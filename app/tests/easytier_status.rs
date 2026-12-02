use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use rustkvm::network::easytier::read_status;

// Forked CLI children can briefly inherit another test's executable write handle.
static CLI_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn cli(script: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().expect("temporary CLI directory");
    let path = directory.path().join("easytier-cli");
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("write fake CLI");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .expect("set CLI permissions");
    (directory, path)
}

#[tokio::test]
async fn real_node_fields_are_read_without_exposing_credentials() {
    let _guard = CLI_LOCK.lock().await;
    let (directory, path) = cli(r#"printf '%s\n' "$@" > "$0.args"
printf '%s\n' '{"hostname":"radxa","ipv4_addr":"10.89.57.1/24","config":"network_secret=hidden-test-secret","peer_id":123}'"#);
    let status = read_status(&path, "127.0.0.1:15889").await.expect("node status");
    assert!(status.running);
    assert_eq!(status.hostname.as_deref(), Some("radxa"));
    assert_eq!(status.ipv4_address.as_deref(), Some("10.89.57.1/24"));
    let json = serde_json::to_value(status).expect("status JSON");
    assert_eq!(json.as_object().expect("object").len(), 3);
    assert!(!json.to_string().contains("hidden-test-secret"));
    assert_eq!(
        std::fs::read_to_string(directory.path().join("easytier-cli.args")).expect("CLI args"),
        "--rpc-portal\n127.0.0.1:15889\n--output\njson\nnode\ninfo\n"
    );
}

#[tokio::test]
async fn running_node_without_an_assigned_ipv4_does_not_invent_an_address() {
    let _guard = CLI_LOCK.lock().await;
    let (_directory, path) = cli(r#"printf '%s\n' '{"hostname":"","ipv4_addr":null}'"#);
    let status = read_status(&path, "127.0.0.1:15888").await.expect("node status");
    assert!(status.running);
    assert_eq!(status.hostname, None);
    assert_eq!(status.ipv4_address, None);
}

#[tokio::test]
async fn missing_cli_reports_unavailable() {
    let _guard = CLI_LOCK.lock().await;
    let directory = tempfile::tempdir().expect("tempdir");
    let status = read_status(&directory.path().join("missing-cli"), "127.0.0.1:15888")
        .await
        .expect("missing CLI status");
    assert!(!status.running);
    assert_eq!(status.hostname, None);
    assert_eq!(status.ipv4_address, None);
}

#[tokio::test]
async fn failed_rpc_reports_error_instead_of_successful_status() {
    let _guard = CLI_LOCK.lock().await;
    let (_directory, path) = cli("printf '%s\\n' 'RPC connection refused' >&2\nexit 1");
    let error = read_status(&path, "127.0.0.1:15889").await.expect_err("RPC failure");
    assert!(error.to_string().contains("RPC connection refused"));
}

#[tokio::test]
async fn invalid_node_output_is_rejected() {
    let _guard = CLI_LOCK.lock().await;
    for output in ["not JSON", "{}"] {
        let (_directory, path) = cli(&format!("printf '%s\\n' '{output}'"));
        assert!(read_status(&path, "127.0.0.1:15888").await.is_err(), "{output}");
    }
}

#[tokio::test]
async fn hung_cli_is_timed_out() {
    let _guard = CLI_LOCK.lock().await;
    let (_directory, path) = cli("exec sleep 30");
    let error = read_status(&path, "127.0.0.1:15888").await.expect_err("timeout");
    assert!(error.to_string().contains("timed out"));
}
