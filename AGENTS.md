# AGENTS.md — RKBMC

## Build: cross-compilation only

The device binary targets **aarch64-unknown-linux-gnu** (RK3588 ARM64) and uses a **self-built Rust stage2 toolchain** (compiled from `rust/` source, linked via `rustup toolchain link stage2`). The root `rust-toolchain.toml` pins `channel = "stage2"`.

Build pipeline:  `rust/` source → `./x build --stage 2` → `rustup link stage2` → `cargo +stage2 build`

```bash
# Build application (uses self-built stage2 compiler + std from source).
# panic_abort std variant is required because [profile.release] sets panic = "abort".
cargo +stage2 build -Z build-std=std,panic_abort --target aarch64-unknown-linux-gnu -p rkbmc --bin rkbmc_app --release
./dev_deploy.sh -r <device_ip>
```

The app embeds the frontend at compile time from `crates/rkbmc-web/dist/` (see [Frontend](#frontend)). Build the frontend with Trunk **before** building the app, or the embedded assets will be stale/missing.

Strict workspace checks (clippy uses default-toolchain std, no -Z build-std needed):

```bash
cargo +nightly clippy --workspace --release --all-targets -- -D warnings
```

**No clippy suppression is permitted.** `#[allow(dead_code)]`, `#[allow(clippy::…)]`, and equivalent attributes are forbidden — fix or remove the offending code instead.

## Workspace layout

Cargo workspace (`resolver = "2"`, `edition = "2024"`, MSRV `1.87`): one binary crate plus four internal crates. The WASM frontend is a **separate** crate, excluded from the workspace.

```toml
members = ["app", "crates/rkbmc-core", "crates/rkbmc-net", "crates/rkbmc-proto", "crates/rkbmc-vision"]
exclude = ["crates/rkbmc-web", "rust"]
```

```
rkbmc/                     # root workspace
  Cargo.toml
  app/                       # binary crate `rkbmc` (lib + bin)
    src/main.rs              # binary entrypoint
    src/lib.rs               # library root
  crates/
    rkbmc-core/               # startup wall-clock sync
    rkbmc-net/                # mDNS, WoL, local-IP enumeration
    rkbmc-proto/              # shared protocol types (hidrpc binary + JSON-RPC), used by app + rkbmc-web
    rkbmc-vision/             # screen OCR on the RK3588 NPU (PP-OCRv4, librknnrt dlopened at run time)
    rkbmc-web/                # Leptos 0.8 CSR WASM frontend (excluded; own Cargo.lock + toolchain)
  assets/images/             # disk images → BuiltinImages
  docs/                      # ReleaseNote.md
  tests/                     # WebRTC manual-test HTML pages + bundled tooling
```

## Architecture

RKBMC is a KVM-over-IP RK3588 appliance: a Rust backend (device binary) serving a Rust/WASM single-page app.

| Concern         | Crate / Module                                                  |
| --------------- | --------------------------------------------------------------- |
| Web server      | `salvo` (routes, middleware, static, Socket.IO)                 |
| Frontend        | `rkbmc-web` — Leptos 0.8 CSR, built with Trunk, embedded via rust-embed |
| Video           | `gstreamer` + Rockchip MPP (H.264/H.265 HW encode)              |
| Streaming       | `webrtc` crate (peer connections, data channels)                |
| Signaling       | `socketioxide` (Socket.IO)                                      |
| TLS             | `rustls` + `rcgen` (self-signed, generated at startup)          |
| mDNS            | `rkbmc-net::mdns` (wraps `mdns-sd`)                              |
| Wake-on-LAN     | `rkbmc-net::wol`                                                 |
| EasyTier status | `app::network::easytier` (local CLI JSON query)                  |
| Local-IP        | `rkbmc-net::local_ip` (`if-addrs`)                               |
| Time sync       | `rkbmc-core::time_sync` (HTTP `Date` fallback: steps the clock only when it is more than 3 s off; chrony owns it otherwise) |
| Protocol types  | `rkbmc-proto` (hidrpc framing + JSON-RPC request/response/event) |
| MQTT            | `app::mqtt` over `rumqttc` (HA discovery, commands, publish)    |
| MCP             | `app::mcp` (Streamable-HTTP JSON responses at `POST /mcp`; tools wrap RPC methods, `rpc_call` reaches any method) |
| Screen OCR      | `app::vision` + `rkbmc-vision` (NPU text detection/recognition, screen-stable wait; [`docs/vision.md`](docs/vision.md)) |
| JSON-RPC        | `app::api` (120+ handlers + 5 broadcast events incl. `failsafeMode`/`willReboot`/`networkState`) |
| HID-RPC         | `app::hidrpc` (binary protocol over WebRTC data channels, zero-copy `KeyboardReport`; codec re-exports `rkbmc_proto::hidrpc`) |
| Observability   | `app::observability` (`rkbmc_app_info` + frame/rpc counters + RPC latency histogram + live log-level reload) |
| Failsafe        | `app::failsafe` (env/file/crash-log boot detection)             |
| Rate-limit      | `app::web::ratelimit` (login exponential backoff 5→15m/30m/1h/2h) |
| Power           | `app::power::{atx,dc}` (GPIO + sysfs)                           |
| Auth            | `app::middleware` + `app::web::auth` (noPassword/password, bcrypt, rate-limited login; `Authorization: Bearer` API token for agents, sha256-hashed in config via `config::api_token`) |
| Cloud           | `app::cloud` (OIDC verifier, WebSocket relay)                   |
| Hardware        | USB gadget, EDID, display (LVGL), watchdog, jiggler, native     |
| Logging         | `tracing`                                                       |

## Module tree

### `app/src/`

```
main.rs                  # CLI → failsafe → tuning → time_sync (+periodic 1h) → config → network (hostname+state monitor)
                         # → watchdog → tls → prometheus → ctrl socket → webrtc → usb → display → video
                         # → virtual media restore → jiggler → mqtt → mdns → web/cloud → serve
lib.rs                   # module roots (see below)
├── cli.rs               # Clap arguments
├── config/              # OnceCell<ConfigManager>, TOML at /userdata/rkbmc/config.toml (auto-migrates legacy JSON)
│                        # api_token.rs: agent bearer token (create/revoke/getApiTokenState RPCs; only the sha256 is stored)
├── failsafe.rs          # Boot crash-log / env-var / .enablefailsafe trigger + RPC + broadcast event
├── api/                 # JSON-RPC 2.0
│   ├── registry.rs      # RpcRegistry; transport-agnostic `JsonRpcProcessor::dispatch`; per-call counter + latency histogram
│   ├── registry_builder.rs
│   ├── handlers/{hid,media,network,system,usb}.rs
│   ├── events.rs        # broadcast events: usbState, keyboardLedState, failsafeMode, willReboot, networkState (videoInputState comes from video.rs)
│   └── types.rs
├── web/                 # Salvo router (split by concern)
│   ├── routes.rs        # protected / public / developer / static
│   ├── auth.rs          # login (rate-limited), logout, mode switch
│   ├── ratelimit.rs     # login exponential backoff
│   ├── device.rs        # device endpoints (robots.txt, info, cloud state, JPEG screenshot, `POST /device/rpc` JSON-RPC over HTTP, `GET /device/health`)
│   ├── storage.rs       # virtual-media upload / list
│   ├── socket.rs        # Socket.IO signaling namespace (join, signal, ice-candidate)
│   ├── webrtc_handlers.rs # offer/answer + signaling glue
│   ├── pprof.rs         # `/debug/pprof` (dev only)
│   └── types.rs
├── webrtc.rs            # PeerConnection factory, ICE, data channels (incl. cdcacm route)
├── video.rs             # GStreamer + MPP pipeline; zero-copy `bytes::Bytes::from_owner(MappedBuffer)`
                         # frames into WebRTC RTP — no per-frame memcpy
                         # supervisor rebuilds the pipeline when it dies or capture stalls (5s→300s backoff),
                         # and replugs HDMI (HPD pulse) on a receiver relock storm; `restartVideoPipeline` RPC
├── hardware/
│   ├── usb/             # HID (keyboard/mouse), storage (virtual media), gadget, descriptors
│   ├── native/          # Ctrl socket (SEQPACKET), JSON-RPC bridge
│   ├── block_device.rs  # NBD-backed virtual-media block device
│   ├── display.rs       # Backlight + LVGL
│   ├── edid.rs          # EDID parsing + persistence
│   ├── hw.rs            # Hardware probe / capability table, watchdog
│   ├── jiggler.rs       # Mouse jiggler
│   ├── input.rs         # shared USB/uinput target for RPC, HID-RPC and macros
│   ├── uinput.rs        # Linux kernel keyboard and absolute/relative pointers
│   ├── tuning.rs        # RK3588 big-core CPU governor / IRQ affinity
│   └── v4l2.rs          # Capture-node G_FMT/QUERY_DV_TIMINGS, source-change events, hdmirx HPD pulse
├── cloud/               # CloudManager singleton via `get_cloud_manager()`; OIDC, WebSocket relay
├── middleware.rs        # Auth hoop (noPassword/password/cookie), dev mode
├── state.rs             # AppState (sessions, sockets, ICE queue)
├── session.rs           # WebRTC session lifecycle (signaling lives in web/socket.rs + web/webrtc_handlers.rs)
├── data_channel.rs      # WebRTC routes: rpc, disk, terminal, serial, hidrpc(+variants), upload_*, cdcacm
├── tls.rs               # Self-signed certs via rcgen
├── terminal.rs          # web terminal: /bin/sh on a PTY (`AsyncFd`), one ordered output task per data channel, shell reaped on close
├── pipeline.rs          # Video/audio pipeline (zero-copy)
├── remote_mount.rs      # Remote filesystem mount
├── assets.rs            # rust-embed: ClientAssets (../crates/rkbmc-web/dist), BuiltinImages (../assets/images)
├── ssh.rs               # OpenSSH systemd service + root authorized keys
├── network.rs           # NetworkConfig, hostname init, 30s state broadcast
│   ├── network/easytier.rs # EasyTier node status via local CLI
│   └── network/settings.rs # NetworkManager IPv4 configuration via nmcli
├── mcp.rs               # MCP server (`POST /mcp`, protected): initialize, tools/list, tools/call → RpcRegistry::call; screenshot returns a JPEG image block
├── vision.rs            # readScreenText/findScreenText/waitForText/waitScreenStable: raw NV12 frame → rkbmc_vision::Engine (lazy, models in /userdata/rkbmc/vision); last read cached by frame fingerprint
├── hidrpc/              # Binary HID-RPC over WebRTC data channels
│   ├── codec.rs         # `pub use rkbmc_proto::hidrpc::*` (framing + zero-copy KeyboardReport)
│   ├── dispatcher.rs    # In-process routing to USB HID; `play_macro` runs keyboard macros (typeText/pressCombo/executeKeyboardMacro RPCs)
│   └── mod.rs
├── mqtt/                # rumqttc client + Home Assistant integration
│   ├── manager.rs / lifecycle.rs / commands.rs / publish.rs
│   ├── discovery.rs     # HA discovery payloads
│   ├── rpc.rs / stubs.rs / tls.rs / types.rs
├── observability/       # Prometheus metrics + live log-level reload
│   ├── metrics.rs       # app_info, video/audio frame counters, RPC call counter + latency histogram
│   ├── log_buffer.rs    # tracing layer: last 1000 events in a ring buffer; `getRecentLogs` RPC / `get_logs` MCP tool
│   ├── log_file.rs      # `--log-file`: append-only log rotated to `<name>.1` at 8 MB
│   ├── diagnostics.rs   # `/diagnostics.json`
│   ├── health.rs        # aggregated health report (`GET /device/health`, `getHealth` RPC): status ok/degraded + issues
│   └── mod.rs           # `install_log_reload_handle` + `set_log_filter`
├── version.rs           # build.rs-populated GIT_REVISION/GIT_BRANCH/BUILD_DATE/RUSTC_VERSION via option_env!
└── power/               # ATX/DC power button + LED control
    ├── atx.rs           # ATX GPIO state machine
    ├── dc.rs            # DC sysfs monitoring + GPIO control
    └── mod.rs
```

### `app/build.rs`

Populates `GIT_REVISION`, `GIT_BRANCH`, `BUILD_DATE`, `RUSTC_VERSION` via `cargo:rustc-env`; consumed by `version.rs::VersionInfo` and exported as `rkbmc_app_info`.

### `crates/rkbmc-core/src/`

```
lib.rs                   # exposes `error` (Error/Result) + `time_sync`
├── error.rs             # crate Error/Result types
└── time_sync.rs         # NTP-like best-effort sync at startup
```

### `crates/rkbmc-net/src/`

```
lib.rs                   # exposes `error` (Error/Result), `local_ip`, `mdns`, `wol`
├── error.rs             # crate Error/Result types
├── local_ip.rs          # first non-loopback IPv4 via `if-addrs`
├── mdns/                # mDNS-SD service registration wrapper (config.rs, server.rs, mod.rs)
└── wol.rs               # Wake-on-LAN magic-packet sender
```

### `crates/rkbmc-vision/src/`

Screen OCR on the RK3588 NPU, used in-process by `app::vision`. `librknnrt.so` is `dlopen`ed by `rknn.rs` (types from `rknpu2-sys`), so builds and hosts without it work; see [`docs/vision.md`](docs/vision.md) for models, licences and installation.

```
lib.rs                   # re-exports Engine, Frame, Nv12Frame, RgbImage and the option/result types
├── rknn.rs              # thin librknnrt binding: contexts, core mask, shared internal memory, FP16 raw output
├── npu.rs               # Engine: two workers per NPU core (det+rec, rec only) on a job queue; detector shape per call;
│                        # auto = fast, then full for small text; CTC decode on the workers
├── det.rs               # DB post-processing (components + unclip), tile plan, detector shape choice, box merge, reading order
├── rec.rs               # dictionary, CTC decode (f32 and raw FP16, incl. space class), long-line split, width buckets
├── image.rs             # Frame trait (RgbImage, Nv12Frame read in place), row-parallel bilinear BGR sampling, blank columns
├── signature.rs         # coarse luma grid ("has the screen changed") and exact frame fingerprint (OCR cache)
└── types.rs             # re-exports rkbmc_proto::vision (Detail, Rect, OcrOptions, TextLine, OcrResult)
```

### `crates/rkbmc-proto/src/`

Protocol types shared by the backend and the WASM frontend (no I/O, no platform deps — `anyhow`/`serde` only).

```
lib.rs                   # re-exports hidrpc + jsonrpc
├── hidrpc.rs            # binary HID-RPC: VERSION, MessageType, framing, KeyboardReport
├── keymap.rs            # DOM code/alias → HID usage, US-layout text → macro steps, key combos
├── remote.rs            # HDMI/desktop control-mode protocol enum
├── jsonrpc.rs           # JSON-RPC 2.0 request / response / error / event structs
└── vision.rs            # screen OCR options and result (readScreenText), used by rkbmc-vision and the OCR dialog
```

### `crates/rkbmc-web/src/` (frontend, workspace-excluded)

```
main.rs                  # WASM entry: panic hook + tracing-wasm + mount Leptos App
├── app.rs               # root component: connection state, handlers, page content inside the shell
├── shell/               # Full-width frame: titlebar.rs (connection status, targets, actions, settings)
├── ui/                  # design-system components: icon.rs, button.rs (Button, IconButton), field.rs (Field, Callout)
├── i18n.rs              # zh/en copy via `i18n.t("中文", "English")`, zh by default
├── theme.rs             # light/dark toggle (boot script in index.html applies it before paint)
├── rpc.rs               # JSON-RPC over WebRTC data channel
├── net/                 # peer.rs (WebRTC PeerConnection), rest.rs (HTTP), upload.rs (virtual media)
├── hid/                 # keymap.rs (re-exports rkbmc_proto::keymap) + mod.rs (keyboard/mouse → hidrpc via rkbmc-proto)
├── terminal.rs          # vt100 terminal view
├── ocr.rs               # OCR dialog state: device-side readScreenText (NPU), progress, line count and time, actionable errors
├── settings.rs / settings_advanced.rs  # settings dialog sections
├── settings_nav.rs                      # settings dialog pages, search
└── util.rs
```

Styles live in `crates/rkbmc-web/style/` (`tokens.css` → `base.css` → `components.css` → `shell.css` → `panels.css`, linked from `index.html` with `data-trunk rel="css"`). The design rules (tokens, layout, components, copy) are in [`docs/design-system.md`](docs/design-system.md); follow it for any UI change.

## Frontend

The SPA is the in-tree **`crates/rkbmc-web`** crate (Leptos 0.8, CSR / `wasm32-unknown-unknown`). It is **excluded from the workspace** — it has its own `Cargo.lock`, `rust-toolchain.toml` (`stable` + `wasm32-unknown-unknown`), `Trunk.toml`, and `deny.toml`.

Build with Trunk; output lands in `crates/rkbmc-web/dist/` (git-ignored) and is embedded into the device binary by `app/src/assets.rs` (`#[folder = "../crates/rkbmc-web/dist"]`).

```bash
cd crates/rkbmc-web
trunk build --release        # → crates/rkbmc-web/dist/  (then rebuild the app to embed)
trunk serve                  # local dev server on :9000 (Trunk.toml)
```

### Backend ⇄ frontend contract
- **HTTP REST** — Salvo router (`web/routes.rs`: protected/public/developer/static)
- **Socket.IO** — real-time signaling (join, signal, ice-candidate, offer)
- **WebRTC** — video streaming (zero-copy `Bytes`) + JSON-RPC + binary HID-RPC over data channels
- **JSON-RPC 2.0** — 120+ method registrations in `api/registry_builder.rs`
- **Shared types** — request/response/event and HID framing come from `rkbmc-proto`, depended on by both sides

## CI

- **`.github/workflows/ci.yml`** — workspace `rustfmt` (nightly) + `cargo deny` + host `clippy --workspace --release --all-targets -D warnings` + aarch64 `clippy --target aarch64-unknown-linux-gnu` (Ubuntu cross gcc, no link) + `cargo test --workspace` (GStreamer dev libs, stub `rkbmc-web/dist`) + `actionlint` over every workflow, gated by a `CI Success` summary check.
- **`.github/workflows/web.yml`** — `rkbmc-web` only (triggers on `crates/rkbmc-web/**`, `crates/rkbmc-proto/**`): `rustfmt` (nightly) → `clippy` (stable, `--target wasm32-unknown-unknown -D warnings`) → `trunk build --locked` → `cargo deny`, gated by a `Web CI Success` summary check.

## Reproducible builds (devkit and firmware)

Only Docker is needed on a host; full guide in [`docs/building.md`](docs/building.md), shipping flow in [`docs/firmware-release.md`](docs/firmware-release.md).

```
ci/buildkit/Dockerfile       # RK3588 cross gcc + sysroot image (Buildroot host dir as named context, docs/target binaries pruned)
ci/devkit/Dockerfile         # buildkit + one pinned nightly (aarch64 + wasm32) + trunk; RUSTUP_TOOLCHAIN overrides `stage2`
ci/firmware/Dockerfile       # Ubuntu 22.04 SDK host + repo; runs --privileged (loop devices)
.devcontainer/               # VS Code devcontainer on the devkit image
scripts/devkit.sh            # buildkit | image | shell | run CMD | firmware-image | firmware STEPS
scripts/build-app.sh         # trunk + device binary → out/app/ (binary, .sha256, BUILD_INFO)
scripts/build-firmware.sh    # sync | patch | build | collect → out/firmware/ (sd + eflasher images)
scripts/gpl-source-bundle.sh # release source tarball (+ Buildroot legal-info with LEGAL_INFO=1)
scripts/release-firmware.sh  # sign out/firmware checksums and attach them to the draft release
os/rk3588/manifest.xml       # FriendlyElec SDK projects pinned to exact commits
os/rk3588/patches/<project>/ # every local SDK change, applied with git apply after a reset
os/rk3588/rootfs-overlay/    # S99rkbmc (app supervisor), sysctl.d (panic on oops), dhcpcd/network config, dropbear devmode wrapper
```

Toolchain pins live in `ci/devkit/Dockerfile`; SDK changes go into `os/rk3588/patches`, never only into a local SDK checkout.

## Deployment

```bash
./dev_deploy.sh -r <device_ip> -u root   # one-step

# Manual:
cargo +stage2 build -Z build-std=std,panic_abort --target aarch64-unknown-linux-gnu -p rkbmc --bin rkbmc_app --release
scp target/aarch64-unknown-linux-gnu/release/rkbmc_app root@<device_ip>:/userdata/rkbmc/bin/
```

### Hardware test loop
Cross-compile on the Linux/WSL build host and deploy over SSH. See [docs/radxa-runtime-layout.md](docs/radxa-runtime-layout.md) and [docs/testing.md](docs/testing.md). Keep device credentials and local host information out of the source tree.

### Start on device
```bash
ssh root@<device_ip>
/etc/init.d/S99rkbmc restart      # SIGTERM, wait for the clean exit, start again
```
`S99rkbmc` runs the app under a small supervisor loop: a crash (release builds abort on panic) is restarted within a second, so the armed watchdog does not reboot the device; a clean exit (SIGTERM) ends the loop. The app logs to `/userdata/rkbmc/log/rkbmc_app.log` (`--log-file`, rotated to `.1` at 8 MB); its stdout/stderr (panic messages, C library output, supervisor notes) go to `rkbmc_app.out`.

**DO NOT use `fuser -k` or `killall -9`** — watchdog may reboot the device. The only exception is recovering from `Text file busy` on redeploy: `killall -9 rkbmc_app; sleep 2` before scp.

## Conventions

- **Edition 2024**, MSRV `1.87`. `cargo +nightly fmt --all` before commits.
- **Workspace lints** raised to `warn`: `unnecessary_to_owned`, `redundant_clone`, `inefficient_to_string`; `unsafe_op_in_unsafe_fn` for edition-2024 unsafe hygiene. Suppression attributes (`#[allow(...)]`) are not allowed anywhere in the tree.
- **Release profile**: `lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`, `overflow-checks = false`, `incremental = false`. Final stripped binary ≈ 27 MB on aarch64. Requires `-Z build-std=std,panic_abort`.
- **Error handling**: `anyhow::Result` + `?`. No `unwrap`/`expect` in production paths.
- **Sync primitives**: `parking_lot::Mutex` / `parking_lot::RwLock` for synchronous code. Use `tokio::sync` only when holding a guard across `.await`.
- **Periodic loops**: every `tokio::time::interval` MUST `.set_missed_tick_behavior(MissedTickBehavior::Delay)`. For one-shot delays use `tokio::time::sleep` (NOT `interval(...).tick()` — the first tick is immediate, which silently breaks "fire after N seconds" semantics).
- **Hot-path allocations**: video/audio frames flow via `bytes::Bytes::from_owner(gst::MappedBuffer)`. Never `.to_vec()` a GStreamer mapped buffer. JSON-RPC dispatch uses `serde_json::from_slice(&data)` on the raw `Bytes` — no UTF-8 → String intermediate.
- **Singletons**: `CloudManager`, `ConfigManager` are global. ALWAYS use `cloud::manager::get_cloud_manager()` / `config::get_config_manager()`. Never call `::new()` outside the singleton's init.
- **Log output**: one plain line per event when stdout is not a terminal or `--log-file` is set (pretty and coloured only on a TTY).
- **Tracing**: structured key-value fields, not free-form prose. `debug!`/`trace!` for hot paths, `info!` for lifecycle. Live log-level reload via `observability::set_log_filter()` (`setDefaultLogLevel` RPC or `RUST_LOG` at startup).
- **Global state**: `OnceCell`/`OnceLock`. Panic on uninitialized access is intentional.
- **Comments**: only when the *why* is non-obvious (hidden invariants, hardware quirks, workarounds) and for `unsafe { … }` blocks (`// SAFETY: …`). Section dividers, header banners, and "what this does" comments are forbidden — names should carry the meaning.
- **Shared protocol**: types crossing the backend/frontend boundary live in `rkbmc-proto` (no I/O, `serde`-only). Do not duplicate them in `app/` or `rkbmc-web/`.
- **Tests**: no `#[cfg(test)]` modules. Automated tests are integration tests in each crate's own `tests/` dir (`crates/rkbmc-proto/tests/`, `app/tests/`) against the public API, run by `cargo test --workspace`. Changing the RPC method set requires updating `app/tests/rpc_methods.txt`. The root `tests/` holds WebRTC manual-test HTML pages only.

## Gotchas

1. **Cross-compile only** — MUST use `-Z build-std=std,panic_abort --target aarch64-unknown-linux-gnu`. The `panic_abort` std variant is required because the release profile sets `panic = "abort"`.
2. **No C toolchain dependency** — EDID ioctls are pure-Rust via `rustix::ioctl` (`hardware/edid.rs`). Do not reintroduce a build script without a genuinely irreducible C dep.
3. **Config path** — `/userdata/rkbmc/config.toml`. Legacy `config.json` is auto-migrated. Default `local_auth_mode = ""` (empty → frontend setup wizard). Persisted RPC settings: `auto_update_enabled`, `include_pre_release`, `display_rotation`, `display_{max_brightness,dim_after_sec,off_after_sec}`. Persisted file: `serialCommandHistory.json`.
4. **Auth middleware** — Salvo hoops auto-call `ctrl.call_next()` on return. Do NOT add it manually.
5. **Error bodies** — Salvo `StatusError` renders empty on 4xx/5xx. Frontend checks status codes, not body.
6. **TLS certs** at `/tmp/rkbmc/` — not persisted across reboots.
7. **Device stability** — `killall -9` triggers watchdog reboot. Use `killall` (SIGTERM) except for the redeploy `Text file busy` case.
8. **Ctrl socket** — `hardware::native::socket::init_ctrl_socket()` MUST be called from `main.rs` after `tls::init()`; otherwise every native bridge call logs `ctrl socket not initialized`. The LVGL companion binary listens on `/var/run/rkbmc_ctrl.sock` (Unix `SEQPACKET`).
9. **Version reporting** — use `version::built_app_version()` and `version::VersionInfo`. Never hard-code version strings in event payloads.
10. **Frontend is a separate crate** — `rkbmc-web` is workspace-excluded with its own `Cargo.lock`/toolchain. Build it with Trunk first; the app embeds `crates/rkbmc-web/dist/` at compile time, so stale/missing `dist/` ships stale UI. The old `client/static` upstream-Go SPA mirror no longer exists.
11. **Module tree is authoritative** — check `lib.rs` / `mod.rs` before re-adding modules. Do not reintroduce without a real call-site: `hardware::serial`, `fuse`, `hardware::manager`, `hardware::usb::jiggler`, `util`, `web.rs` (→ `web/`), `jsonrpc.rs` (→ `api/`), `app::mdns` (→ `rkbmc-net`), `ota/` (→ `version.rs`), `hardware::native::process`, `rkbmc_core::lock`, `rkbmc_net::mdns::utils`, `signaling` (signaling now lives in `web/socket.rs` + `web/webrtc_handlers.rs`).
12. **Conservative dep pins** documented in root `Cargo.toml` (post-`cargo update`):
    - `reqwest = 0.12.x` (latest 0.12.28) — `0.13` requires TLS-feature migration; `rustls` feature in 0.13 pulls aws-lc-rs (aarch64 cross-compile hazard).
    - `webrtc = 0.17.1` — latest stable; `0.20.0-alpha.1` is alpha-only.
    - `rustls = 0.23.x` (latest 0.23.40) — `0.24.0-dev` is dev-only.
    - `libc = 0.2.x` — `1.0.0` is alpha.
13. **Internal crates are path deps** (`rkbmc-core`, `rkbmc-net`, `rkbmc-proto`, `rkbmc-vision`). When refactoring shared infra, prefer extending these crates over adding `pub mod` to `app/`.
14. **Zero-copy invariants** — GStreamer→WebRTC path MUST stay zero-copy: `sample.buffer_owned() → into_mapped_buffer_readable() → bytes::Bytes::from_owner(mapped)`. Never `.to_vec()` a GStreamer mapped buffer.
15. **Reboot semantics** — `reboot` RPC emits `willReboot` event, sleeps 250ms, then calls `/sbin/reboot`.
16. **Setup wizard** — `Config::default().local_auth_mode = ""`. `/device/status` returns `is_setup: false` → frontend triggers setup.
17. **librknnrt is loaded at run time** — `rkbmc_vision::rknn` `dlopen`s it and looks up every symbol up front, returning an error (never panicking) when one is missing; linking `rknnrt` would make the app fail to start on devices or hosts without it. `rknpu2-sys` is used for its C types only. Two librknnrt 2.5.0 traps: `rknn_dup_context` duplicates running at the same time overwrite each other's outputs (each worker loads its own contexts instead), and the GStreamer capture buffer is uncached, so OCR copies it once into a reused buffer before sampling (the video path itself stays zero-copy).
18. **No /dev/hidgN fd may stay open across a gadget rebind** — the 6.1 `f_hid` re-runs `init_waitqueue_head`/`cdev_init` on the same `struct f_hidg` at every bind, so a reader still in `poll()` or a later `close()` corrupts kernel lists (`list_del corruption` oops in `hid-kbd-reader`/`hid-writer`, HID dead until reboot, can end in a soft lockup and watchdog reboot). The kernel rebinds by itself when the target detaches: tcpm switches dwc3 to host role (UDC disappears) and back on reattach. `usb::UsbManager::start_polling` therefore calls `Hid::suspend_io` whenever the UDC is `not attached` or gone and `resume_io` when a link is back; the USB emulation toggle does the same around its own unbind/bind. At startup `hw::log_previous_kernel_crashes` logs any pstore crash record.
