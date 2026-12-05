#!/bin/bash

# RKBMC Development Deployment Script

set -e  # Exit on error

echo "🚀 Starting RKBMC deployment..."

# Args: -r/--remote <host> (required), -u/--user <user> (optional, default: root)
REMOTE_USER="root"
while [[ $# -gt 0 ]]; do
  case $1 in
    -r|--remote)
      REMOTE_HOST="$2"
      shift 2
      ;;
    -u|--user)
      REMOTE_USER="$2"
      shift 2
      ;;
    --help)
      echo "Usage: $0 -r <remote_ip> [-u <remote_user>]"
      echo "Example: $0 -r 192.168.0.17"
      exit 0
      ;;
    *)
      echo "Unknown option: $1"
      echo "Usage: $0 -r <remote_ip> [-u <remote_user>]"
      exit 1
      ;;
  esac
done

if [ -z "${REMOTE_HOST}" ]; then
  echo "Error: remote host is required. Usage: $0 -r <remote_ip> [-u <remote_user>]"
  exit 1
fi

# 1. Build on a configured host or use the Docker devkit.
echo "🔨 Building application..."
ROOT=$(cd "$(dirname "$0")" && pwd)
LINKER=${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-/opt/rk3588-buildkit/bin/aarch64-buildroot-linux-gnu-gcc}
if command -v cargo >/dev/null && command -v trunk >/dev/null && command -v "$LINKER" >/dev/null; then
  OUT="$ROOT/out/app" "$ROOT/scripts/build-app.sh"
else
  "$ROOT/scripts/devkit.sh" run scripts/build-app.sh
fi
APP_BIN="$ROOT/out/app/rkbmc_app-aarch64-unknown-linux-gnu"

# 2. Stop the app through its init script: SIGTERM and a wait for the clean
#    exit. rkbmc_app arms the hardware watchdog and only disarms it on a
#    graceful shutdown, so it must never be killed with SIGKILL or `fuser -k`
#    (that reboots the device).
echo "📱 Stopping existing process (graceful, watchdog-safe)..."
ssh "${REMOTE_USER}@${REMOTE_HOST}" '/etc/init.d/S99rkbmc stop'

# 3. Deploy to device. Written beside the target and renamed, so a failed copy
#    never leaves a truncated binary behind.
echo "📦 Deploying to device..."
ssh "${REMOTE_USER}@${REMOTE_HOST}" 'mkdir -p /userdata/rkbmc/bin /userdata/rkbmc/log'
ssh "${REMOTE_USER}@${REMOTE_HOST}" 'cat > /userdata/rkbmc/bin/rkbmc_app.tmp' < "${APP_BIN}"
ssh "${REMOTE_USER}@${REMOTE_HOST}" 'chmod +x /userdata/rkbmc/bin/rkbmc_app.tmp && mv /userdata/rkbmc/bin/rkbmc_app.tmp /userdata/rkbmc/bin/rkbmc_app && sync'

# 4. Start application
echo "▶️  Starting application..."
ssh "${REMOTE_USER}@${REMOTE_HOST}" '/etc/init.d/S99rkbmc start'
echo "✅ Deployed. Log: ssh ${REMOTE_USER}@${REMOTE_HOST} tail -f /userdata/rkbmc/log/rkbmc_app.log"
