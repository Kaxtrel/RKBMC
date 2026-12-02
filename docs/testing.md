# Testing

Formal integration tests are in `app/tests/` and each crate's `tests/` directory.
They cover RPC, configuration migration, network settings, SSH access, HID/uinput,
desktop layouts, OCR processing and other application contracts. Hardware-dependent
tests are separate from tests that can run on a build host.

Run the existing checks in an environment with the required GStreamer development
packages and the appropriate Rust toolchain:

```bash
cargo +nightly fmt --all -- --check
cargo +nightly test --workspace --locked
cargo +nightly clippy --workspace --release --all-targets --locked -- -D warnings
```

For frontend changes, run formatting, wasm32 Clippy and Trunk from `crates/rkvm-web`.
See `.github/workflows/ci.yml` and `web.yml` for reproducible host check setup.
Device application builds must use the ARM64 cross-compilation path in
[building.md](building.md); host test binaries are not deployable device builds.

Before a device deployment, build frontend assets, save the current executable and
configuration privately, stop the application gracefully, install the new binary,
and restart `rustkvm-app.service`. Check health, HDMI and Linux video, keyboard and
mouse input, reconnects and idle behavior. Keep EasyTier independent.

Performance checks should record resolution, source refresh rate, codec, audio
state, network path, application checksum and client. Measure frame rate separately
from pixel readback or input-response probes. Browser timings are not physical
display latency. Temporary patterns, screenshots, packet captures, probe scripts
and build targets belong outside this repository and should be removed afterward.
