use std::net::Ipv4Addr;

use anyhow::{Context, Result, bail, ensure};
use rkbmc_proto::network::NetworkSettings;
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::time::{Duration, timeout};

static SETTINGS_LOCK: Mutex<()> = Mutex::const_new(());
const PROPERTIES: [&str; 5] =
    ["ipv4.method", "ipv4.addresses", "ipv4.gateway", "ipv4.dns", "ipv4.ignore-auto-dns"];

async fn nmcli(args: &[&str]) -> Result<String> {
    let output = timeout(
        Duration::from_secs(15),
        Command::new("nmcli")
            .args(["--wait", "10", "--escape", "no"])
            .args(args)
            .env("LC_ALL", "C")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("NetworkManager operation timed out")?
    .context("Failed to run nmcli; NetworkManager is required")?;
    ensure!(
        output.status.success(),
        "NetworkManager: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8(output.stdout).context("Invalid NetworkManager response")
}

struct Device {
    interface_name: String,
    uuid: String,
    address: Option<String>,
    gateway: Option<String>,
    dns: Vec<String>,
}

async fn current_device() -> Result<Device> {
    let interface_name = super::get_network_state().interface_name;
    ensure!(!interface_name.is_empty(), "No active network interface");
    let output = nmcli(&[
        "--terse",
        "--fields",
        "GENERAL.TYPE,GENERAL.CON-UUID,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS",
        "device",
        "show",
        &interface_name,
    ])
    .await?;
    let fields: Vec<_> = output.lines().filter_map(|line| line.split_once(':')).collect();
    let field = |name| fields.iter().find(|(key, _)| *key == name).map(|(_, value)| *value);
    ensure!(
        matches!(field("GENERAL.TYPE"), Some("wifi" | "ethernet")),
        "The active interface is not a NetworkManager Wi-Fi or Ethernet device"
    );
    let uuid = field("GENERAL.CON-UUID").context("Active NetworkManager connection not found")?;
    uuid::Uuid::parse_str(uuid).context("Active NetworkManager connection has no valid UUID")?;
    let first =
        |name| field(name).filter(|value| !value.is_empty() && *value != "--").map(str::to_string);
    let address = first("IP4.ADDRESS[1]");
    let gateway = first("IP4.GATEWAY");
    let dns = fields
        .iter()
        .filter(|(key, _)| key.starts_with("IP4.DNS["))
        .map(|(_, value)| value.to_string())
        .collect();
    Ok(Device { interface_name, uuid: uuid.to_string(), address, gateway, dns })
}

struct Profile {
    values: [String; 5],
}

impl Profile {
    async fn read(uuid: &str) -> Result<Self> {
        let fields = PROPERTIES.join(",");
        let output = nmcli(&["--get-values", &fields, "connection", "show", "uuid", uuid]).await?;
        let values: Vec<_> = output.lines().map(str::to_string).collect();
        let values = values
            .try_into()
            .map_err(|_| anyhow::anyhow!("Incomplete NetworkManager IPv4 configuration"))?;
        Ok(Self { values })
    }

    async fn write(&self, uuid: &str) -> Result<()> {
        let mut args = vec!["connection", "modify", "uuid", uuid];
        for (property, value) in PROPERTIES.iter().zip(&self.values) {
            args.extend([*property, value]);
        }
        nmcli(&args).await?;
        Ok(())
    }
}

pub fn validate_settings(settings: &NetworkSettings) -> Result<()> {
    ensure!(!settings.interface_name.is_empty(), "Network interface is required");
    uuid::Uuid::parse_str(&settings.connection_uuid).context("Invalid network connection UUID")?;
    if settings.dhcp_enabled {
        return Ok(());
    }
    let address =
        settings.static_ip.as_deref().context("Static IPv4 address and prefix are required")?;
    let (address, prefix) = address
        .trim()
        .split_once('/')
        .context("Use an IPv4 address with a prefix, for example 192.168.1.50/24")?;
    let address: Ipv4Addr = address.parse().context("Invalid static IPv4 address")?;
    let prefix: u8 = prefix.parse().context("Invalid IPv4 prefix")?;
    ensure!(prefix <= 32, "IPv4 prefix must be between 0 and 32");
    ensure!(
        !address.is_unspecified()
            && !address.is_loopback()
            && !address.is_link_local()
            && !address.is_multicast()
            && !address.is_broadcast(),
        "Static IPv4 address must be a usable unicast address"
    );
    if prefix < 31 {
        let host_mask = u32::MAX >> prefix;
        let host = u32::from(address) & host_mask;
        ensure!(
            host != 0 && host != host_mask,
            "Static IPv4 address cannot be a network or broadcast address"
        );
    }
    if let Some(gateway) = settings.gateway.as_deref().filter(|value| !value.trim().is_empty()) {
        let gateway: Ipv4Addr = gateway.trim().parse().context("Invalid IPv4 gateway")?;
        ensure!(
            !gateway.is_unspecified()
                && !gateway.is_loopback()
                && !gateway.is_multicast()
                && !gateway.is_broadcast(),
            "Invalid IPv4 gateway"
        );
        ensure!(gateway != address, "Gateway cannot be the device's own address");
    }
    for dns in &settings.dns {
        let dns: Ipv4Addr = dns.trim().parse().context("DNS servers must be IPv4 addresses")?;
        ensure!(
            !dns.is_unspecified() && !dns.is_multicast() && !dns.is_broadcast(),
            "Invalid DNS server address"
        );
    }
    Ok(())
}

pub(crate) async fn get_settings() -> Result<NetworkSettings> {
    let _guard = SETTINGS_LOCK.lock().await;
    let device = current_device().await?;
    let profile = Profile::read(&device.uuid).await?;
    let [method, address, gateway, dns, _] = &profile.values;
    ensure!(
        matches!(method.as_str(), "auto" | "manual"),
        "Only DHCP and static IPv4 connections can be edited here"
    );
    ensure!(
        !address.contains(','),
        "This connection has multiple IPv4 addresses; use nmcli to edit it"
    );
    let dhcp_enabled = method == "auto";
    Ok(NetworkSettings {
        interface_name: device.interface_name,
        connection_uuid: device.uuid,
        dhcp_enabled,
        static_ip: if dhcp_enabled { device.address } else { Some(address.clone()) },
        gateway: if dhcp_enabled {
            device.gateway
        } else {
            (!gateway.is_empty()).then(|| gateway.clone())
        },
        dns: if dhcp_enabled {
            device.dns
        } else {
            dns.split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect()
        },
    })
}

pub(crate) async fn set_settings(settings: NetworkSettings) -> Result<()> {
    validate_settings(&settings)?;
    let _guard = SETTINGS_LOCK.lock().await;
    let device = current_device().await?;
    ensure!(
        device.interface_name == settings.interface_name && device.uuid == settings.connection_uuid,
        "The active network connection changed; reopen settings before saving"
    );
    let original = Profile::read(&device.uuid).await?;
    ensure!(
        matches!(original.values[0].as_str(), "auto" | "manual"),
        "Only DHCP and static IPv4 connections can be edited here"
    );
    ensure!(
        !original.values[1].contains(','),
        "This connection has multiple IPv4 addresses; use nmcli to edit it"
    );
    let updated = if settings.dhcp_enabled {
        if original.values[0] == "auto" {
            return Ok(());
        }
        Profile {
            values: ["auto".into(), String::new(), String::new(), String::new(), "no".into()],
        }
    } else {
        Profile {
            values: [
                "manual".into(),
                settings.static_ip.as_deref().unwrap_or_default().trim().into(),
                settings.gateway.as_deref().unwrap_or_default().trim().into(),
                settings.dns.iter().map(|value| value.trim()).collect::<Vec<_>>().join(","),
                "yes".into(),
            ],
        }
    };
    let apply = async {
        updated.write(&device.uuid).await?;
        nmcli(&["device", "reapply", &device.interface_name]).await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    if let Err(error) = apply {
        let restored = async {
            original.write(&device.uuid).await?;
            nmcli(&["device", "reapply", &device.interface_name]).await?;
            Ok::<(), anyhow::Error>(())
        }
        .await;
        match restored {
            Ok(()) => bail!("Network change failed; original IPv4 configuration restored: {error}"),
            Err(restore_error) => bail!(
                "Network change failed: {error}; restoring the original configuration also failed: {restore_error}"
            ),
        }
    }
    tracing::info!(interface = %device.interface_name, dhcp = settings.dhcp_enabled, "Linux IPv4 settings applied");
    Ok(())
}
