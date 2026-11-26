#!/bin/sh
# Homeview's safety net for updates. systemd runs this each time before it starts Homeview
# (ExecStartPre in homeview.service).
#
# When Homeview installs an update it keeps the version it was running as "homeview.previous"
# and leaves a note, "update-pending", which it removes once the new version has stayed up
# for a minute. While the note is there this script counts the starts. If the new version
# has been started three times and the note is still there, it is not staying up: the
# previous version is put back and Homeview is told, so that Settings can say what happened.
#
# Usage: homeview-guard.sh [folder]      (the folder Homeview is installed in)

dir="${1:-/opt/homeview}"
program="$dir/homeview"
previous="$dir/homeview.previous"
pending="$dir/update-pending"
attempts="$dir/update-attempts"
rolled_back="$dir/update-rolled-back"
# Starts the new version gets before it is given up on.
allowed=3

# No update waiting to prove itself: nothing to do.
[ -f "$pending" ] || exit 0

# How many starts so far. Anything that is not a small number counts as none.
count=$(cat "$attempts" 2>/dev/null)
case "$count" in
    [0-9] | [1-9][0-9]) ;;
    *) count=0 ;;
esac
count=$((count + 1))

if [ "$count" -le "$allowed" ]; then
    echo "$count" > "$attempts"
    exit 0
fi

# The note reads "<version before> <version after>".
from=""
to=""
read -r from to < "$pending" || true
if [ -f "$previous" ]; then
    if mv -f "$previous" "$program"; then
        echo "${to:-unknown}" > "$rolled_back"
        echo "homeview-guard: Homeview ${to:-?} did not stay up; ${from:-the previous version} is back" >&2
    else
        echo "homeview-guard: could not put the previous version back" >&2
    fi
else
    echo "homeview-guard: Homeview ${to:-?} is not staying up and there is no previous version to put back" >&2
fi
rm -f "$pending" "$attempts"
exit 0
