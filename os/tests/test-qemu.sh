#!/usr/bin/env bash
# Boot the built HomeOS image as an SD card inside QEMU's Raspberry Pi 4B
# machine (raspi4b from Debian Trixie's QEMU 10) twice in sequence, recording
# the full serial console and verifying initramfs root lookup, rugix-ctrl
# first-start partitioning, systemd boot, and homeview.service startup.
set -euo pipefail

usage() {
    echo "Usage: $0 --image <homeos.img> --artifacts <dir>" >&2
    exit 1
}

IMG=""
ARTIFACTS=""
while [ $# -gt 0 ]; do
    case "$1" in
        --image) IMG="$2"; shift 2 ;;
        --artifacts) ARTIFACTS="$2"; shift 2 ;;
        *) usage ;;
    esac
done

[ -n "$IMG" ] && [ -n "$ARTIFACTS" ] || usage
mkdir -p "$ARTIFACTS"

WORK_DIR="$(mktemp -d /tmp/homeos-qemu-test.XXXXXX)"
cleanup() {
    set +e
    rm -rf "$WORK_DIR"
}
trap cleanup EXIT

# Extract boot-a (partition 2) kernel, initramfs, Pi 4B DTB, and cmdline.txt.
PART2_START="$(sfdisk --json "$IMG" | python3 -c 'import json,sys; d=json.load(sys.stdin)["partitiontable"]["partitions"]; print(d[1]["start"])')"
BOOT_A="$IMG@@$((PART2_START * 512))"

mcopy -n -i "$BOOT_A" ::/kernel8.img "$WORK_DIR/kernel8.img"
mcopy -n -i "$BOOT_A" ::/initramfs8 "$WORK_DIR/initramfs8"
mcopy -n -i "$BOOT_A" ::/bcm2711-rpi-4-b.dtb "$WORK_DIR/bcm2711-rpi-4-b.dtb"
mcopy -n -i "$BOOT_A" ::/overlays/disable-bt.dtbo "$WORK_DIR/disable-bt.dtbo"
mtype -i "$BOOT_A" ::/cmdline.txt > "$WORK_DIR/cmdline.txt"

QEMU_CMDLINE="$(python3 - "$WORK_DIR/cmdline.txt" <<'PY'
import sys
from pathlib import Path

raw = Path(sys.argv[1]).read_text().strip()
# Keep root=, rootfstype=, rootwait, init=, panic=, and splash flags intact;
# move console to PL011 serial (ttyAMA0) and turn on console status so every
# boot stage is visible on the serial log.
drop = {
    "console=tty3",
    "console=tty1",
    "loglevel=0",
    "systemd.show_status=false",
    "rd.systemd.show_status=false",
    "udev.log_level=0",
    "rd.udev.log_level=0",
    "rugix.init.quiet",
}
kept = [tok for tok in raw.split() if tok not in drop and not tok.startswith("console=")]
serial_args = [
    "earlycon=pl011,mmio32,0xfe201000",
    "console=ttyAMA0,115200",
    "loglevel=6",
    "systemd.show_status=true",
    "rd.systemd.show_status=true",
]
print(" ".join(serial_args + kept))
PY
)"
echo "QEMU cmdline: $QEMU_CMDLINE"

# Copy image sparsely and resize to 8 GiB (power of 2 required by QEMU's SD model,
# leaving space for Rugix Ctrl to create system-b (2 GiB) and data (~4 GiB)).
cp --sparse=always "$IMG" "$WORK_DIR/card.img"
truncate -s 8G "$WORK_DIR/card.img"

# Build a small Debian Trixie image with QEMU 10 (-machine raspi4b) and dtc (fdtoverlay).
QEMU_IMAGE="homeos-qemu:trixie"
if ! docker image inspect "$QEMU_IMAGE" >/dev/null 2>&1; then
    docker build -t "$QEMU_IMAGE" - <<'DOCKERFILE'
FROM debian:trixie-slim
RUN apt-get update && \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        device-tree-compiler \
        qemu-system-arm && \
    rm -rf /var/lib/apt/lists/*
DOCKERFILE
fi

# Apply overlays/disable-bt.dtbo to our temporary QEMU copy of the Pi 4B DTB so
# PL011 UART0 (fe201000 -> ttyAMA0) is exposed to /dev/console instead of being
# claimed by the Bluetooth serdev node (real Pi firmware applies DT overlays;
# QEMU -dtb does not). The SD card image itself is not modified.
docker run --rm -v "$WORK_DIR:/work" "$QEMU_IMAGE" \
    fdtoverlay -i /work/bcm2711-rpi-4-b.dtb -o /work/bcm2711-rpi-4-b-qemu.dtb /work/disable-bt.dtbo

run_qemu_boot() {
    local boot_num="$1"
    local timeout_secs="$2"
    local log_file="$ARTIFACTS/qemu-boot-${boot_num}.log"
    local container_name="homeos-qemu-boot-${boot_num}-$$"

    : > "$log_file"
    echo "=== Starting QEMU raspi4b boot ${boot_num} (timeout ${timeout_secs}s) ==="

    docker run --rm --name "$container_name" \
        -v "$WORK_DIR:/work" \
        "$QEMU_IMAGE" \
        qemu-system-aarch64 \
            -machine raspi4b \
            -cpu cortex-a72 \
            -m 2G \
            -smp 4 \
            -nographic \
            -no-reboot \
            -kernel /work/kernel8.img \
            -initrd /work/initramfs8 \
            -dtb /work/bcm2711-rpi-4-b-qemu.dtb \
            -drive file=/work/card.img,if=sd,format=raw \
            -append "$QEMU_CMDLINE" \
            -serial stdio \
            -monitor none \
        > "$log_file" 2>&1 &
    local qpid=$!

    local elapsed=0
    local status="timeout"
    while [ "$elapsed" -lt "$timeout_secs" ]; do
        if grep -qE "ALERT! .* does not exist|Dropping to a shell|Kernel panic|VFS: Unable to mount root fs|error during initialization" "$log_file" 2>/dev/null; then
            sleep 5
            status="boot-error"
            break
        fi
        # Strip ANSI color escapes emitted by systemd before matching unit status.
        if sed -E 's/\x1b\[[0-9;?]*[A-Za-z]//g' "$log_file" 2>/dev/null | grep -qE "Started homeview\.service"; then
            sleep 8
            status="started"
            break
        fi
        if ! kill -0 "$qpid" 2>/dev/null; then
            status="exited"
            break
        fi
        sleep 2
        elapsed=$((elapsed + 2))
    done

    docker rm -f "$container_name" >/dev/null 2>&1 || true
    wait "$qpid" 2>/dev/null || true

    echo "QEMU boot ${boot_num} finished with status=${status} after ${elapsed}s"
    if [ "$status" != "started" ]; then
        echo "=== Tail of $log_file ===" >&2
        tail -n 80 "$log_file" >&2 || true
        return 1
    fi
}

echo "Boot 1 formats the ~3.5 GiB data partition (mkfs.ext4) and runs first-boot ldconfig under QEMU TCG, which typically takes 4-6 minutes."
run_qemu_boot 1 420

# Verify Rugix Ctrl laid out partitions 6 (system-b) and 7 (data) on first boot
# and cleared config/.rugix/bootstrap.
python3 - "$WORK_DIR/card.img" <<'PY'
import json, subprocess, sys
from pathlib import Path

img = Path(sys.argv[1])
info = json.loads(subprocess.check_output(["sfdisk", "--json", str(img)], text=True))["partitiontable"]
parts = {idx: p for idx, p in enumerate(info["partitions"], start=1)}
print("Partitions after boot 1:", {k: (v["type"], round(v["size"] * 512 / (1024**2), 1)) for k, v in parts.items()})
assert set(parts.keys()) == {1, 2, 3, 4, 5, 6, 7}, f"Expected 7 partitions after bootstrapping, got {sorted(parts.keys())}"
assert parts[6]["type"].lower() == "83", f"Partition 6 (system-b) type={parts[6]['type']}"
assert parts[7]["type"].lower() == "83", f"Partition 7 (data) type={parts[7]['type']}"

p1_start = parts[1]["start"]
rugix_dir = subprocess.check_output(["mdir", "-b", "-i", f"{img}@@{p1_start * 512}", "::/.rugix"], text=True)
assert "bootstrap" not in rugix_dir, f".rugix/bootstrap should be cleared after first boot:\n{rugix_dir}"
PY

run_qemu_boot 2 180

echo "QEMU raspi4b test: BOTH BOOTS SUCCEEDED"
