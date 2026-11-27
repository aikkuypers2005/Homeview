#!/bin/sh
# Restore the saved time zone from the persistent data partition before
# systemd-timedated or Homeview start.
set -eu

state_file="/run/rugix/state/app/timezone"
[ -f "$state_file" ] || exit 0

tz="$(tr -d ' \t\r\n' < "$state_file")"
[ -n "$tz" ] || exit 0

case "$tz" in
    /* | *..*) exit 0 ;;
esac

if [ -f "/usr/share/zoneinfo/$tz" ]; then
    ln -sfn "../usr/share/zoneinfo/$tz" /etc/localtime
    printf '%s\n' "$tz" > /etc/timezone
fi
