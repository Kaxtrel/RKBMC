<div align="center">

# RKBMC

[简体中文](README.zh-CN.md) · [Deployment guide](docs/getting-started.md) · [Build guide](docs/building.md) · [API reference](docs/api.md)

</div>

[![CI](https://github.com/Kaxtrel/RKBMC/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/RKBMC/actions/workflows/ci.yml) [![Web CI](https://github.com/Kaxtrel/RKBMC/actions/workflows/web.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/RKBMC/actions/workflows/web.yml)

RKBMC is a browser-based remote console for RK3588 boards. The reference setup runs on a Radxa ROCK 5T with Linux and systemd. From the same page, you can control an attached computer over HDMI and USB, use the Radxa's Linux desktop, or open a shell on the board.

## Choose a target

| Toolbar option | What it opens |
| --- | --- |
| **Windows** | The computer connected to the Radxa's HDMI input and USB OTG port. You can see the boot screen, use BIOS or UEFI, and control a running OS without installing a capture agent on it. |
| **Linux** | The Radxa's desktop. RKBMC captures it through DRM/KMS and sends keyboard and mouse input through `uinput`. |
| **Shell** | A terminal session on the Radxa. |

RKBMC sends video and audio over WebRTC and uses Rockchip MPP for H.264 and H.265 encoding. Mouse mode and keyboard macros are in **Settings → Keyboard & mouse**. For the attached computer, RKBMC can mount an ISO or disk image as USB storage and send Wake-on-LAN to a configured device.

Local OCR runs PP-OCRv4 on the RK3588 NPU and loads the models on first use. The deployment also supports an optional EDID override for headless Linux desktop capture. [OCR setup](docs/vision.md) · [Linux desktop setup](docs/linux-desktop.md)

## Run it on Radxa

The application runs on the board's existing Linux installation. Use a system with Rockchip multimedia drivers and GStreamer MPP plugins. The deployment guide covers wiring, runtime files and systemd setup. [Deployment guide](docs/getting-started.md)

After installing the service, start RKBMC.

```bash
rkbmc start
rkbmc status
```

Open the board's configured address in your browser. A fresh RKBMC configuration defaults to self-signed HTTPS and opens a password setup wizard on first visit. EasyTier is an optional way to connect remotely. [EasyTier configuration](docs/easytier.md)

Use `rkbmc stop` and `rkbmc restart` to manage the app, and `rkbmc enable` or `rkbmc disable` to control startup at boot. The deployed binary is `/root/Work/rkbmc/build/rkbmc_app`, and configuration, EDID files and OCR models live under `/root/Work/rkbmc/runtime/`. [Runtime layout](docs/radxa-runtime-layout.md)

In **Settings → Network**, RKBMC applies DHCP or static IPv4 settings through NetworkManager. **Settings → Access & security** manages the app password and TLS mode, along with the board's OpenSSH service and root public keys.

## Build from source

Build on Linux or WSL with Trunk, an ARM64 cross-compiler and a sysroot that matches the target system. `scripts/build-app.sh` builds the Rust/WebAssembly frontend with Trunk, then embeds it in the ARM64 release binary. The root `rust-toolchain.toml` selects the official nightly and `rust-src` for the device build. [Direct Radxa build instructions](docs/building.md#direct-builds-for-the-installed-radxa-linux-system)

For a Buildroot deployment, the Docker devkit builds its images locally from the SDK's host toolchain.

```bash
scripts/devkit.sh buildkit /path/to/buildroot/host
scripts/devkit.sh run scripts/build-app.sh
```

The script packages the executable as `out/app/rkbmc_app-aarch64-unknown-linux-gnu`. The Buildroot guide also covers the optional full firmware image. [Build guide](docs/building.md)

## Automation

- `POST /device/rpc` exposes the JSON-RPC methods used by the web console.
- `POST /mcp` provides Streamable HTTP tools for screenshots, keyboard and mouse input, and RPC calls.
- `GET /device/health` reports application status. `GET /metrics` exposes Prometheus metrics.

Use an API token as a Bearer token for authenticated requests. MQTT and Home Assistant discovery are also available. [API reference](docs/api.md)

## Contributing and license

[Contributing](CONTRIBUTING.md) · [Security policy](SECURITY.md) · [Changelog](CHANGELOG.md) · [GPL-2.0-only](LICENSE)
