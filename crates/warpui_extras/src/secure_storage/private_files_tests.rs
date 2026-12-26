use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use super::SecureStorage;
use crate::secure_storage::{Error, SecureStorage as _};

fn mode(path: &std::path::Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_value_survives_a_restart_and_can_be_replaced_and_removed() {
    let root = tempfile::tempdir().unwrap();
    let open = || SecureStorage::new("dev.example.App", root.path().join("state"));

    assert!(matches!(open().read_value("User"), Err(Error::NotFound)));
    open().write_value("User", r#"{"name":"שלום"}"#).unwrap();
    assert_eq!(open().read_value("User").unwrap(), r#"{"name":"שלום"}"#);
    open().write_value("User", "second").unwrap();
    assert_eq!(open().read_value("User").unwrap(), "second");
    open().remove_value("User").unwrap();
    assert!(matches!(open().read_value("User"), Err(Error::NotFound)));
    assert!(matches!(open().remove_value("User"), Err(Error::NotFound)));
}

#[test]
fn only_the_owner_can_read_it_even_if_it_was_open_to_others_before() {
    let root = tempfile::tempdir().unwrap();
    let storage = SecureStorage::new("dev.example.App", root.path().to_owned());
    let dir = root.path().join("dev.example.App-private");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.join("User"), "old").unwrap();
    fs::set_permissions(dir.join("User"), fs::Permissions::from_mode(0o644)).unwrap();

    storage.write_value("User", "new").unwrap();

    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("User")), 0o600);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no leftovers");
}

#[test]
fn a_key_never_reaches_outside_its_folder() {
    let root = tempfile::tempdir().unwrap();
    let storage = SecureStorage::new("dev.example.App", root.path().to_owned());

    for key in ["", ".", "..", "../User", "a/b"] {
        assert!(storage.write_value(key, "x").is_err(), "{key}");
        assert!(storage.read_value(key).is_err(), "{key}");
    }
}
