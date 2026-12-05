use std::net::IpAddr;

use salvo::conn::rustls::{Keycert, RustlsConfig};
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::config::get_config_manager;

pub async fn init() -> anyhow::Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(())
}

pub(crate) async fn init_rustls_config(
    local_ip: Option<IpAddr>,
    easytier_ip: Option<IpAddr>,
) -> anyhow::Result<RustlsConfig> {
    let mut subject_alt_names = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    if let Some(local_ip) = local_ip {
        subject_alt_names.push(local_ip.to_string());
    }
    if let Some(easytier_ip) = easytier_ip.filter(|ip| Some(*ip) != local_ip) {
        subject_alt_names.push(easytier_ip.to_string());
    }
    let cert = rcgen::generate_simple_self_signed(subject_alt_names)
        .map_err(|e| anyhow::anyhow!("failed to generate self-signed certificate: {e}"))?;
    let cert_pem = cert.cert.pem();
    let key_pem = cert.signing_key.serialize_pem();
    let key_cert = Keycert::new().cert(cert_pem).key(key_pem);
    Ok(RustlsConfig::new(key_cert))
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct TlsState {
    pub mode: String,
}

pub async fn get_tls_state() -> TlsState {
    let disabled = get_config_manager().read(|config| config.tls_mode == "disabled").await;
    let mode = if disabled { "disabled" } else { "self-signed" };
    TlsState { mode: mode.to_string() }
}

pub async fn apply_tls_state(mode: &str) -> anyhow::Result<()> {
    let mode = match mode {
        "" | "disabled" => "disabled",
        "self-signed" => "self-signed",
        other => anyhow::bail!("unsupported TLS mode: {other}"),
    };
    get_config_manager().set_tls_mode(mode.to_string()).await?;

    info!(mode, "Saved TLS mode for the next start");
    Ok(())
}
