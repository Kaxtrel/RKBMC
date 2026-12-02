# Building RustKVM

The current Radxa installation uses the application on an existing Linux system.
The repository also retains an optional full Buildroot firmware path. The Docker
devkit targets that Buildroot toolchain; direct builds for the Radxa system must
use a compatible ARM64 cross compiler and sysroot.

| Product | Command | Output |
| --- | --- | --- |
| Application (`rustkvm_app` with the embedded web UI) | `scripts/devkit.sh run scripts/build-app.sh` | `out/app/` |
| Firmware image (kernel, u-boot, rootfs, application) | `scripts/devkit.sh firmware` | `out/firmware/` |

The scripts also run directly on a host that has the tools installed; the containers
just pin those tools.

Getting started from nothing:

```bash
git clone https://github.com/Kaxtrel/rustkvm && cd rustkvm
scripts/devkit.sh run scripts/build-app.sh
```

No GitHub account or `docker login` is needed: the repository and the `ghcr.io/rust-kvm`
images are public. Your user must be able to run `docker` (member of the `docker`
group, or Docker Desktop's WSL integration).

> [!NOTE]
> **WSL2:** build and Docker data occupy their respective virtual disks, whose
> location depends on the installation. Check free space on the drive that stores
> them. Prefer the Linux filesystem for build/SDK trees; Windows mounts can affect
> performance and SDK symlinks.

## Pinned versions

| What | Version | Where it is pinned |
| --- | --- | --- |
| Rust (device binary and frontend) | `nightly-2026-06-14` (rustc 1.98.0-nightly) with `aarch64` and `wasm32` targets | `ci/devkit/Dockerfile` |
| Trunk | `0.21.14` | `ci/devkit/Dockerfile`, `web.yml` |
| Cross gcc + sysroot | Buildroot host dir of the firmware below | `rk3588-buildkit` image |
| FriendlyElec Buildroot SDK | exact commit per project | `os/rk3588/manifest.xml` |
| SDK changes | patch files | `os/rk3588/patches/` |
| `repo` launcher | v2.69, sha256-checked | `ci/firmware/Dockerfile` |

The repository's `rust-toolchain.toml` names `stage2`, a self-built toolchain that only
the reference workbench has. The devkit sets `RUSTUP_TOOLCHAIN`, which takes precedence,
so nobody else needs to build rustc.

## 1. Application

```bash
scripts/devkit.sh run scripts/build-app.sh
```

The first run pulls the published devkit image,
`ghcr.io/rust-kvm/rustkvm-devkit:nightly-2026-06-14` (about 3 GB unpacked).
Build time and space depend on the host and cache state. `out/app/` holds
`rustkvm_app-aarch64-unknown-linux-gnu`, its `.sha256` and `BUILD_INFO`.

The devkit image sits on `ghcr.io/rust-kvm/rk3588-buildkit:20250527`, the cross gcc and
sysroot extracted from the firmware build with documentation and target executables
removed. To build both images yourself instead of pulling them:

```bash
scripts/devkit.sh buildkit [HOST_DIR]   # default /opt/rk3588-buildkit, or
                                        # ~/rustkvm-sdk/rk3588/buildroot/output/rockchip_rk3588/host
scripts/devkit.sh image
```

Maintainers publish new images with `scripts/devkit.sh push` after bumping the tags in
`scripts/devkit.sh`, `ci/devkit/Dockerfile` and `.devcontainer/devcontainer.json`.

Day-to-day commands inside the devkit:

```bash
scripts/devkit.sh shell
cargo clippy --workspace --release --all-targets -- -D warnings
cargo test --workspace
cd crates/rkvm-web && trunk serve        # UI dev server on :9000
```

VS Code / any devcontainer client: open the repository and choose *Reopen in
Container*; `.devcontainer/devcontainer.json` uses the same image.

For the current Radxa systemd layout, stop `rustkvm-app.service`, copy the device
binary to `/root/Work/rustkvm/build/rustkvm_app`, make it executable and start the
service. See [getting started](getting-started.md). `dev_deploy.sh` instead targets
the optional Buildroot init-script layout.

### Direct builds for the installed Radxa Linux system

The checked-in `.cargo/config.toml` defaults to `/opt/rk3588-buildkit`. Override
those settings when using the installed Radxa system's cross compiler/sysroot:

```bash
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=/path/to/aarch64-radxa-gcc
export CC_aarch64_unknown_linux_gnu=$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER
export PKG_CONFIG_SYSROOT_DIR=/path/to/radxa-sysroot
export PKG_CONFIG_LIBDIR=$PKG_CONFIG_SYSROOT_DIR/usr/lib/aarch64-linux-gnu/pkgconfig:$PKG_CONFIG_SYSROOT_DIR/usr/share/pkgconfig
export PKG_CONFIG_PATH=$PKG_CONFIG_LIBDIR
export PKG_CONFIG_ALLOW_CROSS=1

# Build the real frontend first, then the device binary.
(cd crates/rkvm-web && trunk build --release --locked)
cargo +nightly-2026-06-14 build --locked -Z build-std=std,panic_abort \
  --target aarch64-unknown-linux-gnu -p rustkvm --bin rustkvm_app --release
```

The compiler or wrapper must pass the matching sysroot to the C compiler/linker;
`PKG_CONFIG_SYSROOT_DIR` alone only affects package discovery. Install `rust-src`
and the ARM64 target for the selected nightly. The application is cross-compiled
on the build host, not compiled by the Radxa service at startup.

## 2. Firmware image

Costs of the first build (the disk figure is measured on the reference workbench; network and time are estimates):

| | |
| --- | --- |
| Disk | about 40 GB for the SDK checkout and build tree (38 GB measured with the headless defconfig), plus about 2 GB of downloads and ccache under `~/.cache/rustkvm` and 2 GB for the builder image; keep 50 GB free |
| Network | about 15 GB on the first sync (shallow clones plus Buildroot package sources) |
| Time | several hours on 16 threads; later builds reuse the tree and ccache |

```bash
scripts/devkit.sh run scripts/build-app.sh     # the image embeds out/app/
scripts/devkit.sh firmware                     # sync, patch, build, collect
```

The builder image (`rustkvm/firmware-builder:local`, Ubuntu 22.04 with the SDK's host
packages) is not published; the first `firmware` run builds it from
`ci/firmware/Dockerfile`, pulling `ubuntu:22.04` from Docker Hub. Every pinned SDK
commit is fetched anonymously from `github.com/friendlyarm`.

Steps can be run separately: `scripts/devkit.sh firmware patch build collect` skips the
sync. The SDK checkout lives in `RUSTKVM_SDK_DIR` (default `~/rustkvm-sdk/rk3588`) and
belongs to the script: the patch step resets every patched project to its pinned commit.

`out/firmware/` then holds:

| File | Use |
| --- | --- |
| `rustkvm-rk3588-<version>-sd.img.gz` | Boots from a microSD card |
| `rustkvm-rk3588-<version>-eflasher.img.gz` | microSD card that writes the system to eMMC |
| `rustkvm-rk3588-<version>.release` | The `/etc/rustkvm-release` baked into the image |
| `rustkvm-rk3588-<version>.SHA256SUMS` | Checksums of the above |

`<version>` is `<app version>-<UTC date>-<git short rev>`, e.g. `0.1.0-20261017-1a2b3c4d`;
set `FW_VERSION` to override it for a release.

The firmware container runs `--privileged` because the SDK packs images through loop
devices. An incremental rebuild after an application or overlay change
(`scripts/devkit.sh firmware patch build collect`) takes 7 to 40 minutes, depending on what changed. What the SDK changes are and how to edit them: [`os/rk3588/README.md`](../os/rk3588/README.md).
Your own hostname, name and version label: [customizing.md](customizing.md).

## Networks behind a proxy

`scripts/devkit.sh` forwards `http_proxy`, `https_proxy` and `no_proxy` into image builds
and containers and uses host networking, so a proxy on `127.0.0.1` works. Base images
come from Docker Hub; if the Docker daemon itself cannot reach it, configure a registry
mirror or proxy for the daemon, or import the Ubuntu base rootfs:

```bash
curl -LO https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/ubuntu-base-24.04.5-base-amd64.tar.gz
docker import -c 'CMD ["/bin/bash"]' ubuntu-base-24.04.5-base-amd64.tar.gz ubuntu:24.04
# and the same for 22.04 (firmware builder)
```

## Without containers

The scripts are plain bash. `build-app.sh` needs `trunk`, a nightly with `rust-src`
and the `aarch64-unknown-linux-gnu` target, and `/opt/rk3588-buildkit`.
`build-firmware.sh` needs `repo` and the packages listed in `ci/firmware/Dockerfile`
(Ubuntu 22.04 is what FriendlyElec supports).
