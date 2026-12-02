# Linux desktop over WebRTC

RustKVM can capture an existing Linux desktop and send keyboard and mouse
input to that desktop over its existing WebRTC data channels. The RK3588 uses
the Rockchip MPP encoder for H.264 video. The default desktop path uses KMS
capture and Linux uinput devices; it does not connect to X11 or use XTest.
KDE Plasma X11 has been tested on the Radxa. Wayland compositors have not yet
been validated against the supported KMS framebuffer layouts.

To stream desktop playback, set `RUSTKVM_DESKTOP_AUDIO_SERVER` or
`--desktop-audio-server` to the desktop user's PulseAudio or PipeWire-Pulse
socket, for example `unix:/run/user/1000/pulse/native`. The GStreamer
`pulsesrc` plugin captures the monitor of the default output. Enable audio
in RustKVM and click the video to allow browser playback.

## KMS capture on RK3588

The default KMS backend passes the desktop's linear BGRx/BGRA DMA-BUF directly
to MPP instead of reading the screen through X11 and converting every frame
on the CPU. It uses the existing RustKVM WebRTC sender and input routing.
Select it at startup:

```bash
rustkvm_app \
  --control-mode desktop --desktop-capture kms \
  --desktop-drm-device /dev/dri/card0 --video-fps 60
```

`--desktop-capture kms` is the default. `auto` tries KMS and falls back to X11
when discovery or pipeline construction/start fails. The supervisor tries KMS
first on each restart. `--desktop-capture kms` reports failures and retries
KMS without choosing X11. These options also accept `RUSTKVM_DESKTOP_CAPTURE`
and `RUSTKVM_DESKTOP_DRM_DEVICE` environment variables.

The backend requires the Rockchip `kmssrc` and MPP GStreamer plugins,
`capssetter`, read/write access to the DRM card, and write access to `/dev/uinput`
for keyboard and mouse input. Desktop geometry comes from DRM. Neither
`DISPLAY` nor `XAUTHORITY` is required. It queries DRM resources without taking DRM
master or changing display modes; no debugfs mount is required. Plane, CRTC and
connector IDs are discovered on every rebuild. Only one active connected
output covering the full desktop is supported, with a linear, unrotated,
unscaled framebuffer. Unsupported layouts fall back under `auto`. The
supervisor checks the active CRTC mode and rebuilds the capture pipeline when
the mode changes. The rebuilt pipeline validates the full framebuffer layout.
Platform devices with no DRM bus ID are supported when exactly one Rockchip
DRM card exists; an ambiguous device selection is rejected.

`--desktop-fps` (`RUSTKVM_DESKTOP_FPS`) overrides `--video-fps` for Linux
desktop capture. When the requested rate reaches the display refresh rate,
RustKVM uses vertical sync to pace KMS capture and supplies the nominal frame
rate separately to MPP. Lower requested rates still use the source's frame
interval limit.

The Radxa deployment uses Thor's `EDID_2K120` for the headless HDMI output.
`rustkvm-headless-edid.service` loads it before SDDM starts, when RustKVM is
enabled. Stopping RustKVM clears its override and restores automatic connector
detection, removing the virtual display without exiting the desktop session.
After reboot,
KDE selected the preferred 2560×1440 mode at 120.00 Hz. DRM reports a
497.76 MHz pixel clock for the 2720×1525 timing.

On the tested Radxa kernel, deployment uses `GST_MPP_NO_RGA=1` to disable the
MPP plugin's optional RGA helper after a previous CPU RGB experiment triggered
RGA mapping errors followed by kernel memory-accounting faults. Direct KMS
BGRx DMA-BUF encoding still uses MPP hardware with that helper disabled.

KMS captures the primary desktop plane. Separate hardware cursor and overlay
planes are not included. Use the browser's local pointer in **absolute** mouse
mode; relative pointer lock hides that pointer and should use the X11 backend
until remote cursor composition is implemented. Remote cursor shapes and
movement performed by other local users are not reproduced by the local
pointer. HDMI capture still includes whatever the target sends in its video.

Screenshots and OCR keep their NV12 input: a requested KMS snapshot is converted
on a worker thread. Streaming frames do not pass through that conversion. The
encoder's `max-pending` limit is reduced to two frames where the installed MPP
plugin supports it. Both desktop backends retain the existing HDMI/desktop
switch, profile negotiation, encoder valve and keyframe handling.

The backend is deployed on the tested Radxa at `http://10.89.57.1:8443/`.
Its service environment enables `RUSTKVM_DESKTOP_CAPTURE=kms` and
`GST_MPP_NO_RGA=1`. The tested deployment captures a 2560×1440 desktop at
120 Hz and uses uinput for keyboard and mouse input. Browser frame rate and
latency depend on the selected stream profile, client and network conditions.
This does not establish a long-term stability guarantee.

One-off investigation reports, probes and measurement records were archived
outside the source tree during project closeout. Old on-device experiment
rollback directories have been removed; they are not part of the deployment.

## X11 capture

Explicit `--desktop-capture x11` and `auto` remain available as compatibility
options. Install the GStreamer `ximagesrc` plugin, supplied by
`gstreamer1.0-plugins-good` on Debian, and its X11 runtime dependencies.
XTest is no longer used. Input uses uinput with every desktop capture backend.
The application also needs its usual Rockchip MPP GStreamer plugin.

Run with the display and authorization file of the logged-in desktop user.
For this Radxa's `radxa` user, the command is

```bash
XAUTHORITY=/home/radxa/.Xauthority rustkvm_app \
  --control-mode desktop --desktop-capture x11 --desktop-display :0 \
  --video-fps 60 --video-bitrate 12000000 --video-max-bitrate 20000000 \
  --easytier-ip 10.89.57.1
```

Open the management page and choose **Linux desktop** or **Windows
HDMI** in the top-left selector or under Settings → Video. Switching
rebuilds the video pipeline, releases held keys and mouse buttons, and redirects
input to the selected target. The WebRTC connection stays open while the stream
restarts. The selected mode is saved in `config.toml` and takes precedence over
`--control-mode` on the next launch. Remove `control_mode` from that file to use
the startup flag again.

The X11 capture option includes the screen cursor. Keyboard input uses physical
HID keys mapped to Linux input keycodes, so the desktop's own keyboard layout
determines the resulting characters. uinput provides a keyboard, an absolute
pointer (0–32767 coordinates), and a relative pointer. The compositor or X server
discovers them as local input devices. RPC keyboard/mouse actions, macros, and
browser HID channels use the same target. Disconnecting releases held input;
switching control targets destroys the virtual devices. Root is sufficient on
the tested device; other service accounts need DRM and uinput permissions and
the desktop must accept the virtual devices on its seat. This grants control
of the local desktop and should only be given to the RustKVM service account.

On an RK3588 without a monitor, KDE may have an active session without rendering
a desktop. A display output must be enabled. On the tested Radxa kernel, forcing
HDMI-A-1 on makes Xorg offer 1920×1080 at 60 Hz

```bash
printf 'on\n' > /sys/class/drm/card0-HDMI-A-1/status
```

This requires root and is specific to the board's DRM driver. Use a startup
script or an HDMI dummy plug for operation after reboot. The command changes the
connector's runtime state. Restore automatic connector detection with
`printf 'detect\n' > /sys/class/drm/card0-HDMI-A-1/status`.

The Radxa deployment uses `rustkvm-app.service`, with video settings in
`/root/Work/rustkvm/runtime/rustkvm.env`. Its `runtime/scripts/wait-linux-desktop.sh` startup helper
loads uinput and enables the headless output when all physical outputs are
disconnected. RustKVM serves the management API while its supervisor retries
desktop capture or input initialization. Only an explicit
X11 capture selection invokes the old X11 readiness helper. System X11
packages remain installed for KDE and the optional compatibility capture path.

See [Radxa runtime layout](radxa-runtime-layout.md) for the independent RustKVM
and EasyTier services, startup helpers and persistent data paths.
