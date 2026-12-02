#!/usr/bin/env bash
set -euo pipefail

capture=${RUSTKVM_DESKTOP_CAPTURE:-kms}
if [[ ! -e /dev/uinput ]] && command -v modprobe >/dev/null; then
    modprobe uinput || printf 'Could not load uinput. RustKVM will retry desktop input.\n' >&2
fi
if [[ "$capture" == x11 ]]; then
    if [[ -w /dev/uinput ]]; then
        "$(dirname "$0")/wait-x11-desktop.sh" || true
    fi
    exit 0
fi

card=${RUSTKVM_DESKTOP_DRM_DEVICE:-/dev/dri/card0}
connector=${RUSTKVM_HEADLESS_CONNECTOR:-}
if [[ -n "$connector" && -f "$connector" ]]; then
    connected=false
    for status in /sys/class/drm/"${card##*/}"-*/status; do
        if [[ -f "$status" && $(cat "$status") == connected ]]; then
            connected=true
        fi
    done
    if [[ "$connected" == false ]]; then
        printf 'on\n' > "$connector" || printf 'Could not enable %s.\n' "$connector" >&2
    fi
fi
# RustKVM retries the DRM and input devices after its management API starts.
