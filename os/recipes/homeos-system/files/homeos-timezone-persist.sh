#!/bin/sh
# Save the active time zone name onto the persistent data partition whenever
# timedatectl updates /etc/localtime.
set -eu

state_dir="/run/rugix/state/app"
[ -d /run/rugix/state ] || exit 0
mkdir -p "$state_dir"

resolved="$(readlink -f /etc/localtime 2>/dev/null || true)"
case "$resolved" in
    /usr/share/zoneinfo/*)
        tz="${resolved#/usr/share/zoneinfo/}"
        ;;
    *)
        exit 0
        ;;
esac

[ -n "$tz" ] || exit 0
tmp="$(mktemp "$state_dir/.timezone.XXXXXX")"
printf '%s\n' "$tz" > "$tmp"
mv -f "$tmp" "$state_dir/timezone"
printf '%s\n' "$tz" > /etc/timezone
