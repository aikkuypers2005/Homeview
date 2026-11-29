#!/bin/bash
# Install HomeOS Debian packages from os/packages.txt, strip unwanted extras,
# lock down consoles/timers/SSH, create the unprivileged homeview user, and
# install Rugix state, audio, timezone, SSH-on-demand, and boot-report units.
set -euo pipefail

FILES_DIR="${RECIPE_DIR}/files"
PKG_LIST="${RUGIX_PROJECT_DIR}/packages.txt"

if [ ! -f "$PKG_LIST" ]; then
    echo "Error: package list not found at $PKG_LIST" >&2
    exit 1
fi

mapfile -t PACKAGES < <(sed 's/#.*//' "$PKG_LIST" | tr -s ' \t\n' '\n' | grep -v '^$')
if [ "${#PACKAGES[@]}" -eq 0 ]; then
    echo "Error: no packages found in $PKG_LIST" >&2
    exit 1
fi

apt-get update -y
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${PACKAGES[@]}"

# Remove kernel headers installed by core/rpi-debian-setup (plus cron and any
# man/doc/locale packages) so no compilers, headers, cron, manuals, or extra
# locales remain in the read-only image.
DEBIAN_FRONTEND=noninteractive apt-get purge -y \
    'linux-headers-*' \
    cron cron-daemon-common \
    man-db manpages info install-info locales gcc cpp g++ make || true
DEBIAN_FRONTEND=noninteractive apt-get autoremove --purge -y

# Remove leftover docs, man pages, info files, and extra locales from the bootstrap layer.
find /usr/share/doc -mindepth 2 ! -name 'copyright' -delete 2>/dev/null || true
find /usr/share/doc -type d -empty -delete 2>/dev/null || true
rm -rf /usr/share/man/* /usr/share/info/* /usr/share/groff/* /usr/share/lintian/* /usr/share/linda/*
find /usr/share/locale -mindepth 1 -maxdepth 1 ! -name 'locale.alias' -exec rm -rf {} + 2>/dev/null || true

# Lock root password and create the ordinary unprivileged user 'homeview' (no password).
passwd -l root
if ! id -u homeview >/dev/null 2>&1; then
    useradd \
        --uid 1000 \
        --create-home \
        --home-dir /var/lib/homeview \
        --shell /usr/sbin/nologin \
        --groups video,render,input,audio,tty \
        homeview
fi
passwd -l homeview
install -d -m 0755 -o homeview -g homeview /var/lib/homeview /var/lib/homeview/config

# Ensure persisted directories exist with proper ownership so Rugix Ctrl's initial
# cp -a copies them cleanly into /run/rugix/mounts/data/state/default/persist/.
install -d -m 0700 -o root -g root /etc/NetworkManager/system-connections
install -d -m 0755 -o root -g root /var/lib/NetworkManager
if id -u systemd-timesync >/dev/null 2>&1; then
    install -d -m 0755 -o systemd-timesync -g systemd-timesync /var/lib/systemd/timesync
else
    install -d -m 0755 -o root -g root /var/lib/systemd/timesync
fi

# Install Rugix bootstrapping and state persistence config.
install -D -m 0644 "${FILES_DIR}/bootstrapping.toml" /etc/rugix/bootstrapping.toml
install -D -m 0644 "${FILES_DIR}/state.toml" /etc/rugix/state.toml
install -D -m 0644 "${FILES_DIR}/state-homeos.toml" /etc/rugix/state/homeos.toml

# Install journald, sysctl, NetworkManager, and SSH config drop-ins.
install -D -m 0644 "${FILES_DIR}/journald-homeos.conf" /etc/systemd/journald.conf.d/homeos.conf
install -D -m 0644 "${FILES_DIR}/sysctl-homeos.conf" /etc/sysctl.d/90-homeos.conf
install -D -m 0644 "${FILES_DIR}/nm-homeos.conf" /etc/NetworkManager/conf.d/homeos.conf
install -D -m 0644 "${FILES_DIR}/sshd-homeos.conf" /etc/ssh/sshd_config.d/90-homeos.conf

# Install runtime helper scripts and systemd units.
install -D -m 0755 "${FILES_DIR}/homeos-audio-init.sh" /usr/local/bin/homeos-audio-init.sh
install -D -m 0644 "${FILES_DIR}/homeos-audio-init.service" /etc/systemd/system/homeos-audio-init.service

install -D -m 0755 "${FILES_DIR}/homeos-timezone-restore.sh" /usr/local/bin/homeos-timezone-restore.sh
install -D -m 0644 "${FILES_DIR}/homeos-timezone-restore.service" /etc/systemd/system/homeos-timezone-restore.service
install -D -m 0755 "${FILES_DIR}/homeos-timezone-persist.sh" /usr/local/bin/homeos-timezone-persist.sh
install -D -m 0644 "${FILES_DIR}/homeos-timezone-persist.service" /etc/systemd/system/homeos-timezone-persist.service
install -D -m 0644 "${FILES_DIR}/homeos-timezone-persist.path" /etc/systemd/system/homeos-timezone-persist.path

install -D -m 0755 "${FILES_DIR}/homeos-ssh-check.sh" /usr/local/bin/homeos-ssh-check.sh
install -D -m 0644 "${FILES_DIR}/homeos-ssh-check.service" /etc/systemd/system/homeos-ssh-check.service

install -D -m 0755 "${FILES_DIR}/homeos-report.sh" /usr/local/bin/homeos-report.sh
install -D -m 0644 "${FILES_DIR}/homeos-report.service" /etc/systemd/system/homeos-report.service
install -D -m 0644 "${FILES_DIR}/homeos-report.timer" /etc/systemd/system/homeos-report.timer

# Wi-Fi after a restart: the regulatory country before NetworkManager starts (remembered from
# the router), and a retry while NetworkManager has given up on the saved network.
install -D -m 0755 "${FILES_DIR}/homeos-wifi-country.sh" /usr/local/bin/homeos-wifi-country.sh
install -D -m 0644 "${FILES_DIR}/homeos-wifi-country.service" /etc/systemd/system/homeos-wifi-country.service
install -D -m 0644 "${FILES_DIR}/99-homeos-wifi-country.rules" /etc/udev/rules.d/99-homeos-wifi-country.rules
install -D -m 0755 "${FILES_DIR}/nm-dispatcher-wifi-country.sh" /etc/NetworkManager/dispatcher.d/50-homeos-wifi-country
install -D -m 0755 "${FILES_DIR}/homeos-wifi-retry.sh" /usr/local/bin/homeos-wifi-retry.sh
install -D -m 0644 "${FILES_DIR}/homeos-wifi-retry.service" /etc/systemd/system/homeos-wifi-retry.service
install -D -m 0644 "${FILES_DIR}/homeos-wifi-retry.timer" /etc/systemd/system/homeos-wifi-retry.timer

# Enable required services and timers.
systemctl enable \
    seatd.service \
    NetworkManager.service \
    systemd-timesyncd.service \
    polkit.service \
    homeos-audio-init.service \
    homeos-timezone-restore.service \
    homeos-timezone-persist.path \
    homeos-ssh-check.service \
    homeos-report.timer \
    homeos-wifi-country.service \
    homeos-wifi-retry.timer

# Disable SSH by default (only started by homeos-ssh-check if a key is on config).
systemctl disable ssh.service ssh.socket 2>/dev/null || true

# Mask every console login prompt, apt/package timers, and network-online wait units.
systemctl mask \
    getty@.service \
    serial-getty@.service \
    console-getty.service \
    container-getty@.service \
    autovt@.service \
    apt-daily.timer \
    apt-daily-upgrade.timer \
    dpkg-db-backup.timer \
    e2scrub_all.timer \
    e2scrub_reap.service \
    NetworkManager-wait-online.service \
    systemd-networkd-wait-online.service

# Record the exact installed Debian package list with sizes for workflow artifacts and checks.
dpkg-query -W -f='${Installed-Size}\t${Package}\t${Version}\n' | sort -rn > /etc/homeos-packages.tsv
