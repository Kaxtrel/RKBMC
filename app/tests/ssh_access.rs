use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use rustkvm::ssh::{save_ssh_key_file, validate_ssh_key};

fn public_key(directory: &Path, name: &str) -> String {
    let path = directory.join(name);
    let output = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&path)
        .output()
        .expect("run ssh-keygen");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::read_to_string(path.with_extension("pub")).expect("read public key")
}

#[tokio::test]
async fn authorized_keys_save_preserves_multiple_keys_and_sets_permissions() {
    let directory = tempfile::tempdir().expect("tempdir");
    let first = public_key(directory.path(), "first");
    let second = public_key(directory.path(), "second");
    let keys = format!("# workstations\n{first}\nrestrict {second}");
    let path = directory.path().join(".ssh/authorized_keys");
    save_ssh_key_file(&path, &keys).await.expect("save keys");
    assert_eq!(std::fs::read_to_string(&path).expect("read keys"), keys);
    assert_eq!(
        std::fs::metadata(path.parent().expect("parent"))
            .expect("directory metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(&path).expect("file metadata").permissions().mode() & 0o777,
        0o600
    );
    assert!(!path.with_extension("tmp").exists());
}

#[tokio::test]
async fn invalid_key_in_list_does_not_replace_existing_keys() {
    let directory = tempfile::tempdir().expect("tempdir");
    let keys = public_key(directory.path(), "first");
    let path = directory.path().join(".ssh/authorized_keys");
    save_ssh_key_file(&path, &keys).await.expect("save original");
    let mixed = format!("{keys}ssh-ed25519 ZmFrZQ== invalid-key\n");
    assert!(save_ssh_key_file(&path, &mixed).await.is_err());
    assert_eq!(std::fs::read_to_string(&path).expect("read keys"), keys);
}

#[tokio::test]
async fn validator_rejects_private_keys_and_comments_without_public_keys() {
    let directory = tempfile::tempdir().expect("tempdir");
    let _key = public_key(directory.path(), "first");
    let private_key = std::fs::read_to_string(directory.path().join("first")).expect("private key");
    assert!(validate_ssh_key(&private_key).await.is_err());
    assert!(validate_ssh_key("# only a comment\n").await.is_err());
    assert!(validate_ssh_key("ssh-ed25519 not-base64\n").await.is_err());
}

#[tokio::test]
async fn empty_key_list_removes_authorized_keys_and_is_idempotent() {
    let directory = tempfile::tempdir().expect("tempdir");
    let keys = public_key(directory.path(), "first");
    let path = directory.path().join(".ssh/authorized_keys");
    save_ssh_key_file(&path, &keys).await.expect("save original");
    save_ssh_key_file(&path, " \n").await.expect("remove keys");
    assert!(!path.exists());
    save_ssh_key_file(&path, "").await.expect("already absent");
}
