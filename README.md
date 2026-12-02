<div align="center">

# RustKVM

**Open-source KVM-over-IP for the Rockchip RK3588, written end to end in Rust.**
Control an attached computer over HDMI and USB, or the Radxa's own Linux desktop:
hardware-encoded video over WebRTC, keyboard and mouse input, virtual media, local
OCR, and a built-in MCP endpoint for automation.

[![CI](https://github.com/Kaxtrel/rustkvm/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/rustkvm/actions/workflows/ci.yml)
[![Web CI](https://github.com/Kaxtrel/rustkvm/actions/workflows/web.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/rustkvm/actions/workflows/web.yml)
[![License: GPL-2.0-only](https://img.shields.io/badge/license-GPL--2.0--only-blue.svg)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/rust-edition%202024-orange.svg?logo=rust)](https://doc.rust-lang.org/edition-guide/rust-2024/index.html)
[![Platform: RK3588](https://img.shields.io/badge/platform-RK3588%20aarch64-8A2BE2.svg)](#hardware)

[Features](#features) · [Interface](#interface-overview) · [Architecture](#architecture) · [Quick start](#quick-start) · [Build](#building-from-source) · [API](#api-overview) · [Contributing](CONTRIBUTING.md) · [中文](README.zh-CN.md)

</div>

---

## What is RustKVM?

RustKVM turns an RK3588 single-board computer into an **IP-KVM**: plug its HDMI input
and USB OTG port into a target machine, and you get that machine's screen, keyboard,
mouse and virtual media in a web browser, including the target's boot firmware,
with no capture agent installed on the target. It can also control the Radxa's
Linux desktop through KMS capture and uinput, or open a local Shell terminal.

It is a Rust rewrite of the device side of the [JetKVM](https://github.com/jetkvm/kvm)
approach, re-targeted at the RK3588 so the SoC's **Rockchip MPP** hardware encoder does
the video work. The backend and the browser frontend (Leptos compiled to WebAssembly)
are both Rust and share one protocol crate.

**Who it is for**

- **Homelab and server operators** who want BIOS-level remote access without a
  vendor BMC.
- **Hardware and firmware developers** who need to watch boot, flash images, and
  power-cycle boards remotely.
- **Automation and AI-agent builders**: device-control RPCs are reachable over
  WebRTC, HTTP, MQTT or the Model Context Protocol.

> [!NOTE]
> The current reference device is a Radxa ROCK 5T running Linux with systemd.
> Deploy the application on that system; rebuilding or flashing a full firmware
> image is optional. Workspace version: `0.1.0`.

## Features

### Remote console
- **Hardware-accelerated video**: H.264 or H.265 via Rockchip MPP (`mpph264enc` /
  `mpph265enc`) in a GStreamer pipeline, with VBR / CBR / AVBR rate control.
  The CLI defaults to 60fps; the Radxa service is configured for 1440p120.
- **Zero-copy streaming**: encoded frames go from GStreamer into WebRTC RTP as
  `bytes::Bytes` without a per-frame copy.
- **Low-latency WebRTC** with Opus audio, WebSocket/Socket.IO
  signaling, and a self-healing video pipeline that restarts with backoff.
- **Adjustable quality**, codec preference, video sleep mode, and a JPEG screenshot
  endpoint.
- **EDID control** to present a chosen display identity to the target.
- **On-demand capture**: the stream pauses when unused; screenshots and OCR can
  request frames. Linux desktop display power follows capture activity.
- **Local OCR**: PP-OCRv4 detection and recognition on the RK3588 NPU, running
  inside `rustkvm_app`. Models load on first use; no Python service or cloud OCR
  is needed. See [OCR setup](docs/vision.md).

### Input and USB
- **USB HID gadget**: keyboard plus absolute and relative mouse, over a compact binary
  HID-RPC protocol on reliable and unreliable WebRTC data channels.
- **Keyboard layouts** (English US/UK, German, French, Spanish, Italian, Japanese),
  Caps Lock and Num Lock indicators, Ctrl+Alt+Del, text typing, and saved
  **keyboard macros**. Mouse mode is selected in Settings → Keyboard & mouse.
- **Mouse jiggler** to keep the target awake.
- **Virtual media**: mount an ISO or disk image as a USB CD-ROM or disk, from device
  storage, an HTTP URL, a browser upload over WebRTC, or the bundled
  [netboot.xyz](https://netboot.xyz) image.

### Power and peripherals
- **Wake-on-LAN** with a saved device list.
- **Shell terminal** on the Radxa, selected alongside Linux and Windows.
- **Hardware-dependent integrations**: ATX GPIO control, DC extensions and device
  panel/backlight support remain in the code. They require matching hardware and
  configuration and are not assumed to work on a bare Radxa board.
- Serial settings and the legacy `serial` channel are compatibility interfaces,
  not a completed physical UART console. The Shell terminal is a real local PTY.

### Automation and integration
- **JSON-RPC 2.0 API** with 130+ methods, the same set the web UI uses.
- **MCP server** at `POST /mcp`: screenshots, typing, key combos, mouse, power and a
  generic `rpc_call` tool, so Claude and other MCP clients can drive the target machine.
- **API tokens** (`Authorization: Bearer rkvm_…`), stored only as SHA-256 hashes.
- **MQTT with Home Assistant discovery**; hardware-specific entities need the
  corresponding extensions. MQTT is optional in the Radxa deployment.
- **Prometheus metrics** at `/metrics` and an aggregated health report at
  `/device/health`.
- **OpenAPI document** at `/api-doc/openapi.json` with a Scalar UI at `/scalar-ui`.

### Network and security
- **HTTP or self-signed HTTPS**, selected by the saved TLS mode. TLS changes take
  effect after restarting the application; custom certificate installation is
  not implemented by the current TLS API.
- **Local auth**: password (bcrypt) or no-password mode, a first-run setup wizard, and
  rate-limited login with exponential backoff.
- **NetworkManager IPv4 configuration**: DHCP or static IP, gateway and DNS apply
  to the selected active connection. **OpenSSH** and root authorized keys are
  managed under Settings → Access & security, without a developer-mode switch.
- **Independent EasyTier service**, allowing P2P with relay fallback. RustKVM only
  reads its local status; stopping either service does not stop the other.
  See the [EasyTier setup guide](docs/easytier.md).
- mDNS and cloud/OIDC integrations remain optional; both are disabled in the
  current Radxa service. Its normal entry point is the EasyTier address.
- **Linux desktop control** using KMS capture and uinput, with a web UI selector for the desktop or HDMI
  target, using the same hardware encoder and WebRTC connection. See
  [Linux desktop setup](docs/linux-desktop.md).
- **Failsafe mode** for startup/crash recovery, separate from the video supervisor's
  automatic pipeline restart.

## Interface overview

The web UI is a single-page app served by the device itself. The main sidebar has
been removed; Settings is in the top-right toolbar.

| Area | What you get |
| --- | --- |
| **Target selector** | Linux controls the Radxa desktop; Shell opens its local terminal; Windows selects the HDMI/USB target, which can also run another OS or firmware. |
| **Video view** | Click to capture keyboard and mouse. Pointer mode is configured under Keyboard & mouse; KMS does not include a separate hardware cursor plane, so absolute mode uses a local pointer. |
| **Toolbar** | Connection status, target selector, Caps/Num indicators, Ctrl+Alt+Del, quality, audio, OCR, focus mode, fullscreen and Settings. |
| **Settings** | General, Video, Keyboard & mouse, Virtual media, Network, Access & security, Hardware and System pages. No main sidebar, Scroll Lock indicator or toolbar mouse-mode switch. |
| **Access & network** | Actual NetworkManager settings, EasyTier status, OpenSSH enable/disable and root public keys, application password and TLS mode. |

First launch opens a **setup wizard** where you choose password or no-password mode.

## Architecture

```mermaid
flowchart LR
    subgraph Target["Target computer"]
        HDMI[HDMI out]
        USB[USB port]
    end

    subgraph Device["RK3588 running rustkvm_app"]
        CAP["HDMI-RX capture<br/>/dev/video0"] --> MPP["GStreamer + MPP<br/>H.264 / H.265"]
        KMS["Radxa Linux desktop<br/>KMS DMA-BUF capture"] --> MPP
        MPP --> RTC["WebRTC<br/>video, audio, data channels"]
        RTC --> RPC["JSON-RPC registry<br/>130+ methods"]
        RTC --> HID["HID-RPC"]
        HID --> INPUT["Target input routing"]
        INPUT --> GADGET["USB gadget<br/>HID + mass storage"]
        INPUT --> UINPUT["Linux uinput"]
        WEB["Salvo HTTP / HTTPS<br/>REST, Socket.IO, /mcp, /metrics"] --> RPC
        RPC --> OCR["PP-OCRv4<br/>RK3588 NPU, on demand"]
        RTC --> PTY["Local Shell PTY<br/>terminal data channel"]
        MQTT["MQTT + Home Assistant"] --> RPC
    end

    HDMI --> CAP
    GADGET --> USB

    Browser["Browser<br/>Leptos / WASM UI"] <--> RTC
    Browser <--> WEB
    Agent["AI agent<br/>MCP client"] --> WEB
```

All transports funnel into one transport-agnostic JSON-RPC registry, so a method added
once is available to the UI, HTTP, MQTT and MCP.

### Repository layout

```text
rustkvm/
├── app/                  # device binary `rustkvm_app` (web server, video, USB, RPC, MCP, MQTT)
├── crates/
│   ├── rkvm-core/        # startup wall-clock sync, shared error types
│   ├── rkvm-net/         # mDNS, Wake-on-LAN, local-IP discovery
│   ├── rkvm-proto/       # protocol types shared with the frontend (HID-RPC, JSON-RPC, keymaps)
│   ├── rkvm-vision/      # PP-OCRv4 inference on the RK3588 NPU
│   └── rkvm-web/         # Leptos 0.8 CSR frontend, built with Trunk (not a workspace member)
├── assets/images/        # built-in virtual-media images
├── ci/                   # Docker images: cross toolchain, devkit, firmware builder
├── os/rk3588/            # firmware layer: pinned SDK manifest, patches, rootfs overlay
├── scripts/              # builds, model conversion, Radxa services and startup helpers
├── rust/                 # rust-lang/rust submodule for the self-built stage2 toolchain
└── dev_deploy.sh         # legacy Buildroot init-script deployment
```

[`AGENTS.md`](AGENTS.md) holds the full module tree, conventions and gotchas.

## Hardware

| Component | Requirement |
| --- | --- |
| SoC | Rockchip **RK3588** (aarch64), with Rockchip MPP and the `gstreamer-rockchip` plugins |
| Reference board | Radxa ROCK 5T; other RK3588 boards need matching drivers and device paths |
| Video in | HDMI-RX/V4L2 for an attached target; DRM/KMS for the Radxa desktop |
| USB | OTG / device-mode port for controlling an attached target; local desktop input uses uinput |
| Power control | Optional ATX and DC extension boards wired to GPIO |
| OS | Linux with Rockchip multimedia drivers/plugins; current deployment uses systemd, NetworkManager and OpenSSH |

## How it compares

RustKVM sits next to two well-known open-source IP-KVMs and borrows ideas from both.

| | **RustKVM** | [JetKVM](https://github.com/jetkvm/kvm) | [PiKVM](https://github.com/pikvm/pikvm) |
| --- | --- | --- | --- |
| Hardware | Radxa ROCK 5T reference; RK3588 with matching drivers | JetKVM device | Raspberry Pi + capture board |
| Device software | Rust | Go | Python |
| Web UI | Rust / WebAssembly (Leptos) | React | JavaScript |
| License | GPL-2.0-only | GPL-2.0 | GPL-3.0 |

What RustKVM focuses on:

- **RK3588 headroom**: an 8-core SoC with a hardware H.264 / H.265 encoder, so video
  encoding stays off the CPU.
- **One language end to end**: backend, frontend and the shared protocol crate are all
  Rust, and the tree carries no hand-written C (EDID ioctls go through `rustix`).
- **Agent-ready API**: device-control RPCs are exposed over HTTP, MQTT and a
  built-in MCP endpoint with API-token auth.

## Quick start

The current deployment runs on the Radxa's existing Linux system. See
[getting started](docs/getting-started.md) and the
[runtime layout](docs/radxa-runtime-layout.md) for setup and service files.

1. Build the ARM64 application, including the frontend, on a Linux/WSL build host.
2. Install it as `/root/Work/rustkvm/build/rustkvm_app`, with configuration,
   scripts, EDID and OCR models under `/root/Work/rustkvm/runtime/`.
   `/userdata/rustkvm` is a compatibility symlink to that runtime directory.
3. Configure EasyTier independently under `/userdata/easytier/`, using unique
   virtual IPs, matching credentials, P2P enabled and an available peer/relay.
4. Start `easytier.service` and `rustkvm-app.service`. The current deployment is
   `http://10.89.57.1:8443/`; a fresh configuration uses self-signed HTTPS unless
   TLS is disabled. Use the protocol and port configured on your device.
5. Complete the setup wizard on a fresh device and select Linux, Shell or Windows.

On the installed Radxa:

```bash
rustkvm status
rustkvm start
rustkvm stop
rustkvm restart
rustkvm enable     # boot startup
rustkvm disable
systemctl status easytier
```

For an application update, stop RustKVM gracefully, copy the new binary to
`build/rustkvm_app`, make it executable, then start it. The legacy `dev_deploy.sh`
targets the optional Buildroot init-script layout, not this systemd deployment.

Useful runtime flags (all also settable via `RUSTKVM_*` environment variables, see
`rustkvm_app --help`):

```bash
rustkvm_app --video-encoder h265 --video-bitrate 20000000 --video-fps 60 \
            --mdns-hostname rustkvm --log-level info
```

## Building from source

RustKVM has two build products: the **WASM frontend** (any host, stable Rust) and the
**device binary** (cross-compiled for `aarch64-unknown-linux-gnu`). The frontend is
embedded into the binary at compile time, so build it first.

**Quickest path, any Linux host with Docker:**

```bash
scripts/devkit.sh run scripts/build-app.sh   # → out/app/rustkvm_app-aarch64-unknown-linux-gnu
scripts/devkit.sh firmware                   # → out/firmware/ SD and eMMC images
```

The firmware command is optional and is not the current Radxa installation path.
The container path uses public build images; direct Radxa builds can instead use
an ARM64 cross compiler and a sysroot matching the board's installed Linux system.
Pinned versions, disk space, caches, proxies and the firmware build are covered in
[`docs/building.md`](docs/building.md); renaming and rebranding your build in
[`docs/customizing.md`](docs/customizing.md). The manual setup below is what the
containers automate, and you only need it to work without Docker.

### 1. Frontend (any host)

```bash
rustup target add --toolchain stable wasm32-unknown-unknown
cargo +stable install trunk
cd crates/rkvm-web
trunk build --release --locked      # output: crates/rkvm-web/dist/
# trunk serve              # dev server on :9000
```

### 2. Host build (x86_64, for development and tests)

The workspace compiles and tests on an x86_64 Linux host, which is what CI does. It does
not stream video there (no MPP), but it is the fastest loop for backend work.

```bash
sudo apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
mkdir -p crates/rkvm-web/dist && touch crates/rkvm-web/dist/index.html   # or a real Trunk build
(
  export PKG_CONFIG_SYSROOT_DIR=/
  export PKG_CONFIG_LIBDIR=/usr/lib/x86_64-linux-gnu/pkgconfig:/usr/share/pkgconfig
  export PKG_CONFIG_PATH=$PKG_CONFIG_LIBDIR
  cargo +nightly clippy --workspace --release --all-targets -- -D warnings
  cargo +nightly test --workspace
)
```

### 3. Device build (aarch64 / RK3588)

Without Docker, use an ARM64 toolchain/sysroot matching the target Linux system
and a nightly Rust with `rust-src` (`-Z build-std`). The repository's Cargo config
defaults to the Buildroot toolchain; [the direct Radxa build instructions](docs/building.md#direct-builds-for-the-installed-radxa-linux-system)
explain the overrides for the installed Radxa Linux system.
`rust-toolchain.toml` names the optional self-built `stage2` toolchain; the devkit
instead selects `nightly-2026-06-14`.

<details>
<summary><b>Step-by-step cross-compilation setup</b></summary>

```mermaid
graph LR
    A[Buildroot SDK] --> B[RK3588 host toolchain<br/>/opt/rk3588-buildkit]
    B --> C[Rust stage2 toolchain<br/>rust/ submodule]
    C --> D[rustkvm_app<br/>aarch64]
```

**Prerequisites** (Ubuntu 24.04, WSL2 works):

```bash
sudo apt update
sudo apt install pkg-config gcc-aarch64-linux-gnu clang llvm-dev libclang-dev unzip \
  build-essential zstd device-tree-compiler gperf libnl-3-dev libdbus-1-dev \
  libelf-dev libmpc-dev dwarves bc openssl flex bison libssl-dev python3 \
  python-is-python3 texinfo kmod cmake
```

**Buildroot host toolchain.** Build the firmware once (`scripts/build-firmware.sh`, on a
Linux filesystem; a Windows drive breaks the SDK's symlinks) and copy its host dir:

```bash
sudo mkdir -p /opt/rk3588-buildkit
sudo cp -r ~/rustkvm-sdk/rk3588/buildroot/output/rockchip_rk3588/host/* /opt/rk3588-buildkit/
```

Or copy it out of the published image:

```bash
docker create --name bk ghcr.io/rust-kvm/rk3588-buildkit:20250527
sudo docker cp bk:/opt/rk3588-buildkit /opt/ && docker rm bk
```

**Rust stage2 toolchain** (optional; skip it to use the pinned nightly). In the `rust/` submodule, create `bootstrap.toml`:

```toml
[build]
target = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]

[target.aarch64-unknown-linux-gnu]
cc = "/opt/rk3588-buildkit/bin/aarch64-buildroot-linux-gnu-gcc"
```

then build and link it:

```bash
git submodule update --init rust
cd rust
./x build --stage 2
rustup toolchain link stage2 build/x86_64-unknown-linux-gnu/stage2
```

</details>

**Build the binary** (the `panic_abort` std variant is required because the release
profile sets `panic = "abort"`):

```bash
cargo +stage2 build -Z build-std=std,panic_abort \
  --target aarch64-unknown-linux-gnu -p rustkvm --bin rustkvm_app --release
# → target/aarch64-unknown-linux-gnu/release/rustkvm_app
# without stage2: rustup toolchain install nightly-2026-06-14 --component rust-src \
#   --target aarch64-unknown-linux-gnu, then replace +stage2 with +nightly-2026-06-14
```

## API overview

Every endpoint below except the public ones requires a session cookie or an
`Authorization: Bearer <api token>` header. Full details are in
[`docs/api.md`](docs/api.md).

| Interface | Endpoint | Purpose |
| --- | --- | --- |
| Web UI | `GET /` | Single-page app (embedded) |
| JSON-RPC over HTTP | `POST /device/rpc` | Call any of the 130+ RPC methods |
| MCP | `POST /mcp` | Model Context Protocol (Streamable HTTP, JSON responses) |
| WebRTC | `WS /webrtc/signaling/client`; also `POST /webrtc/session` and Socket.IO `/` | Video, audio, RPC, HID and terminal data channels |
| Screenshot | `GET /device/screenshot` | Current screen as JPEG |
| Health | `GET /device/health` | `ok` / `degraded` plus issues |
| Metrics | `GET /metrics` | Prometheus (public) |
| OpenAPI | `GET /api-doc/openapi.json`, `/scalar-ui` | HTTP API schema |

```bash
# Create an API token once (from a logged-in session), then call any method with it.
export RUSTKVM_URL=http://10.89.57.1:8443
curl "$RUSTKVM_URL/device/rpc" \
  -H 'Content-Type: application/json' \
  -H "Authorization: Bearer $RUSTKVM_TOKEN" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}'
```

Connect an MCP client such as Claude Code:

```bash
claude mcp add --transport http rustkvm "$RUSTKVM_URL/mcp" \
  --header "Authorization: Bearer $RUSTKVM_TOKEN"
```

## Documentation

- [`docs/quickstart.md`](docs/quickstart.md): connect to the installed Radxa services
- [`docs/getting-started.md`](docs/getting-started.md): prepare, deploy and manage the Radxa application
- [`docs/radxa-runtime-layout.md`](docs/radxa-runtime-layout.md): Work directory, systemd services and persistent data
- [`docs/linux-desktop.md`](docs/linux-desktop.md): Linux capture, uinput and headless displays
- [`docs/easytier.md`](docs/easytier.md): independent P2P networking and relay fallback
- [`docs/vision.md`](docs/vision.md): local PP-OCRv4 models and APIs
- [`docs/building.md`](docs/building.md): Docker devkit, application and firmware builds
- [`docs/customizing.md`](docs/customizing.md): your own hostname, name, USB IDs and firmware version
- [`docs/api.md`](docs/api.md): HTTP, JSON-RPC, MCP, HID-RPC and metrics reference
- [`AGENTS.md`](AGENTS.md): architecture, module tree, coding conventions and gotchas
- [`CONTRIBUTING.md`](CONTRIBUTING.md): development workflow and quality gates
- [`SECURITY.md`](SECURITY.md): how to report a vulnerability
- [`CHANGELOG.md`](CHANGELOG.md): release history

## Contributing

Issues and pull requests are welcome. Read [`CONTRIBUTING.md`](CONTRIBUTING.md) first:
the project enforces `rustfmt`, `clippy -D warnings` with no `#[allow]` suppressions,
`cargo deny`, and integration tests on every PR.

## License

RustKVM is licensed under the [GNU General Public License v2.0 only](LICENSE)
(`GPL-2.0-only`).
