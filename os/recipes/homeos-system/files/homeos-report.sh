#!/bin/bash
# Write a plain-language diagnostic report (homeos-report.txt) to the
# Windows-readable config partition after boot, or to stdout / --output <file>.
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

{
    echo "================================================================"
    echo "HomeOS Start-up Report"
    echo "Generated: $(date -u '+%Y-%m-%d %H:%M:%S UTC' 2>/dev/null || date)"
    echo "================================================================"
    echo

    echo "=== 1. Raspberry Pi & Bootloader ==="
    pi_model="$(read_dt_string /proc/device-tree/model || true)"
    pi_serial="$(read_dt_string /proc/device-tree/serial-number || true)"
    echo "Board model: ${pi_model:-Unknown (not running on Raspberry Pi hardware)}"
    echo "Board serial: ${pi_serial:-Unavailable}"

    if command -v vcgencmd >/dev/null 2>&1 && vcgencmd bootloader_version >/dev/null 2>&1; then
        echo "Bootloader (vcgencmd):"
        vcgencmd bootloader_version 2>&1 | sed 's/^/  /'
    else
        echo "Bootloader (vcgencmd): unavailable (no VideoCore firmware interface)"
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

    echo "=== 2. HomeOS Version, Active Copy & Kernel ==="
    homeos_ver="$(cat /etc/homeos-version 2>/dev/null || echo 'unknown')"
    echo "HomeOS version: $homeos_ver"
    echo "Kernel: $(uname -a)"

    active_copy="unknown"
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

    if [ -d /run/rugix/mounts/data ]; then
        echo "Data area usage:"
        df -h /run/rugix/mounts/data 2>&1 | sed 's/^/  /'
    fi
    echo

    echo "=== 3. Screens & Display Modes ==="
    found_drm=0
    for conn in /sys/class/drm/card*-*; do
        [ -e "$conn" ] || continue
        found_drm=1
        cname="$(basename "$conn")"
        cstatus="$(cat "$conn/status" 2>/dev/null || echo 'unknown')"
        cenabled="$(cat "$conn/enabled" 2>/dev/null || echo 'unknown')"
        echo "Connector $cname: status=$cstatus, enabled=$cenabled"
        if [ -r "$conn/modes" ] && [ -s "$conn/modes" ]; then
            echo "  Available modes:"
            head -n 20 "$conn/modes" | sed 's/^/    /'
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
    mode_lines="$(journalctl -u homeview.service --no-pager 2>/dev/null | grep -iE 'mode|resolution|scale|output|display|vulkan|adapter|wgpu' | tail -n 15 || true)"
    if [ -n "$mode_lines" ]; then
        printf '%s\n' "$mode_lines" | sed 's/^/  /'
    else
        echo "  (no mode lines logged yet)"
    fi
    echo

    echo "=== 4. Touch & Other Input Devices ==="
    if [ -r /proc/bus/input/devices ] && [ -s /proc/bus/input/devices ]; then
        grep -E '^(I:|N:|P:|H:)' /proc/bus/input/devices | sed 's/^/  /'
    else
        echo "No input devices found in /proc/bus/input/devices."
    fi
    if [ -d /dev/input/by-id ]; then
        echo "Input links (/dev/input/by-id):"
        ls -1 /dev/input/by-id 2>/dev/null | sed 's/^/  /' || true
    fi
    echo

    echo "=== 5. Sound Devices ==="
    if command -v aplay >/dev/null 2>&1; then
        aplay -l 2>&1 | sed 's/^/  /' || true
    fi
    if [ -r /proc/asound/cards ] && [ -s /proc/asound/cards ]; then
        echo "ALSA cards (/proc/asound/cards):"
        sed 's/^/  /' /proc/asound/cards
    else
        echo "No ALSA sound cards detected."
    fi
    echo

    echo "=== 6. Wi-Fi Device & Country ==="
    if command -v nmcli >/dev/null 2>&1; then
        echo "NetworkManager devices:"
        nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device 2>&1 | sed 's/^/  /' || true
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

    echo "=== 7. Backlight Control & 1-Wire Temperature Sensor ==="
    found_bl=0
    for bl in /sys/class/backlight/*; do
        [ -e "$bl" ] || continue
        found_bl=1
        echo "Backlight found: $(basename "$bl") (brightness=$(cat "$bl/brightness" 2>/dev/null || echo '?') / max=$(cat "$bl/max_brightness" 2>/dev/null || echo '?'))"
    done
    if [ "$found_bl" -eq 0 ]; then
        echo "Backlight control: none found in /sys/class/backlight (expected for HDMI screens without DDC/hardware backlight)"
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

    echo "=== 8. Start-up Time ==="
    echo "Total:"
    systemd-analyze time 2>&1 | sed 's/^/  /' || true
    echo
    echo "Slowest 15 units:"
    systemd-analyze blame 2>&1 | head -n 15 | sed 's/^/  /' || true
    echo
    echo "Chain leading to Homeview:"
    systemd-analyze critical-chain homeview.service 2>&1 | sed 's/^/  /' || true
    echo

    echo "=== 9. Failed Units ==="
    failed_units="$(systemctl --failed --no-pager --plain --no-legend 2>&1 || true)"
    if [ -n "$failed_units" ]; then
        printf '%s\n' "$failed_units" | sed 's/^/  /'
    else
        echo "  None (every unit started cleanly)."
    fi
    echo

    echo "=== 10. Last 100 Lines from Homeview & Cage ==="
    journalctl -u homeview.service -n 100 --no-pager 2>&1 || echo "(no journal entries)"
} > "$tmp_report"

case "$output_mode" in
    stdout)
        cat "$tmp_report"
        ;;
    file)
        mkdir -p "$(dirname "$output_file")"
        cp "$tmp_report" "$output_file"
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
            cp "$tmp_report" "$output_file"
            sync
            mount -o remount,ro "$config_dir"
        else
            echo "Warning: could not remount $config_dir read-write." >&2
        fi
        ;;
esac
