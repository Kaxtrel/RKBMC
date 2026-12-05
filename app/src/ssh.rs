use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Output, Stdio};

use anyhow::{Context, Result, bail};
use rkbmc_proto::network::SshState;
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::time::{Duration, timeout};

use crate::config::persistence::write_atomic_secret;

const SSH_KEY_FILE: &str = "/root/.ssh/authorized_keys";
static SSH_KEYS_LOCK: Mutex<()> = Mutex::const_new(());
static SSH_SERVICE_LOCK: Mutex<()> = Mutex::const_new(());

async fn systemctl(args: &[&str]) -> Result<Output> {
    timeout(
        Duration::from_secs(10),
        Command::new("systemctl").args(args).kill_on_drop(true).output(),
    )
    .await
    .context("OpenSSH service operation timed out")?
    .context("Failed to run systemctl for OpenSSH")
}

pub(crate) async fn get_ssh_state() -> Result<SshState> {
    let output = systemctl(&["is-active", "ssh.service"]).await?;
    match String::from_utf8_lossy(&output.stdout).trim() {
        "active" => Ok(SshState { enabled: true }),
        "inactive" | "failed" | "activating" | "deactivating" => Ok(SshState { enabled: false }),
        _ => bail!(
            "Failed to read OpenSSH service state: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

pub(crate) async fn set_ssh_state(enabled: bool) -> Result<()> {
    let _guard = SSH_SERVICE_LOCK.lock().await;
    let action = if enabled { "enable" } else { "disable" };
    let output = systemctl(&[action, "--now", "ssh.service"]).await?;
    if !output.status.success() {
        bail!("Failed to {action} OpenSSH: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    if get_ssh_state().await?.enabled != enabled {
        bail!("OpenSSH did not reach the requested state");
    }
    Ok(())
}

pub(crate) async fn get_ssh_key_state() -> Result<String> {
    match fs::read_to_string(SSH_KEY_FILE).await {
        Ok(keys) => Ok(keys),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).context("Failed to read OpenSSH authorized keys"),
    }
}

pub(crate) async fn set_ssh_key_state(keys: &str) -> Result<()> {
    save_ssh_key_file(Path::new(SSH_KEY_FILE), keys).await
}

pub async fn save_ssh_key_file(path: &Path, keys: &str) -> Result<()> {
    let _guard = SSH_KEYS_LOCK.lock().await;
    let keys = keys.trim();
    if keys.is_empty() {
        return match fs::remove_file(path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context("Failed to remove OpenSSH authorized keys"),
        };
    }
    validate_ssh_key(keys).await?;
    let directory = path.parent().context("OpenSSH key file has no parent directory")?;
    fs::create_dir_all(directory).await.context("Failed to create OpenSSH key directory")?;
    fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
        .await
        .context("Failed to set OpenSSH key directory permissions")?;
    write_atomic_secret(path, format!("{keys}\n").as_bytes()).await?;
    fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .await
        .context("Failed to set OpenSSH key file permissions")?;
    Ok(())
}

pub async fn validate_ssh_key(keys: &str) -> Result<()> {
    let mut count = 0;
    for (index, line) in keys.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut child = Command::new("ssh-keygen")
            .args(["-l", "-f", "/dev/stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Failed to run OpenSSH public key validation")?;
        let mut stdin = child.stdin.take().context("OpenSSH key validator stdin unavailable")?;
        stdin.write_all(format!("{line}\n").as_bytes()).await?;
        drop(stdin);
        let output = timeout(Duration::from_secs(5), child.wait_with_output())
            .await
            .context("OpenSSH public key validation timed out")??;
        if !output.status.success() {
            bail!("Invalid OpenSSH public key on line {}", index + 1);
        }
        count += 1;
    }
    if count == 0 {
        bail!("No OpenSSH public key provided");
    }
    Ok(())
}
