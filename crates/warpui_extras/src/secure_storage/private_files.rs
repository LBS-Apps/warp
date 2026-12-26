//! [`SecureStorage`] provider that keeps each value in a file only its owner can read.
//!
//! For macOS builds signed without an Apple team. The keychain ties an entry to the exact build of
//! such an app (its `cdhash`), so the first start after every update asks for the keychain password,
//! once per entry, and startup is blocked until somebody answers.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::PathBuf;

use anyhow::anyhow;

use super::Error;

pub struct SecureStorage {
    /// Holds one file per key. Nothing else belongs in it: its permissions are set to owner-only.
    dir: PathBuf,
}

impl SecureStorage {
    /// `service_name` is the namespace for the keys, as in the other providers.
    pub fn new(service_name: &str, parent_dir: PathBuf) -> Self {
        Self {
            dir: parent_dir.join(format!("{service_name}-private")),
        }
    }

    fn file(&self, key: &str) -> Result<PathBuf, Error> {
        if key.is_empty() || key.starts_with('.') || key.contains('/') {
            return Err(Error::Unknown(anyhow!("not usable as a file name: {key}")));
        }
        Ok(self.dir.join(key))
    }
}

impl super::SecureStorage for SecureStorage {
    fn write_value(&self, key: &str, value: &str) -> Result<(), Error> {
        let file = self.file(key)?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)
            .map_err(io_error)?;
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700)).map_err(io_error)?;

        // Written beside the real file and renamed over it, so a crash never leaves half a value. A
        // leftover from such a crash is removed first: `mode` only applies to a file being created.
        let unfinished = self.dir.join(format!(".{key}.{}", std::process::id()));
        let _ = fs::remove_file(&unfinished);
        let written = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&unfinished)
            .and_then(|mut new_file| {
                new_file.write_all(value.as_bytes())?;
                new_file.sync_all()
            })
            .and_then(|()| fs::rename(&unfinished, &file));
        if written.is_err() {
            let _ = fs::remove_file(&unfinished);
        }
        written.map_err(io_error)
    }

    fn read_value(&self, key: &str) -> Result<String, Error> {
        let bytes = fs::read(self.file(key)?).map_err(io_error)?;
        String::from_utf8(bytes).map_err(|err| Error::DecodeError(err.utf8_error()))
    }

    fn remove_value(&self, key: &str) -> Result<(), Error> {
        fs::remove_file(self.file(key)?).map_err(io_error)
    }
}

fn io_error(err: std::io::Error) -> Error {
    match err.kind() {
        ErrorKind::NotFound => Error::NotFound,
        _ => Error::Unknown(err.into()),
    }
}

#[cfg(test)]
#[path = "private_files_tests.rs"]
mod tests;
