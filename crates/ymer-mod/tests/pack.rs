use ymer_mod::{ModError, ModPack};

const MANIFEST: &str = r#"{"id":"demo","version":"1.0.0","api":1,"name":"Demo"}"#;

fn files(extra: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
    let mut v = vec![("mod.json".to_string(), MANIFEST.as_bytes().to_vec())];
    for (p, c) in extra {
        v.push((p.to_string(), c.as_bytes().to_vec()));
    }
    v
}

#[test]
fn hash_ignores_file_order() {
    let a = ModPack::from_files(files(&[("a.txt", "1"), ("b.txt", "2")])).unwrap();
    let mut rev = files(&[("a.txt", "1"), ("b.txt", "2")]);
    rev.reverse();
    let b = ModPack::from_files(rev).unwrap();
    assert_eq!(a.hash(), b.hash());
    assert_eq!(a.manifest.id, "demo");
    assert_eq!(a.manifest.api, 1);
}

#[test]
fn hash_changes_with_content_and_with_path() {
    let base = ModPack::from_files(files(&[("a.txt", "1")]))
        .unwrap()
        .hash();
    let content = ModPack::from_files(files(&[("a.txt", "2")]))
        .unwrap()
        .hash();
    let path = ModPack::from_files(files(&[("b.txt", "1")]))
        .unwrap()
        .hash();
    assert_ne!(base, content);
    assert_ne!(base, path);
    // Gränsen mellan filer ska räknas: "a"+"bc" är inte "ab"+"c".
    let x = ModPack::from_files(files(&[("a", "bc")])).unwrap().hash();
    let y = ModPack::from_files(files(&[("ab", "c")])).unwrap().hash();
    assert_ne!(x, y);
}

#[test]
fn missing_mod_json_is_an_error() {
    let r = ModPack::from_files(vec![("a.txt".into(), b"x".to_vec())]);
    assert!(matches!(r, Err(ModError::MissingManifest)), "{r:?}");
}

#[test]
fn bad_manifest_fields_are_errors() {
    for bad in [
        r#"{"id":"","version":"1","api":1,"name":"x"}"#,
        r#"{"id":"a/b","version":"1","api":1,"name":"x"}"#,
        r#"{"id":"demo","version":"1","api":0,"name":"x"}"#,
        r#"{"id":"demo","version":"1","api":1}"#,
        "inte json",
    ] {
        let r = ModPack::from_files(vec![("mod.json".into(), bad.as_bytes().to_vec())]);
        assert!(matches!(r, Err(ModError::BadManifest(_))), "{bad}: {r:?}");
    }
}

#[test]
fn dotdot_and_absolute_paths_are_rejected() {
    for p in [
        "../x",
        "a/../../x",
        "/etc/passwd",
        "a\\b",
        "",
        "a//b",
        "./x",
        "C:/x",
    ] {
        let r = ModPack::from_files(files(&[(p, "x")]));
        assert!(matches!(r, Err(ModError::UnsafePath(_))), "{p:?}: {r:?}");
    }
}

#[test]
fn duplicate_paths_are_rejected() {
    let r = ModPack::from_files(files(&[("a.txt", "1"), ("a.txt", "2")]));
    assert!(matches!(r, Err(ModError::DuplicatePath(_))), "{r:?}");
}

#[test]
fn files_with_ext_filters() {
    let p = ModPack::from_files(files(&[
        ("scripts/a.ts", "1"),
        ("scripts/b.js", "2"),
        ("rooms/r.room", "3"),
    ]))
    .unwrap();
    let ts: Vec<_> = p.files_with_ext("ts").map(|(n, _)| n).collect();
    assert_eq!(ts, ["scripts/a.ts"]);
    assert_eq!(p.files_with_ext("room").count(), 1);
}

#[test]
fn from_dir_reads_a_folder_and_skips_nothing_unsafe() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mod.json"), MANIFEST).unwrap();
    std::fs::create_dir(dir.path().join("rooms")).unwrap();
    std::fs::write(dir.path().join("rooms/a.room"), b"abc").unwrap();
    let p = ModPack::from_dir(dir.path()).unwrap();
    let names: Vec<_> = p.files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["mod.json", "rooms/a.room"]);
    let same = ModPack::from_files(files(&[("rooms/a.room", "abc")])).unwrap();
    assert_eq!(p.hash(), same.hash());
}

#[cfg(unix)]
#[test]
fn from_dir_rejects_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mod.json"), MANIFEST).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", dir.path().join("link.txt")).unwrap();
    let r = ModPack::from_dir(dir.path());
    assert!(matches!(r, Err(ModError::Symlink(_))), "{r:?}");
}

#[test]
fn the_id_must_be_lowercase() {
    for bad in ["Demo", "DEMO", "a b", "é"] {
        let m = format!(r#"{{"id":"{bad}","version":"1","api":1,"name":"x"}}"#);
        let r = ModPack::from_files(vec![("mod.json".into(), m.into_bytes())]);
        assert!(matches!(r, Err(ModError::BadManifest(_))), "{bad}: {r:?}");
    }
}

#[test]
fn the_digest_is_a_sha256_and_the_hash_is_its_first_eight_bytes() {
    let p = ModPack::from_files(files(&[("a.txt", "1")])).unwrap();
    let d = p.digest();
    assert_eq!(d.len(), 32);
    assert_eq!(p.hash(), u64::from_le_bytes(d[..8].try_into().unwrap()));
    let q = ModPack::from_files(files(&[("a.txt", "2")])).unwrap();
    assert_ne!(p.digest(), q.digest());
}

#[test]
fn os_junk_files_are_not_part_of_a_directory_pack() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mod.json"), MANIFEST).unwrap();
    std::fs::write(dir.path().join("a.txt"), b"1").unwrap();
    let clean = ModPack::from_dir(dir.path()).unwrap().hash();
    std::fs::write(dir.path().join(".DS_Store"), b"junk").unwrap();
    std::fs::write(dir.path().join("Thumbs.db"), b"junk").unwrap();
    std::fs::write(dir.path().join("desktop.ini"), b"junk").unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/config"), b"junk").unwrap();
    let dirty = ModPack::from_dir(dir.path()).unwrap();
    assert_eq!(dirty.hash(), clean);
    assert_eq!(dirty.files.len(), 2);
}

fn code_files(module_bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let manifest =
        r#"{"id":"code","version":"1.0.0","api":1,"name":"Code","module":"code/mod.wasm"}"#;
    vec![
        ("mod.json".to_string(), manifest.as_bytes().to_vec()),
        ("code/mod.wasm".to_string(), module_bytes.to_vec()),
    ]
}

#[test]
fn the_digest_covers_the_module_bytes() {
    let a = ModPack::from_files(code_files(b"\0asm-one")).unwrap();
    let b = ModPack::from_files(code_files(b"\0asm-two")).unwrap();
    assert_eq!(a.manifest.module.as_deref(), Some("code/mod.wasm"));
    assert_ne!(a.digest(), b.digest());
    assert_ne!(a.hash(), b.hash());
    // The same bytes in a .pak give the same digest.
    let again = ModPack::from_pak_bytes(a.to_pak_bytes().unwrap()).unwrap();
    assert_eq!(a.digest(), again.digest());
}

#[test]
fn module_must_name_a_file_in_the_mod() {
    let manifest = |m: &str| {
        format!(r#"{{"id":"code","version":"1","api":1,"name":"C","module":{m}}}"#).into_bytes()
    };
    let with = |m: &str| vec![("mod.json".to_string(), manifest(m))];
    assert!(matches!(
        ModPack::from_files(with(r#""missing.wasm""#)),
        Err(ModError::BadManifest(_))
    ));
    for bad in [r#""../x.wasm""#, r#""""#, r#""a\\b.wasm""#] {
        assert!(
            matches!(
                ModPack::from_files(with(bad)),
                Err(ModError::BadManifest(_))
            ),
            "{bad}"
        );
    }
    // A mod without `module` is data only.
    assert_eq!(
        ModPack::from_files(files(&[])).unwrap().manifest.module,
        None
    );
}
