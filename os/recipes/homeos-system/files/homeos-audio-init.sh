#!/bin/sh
# Ensure playback channels are unmuted on boot so the Homeview chime is audible.
# Ignore errors when a card or mixer control does not exist (e.g. headless/CI).
set -eu

command -v amixer >/dev/null 2>&1 || exit 0
[ -r /proc/asound/cards ] || exit 0

for card_dir in /proc/asound/card[0-9]*; do
    [ -d "$card_dir" ] || continue
    card="${card_dir##*/card}"
    for ctrl in Master PCM Headphone HDMI; do
        amixer -q -c "$card" sset "$ctrl" unmute 2>/dev/null || true
    done
done
exit 0
