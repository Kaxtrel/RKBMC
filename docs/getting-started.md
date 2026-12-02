# Getting started on Radxa

The current deployment runs `rustkvm_app` on the Radxa's existing Linux system,
managed by systemd. It does not require a custom firmware image. The optional
Buildroot image path in `os/rk3588/` uses a different init-script layout.

## 1. Requirements and wiring

- RK3588 Linux with Rockchip MPP and GStreamer plugins; the reference board is
  Radxa ROCK 5T. Install the system's matching multimedia drivers and libraries.
- HDMI-RX/V4L2 and a USB OTG/device-mode port for an attached computer. Connect
  the computer's HDMI output to HDMI IN, and Radxa's device-mode USB to that computer.
- For the Radxa desktop: a running desktop session, supported DRM/KMS layout and
  `/dev/uinput`. KDE Plasma X11 has been tested. Headless operation needs an active
  display output; see [Linux desktop](linux-desktop.md).
- NetworkManager for IPv4 configuration and OpenSSH for the SSH settings page.
- EasyTier on the Radxa and control machine if using the virtual network.

ATX/DC extensions and panel/backlight controls require separate compatible
hardware. They are not requirements for HDMI video, USB input or the Linux desktop.

## 2. Place source, executable and runtime files

Build the frontend and ARM64 executable on a Linux/WSL host using
[building.md](building.md). Keep source at `/root/Work/rustkvm` on the board, put
the executable at `build/rustkvm_app`, and persistent data under `runtime/`.
Make the installed executable and startup scripts executable.

Use the layout in [radxa-runtime-layout.md](radxa-runtime-layout.md):

```text
/root/Work/rustkvm/
├── app/, crates/, scripts/, docs/, Cargo.toml
├── build/rustkvm_app
└── runtime/
    ├── config.toml
    ├── rustkvm.env
    ├── scripts/
    ├── edid/
    ├── vision/
    └── images/
```

The existing binary uses fixed `/userdata/rustkvm` data paths. On this deployment,
that path is a symlink to `/root/Work/rustkvm/runtime`. For a fresh installation,
create the link after creating the runtime directory. If the old path already
contains data, back it up and migrate it before replacing the directory with a
link; do not create a second, empty configuration tree.

Copy the board-specific helpers from `scripts/radxa/` and shared
`scripts/wait-linux-desktop.sh` / `wait-x11-desktop.sh` into `runtime/scripts/`.
The environment example is `scripts/radxa/rustkvm.env.example`; adapt audio,
display and WoL settings to the board. Environment files should be root-readable
only (`chmod 600`).

EDID files are device configuration, not bundled release assets. Provide
`runtime/edid/hdmi-in.edid` for the HDMI input helper and
`runtime/edid/headless-1440p120.bin` for the headless helper when using them.
The tested deployment uses a 1440p120 headless EDID. Install the headless service
only when that output is wanted; also unset `RUSTKVM_HEADLESS_CONNECTOR` if no
startup helper should force an output on.

OCR is optional. Install PP-OCRv4 models, dictionary and the appropriate NPU runtime
under `runtime/vision/` following [vision.md](vision.md). Missing models make OCR
calls fail; they do not prevent ordinary video and input control.

## 3. Install independent systemd services

EasyTier executables and its private environment belong under `/userdata/easytier/`.
Use `scripts/radxa/easytier.env.example`, replace the example secret and peer, and
follow [easytier.md](easytier.md). Each node needs a unique virtual IP. Allow P2P;
the public peer can provide discovery and relay fallback.

The service templates are in `scripts/radxa/`. Adapt their paths and listener IPs,
install the required units in `/etc/systemd/system/`, then run
`systemctl daemon-reload`. Enable `easytier.service` and `rustkvm-app.service` for
boot startup. If using the headless EDID, enable `rustkvm-headless-edid.service`;
its startup link is under RustKVM, and stopping RustKVM releases its override.

The app service loads USB gadget modules before startup. It is ordered after
EasyTier but does not require it as a systemd dependency. The current listener
still needs its configured virtual address to exist before application startup.

The management command is `runtime/scripts/rustkvm`, linked from
`/usr/local/bin/rustkvm`. After installation:

```bash
systemctl start easytier
rustkvm start
rustkvm status
journalctl -u rustkvm-app -n 50 --no-pager
```

## 4. Connect and select a target

The current deployment uses `http://10.89.57.1:8443/`. A fresh configuration uses
self-signed HTTPS unless TLS is disabled. Use the actual configured protocol and
port; the `--https-addr` flag name does not force TLS when the saved mode is disabled.
Current mDNS and cloud connections are disabled, so do not assume a `.local` URL.

Complete the password/no-password setup on a fresh configuration, then select:

- **Linux**: Radxa desktop, using KMS and uinput by default.
- **Shell**: local Radxa terminal over a real PTY.
- **Windows**: attached HDMI/USB computer; it can run another OS or firmware too.

Set pointer mode under Keyboard & mouse. KMS does not include separate hardware
cursor planes; absolute mode supplies a browser-local pointer. Physical serial
console settings are compatibility interfaces, not a working UART bridge.

SSH enable/disable and root public keys are under Access & security. Saving keys
replaces `/root/.ssh/authorized_keys`, so retain any keys that should keep access.
There is no developer-mode gate for OpenSSH.

## 5. Updates and troubleshooting

For an update, build the real frontend first, save the current executable privately,
stop `rustkvm-app.service`, replace `build/rustkvm_app`, set executable permissions
and start the service. Use `rustkvm stop/start` or systemctl, not `killall -9`.
`dev_deploy.sh` is for the separate Buildroot init-script layout.

Check `http://127.0.0.1:8000/device/health` on the board and
`journalctl -u rustkvm-app`. A video-idle state with no viewer can be normal.
For no HDMI picture, check input timing and cables; for no USB input, check the
device-mode cable and USB `configured` state; for no EasyTier access, inspect
`easytier-cli peer` and confirm the intended node is P2P or relayed as expected.
Do not infer a working client route just because the public server itself is P2P.
