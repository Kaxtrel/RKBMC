#!/usr/bin/env bash
set -euo pipefail

for attempt in {1..25}; do
    if [[ -n $(ip -4 -o address show to 10.89.57.1/32) ]]; then
        exit 0
    fi
    sleep 1
done
echo 'Listen address 10.89.57.1 did not become available' >&2
exit 1
