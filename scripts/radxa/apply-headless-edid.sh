#!/usr/bin/env bash
set -euo pipefail

connector=/sys/class/drm/card0-HDMI-A-1
override=/sys/kernel/debug/dri/0/HDMI-A-1/edid_override
edid=/root/Work/rustkvm/runtime/edid/headless-1440p120.bin
if [[ ${1:-start} == stop ]]; then
    # debugfs reports size zero; cmp -s can skip reading the actual contents.
    if cmp "$edid" "$override" >/dev/null 2>&1; then
        printf 'reset' > "$override"
        printf 'detect\n' > "$connector/status"
    fi
    exit 0
fi
for attempt in {1..20}; do
    if [[ -f $connector/status && -w $override ]]; then break; fi
    sleep 0.25
done
test -w "$override"
for status in /sys/class/drm/card*-*/status; do
    [[ -f $status ]] || continue
    if [[ $(<"$status") == connected ]]; then
        if [[ $status != "$connector/status" || $(wc -c < "$connector/edid") -ne 0 ]]; then
            exit 0
        fi
    fi
done
cat "$edid" > "$override"
printf 'on\n' > "$connector/status"
cmp "$edid" "$override"
