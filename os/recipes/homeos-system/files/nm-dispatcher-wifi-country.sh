#!/bin/sh
# NetworkManager dispatcher: once Wi-Fi is up, remember the country the router announced, so
# that homeos-wifi-country.sh can set it at the next start before the first connection.
# Writes to the data partition only when the country actually changed.
set -eu

interface="${1:-}"
action="${2:-}"
[ "$action" = "up" ] || exit 0
[ -n "$interface" ] && [ -d "/sys/class/net/$interface/wireless" ] || exit 0
[ -d /run/rugix/state ] || exit 0

# The first "country XX:" line of `iw reg get` is the global domain, which follows the
# router's country element after association.
country="$(iw reg get 2>/dev/null | sed -n 's/^country \([A-Z][A-Z]\):.*/\1/p' | head -n 1)"
case "$country" in
    [A-Z][A-Z]) ;;
    *) exit 0 ;;
esac
[ "$country" != "00" ] || exit 0

state_dir="/run/rugix/state/app"
mkdir -p "$state_dir"
old="$(cat "$state_dir/wifi-country" 2>/dev/null || true)"
[ "$old" = "$country" ] && exit 0
tmp="$(mktemp "$state_dir/.wifi-country.XXXXXX")"
printf '%s\n' "$country" > "$tmp"
mv -f "$tmp" "$state_dir/wifi-country"
