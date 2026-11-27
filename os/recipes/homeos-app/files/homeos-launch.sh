#!/bin/sh
# Start cage + Homeview with optional overrides from homeos-settings.txt on the
# Windows-readable config partition, or automatic fallback when graphics init
# causes Homeview to exit within 20 seconds twice in a row.
set -eu

settings_file="/run/rugix/mounts/config/homeos-settings.txt"
state_dir="/run/homeos-graphics"
failures_file="$state_dir/failures"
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
if [ "$frame_read" = "off" ]; then
    export HOMEVIEW_NO_FRAME_READ=1
else
    unset HOMEVIEW_NO_FRAME_READ || true
fi

printf 'WGPU_BACKEND=%s\nframe_read=%s\nsource=%s\nquick_exit_strikes=%s\n' \
    "$backend" "$frame_read" "$source_desc" "$failures" > "$choice_file"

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

# Update quick-exit strike counter for automatic graphics fallback on next restart.
if [ "$rc" -eq 0 ] || [ "$elapsed" -ge 20 ]; then
    printf '0\n' > "$failures_file"
else
    printf '%s\n' "$((failures + 1))" > "$failures_file"
fi

exit "$rc"
