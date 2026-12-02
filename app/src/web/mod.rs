use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, OnceLock};

use anyhow::Result;
use salvo::http::HeaderMap;
use salvo::http::header::HOST;
use salvo::http::uri::{Authority, Uri};
use salvo::prelude::*;
use tokio::task::JoinHandle;
use tracing::info;

use crate::cli::NetworkArgs;
use crate::config::get_config_manager;
use crate::state::AppState;
use crate::tls;

mod auth;
mod device;
mod pprof;
mod ratelimit;
mod routes;
mod socket;
mod storage;
mod types;
mod webrtc_handlers;

pub(super) mod sio {
    pub use socketioxide::SocketIo;
    pub use socketioxide::extract::{AckSender, Data, SocketRef, State};
}

static GLOBAL_APP_STATE: OnceLock<Arc<AppState>> = OnceLock::new();

pub fn get_global_app_state() -> &'static Arc<AppState> {
    GLOBAL_APP_STATE.get().expect("Global app state not initialized")
}

pub(super) fn global_app_state() -> Option<Arc<AppState>> {
    GLOBAL_APP_STATE.get().cloned()
}

pub async fn init(network: &NetworkArgs) -> Result<JoinHandle<()>> {
    let app_state = Arc::new(AppState { easytier_ip: network.easytier_ip, ..AppState::new() });

    GLOBAL_APP_STATE
        .set(app_state.clone())
        .map_err(|_| anyhow::anyhow!("Failed to initialize global AppState"))?;

    let (layer, io) = sio::SocketIo::builder().with_state(app_state.clone()).build_layer();

    io.ns("/", socket::handle_session_connect);

    let app = Router::new()
        .hoop(routes::security_headers_hoop)
        .push(Router::with_path("/robots.txt").get(device::handle_robots_txt))
        .push(routes::init_protected_routes().await?)
        .push(routes::init_public_routes().await?)
        .push(routes::init_developer_routes().await?)
        .push(routes::init_static_routes().await?)
        .hoop(layer.compat());

    let doc = OpenApi::new("rustkvm api", "0.0.1").merge_router(&app);

    let app = app
        .unshift(doc.into_router("/api-doc/openapi.json"))
        .unshift(Scalar::new("/api-doc/openapi.json").into_router("/scalar-ui"));

    let config_manager = get_config_manager();
    let config = config_manager.get().await;

    let http_bind_address = bind_address(network.http_addr, config.local_loopback_only);
    let https_bind_address = bind_address(network.https_addr, config.local_loopback_only);
    let management = TcpListener::new(https_bind_address);
    let http = TcpListener::new(http_bind_address);

    if config.tls_mode == "disabled" {
        info!("Starting web server - HTTP: {http_bind_address}, {https_bind_address}");
        let acceptor = management.join(http).try_bind().await?;
        return Ok(tokio::spawn(async move {
            Server::new(acceptor).serve(app).await;
        }));
    }

    let local_ip = rkvm_net::local_ip::local_ip();
    let rustls_config = tls::init_rustls_config(local_ip, network.easytier_ip).await?;
    info!(
        "Starting web server - HTTP: {}, HTTPS: {}, loopback_only: {}",
        http_bind_address, https_bind_address, config.local_loopback_only
    );

    let acceptor = management.rustls(rustls_config).join(http).try_bind().await?;

    let handle = tokio::spawn(async move {
        Server::new(acceptor).serve(app).await;
    });

    Ok(handle)
}

fn bind_address(mut address: SocketAddr, loopback_only: bool) -> SocketAddr {
    if loopback_only && !address.ip().is_loopback() {
        address.set_ip(match address.ip() {
            IpAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
            IpAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
        });
    }
    address
}

fn easytier_ice_ip(
    configured_ip: Option<IpAddr>,
    listener_ip: Option<IpAddr>,
    uri: &Uri,
    headers: &HeaderMap,
) -> Option<IpAddr> {
    let easytier_ip = configured_ip?.to_canonical();
    if let Some(ip) = listener_ip.filter(|ip| !ip.is_unspecified()) {
        return (ip.to_canonical() == easytier_ip).then_some(easytier_ip);
    }

    // Salvo reports the listener address on wildcard sockets. Use the request
    // authority only to select the device's configured overlay address.
    let host = headers.get(HOST).and_then(|value| value.to_str().ok());
    let authority = uri.authority().cloned().or_else(|| host?.parse::<Authority>().ok())?;
    let address = authority.host().trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>();
    (address.ok()?.to_canonical() == easytier_ip).then_some(easytier_ip)
}
