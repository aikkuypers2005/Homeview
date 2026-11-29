#!/bin/sh
# Bring a saved Wi-Fi network back when NetworkManager has given up on it.
#
# After three failed association attempts NetworkManager asks for a new password; with nobody
# to answer at start it fails the attempt with reason 'no-secrets' and then blocks that saved
# network from connecting by itself until someone picks it by hand (seen on the owner's display:
# blocked from 93 s after start until the network was picked again in Homeview at 260 s). An
# explicit `nmcli connection up` lifts that block, so this runs every minute and asks for the
# saved network again while there is no Wi-Fi connection.
set -u

systemctl is-active --quiet NetworkManager.service || exit 0

# Anything Wi-Fi already active (a connection, or the "Homeview Setup" hotspot): leave it be.
if nmcli -t -f TYPE connection show --active 2>/dev/null | grep -q '^802-11-wireless$'; then
    exit 0
fi
# A connection attempt is under way (by NetworkManager itself or from Homeview): do not disturb.
if nmcli -t -f TYPE,STATE device 2>/dev/null | grep -q '^wifi:connecting'; then
    exit 0
fi

# The saved Wi-Fi network that may connect by itself, highest priority first, then the one
# used most recently. The setup hotspot is not a network to join.
best=""
best_priority=0
best_stamp=0
for uuid in $(nmcli -t -f UUID,TYPE connection show 2>/dev/null | sed -n 's/:802-11-wireless$//p'); do
    fields="$(nmcli -t -g connection.id,connection.autoconnect,connection.autoconnect-priority,connection.timestamp,802-11-wireless.mode connection show uuid "$uuid" 2>/dev/null)" || continue
    id="$(printf '%s\n' "$fields" | sed -n 1p)"
    autoconnect="$(printf '%s\n' "$fields" | sed -n 2p)"
    priority="$(printf '%s\n' "$fields" | sed -n 3p)"
    stamp="$(printf '%s\n' "$fields" | sed -n 4p)"
    mode="$(printf '%s\n' "$fields" | sed -n 5p)"
    [ "$id" != "homeview-setup" ] || continue
    [ "$autoconnect" = "yes" ] || continue
    [ "$mode" != "ap" ] || continue
    case "$priority" in -[0-9]* | [0-9]*) ;; *) priority=0 ;; esac
    case "$stamp" in [0-9]*) ;; *) stamp=0 ;; esac
    if [ -z "$best" ] || [ "$priority" -gt "$best_priority" ] ||
        { [ "$priority" -eq "$best_priority" ] && [ "$stamp" -gt "$best_stamp" ]; }; then
        best="$uuid"
        best_priority="$priority"
        best_stamp="$stamp"
    fi
done
[ -n "$best" ] || exit 0

echo "No Wi-Fi connection; asking NetworkManager for saved network $best again"
nmcli --wait 45 connection up uuid "$best" > /dev/null 2>&1 || echo "Not connected yet; trying again in a minute"
exit 0
