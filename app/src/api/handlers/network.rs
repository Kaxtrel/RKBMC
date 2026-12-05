use anyhow::{Result, anyhow};
pub use rkbmc_proto::network::NetworkSettingsParams;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::info;

use crate::cloud::types::{CloudConnectionState, CloudState};

pub async fn get_network_settings() -> Result<rkbmc_proto::network::NetworkSettings> {
    crate::network::settings::get_settings().await
}

pub async fn set_network_settings(params: NetworkSettingsParams) -> Result<Value> {
    crate::network::settings::set_settings(params.settings).await?;
    crate::api::broadcast_network_state(crate::network::get_network_state()).await;
    Ok(Value::Null)
}

pub fn get_network_ip_address() -> Result<String> {
    Ok(get_network_state()?.ip)
}

#[derive(Serialize)]
pub struct NetworkStateResponse {
    pub online: bool,
    pub ip: String,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
}

pub fn get_network_state() -> Result<NetworkStateResponse> {
    let state = crate::network::get_network_state();
    let gateway = [state.ipv4_gateway, state.ipv6_gateway].into_iter().find(|g| !g.is_empty());
    let dns = if state.dns_servers.is_empty() {
        state.dhcp_lease.map(|l| l.dns).unwrap_or_default()
    } else {
        state.dns_servers
    };
    let ip = if state.ipv4_address.is_empty() { state.ipv6_address } else { state.ipv4_address };
    Ok(NetworkStateResponse { online: state.online, ip, gateway, dns })
}

pub async fn get_wake_on_lan_devices() -> Result<Vec<crate::config::types::WakeOnLanDevice>> {
    let mgr = crate::config::get_config_manager();
    let cfg = mgr.get().await;
    Ok(cfg.wake_on_lan_devices)
}

#[derive(Deserialize)]
pub struct SetWakeOnLanDevicesParams {
    pub devices: Vec<crate::config::types::WakeOnLanDevice>,
}

pub async fn set_wake_on_lan_devices(params: SetWakeOnLanDevicesParams) -> Result<Value> {
    let mgr = crate::config::get_config_manager();
    let devices = params.devices;
    mgr.update(move |cfg| {
        cfg.wake_on_lan_devices = devices;
    })
    .await?;
    info!("Wake-on-LAN devices updated");
    Ok(Value::Null)
}

#[derive(Default, Deserialize)]
pub struct SendWOLMagicPacketParams {
    #[serde(rename = "macAddress")]
    pub mac_address: Option<String>,
    #[serde(default, rename = "broadcastIP")]
    pub broadcast_ip: Option<String>,
}

pub async fn send_wol_magic_packet(params: SendWOLMagicPacketParams) -> Result<Value> {
    let mac_address = match params.mac_address {
        Some(mac) => mac,
        None => match get_wake_on_lan_devices().await?.as_slice() {
            [device] => device.mac_address.clone(),
            [] => anyhow::bail!("No Wake-on-LAN device saved. Start Windows once for discovery."),
            _ => anyhow::bail!("Multiple Wake-on-LAN devices are saved. Specify a MAC address."),
        },
    };
    let broadcast_ip = params.broadcast_ip.as_deref();
    let interface = broadcast_ip.is_none().then(crate::network::wol_interface).flatten();
    rkbmc_net::wol::send_magic_packet(&mac_address, broadcast_ip, interface.as_deref()).await?;
    Ok(Value::Null)
}

pub async fn get_local_loopback_only() -> Result<bool> {
    let config_manager = crate::config::get_config_manager();
    let config = config_manager.get().await;
    Ok(config.local_loopback_only)
}

#[derive(Deserialize)]
pub struct LocalLoopbackParams {
    pub enabled: bool,
}

pub async fn set_local_loopback_only(params: LocalLoopbackParams) -> Result<Value> {
    let config_manager = crate::config::get_config_manager();

    config_manager
        .update(|config| {
            config.local_loopback_only = params.enabled;
        })
        .await?;

    let new_state = config_manager.get().await.local_loopback_only;

    info!("Local loopback only mode set to: {}", new_state);
    Ok(serde_json::to_value(new_state)?)
}

#[derive(Serialize)]
pub struct PublicIPResponse {
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
}

#[derive(Deserialize)]
pub struct CheckPublicIPParams {
    pub refresh: Option<bool>,
}

async fn fetch_text(url: &str) -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .use_rustls_tls()
        .build()
        .ok()?;
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
}

pub async fn get_public_ip_addresses(_params: CheckPublicIPParams) -> Result<PublicIPResponse> {
    let (ipv4, ipv6) =
        tokio::join!(fetch_text("https://api.ipify.org"), fetch_text("https://api6.ipify.org"),);
    let ipv6 = ipv6.filter(|v| v.contains(':'));
    Ok(PublicIPResponse { ipv4, ipv6 })
}

pub async fn check_public_ip_addresses() -> Result<Value> {
    let _ = get_public_ip_addresses(CheckPublicIPParams { refresh: Some(true) }).await?;
    Ok(Value::Null)
}

pub async fn get_cloud_state() -> Result<CloudState> {
    Ok(crate::cloud::manager::get_cloud_manager().get_cloud_state().await)
}

pub async fn deregister_device() -> Result<Value> {
    crate::cloud::manager::get_cloud_manager().deregister_device().await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct CloudStateParam {
    pub state: String,
}

pub fn set_cloud_state(param: CloudStateParam) -> Result<Value> {
    let new_state = param
        .state
        .parse::<CloudConnectionState>()
        .map_err(|e| anyhow!("invalid cloud state: {}", e))?;
    crate::cloud::manager::get_cloud_manager().set_state(new_state);
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct CloudUrlParams {
    #[serde(rename = "apiUrl")]
    pub api_url: String,
    #[serde(rename = "appUrl")]
    pub app_url: String,
}

pub async fn set_cloud_url(params: CloudUrlParams) -> Result<Value> {
    crate::cloud::manager::get_cloud_manager()
        .set_cloud_url(&params.api_url, &params.app_url)
        .await?;
    Ok(Value::Null)
}

pub async fn get_easytier_status() -> Result<rkbmc_proto::network::EasyTierStatus> {
    crate::network::easytier::get_status().await
}
