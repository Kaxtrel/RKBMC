#!/usr/bin/env bash
set -euo pipefail

for attempt in {1..25}; do
    if ip -4 -o address show dev rkbmc-et 2>/dev/null | grep -q ' 10\.89\.57\.1/24 '; then
        exit 0
    fi
    sleep 1
done
echo 'Listen address 10.89.57.1 did not become available' >&2
exit 1
