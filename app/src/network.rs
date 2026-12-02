use std::net::IpAddr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

pub mod easytier;
pub mod settings;

pub(crate) fn wol_interface() -> Option<String> {
    std::env::var("RUSTKVM_WOL_INTERFACE").ok().filter(|name| !name.is_empty())
}

pub fn spawn_wol_discovery() {
    if std::env::var("RUSTKVM_WOL_DISCOVERY").as_deref() != Ok("1") {
        return;
    }
    let Some(interface) = wol_interface() else { return };
    tokio::spawn(async move {
        let config = crate::config::get_config_manager();
        if !config.get().await.wake_on_lan_devices.is_empty() {
            return;
        }
        match discover_wol_mac(&interface).await {
            Ok(mac_address) => {
                let device = crate::config::WakeOnLanDevice { name: "Windows".into(), mac_address };
                if let Err(error) = config.remember_wol_device(device).await {
                    warn!(%interface, %error, "could not save the discovered Wake-on-LAN device");
                }
            }
            Err(error) => warn!(%interface, %error, "Wake-on-LAN discovery stopped"),
        }
    });
}

async fn discover_wol_mac(interface: &str) -> Result<String> {
    use std::ffi::CString;
    use std::io;
    use std::time::Duration;

    use tokio::io::unix::AsyncFd;
    use tokio::time::Instant;

    let name = CString::new(interface)?;
    // SAFETY: name is NUL-terminated. The new descriptor is owned by this function.
    let (index, fd) = unsafe {
        let index = libc::if_nametoindex(name.as_ptr());
        if index == 0 {
            return Err(io::Error::last_os_error()).context("find the Wake-on-LAN interface");
        }
        let fd = libc::socket(
            libc::AF_PACKET,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        );
        if fd == -1 {
            return Err(io::Error::last_os_error()).context("open the Wake-on-LAN packet socket");
        }
        (index, OwnedFd::from_raw_fd(fd))
    };
    let address = libc::sockaddr_ll {
        sll_family: libc::AF_PACKET as _,
        sll_protocol: (libc::ETH_P_ALL as u16).to_be(),
        sll_ifindex: index as _,
        sll_hatype: 0,
        sll_pkttype: 0,
        sll_halen: 0,
        sll_addr: [0; 8],
    };
    let enabled: libc::c_int = 1;
    // SAFETY: both syscall arguments point to initialized values of the supplied sizes.
    unsafe {
        if libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_PACKET,
            libc::PACKET_IGNORE_OUTGOING,
            std::ptr::from_ref(&enabled).cast(),
            std::mem::size_of_val(&enabled) as _,
        ) == -1
            || libc::bind(
                fd.as_raw_fd(),
                std::ptr::from_ref(&address).cast(),
                std::mem::size_of_val(&address) as _,
            ) == -1
        {
            return Err(io::Error::last_os_error()).context("listen on the Wake-on-LAN interface");
        }
    }
    // SAFETY: fd is nonblocking and this registration has exclusive ownership.
    let socket = unsafe { AsyncFd::register(fd) }?;
    let read_mac = || async {
        let mut header = [0_u8; 14];
        loop {
            let size = socket
                .async_io(tokio::io::Interest::READABLE, |fd| {
                    // SAFETY: recv writes at most the length of header, and the socket owns the fd.
                    let size = unsafe {
                        libc::recv(fd.as_raw_fd(), header.as_mut_ptr().cast(), header.len(), 0)
                    };
                    if size == -1 { Err(io::Error::last_os_error()) } else { Ok(size as usize) }
                })
                .await?;
            if size == header.len()
                && matches!(&header[12..14], [0x08, 0x00] | [0x08, 0x06] | [0x86, 0xdd])
            {
                let mac = [header[6], header[7], header[8], header[9], header[10], header[11]];
                if mac != [0; 6] && mac[0] & 1 == 0 {
                    return Ok::<_, io::Error>(mac);
                }
            }
        }
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    let mac = tokio::time::timeout_at(deadline, read_mac())
        .await
        .context("Wake-on-LAN discovery timed out")??;
    while let Ok(other) = tokio::time::timeout_at(deadline, read_mac()).await {
        anyhow::ensure!(other? == mac, "multiple peers on the Wake-on-LAN interface");
    }
    Ok(mac.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(":"))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DhcpLease {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub netmask: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broadcast: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routers: Vec<String>,
    #[serde(rename = "dns_servers", default, skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<String>,
    #[serde(rename = "ntp_servers", default, skip_serializing_if = "Vec::is_empty")]
    pub ntp: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expiry: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dhcp_client: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcIPv6Address {
    pub address: String,
    pub prefix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_lifetime: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_lifetime: Option<DateTime<Utc>>,
    pub scope: i32,
    pub flags: i32,
    pub flag_secondary: bool,
    pub flag_permanent: bool,
    pub flag_temporary: bool,
    pub flag_stable_privacy: bool,
    pub flag_deprecated: bool,
    pub flag_optimistic: bool,
    pub flag_dad_failed: bool,
    pub flag_tentative: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InterfaceState {
    pub interface_name: String,
    pub hostname: String,
    pub mac_address: String,
    pub up: bool,
    pub online: bool,
    pub ipv4_ready: bool,
    pub ipv6_ready: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ipv4_address: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ipv6_address: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ipv6_link_local: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ipv6_gateway: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ipv4_gateway: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns_servers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ipv4_addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ipv6_addresses: Vec<RpcIPv6Address>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ntp_servers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dhcp_lease: Option<DhcpLease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dhcp_lease6: Option<DhcpLease>,
    pub last_updated: DateTime<Utc>,
}

pub fn get_network_state() -> InterfaceState {
    let addrs = match if_addrs::get_if_addrs() {
        Ok(v) => v,
        Err(e) => {
            warn!("get_if_addrs failed: {e}");
            return InterfaceState { last_updated: Utc::now(), ..Default::default() };
        }
    };
    let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let mut state = network_state_from_interfaces(addrs, &routes);
    if let Ok(resolv) = std::fs::read_to_string("/etc/resolv.conf") {
        state.dns_servers = parse_nameservers(&resolv);
    }
    state
}

pub fn network_state_from_interfaces(
    mut addrs: Vec<if_addrs::Interface>,
    routes: &str,
) -> InterfaceState {
    let mut state = InterfaceState { last_updated: Utc::now(), ..Default::default() };
    addrs.retain(|iface| {
        !iface.is_loopback()
            && (iface.ip().is_ipv6() || !iface.is_link_local())
            && !iface.ip().is_unspecified()
            && !iface.ip().is_multicast()
            && matches!(
                iface.oper_status,
                if_addrs::IfOperStatus::Up | if_addrs::IfOperStatus::Unknown
            )
    });
    addrs.sort_by_key(|iface| (iface.name.clone(), !iface.ip().is_ipv4(), iface.ip()));
    let default_route = default_routes(routes)
        .filter(|(_, name, _)| {
            addrs.iter().any(|iface| iface.name == *name && iface.ip().is_ipv4())
        })
        .min();
    let selected = default_route.map(|(_, name, _)| name).or_else(|| {
        addrs.iter().find(|iface| !iface.is_link_local()).map(|iface| iface.name.as_str())
    });
    let Some(selected) = selected else { return state };
    state.interface_name = selected.to_string();
    state.up = true;
    if let Some((_, _, gateway)) = default_route.filter(|(_, _, gateway)| !gateway.is_unspecified())
    {
        state.ipv4_gateway = gateway.to_string();
    }

    for iface in addrs.into_iter().filter(|iface| iface.name == state.interface_name) {
        match iface.addr {
            if_addrs::IfAddr::V4(v) => {
                state.ipv4_addresses.push(v.ip.to_string());
                if state.ipv4_address.is_empty() {
                    state.ipv4_address = v.ip.to_string();
                }
                state.ipv4_ready = true;
            }
            if_addrs::IfAddr::V6(v) => {
                let ip = IpAddr::V6(v.ip);
                let addr = v.ip.to_string();
                if v.ip.segments()[0] & 0xffc0 == 0xfe80 {
                    if state.ipv6_link_local.is_empty() {
                        state.ipv6_link_local = addr;
                    }
                } else {
                    if state.ipv6_address.is_empty() {
                        state.ipv6_address = addr;
                    }
                    state.ipv6_ready = true;
                }
                state.ipv6_addresses.push(RpcIPv6Address {
                    address: ip.to_string(),
                    prefix: String::new(),
                    valid_lifetime: None,
                    preferred_lifetime: None,
                    scope: 0,
                    flags: 0,
                    flag_secondary: false,
                    flag_permanent: false,
                    flag_temporary: false,
                    flag_stable_privacy: false,
                    flag_deprecated: false,
                    flag_optimistic: false,
                    flag_dad_failed: false,
                    flag_tentative: false,
                });
            }
        }
    }

    state.online = state.ipv4_ready || state.ipv6_ready;
    state
}

fn default_routes(routes: &str) -> impl Iterator<Item = (u32, &str, std::net::Ipv4Addr)> {
    routes.lines().skip(1).filter_map(|line| {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let (iface, dest, gw, metric) = (cols.first()?, cols.get(1)?, cols.get(2)?, cols.get(6)?);
        let flags = u32::from_str_radix(cols.get(3)?, 16).ok()?;
        if *dest != "00000000"
            || *cols.get(7)? != "00000000"
            || flags & 1 == 0
            || flags & 0x200 != 0
        {
            return None;
        }
        // The kernel prints addresses as host-endian u32 hex; on the
        // little-endian targets we run on that is reversed byte order.
        let gw = u32::from_str_radix(gw, 16).ok()?;
        let metric: u32 = metric.parse().ok()?;
        Some((metric, *iface, std::net::Ipv4Addr::from(gw.to_ne_bytes())))
    })
}

/// Returns the unique `nameserver` entries of a resolv.conf, in order.
pub fn parse_nameservers(resolv: &str) -> Vec<String> {
    let mut servers: Vec<String> = Vec::new();
    for line in resolv.lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some("nameserver") {
            continue;
        }
        if let Some(addr) = words.next().filter(|a| a.parse::<IpAddr>().is_ok())
            && !servers.iter().any(|s| s == addr)
        {
            servers.push(addr.to_string());
        }
    }
    servers
}

pub fn spawn_state_monitor(period: std::time::Duration) {
    use tokio::time::{MissedTickBehavior, interval};
    tokio::spawn(async move {
        let mut tick = interval(period);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut prev: Option<InterfaceState> = None;
        loop {
            tick.tick().await;
            let cur = get_network_state();
            let changed = match &prev {
                None => true,
                Some(p) => {
                    p.up != cur.up
                        || p.online != cur.online
                        || p.interface_name != cur.interface_name
                        || p.ipv4_address != cur.ipv4_address
                        || p.ipv6_address != cur.ipv6_address
                        || p.ipv6_link_local != cur.ipv6_link_local
                        || p.ipv4_addresses != cur.ipv4_addresses
                        || p.ipv4_gateway != cur.ipv4_gateway
                        || p.dns_servers != cur.dns_servers
                }
            };
            if changed {
                debug!(?cur, "network state changed, broadcasting");
                crate::api::broadcast_network_state(cur.clone()).await;
            }
            prev = Some(cur);
        }
    });
}

pub async fn init_network(fallback_hostname: &str) -> Result<()> {
    let cfg = crate::config::get_config_manager().get().await;
    let hostname = cfg
        .network_config
        .hostname
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_hostname);

    rustix::system::sethostname(hostname.as_bytes())
        .with_context(|| format!("sethostname({hostname}) failed"))?;

    info!(hostname, "system hostname set");
    Ok(())
}
