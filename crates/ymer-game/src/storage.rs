//! Persistent key/value storage for game modules (`storage_read`, `storage_write`,
//! `storage_remove` in `docs/abi.md`). Saves, settings and anything else a game wants to
//! keep between runs go here; the runtime never interprets the bytes.
//!
//! [`Storage`] is the host side. [`FileStorage`] keeps one file per key in a directory
//! per game; [`MemoryStorage`] keeps everything in memory (tests, and targets without a
//! file system such as wasm32). Both enforce the same rules:
//!
//! - A key is 1 to [`MAX_KEY_BYTES`] bytes of `A-Z a-z 0-9 . _ -` and does not start with
//!   `.`. So `..`, `/`, `\` and hidden or temporary names never reach the file system.
//! - A value is at most [`MAX_VALUE_BYTES`] (1 MiB); all values of one game together at
//!   most [`MAX_TOTAL_BYTES`] (16 MiB).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// Longest key in bytes.
pub const MAX_KEY_BYTES: usize = 128;
/// Largest value in bytes: 1 MiB.
pub const MAX_VALUE_BYTES: usize = 1024 * 1024;
/// Largest total size of all values of one game: 16 MiB.
pub const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    InvalidKey,
    ValueTooLarge,
    QuotaExceeded,
    /// The file system failed; the text is for the log.
    Io(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageError::InvalidKey => write!(
                f,
                "invalid storage key (1 to {MAX_KEY_BYTES} bytes of A-Z a-z 0-9 . _ -, not starting with a dot)"
            ),
            StorageError::ValueTooLarge => {
                write!(f, "value is larger than {MAX_VALUE_BYTES} bytes")
            }
            StorageError::QuotaExceeded => {
                write!(f, "storage would exceed {MAX_TOTAL_BYTES} bytes in total")
            }
            StorageError::Io(msg) => write!(f, "storage i/o error: {msg}"),
        }
    }
}

impl std::error::Error for StorageError {}

#[cfg(not(target_arch = "wasm32"))]
impl From<StorageError> for ymer_script::StorageFault {
    fn from(err: StorageError) -> Self {
        use ymer_script::StorageFault;
        match err {
            StorageError::InvalidKey => StorageFault::InvalidKey,
            StorageError::ValueTooLarge => StorageFault::ValueTooLarge,
            StorageError::QuotaExceeded => StorageFault::QuotaExceeded,
            StorageError::Io(_) => StorageFault::Io,
        }
    }
}

/// Checks a key against the rules in the module documentation.
pub fn validate_key(key: &str) -> Result<(), StorageError> {
    let ok = !key.is_empty()
        && key.len() <= MAX_KEY_BYTES
        && !key.starts_with('.')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(StorageError::InvalidKey)
    }
}

/// The host side of the storage imports. Implementations validate keys and limits
/// themselves (use [`validate_key`]).
pub trait Storage: Send {
    /// The value under `key`, or `None` when there is none.
    fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError>;
    /// Stores `value` under `key`, replacing any earlier value.
    fn write(&mut self, key: &str, value: &[u8]) -> Result<(), StorageError>;
    /// Removes `key`. `Ok(true)` if it existed.
    fn remove(&mut self, key: &str) -> Result<bool, StorageError>;
}

fn check_value(value: &[u8]) -> Result<(), StorageError> {
    if value.len() > MAX_VALUE_BYTES {
        return Err(StorageError::ValueTooLarge);
    }
    Ok(())
}

/// Storage in memory. Nothing survives the process.
#[derive(Default, Debug, Clone)]
pub struct MemoryStorage {
    values: BTreeMap<String, Vec<u8>>,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Storage for MemoryStorage {
    fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        validate_key(key)?;
        Ok(self.values.get(key).cloned())
    }

    fn write(&mut self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        validate_key(key)?;
        check_value(value)?;
        let others: usize = self
            .values
            .iter()
            .filter(|(k, _)| k.as_str() != key)
            .map(|(_, v)| v.len())
            .sum();
        if others + value.len() > MAX_TOTAL_BYTES {
            return Err(StorageError::QuotaExceeded);
        }
        self.values.insert(key.to_string(), value.to_vec());
        Ok(())
    }

    fn remove(&mut self, key: &str) -> Result<bool, StorageError> {
        validate_key(key)?;
        Ok(self.values.remove(key).is_some())
    }
}

/// One file per key in a directory. A write goes to a temporary file in the same
/// directory (its name starts with a dot, which no key can) and is renamed over the
/// target, so a crash leaves either the old or the new value, never half of one.
///
/// Where a rename does not replace an existing file (the 3DS's SD card) the old value is first
/// set aside as `.old-<key>`; `read` falls back to it, so an interrupted write still leaves a
/// whole value.
#[derive(Debug, Clone)]
pub struct FileStorage {
    root: PathBuf,
    rename: Rename,
}

/// `std::fs::rename`, or a stand-in for a file system with other rules.
pub type Rename = fn(&Path, &Path) -> std::io::Result<()>;

impl FileStorage {
    /// Storage in exactly `root`. The directory is created by the first write, so a game that
    /// never saves leaves nothing behind and a read-only install fails only when it saves.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        Ok(Self {
            root: root.into(),
            rename: |from, to| std::fs::rename(from, to),
        })
    }

    /// Renames files with `rename` instead of `std::fs::rename` (tests).
    pub fn with_rename(mut self, rename: Rename) -> Self {
        self.rename = rename;
        self
    }

    fn set_aside(&self, key: &str) -> PathBuf {
        self.root.join(format!(".old-{key}"))
    }

    /// Moves the finished `tmp` to `key`'s file.
    fn put_in_place(&self, tmp: &Path, key: &str) -> std::io::Result<()> {
        let (target, old) = (self.root.join(key), self.set_aside(key));
        if let Err(err) = (self.rename)(tmp, &target) {
            if !target.exists() {
                return Err(err);
            }
            let _ = std::fs::remove_file(&old);
            (self.rename)(&target, &old)?;
            if let Err(err) = (self.rename)(tmp, &target) {
                let _ = (self.rename)(&old, &target);
                return Err(err);
            }
        }
        let _ = std::fs::remove_file(&old);
        Ok(())
    }

    /// Storage for one game: the directory `<saves_dir>/<game name>`. The name is reduced
    /// to `A-Z a-z 0-9 . _ -` (anything else becomes `_`, a leading dot too), so it cannot
    /// point outside `saves_dir`.
    pub fn for_game(saves_dir: impl AsRef<Path>, game_name: &str) -> Result<Self, StorageError> {
        Self::new(saves_dir.as_ref().join(sanitize_dir_name(game_name)))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn total_excluding(&self, key: &str) -> Result<usize, StorageError> {
        let mut total = 0usize;
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(io(err)),
        };
        for entry in entries {
            let entry = entry.map_err(io)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name == key {
                continue;
            }
            total += entry.metadata().map_err(io)?.len() as usize;
        }
        Ok(total)
    }
}

fn io(err: std::io::Error) -> StorageError {
    StorageError::Io(err.to_string())
}

fn sanitize_dir_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() || out.starts_with('.') {
        out.insert(0, '_');
    }
    out.truncate(MAX_KEY_BYTES);
    out
}

impl Storage for FileStorage {
    fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        validate_key(key)?;
        for path in [self.root.join(key), self.set_aside(key)] {
            match std::fs::read(path) {
                Ok(bytes) => return Ok(Some(bytes)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(io(err)),
            }
        }
        Ok(None)
    }

    fn write(&mut self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        validate_key(key)?;
        check_value(value)?;
        if self.total_excluding(key)? + value.len() > MAX_TOTAL_BYTES {
            return Err(StorageError::QuotaExceeded);
        }
        std::fs::create_dir_all(&self.root).map_err(io)?;
        let tmp = self.root.join(format!(".tmp-{key}"));
        let result = std::fs::write(&tmp, value).and_then(|()| self.put_in_place(&tmp, key));
        if let Err(err) = result {
            let _ = std::fs::remove_file(&tmp);
            return Err(io(err));
        }
        Ok(())
    }

    fn remove(&mut self, key: &str) -> Result<bool, StorageError> {
        validate_key(key)?;
        let mut existed = false;
        for path in [self.set_aside(key), self.root.join(key)] {
            match std::fs::remove_file(path) {
                Ok(()) => existed = true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(io(err)),
            }
        }
        Ok(existed)
    }
}
