#!/bin/sh
# Set the Wi-Fi regulatory country before NetworkManager starts.
#
# Without it the kernel starts in the "world" domain (country 00) and the Wi-Fi chip in its own
# unset one (99), where the 5 GHz radar channels (52-144, e.g. channel 100 at 5500 MHz, which
# many home routers pick) may only be listened to. The country is learned again only after a
# connection succeeds (from the router's beacon), which is too late for the first connection
# after a restart.
#
# The country comes from, in this order:
#   1. wifi-country=XX in homeos-settings.txt on the Windows-readable config partition;
#   2. the country the router announced last time, saved by
#      /etc/NetworkManager/dispatcher.d/50-homeos-wifi-country.
# With neither, nothing is changed.
set -eu

settings_file="/run/rugix/mounts/config/homeos-settings.txt"
learned_file="/run/rugix/state/app/wifi-country"

country=""
if [ -r "$settings_file" ]; then
    while IFS= read -r raw_line || [ -n "$raw_line" ]; do
        line="$(printf '%s' "$raw_line" | tr -d '\r' | sed 's/#.*//; s/^[[:space:]]*//; s/[[:space:]]*$//')"
        case "$line" in
            wifi-country=*) country="${line#wifi-country=}" ;;
        esac
    done < "$settings_file"
fi
if [ -z "$country" ] && [ -r "$learned_file" ]; then
    country="$(tr -d ' \t\r\n' < "$learned_file")"
fi

country="$(printf '%s' "$country" | tr '[:lower:]' '[:upper:]')"
case "$country" in
    [A-Z][A-Z]) ;;
    *) exit 0 ;;
esac
# 00 is the world domain itself, nothing to set.
[ "$country" != "00" ] || exit 0

# Never wait for a Wi-Fi chip here: on a display without Wi-Fi (or in QEMU) none ever
# appears, and blocking NetworkManager would delay Homeview. If the chip appears later,
# 99-homeos-wifi-country.rules runs this script again on the ieee80211 add event.
if ! ls /sys/class/ieee80211/ 2> /dev/null | grep -q .; then
    exit 0
fi

if ! iw reg set "$country"; then
    echo "iw reg set $country failed" >&2
    exit 0
fi
now="$(iw reg get 2> /dev/null | sed -n 's/^country \([0-9A-Z][0-9A-Z]\):.*/\1/p' | tr '\n' ' ')"
echo "Wi-Fi regulatory country set to $country (iw reg get: ${now:-nothing})"
exit 0
