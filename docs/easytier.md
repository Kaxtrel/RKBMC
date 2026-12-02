# RustKVM over EasyTier

Run [EasyTier](https://github.com/EasyTier/EasyTier/releases) on the RK3588 and on
the machine running the management browser, with a TUN adapter on both. RustKVM
uses the virtual IP for HTTPS and WebSocket signaling. WebRTC uses the same
GStreamer encoding pipeline and streams media and data over the EasyTier route.

Choose an unused subnet and give each node a different static virtual IP. Set
`ET_NETWORK_NAME` and `ET_NETWORK_SECRET` to the same private network name and
secret on both nodes. Keep these values in your EasyTier configuration or service
environment. This example uses TCP and UDP listeners on the same LAN as the
management machine.

```bash
sudo --preserve-env=ET_NETWORK_NAME,ET_NETWORK_SECRET easytier-core \
  --hostname rustkvm-device --ipv4 10.89.57.1/24 \
  --listeners tcp://0.0.0.0:11010 udp://0.0.0.0:11010 --disable-upnp true
```

On the management machine, replace `192.168.31.105` with the RK3588's reachable
address. Run `easytier-core` with the permissions needed to create a TUN adapter.
On Windows, use the EasyTier GUI or run `easytier-core.exe` as Administrator with
the same arguments. When EasyTier runs in WSL, open the browser in WSL as well.

```bash
sudo --preserve-env=ET_NETWORK_NAME,ET_NETWORK_SECRET easytier-core \
  --hostname management --ipv4 10.89.57.2/24 --no-listener \
  --peers udp://192.168.31.105:11010 tcp://192.168.31.105:11010 --disable-upnp true
```

For separate physical networks, configure both nodes with a reachable EasyTier
peer or relay for the private network. Check `easytier-cli peer` and confirm the
management machine can reach `10.89.57.1` before starting RustKVM.

The Network settings page reads local EasyTier status, hostname and virtual IPv4
through `easytier-cli --output json node info`. Place `easytier-cli` beside
`rustkvm_app` or on `PATH`; `RUSTKVM_EASYTIER_CLI` can specify a different path.
Set `RUSTKVM_EASYTIER_RPC_PORTAL` in the RustKVM service environment when the core
uses a non-default portal (the default is `127.0.0.1:15888`; our Radxa service uses
`127.0.0.1:15889`). The panel refreshes each time settings are opened, displays
query failures, and never returns network credentials. A running local node does
not imply other peers are reachable.

```bash
rustkvm_app --easytier-ip 10.89.57.1
```

Open `https://10.89.57.1/` in the management browser and complete the usual login
or first-time setup. The self-signed certificate includes the configured EasyTier
IP. RustKVM uses that IP for its WebRTC ICE candidates when the browser opens the
virtual address. Existing LAN URLs and cloud sessions use their usual ICE
configuration. Connecting through a DNS name also selects the EasyTier address
for the web UI if the HTTPS listener is bound directly to that address.

To serve HTTPS only on the overlay and keep HTTP on loopback, start RustKVM after
the EasyTier address has been assigned.

```bash
rustkvm_app --easytier-ip 10.89.57.1 \
  --https-addr 10.89.57.1:8443 --http-addr 127.0.0.1:8000
```

If the target computer is connected to a separate Ethernet port, set
`RUSTKVM_WOL_INTERFACE` to that interface on the RK3588. The web UI's
Wake-on-LAN button sends its UDP broadcast through that port, even when the
RK3588 uses Wi-Fi for its default route.

For a direct Ethernet cable to one Windows target, also set
`RUSTKVM_WOL_DISCOVERY=1`. RustKVM listens on the configured port while its
Wake-on-LAN device list is empty and saves the peer from incoming Ethernet
headers. Start the target once so it can send traffic. The HDMI no-signal card
and Network settings can then wake the saved device without typing its address.

To test before connecting HDMI, add `--video-test-pattern --video-fps 30`. The
browser should show a moving ball at 1280 × 720. Remove `--video-test-pattern`
and restart RustKVM to capture HDMI. In Chromium, `chrome://webrtc-internals`
shows the selected ICE pair and the received and decoded video frame counts.

The [Radxa deployment](radxa-runtime-layout.md) manages EasyTier independently
with `easytier.service`. The executables are in `/userdata/easytier/bin/` and
network credentials and relay settings are in `/userdata/easytier/easytier.env`.
RustKVM reads status through `RUSTKVM_EASYTIER_CLI=/userdata/easytier/bin/easytier-cli`
and `RUSTKVM_EASYTIER_RPC_PORTAL=127.0.0.1:15889`.

Allow automatic P2P connections on both ends: keep Disable P2P off
(`ET_DISABLE_P2P=false` on the Radxa). Retain the public peer for discovery and
relay fallback; do not enable Force P2P, which would prevent fallback when direct
connections are unavailable. Verify the target node with `easytier-cli peer`: the
Windows node should show `p2p`, rather than `relay(...)`. A direct connection to
the public server itself does not prove the Windows-to-Radxa path is direct.
