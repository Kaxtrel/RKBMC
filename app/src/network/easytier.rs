use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use rkvm_proto::network::EasyTierStatus;
use serde::Deserialize;
use tokio::process::Command;
use tokio::time::{Duration, timeout};

#[derive(Deserialize)]
struct NodeInfo {
    hostname: String,
    ipv4_addr: Option<String>,
}

pub(crate) async fn get_status() -> Result<EasyTierStatus> {
    let cli = std::env::var_os("RUSTKVM_EASYTIER_CLI").map(PathBuf::from).unwrap_or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.join("easytier-cli")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| PathBuf::from("easytier-cli"))
    });
    let portal = std::env::var("RUSTKVM_EASYTIER_RPC_PORTAL")
        .unwrap_or_else(|_| "127.0.0.1:15888".to_string());
    read_status(&cli, &portal).await
}

pub async fn read_status(cli: &Path, portal: &str) -> Result<EasyTierStatus> {
    let output = timeout(
        Duration::from_secs(3),
        Command::new(cli)
            .args(["--rpc-portal", portal, "--output", "json", "node", "info"])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("EasyTier status query timed out")?;
    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(EasyTierStatus::default());
        }
        Err(error) => return Err(error).context("Failed to run easytier-cli"),
    };
    ensure!(
        output.status.success(),
        "Cannot query EasyTier: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    // Node info also contains network credentials; deserialize only the display fields.
    let node: NodeInfo =
        serde_json::from_slice(&output.stdout).context("Invalid EasyTier node status")?;
    Ok(EasyTierStatus {
        running: true,
        hostname: (!node.hostname.is_empty()).then_some(node.hostname),
        ipv4_address: node.ipv4_addr.filter(|address| !address.is_empty()),
    })
}
