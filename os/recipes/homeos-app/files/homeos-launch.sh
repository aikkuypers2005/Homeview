#!/bin/sh
# Start cage + Homeview with optional overrides from homeos-settings.txt on the
# Windows-readable config partition, or automatic fallback when graphics init
# causes Homeview to exit within 20 seconds twice in a row.
set -eu

settings_file="/run/rugix/mounts/config/homeos-settings.txt"
state_dir="/run/homeos-graphics"
failures_file="$state_dir/failures"
quick_starts_file="$state_dir/quick_starts"
choice_file="$state_dir/choice"

mkdir -p "$state_dir"

cfg_graphics=""
cfg_frame_read=""

if [ -r "$settings_file" ]; then
    while IFS= read -r raw_line || [ -n "$raw_line" ]; do
        line="$(printf '%s' "$raw_line" | tr -d '\r' | sed 's/#.*//; s/^[[:space:]]*//; s/[[:space:]]*$//')"
        [ -n "$line" ] || continue
        case "$line" in
            graphics=*)
                val="${line#graphics=}"
                case "$val" in
                    vulkan|gl|auto) cfg_graphics="$val" ;;
                esac
                ;;
            frame-read=*)
                val="${line#frame-read=}"
                case "$val" in
                    on|off) cfg_frame_read="$val" ;;
                esac
                ;;
        esac
    done < "$settings_file"
fi

failures=0
if [ -r "$failures_file" ]; then
    raw_failures="$(cat "$failures_file" 2>/dev/null || echo 0)"
    case "$raw_failures" in
        [0-9]*) failures="$raw_failures" ;;
    esac
fi

quick_starts=0
if [ -r "$quick_starts_file" ]; then
    raw_quick="$(cat "$quick_starts_file" 2>/dev/null || echo 0)"
    case "$raw_quick" in
        [0-9]*) quick_starts="$raw_quick" ;;
    esac
fi

source_desc="auto"
backend="vulkan"
frame_read="on"

if [ "$cfg_graphics" = "vulkan" ] || [ "$cfg_graphics" = "gl" ]; then
    backend="$cfg_graphics"
    source_desc="homeos-settings.txt"
else
    if [ "$failures" -ge 4 ]; then
        backend="gl"
        frame_read="off"
        source_desc="auto-fallback after $failures quick exits"
    elif [ "$failures" -ge 2 ]; then
        backend="gl"
        source_desc="auto-fallback after $failures quick exits"
    fi
fi

if [ "$cfg_frame_read" = "off" ]; then
    frame_read="off"
    source_desc="${source_desc} (frame-read=off from homeos-settings.txt)"
elif [ "$cfg_frame_read" = "on" ]; then
    frame_read="on"
    source_desc="${source_desc} (frame-read=on from homeos-settings.txt)"
fi

export WGPU_BACKEND="$backend"
# Keep the mouse pointer invisible in both cage and Homeview on touch displays.
export XCURSOR_THEME="homeos-blank"
export XCURSOR_SIZE="24"
if [ "$frame_read" = "off" ]; then
    export HOMEVIEW_NO_FRAME_READ=1
else
    unset HOMEVIEW_NO_FRAME_READ || true
fi

printf 'WGPU_BACKEND=%s\nframe_read=%s\nsource=%s\ngraphics_strikes=%s\nquick_exit_strikes=%s\n' \
    "$backend" "$frame_read" "$source_desc" "$failures" "$quick_starts" > "$choice_file"

child_pid=""
forward_signal() {
    if [ -n "$child_pid" ]; then
        kill -TERM "$child_pid" 2>/dev/null || true
    fi
}
trap forward_signal TERM INT

uptime_secs() {
    # Monotonic seconds since boot from /proc/uptime so NTP clock jumps never
    # corrupt the 20-second quick-exit check.
    read -r up _ < /proc/uptime
    printf '%s\n' "${up%%.*}"
}

start_uptime="$(uptime_secs)"
set +e
/usr/bin/cage -s -- /usr/local/bin/homeview --fullscreen "$@" &
child_pid=$!
wait "$child_pid"
rc=$?
set -e
end_uptime="$(uptime_secs)"
elapsed=$((end_uptime - start_uptime))

# Update strike counters on quick exit (< 20s).
if [ "$rc" -eq 0 ] || [ "$elapsed" -ge 20 ]; then
    printf '0\n' > "$failures_file"
    printf '0\n' > "$quick_starts_file"
else
    quick_starts=$((quick_starts + 1))
    printf '%s\n' "$quick_starts" > "$quick_starts_file"

    # SIGILL (132) is an instruction-set fault rather than a graphics problem,
    # so do not count it toward the Vulkan -> GL fallback. Every other quick
    # exit (including graphics driver crashes like SIGSEGV 139) counts.
    if [ "$rc" -ne 132 ]; then
        printf '%s\n' "$((failures + 1))" > "$failures_file"
    fi

    # After six quick-exit failures, stop blinking rapidly: show plain instructions
    # on tty1 and wait 30 seconds before systemd retries.
    if [ "$quick_starts" -ge 6 ]; then
        printf '\033[2J\033[H\nHomeview could not start.\nPut this SD card in a PC.\nRead homeos-report.txt on the card to see why.\n' > /dev/tty1 2>/dev/null || true
        sleep 30 &
        child_pid=$!
        wait "$child_pid" || true
    fi
fi

exit "$rc"
