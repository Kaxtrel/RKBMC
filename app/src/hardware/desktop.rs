use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use tokio::fs;
use tokio::process::Command;

pub(crate) async fn set_display_active(display: &str, device: &str, active: bool) -> Result<bool> {
    if !fs::try_exists("/tmp/.X11-unix").await? {
        return Ok(false);
    }
    let card = Path::new(device).file_name().context("DRM device has no name")?;
    let prefix = format!("{}-", card.to_string_lossy());
    let mut connectors = fs::read_dir("/sys/class/drm").await?;
    let mut found = false;
    let mut matches = true;
    while let Some(connector) = connectors.next_entry().await? {
        if !connector.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let path = connector.path();
        if !fs::read_to_string(path.join("enabled")).await.is_ok_and(|s| s.trim() == "enabled") {
            continue;
        }
        found = true;
        matches &= fs::read_to_string(path.join("dpms")).await?.trim()
            == if active { "On" } else { "Off" };
    }
    if found && matches {
        return Ok(false);
    }
    let mut command = Command::new("xset");
    command.kill_on_drop(true);
    command.env("DISPLAY", display).args(["dpms", "force", if active { "on" } else { "off" }]);
    // A root system service does not inherit the desktop's X11 authorization.
    if std::env::var_os("XAUTHORITY").is_none() {
        let mut processes = fs::read_dir("/proc").await?;
        while let Some(process) = processes.next_entry().await? {
            let path = process.path();
            if !fs::read_to_string(path.join("comm")).await.is_ok_and(|s| s.trim() == "Xorg") {
                continue;
            }
            let args = fs::read(path.join("cmdline")).await?;
            let args: Vec<_> = args.split(|b| *b == 0).collect();
            if let Some(auth) = args.windows(2).find(|a| a[0] == b"-auth") {
                use std::os::unix::ffi::OsStrExt;
                command.env("XAUTHORITY", std::ffi::OsStr::from_bytes(auth[1]));
            }
            break;
        }
    }
    let output = tokio::time::timeout(Duration::from_secs(2), command.output())
        .await
        .context("set X11 display power timed out")?
        .context("set X11 display power")?;
    ensure!(output.status.success(), "xset: {}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(true)
}
