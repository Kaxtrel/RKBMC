#!/usr/bin/env bash
set -euo pipefail

display=${RUSTKVM_DESKTOP_DISPLAY:-:0}
for attempt in {1..90}; do
    if xdpyinfo -display "$display" >/dev/null 2>&1; then
        connector=${RUSTKVM_HEADLESS_CONNECTOR:-}
        if [[ -n "$connector" ]]; then
            connected=false
            for status in /sys/class/drm/card*-HDMI-A-*/status /sys/class/drm/card*-DP-*/status; do
                if [[ -f "$status" ]] && [[ $(cat "$status") == connected ]]; then
                    connected=true
                fi
            done
            if [[ "$connected" == false ]]; then
                printf 'on\n' > "$connector"
                sleep 2
            fi
        fi
        exit 0
    fi
    sleep 1
done
printf 'Cannot access X11 display %s. Check the desktop login and XAUTHORITY.\n' "$display" >&2
exit 1
