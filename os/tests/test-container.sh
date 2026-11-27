#!/usr/bin/env bash
# Boot the image's system-a rootfs inside a systemd-nspawn container on the runner
# (no Pi involved) with cage on a headless screen and software Vulkan, capture
# Homeview's initial screen (--capture) and a sample homeos-report.txt.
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

WORK_DIR="$(mktemp -d /tmp/homeos-container-test.XXXXXX)"
CONTAINER_NAME="homeos-ci-$$"
NSPAWN_PID=""

cleanup() {
    set +e
    if [ -n "$NSPAWN_PID" ] && kill -0 "$NSPAWN_PID" 2>/dev/null; then
        machinectl terminate "$CONTAINER_NAME" >/dev/null 2>&1 || true
        sleep 2
        kill -TERM "$NSPAWN_PID" >/dev/null 2>&1 || true
        wait "$NSPAWN_PID" 2>/dev/null || true
    fi
    rm -rf "$WORK_DIR"
}
trap cleanup EXIT

# Extract partition 5 (system-a SquashFS) from the image.
PART5_START="$(sfdisk --json "$IMG" | python3 -c 'import json,sys; d=json.load(sys.stdin)["partitiontable"]["partitions"]; print(d[4]["start"])')"
PART5_SIZE="$(sfdisk --json "$IMG" | python3 -c 'import json,sys; d=json.load(sys.stdin)["partitiontable"]["partitions"]; print(d[4]["size"])')"

dd if="$IMG" of="$WORK_DIR/system-a.squashfs" bs=512 skip="$PART5_START" count="$PART5_SIZE" status=none
unsquashfs -no-xattrs -d "$WORK_DIR/rootfs" "$WORK_DIR/system-a.squashfs" >/dev/null
rm -f "$WORK_DIR/system-a.squashfs"

ROOTFS="$WORK_DIR/rootfs"

# Simulate Rugix Ctrl's first-boot writable state setup with empty Homeview config
# so Homeview opens the Setup Assistant's "hello" screen.
mkdir -p "$ROOTFS/run/rugix/state/app"
chown -R 1000:1000 "$ROOTFS/var/lib/homeview"
systemd-machine-id-setup --root="$ROOTFS" >/dev/null 2>&1 || printf '0123456789abcdef0123456789abcdef\n' > "$ROOTFS/etc/machine-id"

# Test-only systemd drop-in: run homeos-launch.sh with a virtual headless output
# and software Vulkan (lavapipe), passing --capture so Homeview saves a screenshot after 5s.
mkdir -p "$ROOTFS/etc/systemd/system/homeview.service.d"
cat > "$ROOTFS/etc/systemd/system/homeview.service.d/ci-capture.conf" <<'EOF'
[Service]
Environment=WLR_BACKENDS=headless
Environment=WLR_HEADLESS_OUTPUTS=1
Environment=WLR_RENDERER=pixman
Environment=LIBSEAT_BACKEND=noop
Environment=RUST_LOG=info,homeview=debug
ExecStart=
ExecStart=/usr/local/bin/homeos-launch.sh --capture /var/lib/homeview/ci-capture.png
Restart=no
EOF

echo "Booting HomeOS system-a in systemd-nspawn container ($CONTAINER_NAME)..."
systemd-nspawn \
    --boot \
    --directory="$ROOTFS" \
    --machine="$CONTAINER_NAME" \
    --quiet \
    > "$WORK_DIR/nspawn.log" 2>&1 &
NSPAWN_PID=$!

CAPTURE_HOST_PATH="$ROOTFS/var/lib/homeview/ci-capture.png"
for i in $(seq 1 90); do
    if [ -s "$CAPTURE_HOST_PATH" ]; then
        break
    fi
    if ! kill -0 "$NSPAWN_PID" 2>/dev/null; then
        echo "Error: container exited before capture completed." >&2
        cat "$WORK_DIR/nspawn.log" >&2 || true
        exit 1
    fi
    sleep 1
done

if [ ! -s "$CAPTURE_HOST_PATH" ]; then
    echo "Error: Homeview did not produce $CAPTURE_HOST_PATH within 90 seconds." >&2
    systemd-run --machine="$CONTAINER_NAME" --pipe --wait journalctl -u homeview.service --no-pager >&2 || true
    cat "$WORK_DIR/nspawn.log" >&2 || true
    exit 1
fi

cp "$CAPTURE_HOST_PATH" "$ARTIFACTS/homeview-capture.png"

# Verify the captured PNG is valid and not a single solid colour.
python3 - "$ARTIFACTS/homeview-capture.png" <<'PY'
import struct, sys, zlib
from pathlib import Path

data = Path(sys.argv[1]).read_bytes()
assert data[:8] == b"\x89PNG\r\n\x1a\n", "Captured file is not a valid PNG"
width, height = struct.unpack(">II", data[16:24])
print(f"Captured PNG dimensions: {width}x{height} ({len(data)} bytes)")
assert width >= 800 and height >= 600, f"Unexpectedly small capture: {width}x{height}"
assert len(data) > 5000, f"Captured PNG is suspiciously tiny ({len(data)} bytes)"

# Check that IDAT chunks do not decompress to uniform bytes (all-black/blank screen).
pos = 8
idat = bytearray()
while pos < len(data):
    length = struct.unpack(">I", data[pos:pos+4])[0]
    ctype = data[pos+4:pos+8]
    if ctype == b"IDAT":
        idat.extend(data[pos+8:pos+8+length])
    pos += 12 + length
raw = zlib.decompress(bytes(idat))
assert len(set(raw[:65536])) > 4, "Captured PNG appears uniform/blank"
PY

# Generate a sample homeos-report.txt from inside the running container.
# Write under /var/lib/homeview (on the container rootfs, unlike container /tmp
# which is a separate tmpfs invisible to the host).
if ! systemd-run --machine="$CONTAINER_NAME" --pipe --wait \
    /usr/local/bin/homeos-report.sh --output /var/lib/homeview/sample-homeos-report.txt; then
    echo "Warning: systemd-run failed; retrying report generation via nsenter" >&2
    LEADER_PID="$(machinectl show "$CONTAINER_NAME" -p Leader --value)"
    nsenter --target "$LEADER_PID" --mount --uts --ipc --net --pid \
        /usr/local/bin/homeos-report.sh --output /var/lib/homeview/sample-homeos-report.txt
fi
cp "$ROOTFS/var/lib/homeview/sample-homeos-report.txt" "$ARTIFACTS/homeos-report.txt"
grep -q "=== 1. Raspberry Pi, Bootloader, Power & Temperature ===" "$ARTIFACTS/homeos-report.txt"
grep -q "=== 3. Homeview Graphics Choice, Restarts & Data Folder ===" "$ARTIFACTS/homeos-report.txt"
grep -q "=== 13. Last 100 Lines from Homeview & Cage ===" "$ARTIFACTS/homeos-report.txt"

echo "Container test succeeded! Artifacts saved to $ARTIFACTS"
