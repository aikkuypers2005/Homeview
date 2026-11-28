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
