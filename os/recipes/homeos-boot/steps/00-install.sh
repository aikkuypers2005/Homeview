#!/bin/bash
# Bundle the HomeOS boot splash TGA into both kernels' initramfs images and
# install quiet Raspberry Pi 4/5 config.txt and cmdline.txt into the boot tree.
set -euo pipefail

SPLASH_SRC="${RUGIX_PROJECT_DIR}/boot/homeos-splash.tga"
FILES_DIR="${RECIPE_DIR}/files"
BOOT_DIR="${RUGIX_LAYER_DIR}/roots/boot"

if [ ! -f "$SPLASH_SRC" ]; then
    echo "Error: boot splash missing at $SPLASH_SRC" >&2
    exit 1
fi

install -D -m 0644 "$SPLASH_SRC" /lib/firmware/homeos-splash.tga

# Use rpi-splash-screen-support's initramfs hook to embed /lib/firmware/homeos-splash.tga
# into both initramfs8 (Pi 4) and initramfs_2712 (Pi 5).
install -D -m 0755 \
    /usr/share/rpi-splash-screen-support/default-hook.sh \
    /etc/initramfs-tools/hooks/splash-screen-hook.sh
sed -i 's|splash-image-path|homeos-splash.tga|g' /etc/initramfs-tools/hooks/splash-screen-hook.sh

# Ensure squashfs and overlay are in initramfs and rebuild initramfs for every installed kernel.
printf 'squashfs\noverlay\n' > /usr/share/initramfs-tools/modules.d/rugix
update-initramfs -k all -u

install -D -m 0644 "${FILES_DIR}/config.txt" /boot/firmware/config.txt
install -D -m 0644 "${FILES_DIR}/cmdline.txt" /boot/firmware/cmdline.txt

# Refresh Rugix Bakery's boot partition staging tree with the updated initramfs,
# config.txt, and cmdline.txt.
mkdir -p "$BOOT_DIR"
cp -rp /boot/firmware/* "$BOOT_DIR/"
