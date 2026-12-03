#!/bin/bash
# Write a plain-language diagnostic report (homeos-report.txt) to the
# Windows-readable config partition after boot, or to stdout / --output <file>.
# Rotates the previous boot's report to homeos-report-previous.txt once per boot
# and writes atomically via a temporary file + rename + sync.
set -uo pipefail

config_dir="/run/rugix/mounts/config"
output_mode="config"
output_file="$config_dir/homeos-report.txt"

while [ $# -gt 0 ]; do
    case "$1" in
        --stdout)
            output_mode="stdout"
            shift
            ;;
        --output)
            output_mode="file"
            output_file="${2:-}"
            if [ -z "$output_file" ]; then
                echo "Error: --output requires a file path" >&2
                exit 1
            fi
            shift 2
            ;;
        *)
            echo "Usage: $0 [--stdout | --output <file>]" >&2
            exit 1
            ;;
    esac
done

# Wait briefly if systemd is still finishing early boot so systemd-analyze has totals.
for _ in 1 2 3 4 5 6 7 8 9 10; do
    if systemd-analyze time >/dev/null 2>&1; then
        break
    fi
    sleep 1
done

tmp_report="$(mktemp /tmp/homeos-report.XXXXXX)"
cleanup() {
    rm -f "$tmp_report"
}
trap cleanup EXIT

read_dt_string() {
    local path="$1"
    if [ -r "$path" ]; then
        tr -d '\0' < "$path"
    fi
}

homeos_ver="$(cat /etc/homeos-version 2>/dev/null || echo 'unknown')"
up_secs="$(awk '{print $1}' /proc/uptime 2>/dev/null || echo 'unknown')"

{
    echo "================================================================"
    echo "HomeOS Start-up Report"
    echo "Build: $homeos_ver"
    echo "Generated: $(date -u '+%Y-%m-%d %H:%M:%S UTC' 2>/dev/null || date)"
    echo "Time since start: ${up_secs}s"
    echo "================================================================"
    echo

    echo "=== 1. Raspberry Pi, Bootloader, Power & Temperature ==="
    pi_model="$(read_dt_string /proc/device-tree/model || true)"
    pi_serial="$(read_dt_string /proc/device-tree/serial-number || true)"
    echo "Board model: ${pi_model:-Unknown (not running on Raspberry Pi hardware)}"
    echo "Board serial: ${pi_serial:-Unavailable}"

    if command -v vcgencmd >/dev/null 2>&1 && vcgencmd bootloader_version >/dev/null 2>&1; then
        echo "Bootloader (vcgencmd):"
        vcgencmd bootloader_version 2>&1 | sed 's/^/  /'
        echo "Power / throttling (vcgencmd get_throttled):"
        vcgencmd get_throttled 2>&1 | sed 's/^/  /'
        echo "Chip temperature (vcgencmd measure_temp):"
        vcgencmd measure_temp 2>&1 | sed 's/^/  /'
    else
        echo "Bootloader (vcgencmd): unavailable (no VideoCore firmware interface)"
    fi

    if [ -r /sys/class/thermal/thermal_zone0/temp ]; then
        mc="$(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null || echo 0)"
        if [ "$mc" -gt 0 ] 2>/dev/null; then
            echo "Thermal zone 0: $((mc / 1000)).$(( (mc % 1000) / 100 )) C"
        fi
    fi

    bl_ver="$(read_dt_string /proc/device-tree/chosen/bootloader/version || true)"
    bl_ts_file="/proc/device-tree/chosen/bootloader/build-timestamp"
    if [ -n "$bl_ver" ] || [ -r "$bl_ts_file" ]; then
        echo "Bootloader (device-tree):"
        [ -n "$bl_ver" ] && echo "  Version: $bl_ver"
        if [ -r "$bl_ts_file" ]; then
            bl_ts="$(od -An -t u4 --endian=big "$bl_ts_file" 2>/dev/null | tr -d ' \n' || true)"
            if [ -n "$bl_ts" ] && [ "$bl_ts" -gt 0 ] 2>/dev/null; then
                bl_date="$(date -u -d "@$bl_ts" '+%Y-%m-%d %H:%M:%S UTC' 2>/dev/null || echo "$bl_ts")"
                echo "  Build date: $bl_date (epoch $bl_ts)"
            fi
        fi
    fi
    echo

    echo "=== 2. HomeOS Version, Active Copy, Storage & Memory ==="
    echo "HomeOS build: $homeos_ver"
    echo "Kernel: $(uname -a)"

    if command -v rugix-ctrl >/dev/null 2>&1 && rugix_info="$(rugix-ctrl system info 2>/dev/null)"; then
        echo "Rugix system info:"
        printf '%s\n' "$rugix_info" | sed 's/^/  /'
    else
        cmdline="$(cat /proc/cmdline 2>/dev/null || true)"
        case "$cmdline" in
            *partuuid=*-05* | *PARTUUID=*-05*) active_copy="A (partition 5)" ;;
            *partuuid=*-06* | *PARTUUID=*-06*) active_copy="B (partition 6)" ;;
            *) active_copy="unavailable (container or non-Rugix boot)" ;;
        esac
        echo "Active copy: $active_copy"
    fi

    echo "Memory:"
    free -h 2>&1 | sed 's/^/  /'

    echo "Partitions (data area and second system copy):"
    if command -v lsblk >/dev/null 2>&1; then
        lsblk -o NAME,SIZE,FSTYPE,PARTUUID,MOUNTPOINT 2>&1 | sed 's/^/  /'
    fi
    if [ -d /run/rugix/mounts/data ]; then
        echo "Data area usage:"
        df -h /run/rugix/mounts/data 2>&1 | sed 's/^/  /'
    fi
    if [ -d /run/rugix/mounts/system ]; then
        echo "System partition usage:"
        df -h /run/rugix/mounts/system 2>&1 | sed 's/^/  /'
    fi
    echo

    echo "=== 3. Homeview Graphics Choice, Service Status, Permissions & Data Folder ==="
    echo "Contents of /run/homeos-graphics/:"
    if [ -d /run/homeos-graphics ]; then
        ls -la /run/homeos-graphics 2>&1 | sed 's/^/  /' || true
        for gf in /run/homeos-graphics/*; do
            [ -e "$gf" ] || continue
            if [ -f "$gf" ]; then
                echo "  --- $(basename "$gf") ---"
                sed 's/^/    /' "$gf" 2>&1 || true
            fi
        done
    else
        echo "  (/run/homeos-graphics does not exist)"
    fi

    n_restarts="$(systemctl show homeview.service -p NRestarts --value 2>/dev/null || echo 'unknown')"
    echo "Homeview service restarts (NRestarts): $n_restarts"
    echo "Service status (systemctl status homeview.service seatd.service):"
    systemctl status homeview.service seatd.service --no-pager -l 2>&1 | sed 's/^/  /' || true

    echo "User homeview (id):"
    id homeview 2>&1 | sed 's/^/  /' || true
    hv_pids="$(pgrep -u homeview 2>/dev/null || true)"
    if [ -n "$hv_pids" ]; then
        echo "Running homeview process credentials (/proc/<pid>/status):"
        for hv_pid in $hv_pids; do
            if [ -r "/proc/$hv_pid/status" ]; then
                echo "  PID $hv_pid ($(tr '\0' ' ' < "/proc/$hv_pid/cmdline" 2>/dev/null || true)):"
                grep -E '^(Uid|Gid|Groups):' "/proc/$hv_pid/status" 2>/dev/null | sed 's/^/    /' || true
            fi
        done
    else
        echo "Running homeview processes: none at report time"
    fi

    echo "Seat & session state (loginctl):"
    echo "  list-sessions:"
    loginctl list-sessions --no-pager 2>&1 | sed 's/^/    /' || true
    echo "  list-seats:"
    loginctl list-seats --no-pager 2>&1 | sed 's/^/    /' || true

    echo "Display/seat/TTY device nodes (ls -l /dev/dri /dev/input /run/seatd.sock /dev/tty0 /dev/tty1):"
    ls -l /dev/dri /dev/input /run/seatd.sock /dev/tty0 /dev/tty1 2>&1 | sed 's/^/  /' || true

    echo "Vulkan devices (vulkaninfo --summary as homeview, 10s limit):"
    if command -v vulkaninfo >/dev/null 2>&1; then
        (
            cd /var/lib/homeview 2>/dev/null || true
            runuser -u homeview -- env -i \
                PATH=/usr/local/bin:/usr/bin:/bin \
                HOME=/var/lib/homeview \
                USER=homeview \
                XDG_RUNTIME_DIR=/run/homeview-run \
                WLR_LIBINPUT_NO_DEVICES=1 \
                WGPU_BACKEND=vulkan \
                timeout 10s vulkaninfo --summary 2>&1
        ) | sed 's/^/  /' || true
    else
        echo "  (vulkaninfo not installed)"
    fi

    echo "Homeview data folder (/var/lib/homeview and config/):"
    ls -la /var/lib/homeview /var/lib/homeview/config 2>&1 | sed 's/^/  /'
    echo

    echo "=== 4. Screens & Display Modes ==="
    if [ -e /dev/fb0 ]; then
        echo "Framebuffer /dev/fb0: exists ($(ls -l /dev/fb0 2>&1 || true))"
    else
        echo "Framebuffer /dev/fb0: missing"
    fi
    connected_hdmi=""
    for conn in /sys/class/drm/card*-HDMI-*; do
        [ -e "$conn" ] || continue
        if [ "$(cat "$conn/status" 2>/dev/null || true)" = "connected" ]; then
            connected_hdmi="${connected_hdmi:+$connected_hdmi, }$(basename "$conn")"
        fi
    done
    if [ -n "$connected_hdmi" ]; then
        echo "Connected DRM HDMI connector(s): $connected_hdmi"
    else
        echo "Connected DRM HDMI connector(s): none"
    fi
    found_drm=0
    for conn in /sys/class/drm/card*-*; do
        [ -e "$conn" ] || continue
        found_drm=1
        cname="$(basename "$conn")"
        cstatus="$(cat "$conn/status" 2>/dev/null || echo 'unknown')"
        cenabled="$(cat "$conn/enabled" 2>/dev/null || echo 'unknown')"
        echo "Connector $cname: status=$cstatus, enabled=$cenabled"
        if [ -r "$conn/modes" ]; then
            modes_data="$(head -n 20 "$conn/modes" 2>/dev/null || true)"
            if [ -n "$modes_data" ]; then
                echo "  Available modes:"
                printf '%s\n' "$modes_data" | sed 's/^/    /'
            else
                echo "  Available modes: none"
            fi
        else
            echo "  Available modes: none"
        fi
    done
    if [ "$found_drm" -eq 0 ]; then
        echo "No DRM display connectors found in /sys/class/drm."
    fi
    if [ -r /sys/class/graphics/fb0/virtual_size ]; then
        echo "Framebuffer fb0 virtual size: $(cat /sys/class/graphics/fb0/virtual_size 2>/dev/null || true)"
    fi
    echo "Display mode notes from cage/Homeview logs:"
    mode_lines="$(journalctl -u homeview.service --no-pager 2>/dev/null | grep -iE 'mode|resolution|scale|output|display|vulkan|adapter|wgpu|gl' | tail -n 15 || true)"
    if [ -n "$mode_lines" ]; then
        printf '%s\n' "$mode_lines" | sed 's/^/  /'
    else
        echo "  (no mode lines logged yet)"
    fi
    echo

    echo "=== 5. Touch & Other Input Devices ==="
    if [ -r /proc/bus/input/devices ]; then
        input_devs="$(grep -E '^(I:|N:|P:|H:)' /proc/bus/input/devices 2>/dev/null || true)"
        if [ -n "$input_devs" ]; then
            printf '%s\n' "$input_devs" | sed 's/^/  /'
        else
            echo "No input devices found in /proc/bus/input/devices."
        fi
    else
        echo "No input devices found (/proc/bus/input/devices unreadable)."
    fi
    if [ -d /dev/input/by-id ]; then
        echo "Input links (/dev/input/by-id):"
        ls -1 /dev/input/by-id 2>/dev/null | sed 's/^/  /' || true
    fi
    echo

    echo "=== 6. Sound Devices ==="
    if command -v aplay >/dev/null 2>&1; then
        aplay -l 2>&1 | sed 's/^/  /' || true
    fi
    if [ -r /proc/asound/cards ]; then
        asound_cards="$(cat /proc/asound/cards 2>/dev/null || true)"
        if printf '%s' "$asound_cards" | grep -q '[^[:space:]]' && ! printf '%s' "$asound_cards" | grep -q 'no soundcards'; then
            echo "ALSA cards (/proc/asound/cards):"
            printf '%s\n' "$asound_cards" | sed 's/^/  /'
        else
            echo "No ALSA sound cards detected."
        fi
    else
        echo "No ALSA sound cards detected."
    fi
    echo

    echo "=== 7. Wi-Fi Device, Country & rfkill ==="
    if command -v nmcli >/dev/null 2>&1; then
        echo "NetworkManager devices:"
        nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device 2>&1 | sed 's/^/  /' || true
    fi
    if command -v rfkill >/dev/null 2>&1; then
        echo "rfkill state:"
        rfkill_out="$(rfkill list 2>&1 || true)"
        if [ -n "$rfkill_out" ]; then
            printf '%s\n' "$rfkill_out" | sed 's/^/  /'
        else
            echo "  (no rfkill devices)"
        fi
    fi
    if command -v iw >/dev/null 2>&1; then
        echo "Wireless interfaces (iw dev):"
        iw_devs="$(iw dev 2>&1 || true)"
        if [ -n "$iw_devs" ]; then
            printf '%s\n' "$iw_devs" | sed 's/^/  /'
        else
            echo "  none"
        fi
        echo "Regulatory country (iw reg get):"
        iw reg get 2>&1 | sed 's/^/  /' || true
    fi
    if [ -r /sys/module/cfg80211/parameters/ieee80211_regdom ]; then
        echo "cfg80211 regdom parameter: $(cat /sys/module/cfg80211/parameters/ieee80211_regdom 2>/dev/null || true)"
    fi
    echo

    echo "=== 8. Backlight Control & Room Climate Sensors ==="
    found_bl=0
    for bl in /sys/class/backlight/*; do
        [ -e "$bl" ] || continue
        found_bl=1
        echo "Backlight found: $(basename "$bl") (brightness=$(cat "$bl/brightness" 2>/dev/null || echo '?') / max=$(cat "$bl/max_brightness" 2>/dev/null || echo '?'))"
    done
    if [ "$found_bl" -eq 0 ]; then
        echo "Backlight control: none found in /sys/class/backlight (expected for HDMI screens without DDC/hardware backlight)"
    fi

    found_i2c=0
    for hw in /sys/class/hwmon/hwmon*; do
        [ -e "$hw" ] || continue
        hw_name="$(tr -d '\r\n' < "$hw/name" 2>/dev/null || true)"
        case "$hw_name" in
            sht4x|sht3x|shtc1|shtc3|bme280)
                found_i2c=1
                t_raw="$(cat "$hw/temp1_input" 2>/dev/null || echo '?')"
                h_raw="$(cat "$hw/humidity1_input" 2>/dev/null || echo 'n/a')"
                echo "I2C climate sensor found: $(basename "$hw") name=$hw_name temp1_input=$t_raw humidity1_input=$h_raw"
                ;;
        esac
    done
    if [ "$found_i2c" -eq 0 ]; then
        echo "I2C climate sensor (sht4x/sht3x/shtc3/bme280): none found under /sys/class/hwmon"
    fi

    found_w1=0
    for dev in /sys/bus/w1/devices/28-*; do
        [ -e "$dev" ] || continue
        found_w1=1
        dev_id="$(basename "$dev")"
        if [ -r "$dev/w1_slave" ]; then
            w1_raw="$(tr '\n' ' ' < "$dev/w1_slave" 2>/dev/null || true)"
            echo "1-Wire sensor found: $dev_id ($w1_raw)"
        else
            echo "1-Wire sensor found: $dev_id (w1_slave unreadable)"
        fi
    done
    if [ "$found_w1" -eq 0 ]; then
        echo "1-Wire DS18B20 sensor: none found under /sys/bus/w1/devices/28-*"
    fi
    echo

    echo "=== 9. Start-up Time ==="
    echo "Total:"
    systemd-analyze time 2>&1 | sed 's/^/  /' || true
    echo
    echo "Slowest 15 units:"
    systemd-analyze blame 2>&1 | head -n 15 | sed 's/^/  /' || true
    echo
    echo "Chain leading to Homeview:"
    systemd-analyze critical-chain homeview.service 2>&1 | sed 's/^/  /' || true
    echo

    echo "=== 10. Failed Units ==="
    failed_units="$(systemctl --failed --no-pager --plain --no-legend 2>&1 || true)"
    if [ -n "$failed_units" ]; then
        printf '%s\n' "$failed_units" | sed 's/^/  /'
    else
        echo "  None (every unit started cleanly)."
    fi
    echo

    echo "=== 11. Kernel Warnings, Errors & Exception Traces ==="
    k_errs="$(journalctl -k -b -p warning --no-pager -n 80 2>/dev/null || true)"
    if [ -n "$k_errs" ]; then
        printf '%s\n' "$k_errs"
    else
        echo "(no kernel warnings/errors, or unavailable in container)"
    fi
    k_exc="$(journalctl -k -b --no-pager 2>/dev/null | grep -A 18 -E 'unhandled exception|undefined instruction|Code:' | tail -n 80 || true)"
    if [ -n "$k_exc" ]; then
        echo
        echo "Unhandled user-space exception traces (debug.exception-trace):"
        printf '%s\n' "$k_exc"
    fi
    echo

    echo "=== 12. System Error Logs of This Start (last 80 lines) ==="
    sys_errs="$(journalctl -b -p err --no-pager -n 80 2>/dev/null || true)"
    if [ -n "$sys_errs" ]; then
        printf '%s\n' "$sys_errs"
    else
        echo "(none)"
    fi
    echo

    echo "=== 13. Last 100 Lines from Homeview & Cage ==="
    journalctl -u homeview.service -n 100 --no-pager 2>&1 || echo "(no journal entries)"
    echo

    echo "=== 14. Last 60 Lines from seatd ==="
    journalctl -u seatd.service -n 60 --no-pager 2>&1 || echo "(no journal entries)"
} > "$tmp_report"

case "$output_mode" in
    stdout)
        cat "$tmp_report"
        ;;
    file)
        mkdir -p "$(dirname "$output_file")"
        cp "$tmp_report" "${output_file}.tmp"
        chmod 0644 "${output_file}.tmp"
        sync
        mv -f "${output_file}.tmp" "$output_file"
        sync
        ;;
    config)
        if [ ! -d "$config_dir" ]; then
            echo "Warning: $config_dir does not exist; skipping report write." >&2
            exit 0
        fi
        remount_ro() {
            mount -o remount,ro "$config_dir" 2>/dev/null || true
        }
        trap 'remount_ro; cleanup' EXIT
        if mount -o remount,rw "$config_dir" 2>/dev/null; then
            # Rotate previous boot's report once per boot (keep 30s and 120s updates
            # of the current boot overwriting only homeos-report.txt).
            if [ ! -f /run/homeos-report-rotated ] && [ -f "$output_file" ]; then
                cp "$output_file" "$config_dir/homeos-report-previous.txt.tmp"
                sync
                mv -f "$config_dir/homeos-report-previous.txt.tmp" "$config_dir/homeos-report-previous.txt"
            fi
            touch /run/homeos-report-rotated

            cp "$tmp_report" "${output_file}.tmp"
            sync
            mv -f "${output_file}.tmp" "$output_file"
            sync
            mount -o remount,ro "$config_dir"
        else
            echo "Warning: could not remount $config_dir read-write." >&2
        fi
        ;;
esac
