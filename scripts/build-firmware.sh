#!/usr/bin/env bash
# Build the RKBMC RK3588 firmware image from public sources.
#
#   scripts/build-firmware.sh [STEP...]
#
# Steps (default: all, in this order):
#   sync    check out the FriendlyElec Buildroot SDK at the commits pinned in
#           os/rk3588/manifest.xml (needs `repo`)
#   patch   reset patched projects, apply os/rk3588/patches, install the rootfs
#           overlay, the application binary and the release file
#   build   kernel + u-boot + Buildroot + SD image + eMMC (eflasher) image
#   collect copy versioned images and SHA256SUMS into out/firmware/
#
# Environment:
#   RKBMC_SDK_DIR  SDK checkout (default ~/rkbmc-sdk/rk3588). Created and owned by
#                    this script; never point it at a hand-maintained SDK, because
#                    `patch` resets the patched projects.
#   RKBMC_APP      rkbmc_app binary to install (default out/app/rkbmc_app-*)
#   BOARD_MK         FriendlyElec board config (default rk3588.mk)
#   RKBMC_ROOT_PASSWORD
#                    root password for the serial console, preferably a crypt hash
#                    (mkpasswd -m sha-512). Unset: root password login is disabled.
#                    SSH is key-only either way (devmode, dropbear -s).
#   REPO_DEPTH       clone depth for `repo sync` (default 1; 0 = full history)
#   BR2_DL_DIR       Buildroot download cache (honoured by Buildroot itself)
#
# Easiest from any Linux host with Docker: scripts/devkit.sh firmware
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OS=$ROOT/os/rk3588
SDK=${RKBMC_SDK_DIR:-$HOME/rkbmc-sdk/rk3588}
APP=${RKBMC_APP:-$ROOT/out/app/rkbmc_app-aarch64-unknown-linux-gnu}
BOARD_MK=${BOARD_MK:-rk3588.mk}
REPO_DEPTH=${REPO_DEPTH:-1}
OUT=$ROOT/out/firmware
MARKER=.rkbmc-sdk

app_version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n1)
rev=$(git -C "$ROOT" rev-parse --short=8 HEAD 2>/dev/null || echo unknown)
FW_VERSION=${FW_VERSION:-$app_version-$(date -u +%Y%m%d)-$rev}

log() { printf '\033[1;32m==> %s\033[0m\n' "$*"; }
die() { printf '\033[1;31merror: %s\033[0m\n' "$*" >&2; exit 1; }

guard_sdk() {
    mkdir -p "$SDK"
    if [ -n "$(ls -A "$SDK")" ] && [ ! -e "$SDK/$MARKER" ]; then
        die "$SDK is not empty and was not created by this script; use another RKBMC_SDK_DIR"
    fi
    touch "$SDK/$MARKER"
}

patched_projects() {
    (cd "$OS/patches" && find . -name '*.patch' -printf '%h\n' | sed 's|^\./||' | sort -u)
}

step_sync() {
    command -v repo >/dev/null || die "repo not found (https://gerrit.googlesource.com/git-repo)"
    guard_sdk
    log "sync SDK into $SDK"
    # repo wants a manifest git repository; serve the pinned manifest from a local one.
    local mf=$SDK/.rkbmc-manifest
    rm -rf "$mf"
    git init -q -b rkbmc "$mf"
    cp "$OS/manifest.xml" "$mf/default.xml"
    git -C "$mf" add default.xml
    git -C "$mf" -c user.name=rkbmc -c user.email=build@localhost -c commit.gpgsign=false \
        commit -q -m "pinned manifest"

    # Discard earlier patches so repo can move projects to the pinned commits.
    if [ -d "$SDK/.repo" ]; then
        while read -r p; do
            [ -d "$SDK/$p/.git" ] || continue
            git -C "$SDK/$p" reset -q --hard
            git -C "$SDK/$p" clean -fdq
        done < <(patched_projects)
    fi

    cd "$SDK"
    local depth=()
    [ "$REPO_DEPTH" -gt 0 ] && depth=(--depth="$REPO_DEPTH")
    repo init -q -u "file://$mf" -b rkbmc -m default.xml "${depth[@]}"
    repo sync -q -c -d --no-tags --force-sync -j"$(nproc)"
}

step_patch() {
    [ -e "$SDK/$MARKER" ] || die "$SDK has no SDK checkout; run the sync step first"
    log "apply patches"
    while read -r p; do
        git -C "$SDK/$p" reset -q --hard
        git -C "$SDK/$p" clean -fdq
        for f in "$OS/patches/$p"/*.patch; do
            echo "    $p: $(basename "$f")"
            git -C "$SDK/$p" apply --whitespace=nowarn "$f"
        done
    done < <(patched_projects)

    local defconfig=$SDK/buildroot/configs/rockchip_rk3588_defconfig
    sed -i '/^BR2_TARGET_GENERIC_ROOT_PASSWD=/d;/BR2_TARGET_ENABLE_ROOT_LOGIN/d' "$defconfig"
    if [ -n "${RKBMC_ROOT_PASSWORD:-}" ]; then
        log "root password login enabled"
        # Buildroot reads the value through make: a crypt hash needs its '$' doubled.
        printf 'BR2_TARGET_GENERIC_ROOT_PASSWD="%s"\n' "${RKBMC_ROOT_PASSWORD//\$/\$\$}" >>"$defconfig"
    else
        log "root password login disabled (set RKBMC_ROOT_PASSWORD to enable)"
        echo '# BR2_TARGET_ENABLE_ROOT_LOGIN is not set' >>"$defconfig"
    fi

    log "install rootfs overlay ($FW_VERSION)"
    local files=$SDK/device/friendlyelec/rkbmc-files
    rm -rf "$files"
    cp -a "$OS/rootfs-overlay" "$files"
    cat >"$files/etc/rkbmc-release" <<EOF
FIRMWARE_VERSION=$FW_VERSION
APP_VERSION=$app_version
GIT_REVISION=$rev
BOARD=${BOARD_MK%.mk}
EOF
    # Settings → About shows this one line (the app reads /etc/rkbmc-version).
    echo "$FW_VERSION" >"$files/etc/rkbmc-version"

    [ -f "$APP" ] || die "application binary not found: $APP (run scripts/build-app.sh first)"
    # /userdata is its own (initially empty) partition mounted over the rootfs
    # directory, so the factory binary lives in the rootfs and S99rkbmc copies
    # it to /userdata/rkbmc/bin on first boot (and after a userdata wipe).
    log "install application $(basename "$APP")"
    rm -rf "$SDK/device/rockchip/common/images/userdata/normal/rkbmc"
    install -D -m 0755 "$APP" "$files/usr/lib/rkbmc/rkbmc_app"
}

step_build() {
    cd "$SDK"
    # `./build.sh <board>.mk` builds everything twice, the second time as root,
    # which leaves root-owned objects that break the next unprivileged build.
    # Select the board ourselves and build each part as the current user; only
    # image packing needs root (build.sh sudoes for those targets itself).
    if [ -n "$(find u-boot kernel buildroot/output -maxdepth 3 -user root -print -quit 2>/dev/null)" ]; then
        log "reclaim root-owned build files"
        sudo chown -R "$(id -u):$(id -g)" u-boot kernel buildroot/output scripts/sd-fuse/out
    fi
    ln -sfn "$(readlink -f .current)/$BOARD_MK" .current_config.mk
    # mk-buildroot.sh reuses an existing .config, and Buildroot never deletes
    # the files of packages that were turned off: start the Buildroot output
    # over whenever the defconfig (packages, root password) changes.
    local br_out=buildroot/output/rockchip_rk3588 stamp
    stamp=$(sha256sum buildroot/configs/rockchip_rk3588_defconfig | cut -d' ' -f1)
    if [ -d "$br_out" ] && [ "$(cat "$br_out/.rkbmc-defconfig" 2>/dev/null)" != "$stamp" ]; then
        log "defconfig changed: rebuild Buildroot output from scratch"
        rm -rf "$br_out"
    fi
    for part in uboot kernel buildroot; do
        log "build $part ($BOARD_MK)"
        ./build.sh "$part"
    done
    echo "$stamp" >"$br_out/.rkbmc-defconfig"
    # The packers name images by date and never remove older ones (two ~8 GB raw
    # images per build day); keep only the ones this build writes.
    sudo rm -f out/*_sd.img out/*_sd.img.gz out/*_eflasher.img
    log "pack SD image"
    ./build.sh sd-img
    log "pack eMMC flasher image"
    ./build.sh emmc-img
}

step_collect() {
    log "collect images into $OUT"
    mkdir -p "$OUT"
    local sd eflasher
    sd=$(ls -t "$SDK"/out/*_sd.img 2>/dev/null | head -n1) || true
    eflasher=$(ls -t "$SDK"/out/*_eflasher.img 2>/dev/null | head -n1) || true
    [ -n "$sd" ] || die "no SD image under $SDK/out"
    # Name the files after the version baked into the image, not the current HEAD.
    local release=$SDK/device/friendlyelec/rkbmc-files/etc/rkbmc-release
    local built
    built=$(sed -n 's/^FIRMWARE_VERSION=//p' "$release")
    local name=rkbmc-rk3588-$built
    gzip -c "$sd" >"$OUT/$name-sd.img.gz"
    [ -n "$eflasher" ] && gzip -c "$eflasher" >"$OUT/$name-eflasher.img.gz"
    cp "$release" "$OUT/$name.release"
    (cd "$OUT" && sha256sum "$name"-* "$name.release" >"$name.SHA256SUMS")
    ls -lh "$OUT"/"$name"*
}

steps=("$@")
[ ${#steps[@]} -eq 0 ] && steps=(sync patch build collect)
[ "${steps[0]}" = all ] && steps=(sync patch build collect)
for s in "${steps[@]}"; do
    case "$s" in
        sync | patch | build | collect) "step_$s" ;;
        *) die "unknown step: $s (sync, patch, build, collect, all)" ;;
    esac
done
