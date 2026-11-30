#!/bin/bash
# Install the Homeview binary, launcher wrapper, version stamp, systemd kiosk unit,
# and the deploy/*.rules files adapted for the unprivileged "homeview" user.
set -euo pipefail

STAGE_DIR="${RUGIX_PROJECT_DIR}/.stage"
FILES_DIR="${RECIPE_DIR}/files"

if [ ! -x "${STAGE_DIR}/bin/homeview" ]; then
    echo "Error: staged Homeview binary missing at ${STAGE_DIR}/bin/homeview" >&2
    echo "Run os/stage-inputs.sh before running Rugix Bakery." >&2
    exit 1
fi

install -D -m 0755 "${STAGE_DIR}/bin/homeview" /usr/local/bin/homeview
install -D -m 0755 "${FILES_DIR}/homeos-launch.sh" /usr/local/bin/homeos-launch.sh
install -D -m 0644 "${STAGE_DIR}/homeos-version" /etc/homeos-version

for rule in 50-homeview-network.rules 50-homeview-power.rules 50-homeview-time.rules; do
    install -D -m 0644 "${STAGE_DIR}/polkit/${rule}" "/etc/polkit-1/rules.d/${rule}"
done
install -D -m 0644 "${STAGE_DIR}/udev/99-backlight.rules" /etc/udev/rules.d/99-backlight.rules

install -D -m 0644 "${FILES_DIR}/homeview.service" /etc/systemd/system/homeview.service
systemctl enable homeview.service

# Install a 1x1 fully transparent Xcursor theme as the system default so cage
# (wlroots) and Homeview never draw a mouse pointer on the touch display, even
# when a touchscreen controller also exposes a pointer device.
BLANK_CURSOR_DIR="/usr/share/icons/homeos-blank/cursors"
install -d -m 0755 "${BLANK_CURSOR_DIR}" /usr/share/icons/default
cat > /usr/share/icons/homeos-blank/index.theme <<'EOF'
[Icon Theme]
Name=HomeOS Blank
Comment=Invisible cursor theme for the touch-only HomeOS display
EOF
cat > /usr/share/icons/default/index.theme <<'EOF'
[Icon Theme]
Name=Default
Inherits=homeos-blank
EOF

# 68-byte Xcursor binary: "Xcur" header (16B) + 1 TOC entry (12B) +
# 1x1 ARGB8888 image chunk header (36B, nominal size 24, hotspot 0,0, delay 50ms) +
# 1 transparent pixel (4 zero bytes).
printf '\x58\x63\x75\x72\x10\x00\x00\x00\x00\x00\x01\x00\x01\x00\x00\x00\x02\x00\xfd\xff\x18\x00\x00\x00\x1c\x00\x00\x00\x24\x00\x00\x00\x02\x00\xfd\xff\x18\x00\x00\x00\x01\x00\x00\x00\x01\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x32\x00\x00\x00\x00\x00\x00\x00' \
    > "${BLANK_CURSOR_DIR}/left_ptr"
chmod 0644 "${BLANK_CURSOR_DIR}/left_ptr"

for cursor_name in \
    default arrow top_left_arrow left_arrow \
    pointer hand2 hand1 hand pointing_hand \
    progress left_ptr_watch wait watch \
    grab openhand fleur grabbing closedhand \
    crosshair cross text xterm ibeam \
    ew-resize ns-resize nesw-resize nwse-resize \
    not-allowed zoom-in zoom-out cell move copy help \
    context-menu vertical-text alias no-drop \
    e-resize n-resize ne-resize nw-resize s-resize se-resize sw-resize w-resize \
    col-resize row-resize all-scroll dnd-ask all-resize; do
    ln -sf left_ptr "${BLANK_CURSOR_DIR}/${cursor_name}"
done
