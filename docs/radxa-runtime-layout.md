# Radxa runtime layout

The Radxa project is under `/root/Work/rustkvm`, with source and its Git history
alongside the deployed binary, like `/root/Work/Thor`:

- `app/`, `crates/`, `scripts/`, `docs/`, `Cargo.toml` — project source
- `build/rustkvm_app` — deployed ARM64 application binary
- `runtime/rustkvm.env` — video, desktop and EasyTier CLI settings
- `runtime/scripts/` — deployed service startup helpers and management command
- `runtime/edid/` — HDMI input and headless desktop EDID files
- `runtime/config.toml`, `runtime/vision/`, `runtime/images/` — persistent data

`build/` and `runtime/` are ignored by Git. `/userdata/rustkvm` is a compatibility
symlink to `/root/Work/rustkvm/runtime`, because application data paths are fixed
in the existing binary. There is one copy of the data, physically under Work.
The source snapshot includes local modifications; copying source does not rebuild
or change the deployed application. Continue to cross-compile on the build host.

EasyTier is independent under `/userdata/easytier`:

- `bin/easytier-core`, `bin/easytier-cli`
- `easytier.env` — EasyTier network and relay settings

Services are managed independently:

```bash
systemctl status easytier
systemctl restart easytier
systemctl status rustkvm-app
systemctl restart rustkvm-app
```

Use `systemctl stop easytier` or `systemctl stop rustkvm-app` to stop either
service. Both services are enabled at boot.

The `rustkvm` shortcut supports `status`, `start`, `stop`, `restart`, `enable`
and `disable`; running it without arguments shows status and usage, like `thor`.
`enable` and `disable` control boot startup. It manages only `rustkvm-app.service`.
Its script is `/root/Work/rustkvm/runtime/scripts/rustkvm`, with a command symlink at
`/usr/local/bin/rustkvm`; the source is [`scripts/radxa/rustkvm`](../scripts/radxa/rustkvm).

`rustkvm-app.service` only orders itself after `easytier.service`; stopping EasyTier does not stop the RustKVM process. RustKVM still waits for `10.89.57.1` at startup because the deployed HTTPS listener and WebRTC address use that overlay IP.

USB gadget kernel modules are loaded by `rustkvm-app.service` with `ExecStartPre`; a separate `rustkvm-usb.conf` is not needed.

Service definitions are in `/etc/systemd/system/`. Source copies and board-specific
helpers live in [`scripts/radxa/`](../scripts/radxa/); the shared desktop helpers
are [`wait-linux-desktop.sh`](../scripts/wait-linux-desktop.sh) and
[`wait-x11-desktop.sh`](../scripts/wait-x11-desktop.sh). The deployed
`rustkvm-headless-edid.service` runs before SDDM and loads `edid/headless-1440p120.bin`.
It is enabled under `rustkvm-app.service`, rather than SDDM, so starting RustKVM
creates the headless display and stopping RustKVM restores automatic connector
detection and clears its EDID override. `StopWhenUnneeded=yes` releases it after
the application stops. SDDM and the desktop session are not stopped.
When updating an existing deployment, disable the old EDID unit before installing
the new unit, then enable it again to move its startup link from SDDM to RustKVM.
Do not restart SDDM just to restart RustKVM.

The current web address is `http://10.89.57.1:8443/`, with local HTTP health
checks at `http://127.0.0.1:8000/device/health`. The existing TLS setting determines
the protocol even though the listener flag is named `--https-addr`.

Apply service file changes with `systemctl daemon-reload` before restarting
the affected service. Network credentials belong only in the root-readable
`easytier.env`, not in the source tree. Restarting EasyTier interrupts overlay
traffic while RustKVM keeps running; restoring the tunnel restores access.

Public configuration templates are `scripts/radxa/rustkvm.env.example` and
`scripts/radxa/easytier.env.example`. Replace example credentials and peer addresses
before installing them, and make the installed environment files readable only
by root (`chmod 600`). Adapt audio devices, the WoL interface and virtual subnet
to the board. The EasyTier service template listens on available IPv4 interfaces;
an existing deployment may bind listeners to a specific LAN address instead.
