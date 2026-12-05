# Quick start

The current reference deployment is Radxa ROCK 5T on its existing Linux system,
with systemd services. For first installation, follow
[getting-started.md](getting-started.md); building a full firmware image is optional.

## On an installed Radxa

```bash
systemctl start easytier
rkbmc start
rkbmc status
```

Open the configured address from the control machine. The tested installation uses
`http://10.89.57.1:8443/` over EasyTier; other configurations may use self-signed
HTTPS. mDNS and cloud connections are disabled in this service configuration.

Select **Linux**, **Shell** or **Windows** in the top toolbar. Windows denotes the
external HDMI/USB target, including other operating systems and firmware screens.
The mouse-mode setting is under Keyboard & mouse; Settings is at the top right.

## Manage services

```bash
rkbmc stop
rkbmc restart
rkbmc enable
rkbmc disable
systemctl status easytier
systemctl restart easytier
```

EasyTier is managed independently. The headless EDID service, when enabled under
RKBMC, is brought up for the application and released when it stops. It does
not stop the desktop session. USB kernel modules load from the app service.

## Files and checks

- Source: `/root/Work/rkbmc/`
- Executable: `/root/Work/rkbmc/build/rkbmc_app`
- Configuration/models: `/root/Work/rkbmc/runtime/`
- Compatibility data path: `/userdata/rkbmc` → `runtime/`
- Independent networking: `/userdata/easytier/`
- Logs: `journalctl -u rkbmc-app`
- Local health: `http://127.0.0.1:8000/device/health`

See [runtime layout](radxa-runtime-layout.md), [Linux desktop](linux-desktop.md),
[EasyTier](easytier.md) and [OCR](vision.md) for the corresponding setup details.
