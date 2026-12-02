#!/usr/bin/env bash
set -euo pipefail

device=/dev/v4l/by-path/platform-fdee0000.hdmirx-controller-video-index0
edid=/root/Work/rustkvm/runtime/edid/hdmi-in.edid

for attempt in {1..20}; do
    [[ -c "$device" ]] && break
    sleep 0.25
done
if [[ ! -c "$device" ]]; then
    echo "HDMI IN video device is unavailable" >&2
    exit 1
fi

current=$(mktemp)
trap 'rm -f "$current"' EXIT
if ! /usr/bin/v4l2-ctl -d "$device" --get-edid="pad=0,file=$current,format=raw" ||
   ! cmp -s "$edid" "$current"; then
    /usr/bin/v4l2-ctl -d "$device" --set-edid="pad=0,file=$edid,format=raw"
    /usr/bin/v4l2-ctl -d "$device" --get-edid="pad=0,file=$current,format=raw"
    cmp "$edid" "$current"
    echo "Applied HDMI IN EDID"
    sleep 1
fi

if [[ $(/usr/bin/v4l2-ctl -d "$device" --get-ctrl=power_present 2>/dev/null) == "power_present: 0" ]]; then
    exit 0
fi

previous=""
for attempt in {1..16}; do
    if timings=$(/usr/bin/v4l2-ctl -d "$device" --query-dv-timings 2>/dev/null); then
        mode=$(printf '%s\n' "$timings" | awk '/Active (width|height):|Total (width|height):/ { print }')
        if [[ -n "$mode" && "$mode" == "$previous" ]]; then
            printf '%s\n' "$timings" | awk '/Active (width|height):|Pixelclock:/'
            exit 0
        fi
        previous=$mode
    else
        previous=""
    fi
    sleep 0.5
done
echo "HDMI IN timings are still settling"
