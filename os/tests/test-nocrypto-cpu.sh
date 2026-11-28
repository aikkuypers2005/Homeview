#!/usr/bin/env bash
# Verify in QEMU user-mode (qemu-aarch64) with ARMv8 crypto extensions disabled
# (ID_AA64ISAR0 AES/SHA1/SHA2 = 0) that the old -C target-cpu=cortex-a72 build
# (homeos-trial-1 / 1eed95b) crashes with SIGILL (132), while the new plain
# aarch64 build decodes the PNG icon and exits without SIGILL.
set -euo pipefail

usage() {
    echo "Usage: $0 --image <homeos.img> --artifacts <dir> [--old-tag <release-tag>]" >&2
    exit 1
}

IMG=""
ARTIFACTS=""
OLD_TAG="homeos-trial-1"
while [ $# -gt 0 ]; do
    case "$1" in
        --image) IMG="$2"; shift 2 ;;
        --artifacts) ARTIFACTS="$2"; shift 2 ;;
        --old-tag) OLD_TAG="$2"; shift 2 ;;
        *) usage ;;
    esac
done

[ -n "$IMG" ] && [ -n "$ARTIFACTS" ] || usage
mkdir -p "$ARTIFACTS"

WORK_DIR="$(mktemp -d /tmp/homeos-nocrypto-test.XXXXXX)"
cleanup() {
    set +e
    rm -rf "$WORK_DIR"
}
trap cleanup EXIT

LOG="$ARTIFACTS/qemu-nocrypto-cpu.log"
: > "$LOG"

extract_squashfs_file() {
    local src_img="$1"
    local out_sqfs="$2"
    local part5_start part5_size
    part5_start="$(sfdisk --json "$src_img" | python3 -c 'import json,sys; d=json.load(sys.stdin)["partitiontable"]["partitions"]; print(d[4]["start"])')"
    part5_size="$(sfdisk --json "$src_img" | python3 -c 'import json,sys; d=json.load(sys.stdin)["partitiontable"]["partitions"]; print(d[4]["size"])')"
    dd if="$src_img" of="$out_sqfs" bs=512 skip="$part5_start" count="$part5_size" status=none
}

# Extract new system-a rootfs so qemu-aarch64 uses the exact image shared libraries.
extract_squashfs_file "$IMG" "$WORK_DIR/new-system-a.squashfs"
unsquashfs -no-xattrs -d "$WORK_DIR/rootfs" "$WORK_DIR/new-system-a.squashfs" >/dev/null
rm -f "$WORK_DIR/new-system-a.squashfs"

# Extract the old 1eed95b homeview binary from the published homeos-trial-1 release.
if [ -n "$OLD_TAG" ] && gh release view "$OLD_TAG" >/dev/null 2>&1; then
    mkdir -p "$WORK_DIR/old"
    gh release download "$OLD_TAG" -D "$WORK_DIR/old" -p "*.img.xz"
    old_xz="$(ls "$WORK_DIR"/old/*.img.xz | head -n 1)"
    xz -d -c "$old_xz" > "$WORK_DIR/old/old.img"
    rm -f "$old_xz"
    extract_squashfs_file "$WORK_DIR/old/old.img" "$WORK_DIR/old/old-system-a.squashfs"
    rm -f "$WORK_DIR/old/old.img"
    unsquashfs -no-xattrs -d "$WORK_DIR/old/root" "$WORK_DIR/old/old-system-a.squashfs" usr/local/bin/homeview >/dev/null
    cp "$WORK_DIR/old/root/usr/local/bin/homeview" "$WORK_DIR/homeview-old"
    chmod 0755 "$WORK_DIR/homeview-old"
    rm -rf "$WORK_DIR/old"
else
    echo "Warning: release tag '$OLD_TAG' unavailable; skipping old-binary SIGILL comparison." | tee -a "$LOG"
fi

QEMU_USER_IMAGE="homeos-qemu-user:trixie"
if ! docker image inspect "$QEMU_USER_IMAGE" >/dev/null 2>&1; then
    docker build -t "$QEMU_USER_IMAGE" - <<'DOCKERFILE'
FROM debian:trixie-slim
RUN apt-get update && \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        qemu-user gcc libc6-dev && \
    rm -rf /var/lib/apt/lists/*
DOCKERFILE
fi

cat > "$WORK_DIR/probe_isar0.c" <<'EOF'
#include <stdint.h>
#include <stdio.h>
#include <sys/auxv.h>

int main(void) {
    uint64_t isar0 = 0;
    __asm__ volatile("mrs %0, id_aa64isar0_el1" : "=r"(isar0));
    unsigned long hwcap = getauxval(AT_HWCAP);
    unsigned aes = (unsigned)((isar0 >> 4) & 0xf);
    unsigned sha1 = (unsigned)((isar0 >> 8) & 0xf);
    unsigned sha2 = (unsigned)((isar0 >> 12) & 0xf);
    printf("ID_AA64ISAR0=0x%016lx AES=%u SHA1=%u SHA2=%u AT_HWCAP=0x%lx\n",
           (unsigned long)isar0, aes, sha1, sha2, hwcap);
    return (aes == 0 && sha1 == 0 && sha2 == 0) ? 0 : 2;
}
EOF

# Find a QEMU CPU specification where ID_AA64ISAR0 reports AES=0, SHA1=0, SHA2=0.
NOCRYPTO_CPU=""
docker run --rm -v "$WORK_DIR:/work" "$QEMU_USER_IMAGE" \
    gcc -O2 /work/probe_isar0.c -o /work/probe_isar0

{
    echo "=== QEMU CPU property help (aes/pmull/sha) ==="
    docker run --rm "$QEMU_USER_IMAGE" qemu-aarch64 -cpu max,help | grep -iE 'aes|pmull|sha|sve|lse' || true
} >> "$LOG" 2>&1

for candidate in \
    "max,aes=off,pmull=off,sha1=off,sha256=off,sha512=off,sha3=off" \
    "max,aes=off,sha1=off,sha256=off,sha512=off,sha3=off" \
    "cortex-a72,aes=off,pmull=off,sha1=off,sha256=off" \
    "cortex-a53,aes=off,pmull=off,sha1=off,sha256=off"; do
    set +e
    probe_out="$(docker run --rm -v "$WORK_DIR:/work" "$QEMU_USER_IMAGE" \
        sh -c "qemu-aarch64 -cpu '$candidate' /work/probe_isar0; exit \$?" 2>&1)"
    probe_rc=$?
    set -e
    echo "Probe [$candidate] rc=$probe_rc -> $probe_out" | tee -a "$LOG"
    if [ "$probe_rc" -eq 0 ]; then
        NOCRYPTO_CPU="$candidate"
        break
    fi
done

if [ -z "$NOCRYPTO_CPU" ]; then
    echo "Error: QEMU did not expose a CPU model/properties with AES=0 SHA1=0 SHA2=0 in ID_AA64ISAR0" | tee -a "$LOG" >&2
    exit 1
fi
echo "Selected no-crypto QEMU CPU: $NOCRYPTO_CPU" | tee -a "$LOG"

# Verify the new binary survives PNG icon decoding and startup without SIGILL (132).
# Running with no WAYLAND_DISPLAY / DISPLAY executes main() through PNG icon decoding
# (assets/logo/homeview-256.png -> crc32fast) before winit exits on missing display.
# Run qemu-aarch64 under sh -c (never as PID 1) so SIGILL propagates with exit code 132.
set +e
new_out="$(docker run --rm -v "$WORK_DIR:/work" "$QEMU_USER_IMAGE" \
    sh -c "env -i PATH=/usr/local/bin:/usr/bin:/bin HOME=/tmp \
        qemu-aarch64 -L /work/rootfs -cpu '$NOCRYPTO_CPU' \
        /work/rootfs/usr/local/bin/homeview; exit \$?" 2>&1)"
new_rc=$?
set -e
{
    echo "=== New homeview under qemu-aarch64 -cpu $NOCRYPTO_CPU (rc=$new_rc) ==="
    printf '%s\n' "$new_out"
} | tee -a "$LOG"

if [ "$new_rc" -eq 132 ]; then
    echo "Error: new homeview crashed with SIGILL (132) under $NOCRYPTO_CPU" >&2
    exit 1
fi
if ! printf '%s' "$new_out" | grep -q "No config/homeview.toml; using built-in defaults"; then
    echo "Error: new homeview did not reach startup config load under $NOCRYPTO_CPU" >&2
    exit 1
fi

if [ -x "$WORK_DIR/homeview-old" ]; then
    set +e
    old_out="$(docker run --rm -v "$WORK_DIR:/work" "$QEMU_USER_IMAGE" \
        sh -c "env -i PATH=/usr/local/bin:/usr/bin:/bin HOME=/tmp \
            qemu-aarch64 -L /work/rootfs -cpu '$NOCRYPTO_CPU' \
            /work/homeview-old; exit \$?" 2>&1)"
    old_rc=$?
    set -e
    {
        echo "=== Old 1eed95b homeview under qemu-aarch64 -cpu $NOCRYPTO_CPU (rc=$old_rc) ==="
        printf '%s\n' "$old_out"
    } | tee -a "$LOG"

    if [ "$old_rc" -ne 132 ]; then
        echo "Error: expected old 1eed95b homeview to die with SIGILL (132) under $NOCRYPTO_CPU, got rc=$old_rc" >&2
        exit 1
    fi
fi

echo "No-crypto QEMU CPU test succeeded!" | tee -a "$LOG"
