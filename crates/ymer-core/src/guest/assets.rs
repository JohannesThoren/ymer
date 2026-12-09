//! Read-only access to the game's files (ABI imports `asset_read`, `asset_exists`,
//! `asset_list`; see `docs/abi.md`). Paths are relative, use `/`, and must not contain empty
//! parts, `.`, `..`, `\` or `:`. A mod that replaces a file is what these calls see.
//! On native (unit tests) the calls go to [`super::test_host`] (its `assets` map).

#[cfg(target_arch = "wasm32")]
fn raw_read(path: &str, out: &mut [u8]) -> i32 {
    unsafe {
        super::host::ymer_asset_read(
            path.as_ptr() as usize as u32,
            path.len() as u32,
            out.as_mut_ptr() as usize as u32,
            out.len() as u32,
        )
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn raw_read(path: &str, out: &mut [u8]) -> i32 {
    super::test_host::asset_read(path, out)
}

#[cfg(target_arch = "wasm32")]
fn raw_exists(path: &str) -> i32 {
    unsafe { super::host::ymer_asset_exists(path.as_ptr() as usize as u32, path.len() as u32) }
}
#[cfg(not(target_arch = "wasm32"))]
fn raw_exists(path: &str) -> i32 {
    super::test_host::asset_exists(path)
}

#[cfg(target_arch = "wasm32")]
fn raw_list(prefix: &str, out: &mut [u8]) -> i32 {
    unsafe {
        super::host::ymer_asset_list(
            prefix.as_ptr() as usize as u32,
            prefix.len() as u32,
            out.as_mut_ptr() as usize as u32,
            out.len() as u32,
        )
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn raw_list(prefix: &str, out: &mut [u8]) -> i32 {
    super::test_host::asset_list(prefix, out)
}

/// Calls `raw` with a growing buffer until the answer fits (`-2` then a size query).
pub(crate) fn fetch(raw: impl Fn(&mut [u8]) -> i32) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 1024];
    let mut n = raw(&mut buf);
    if n == -2 {
        let size = raw(&mut []);
        if size < 0 {
            return None;
        }
        buf = vec![0u8; size as usize];
        n = raw(&mut buf);
    }
    if n < 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(buf)
}

/// The file at `path`. `None` when it is missing or the path is invalid.
pub fn read(path: &str) -> Option<Vec<u8>> {
    fetch(|out| raw_read(path, out))
}

/// The file at `path` as UTF-8 text.
pub fn read_to_string(path: &str) -> Option<String> {
    String::from_utf8(read(path)?).ok()
}

/// Does the file exist? `false` for an invalid path.
pub fn exists(path: &str) -> bool {
    raw_exists(path) == 1
}

/// Every file whose path starts with `prefix` (`""` for all, `"levels/"` for a folder),
/// sorted. Empty for an invalid prefix.
pub fn list(prefix: &str) -> Vec<String> {
    let Some(blob) = fetch(|out| raw_list(prefix, out)) else {
        return Vec::new();
    };
    blob.split(|&b| b == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::test_host;

    fn files() {
        test_host::reset();
        test_host::set(|h| {
            h.assets
                .insert("levels/1.json".into(), b"{\"w\":3}".to_vec());
            h.assets.insert("levels/2.json".into(), vec![b'x'; 5000]);
            h.assets.insert("readme.txt".into(), b"hej".to_vec());
        });
    }

    #[test]
    fn read_exists_and_list() {
        files();
        assert_eq!(
            read_to_string("levels/1.json").as_deref(),
            Some("{\"w\":3}")
        );
        assert_eq!(
            read("levels/2.json").map(|v| v.len()),
            Some(5000),
            "buffer grows"
        );
        assert_eq!(read("nope"), None);
        assert!(exists("readme.txt"));
        assert!(!exists("nope"));
        assert_eq!(list("levels/"), ["levels/1.json", "levels/2.json"]);
        assert_eq!(list("").len(), 3);
        assert!(list("zzz/").is_empty());
    }

    #[test]
    fn texture_id_is_stable_and_0_for_missing_files() {
        files();
        let a = crate::guest::texture_id("readme.txt");
        let b = crate::guest::texture_id("levels/1.json");
        assert!(a != 0 && b != 0 && a != b);
        assert_eq!(crate::guest::texture_id("readme.txt"), a);
        assert_eq!(crate::guest::texture_id("nope.png"), 0);
        assert_eq!(crate::guest::texture_id("../readme.txt"), 0);
    }

    #[test]
    fn invalid_paths_give_nothing() {
        files();
        assert_eq!(read("../readme.txt"), None);
        assert!(!exists("a\\b"));
        assert!(list("../").is_empty());
    }
}
