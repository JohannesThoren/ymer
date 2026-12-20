//! Persistent storage for a module (ABI imports `storage_read`, `storage_write`,
//! `storage_remove`; see `docs/abi.md`). Keys are 1 to 128 bytes of `A-Z a-z 0-9 . _ -`
//! not starting with `.`; a value is at most 1 MiB and all values together at most 16 MiB.
//! On native (unit tests) the calls go to [`super::test_host`].

use std::fmt;

/// Why a write failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageError {
    InvalidKey,
    ValueTooLarge,
    QuotaExceeded,
    /// The host has no storage, or it failed.
    Unavailable,
}

impl StorageError {
    fn from_code(code: i32) -> StorageError {
        match code {
            -3 => StorageError::InvalidKey,
            -4 => StorageError::ValueTooLarge,
            -5 => StorageError::QuotaExceeded,
            _ => StorageError::Unavailable,
        }
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            StorageError::InvalidKey => "invalid storage key",
            StorageError::ValueTooLarge => "storage value is too large",
            StorageError::QuotaExceeded => "storage is full",
            StorageError::Unavailable => "storage is unavailable",
        })
    }
}

impl std::error::Error for StorageError {}

#[cfg(target_arch = "wasm32")]
fn raw_read(key: &str, out: &mut [u8]) -> i32 {
    unsafe {
        super::host::ymer_storage_read(
            key.as_ptr() as usize as u32,
            key.len() as u32,
            out.as_mut_ptr() as usize as u32,
            out.len() as u32,
        )
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn raw_read(key: &str, out: &mut [u8]) -> i32 {
    super::test_host::storage_read(key, out)
}

#[cfg(target_arch = "wasm32")]
fn raw_write(key: &str, value: &[u8]) -> i32 {
    unsafe {
        super::host::ymer_storage_write(
            key.as_ptr() as usize as u32,
            key.len() as u32,
            value.as_ptr() as usize as u32,
            value.len() as u32,
        )
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn raw_write(key: &str, value: &[u8]) -> i32 {
    super::test_host::storage_write(key, value)
}

#[cfg(target_arch = "wasm32")]
fn raw_remove(key: &str) -> i32 {
    unsafe { super::host::ymer_storage_remove(key.as_ptr() as usize as u32, key.len() as u32) }
}
#[cfg(not(target_arch = "wasm32"))]
fn raw_remove(key: &str) -> i32 {
    super::test_host::storage_remove(key)
}

/// The value stored under `key`. `None` when there is none, and also when the key is
/// invalid or the host has no storage; use [`read_result`] to tell those apart.
pub fn read(key: &str) -> Option<Vec<u8>> {
    read_result(key).ok().flatten()
}

/// The value stored under `key`: `Ok(None)` when there is none, `Err` when the key is
/// invalid or the storage failed (or the host has none), so that a caller does not take a
/// failed read for a missing value and write over it.
pub fn read_result(key: &str) -> Result<Option<Vec<u8>>, StorageError> {
    let mut buf = vec![0u8; 512];
    let mut n = raw_read(key, &mut buf);
    if n == -2 {
        // Too small: a call with an empty buffer reports the size, then read again.
        let size = raw_read(key, &mut []);
        if size < 0 {
            return read_code(size);
        }
        buf = vec![0u8; size as usize];
        n = raw_read(key, &mut buf);
    }
    if n < 0 {
        return read_code(n);
    }
    buf.truncate(n as usize);
    Ok(Some(buf))
}

fn read_code(code: i32) -> Result<Option<Vec<u8>>, StorageError> {
    match code {
        -1 => Ok(None),
        code => Err(StorageError::from_code(code)),
    }
}

/// Stores `value` under `key`, replacing an earlier value.
pub fn write(key: &str, value: &[u8]) -> Result<(), StorageError> {
    match raw_write(key, value) {
        0 => Ok(()),
        code => Err(StorageError::from_code(code)),
    }
}

/// Removes `key`. `Ok(true)` if there was a value.
pub fn remove(key: &str) -> Result<bool, StorageError> {
    match raw_remove(key) {
        0 => Ok(false),
        1 => Ok(true),
        code => Err(StorageError::from_code(code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::test_host;

    #[test]
    fn write_read_remove_round_trip() {
        test_host::reset();
        assert_eq!(read("save"), None);
        write("save", b"hello").unwrap();
        assert_eq!(read("save").as_deref(), Some(&b"hello"[..]));
        write("save", b"").unwrap();
        assert_eq!(read("save").as_deref(), Some(&b""[..]));
        assert_eq!(remove("save"), Ok(true));
        assert_eq!(remove("save"), Ok(false));
        assert_eq!(read("save"), None);
    }

    #[test]
    fn read_grows_the_buffer_for_large_values() {
        test_host::reset();
        let big: Vec<u8> = (0..100_000u32).map(|i| i as u8).collect();
        write("big", &big).unwrap();
        assert_eq!(read("big"), Some(big));
    }

    #[test]
    fn read_result_tells_missing_from_failed() {
        test_host::reset();
        assert_eq!(read_result("save"), Ok(None));
        write("save", b"hi").unwrap();
        assert_eq!(read_result("save"), Ok(Some(b"hi".to_vec())));
        assert_eq!(read_result("a/b"), Err(StorageError::InvalidKey));
        test_host::set(|h| h.storage_fails = true);
        assert_eq!(read_result("save"), Err(StorageError::Unavailable));
        // `read` säger fortfarande bara "inget".
        assert_eq!(read("save"), None);
    }

    #[test]
    fn errors_map_to_variants() {
        test_host::reset();
        assert_eq!(write("../x", b"1"), Err(StorageError::InvalidKey));
        assert_eq!(remove("a/b"), Err(StorageError::InvalidKey));
        assert_eq!(read("a/b"), None);
        assert_eq!(
            write("k", &vec![0; 1024 * 1024 + 1]),
            Err(StorageError::ValueTooLarge)
        );
    }
}
