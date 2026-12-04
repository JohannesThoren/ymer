#![cfg(feature = "pak")]
use ymer_mod::{ModError, ModPack};
use ymer_pak::PakWriter;

const MANIFEST: &str = r#"{"id":"demo","version":"1.0.0","api":1,"name":"Demo"}"#;

fn files() -> Vec<(String, Vec<u8>)> {
    vec![
        ("mod.json".into(), MANIFEST.as_bytes().to_vec()),
        ("monsters.json".into(), br#"[{"a":1}]"#.repeat(50)),
        ("art/x.png".into(), vec![9, 9, 9]),
    ]
}

#[test]
fn a_pack_survives_a_trip_through_pak_bytes_with_the_same_hash() {
    let pack = ModPack::from_files(files()).unwrap();
    let bytes = pack.to_pak_bytes().unwrap();
    let back = ModPack::from_pak_bytes(bytes).unwrap();
    assert_eq!(back.manifest, pack.manifest);
    assert_eq!(back.files, pack.files);
    assert_eq!(
        back.hash(),
        pack.hash(),
        "hashen beror inte på komprimeringen"
    );
}

#[test]
fn pak_file_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo.pak");
    let pack = ModPack::from_files(files()).unwrap();
    pack.to_pak_file(&path).unwrap();
    assert_eq!(ModPack::from_pak_file(&path).unwrap().hash(), pack.hash());
}

#[test]
fn to_pak_file_creates_missing_parent_folders() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dist/nested/demo.pak");
    let pack = ModPack::from_files(files()).unwrap();
    pack.to_pak_file(&path).unwrap();
    assert_eq!(ModPack::from_pak_file(&path).unwrap().hash(), pack.hash());
}

#[test]
fn a_write_failure_is_not_reported_as_a_read_failure() {
    let dir = tempfile::tempdir().unwrap();
    // Föräldern är en fil, så mappen går inte att skapa.
    let blocker = dir.path().join("fil");
    std::fs::write(&blocker, b"x").unwrap();
    let pack = ModPack::from_files(files()).unwrap();
    let err = pack.to_pak_file(&blocker.join("demo.pak")).unwrap_err();
    assert!(err.to_string().contains("skriva"), "{err}");
    assert!(!err.to_string().contains("läsa"), "{err}");
}

#[test]
fn the_same_content_always_gives_the_same_pak_bytes() {
    let a = ModPack::from_files(files())
        .unwrap()
        .to_pak_bytes()
        .unwrap();
    let mut rev = files();
    rev.reverse();
    let b = ModPack::from_files(rev).unwrap().to_pak_bytes().unwrap();
    assert_eq!(a, b);
}

#[test]
fn unsafe_paths_inside_a_pak_are_rejected() {
    for bad in ["../x", "/abs", "a/../b"] {
        let mut w = PakWriter::new();
        w.add("mod.json", MANIFEST.as_bytes().to_vec());
        w.add(bad, b"x".to_vec());
        let r = ModPack::from_pak_bytes(w.to_bytes().unwrap());
        assert!(matches!(r, Err(ModError::UnsafePath(_))), "{bad}: {r:?}");
    }
}

#[test]
fn a_pak_without_a_manifest_is_an_error() {
    let mut w = PakWriter::new();
    w.add("a.txt", b"x".to_vec());
    let r = ModPack::from_pak_bytes(w.to_bytes().unwrap());
    assert!(matches!(r, Err(ModError::MissingManifest)), "{r:?}");
}

#[test]
fn garbage_is_a_pak_error() {
    let r = ModPack::from_pak_bytes(b"inte ett arkiv alls".to_vec());
    assert!(matches!(r, Err(ModError::Pak(_))), "{r:?}");
}

#[test]
fn a_corrupt_file_inside_the_pak_is_a_pak_error() {
    let mut bytes = ModPack::from_files(files())
        .unwrap()
        .to_pak_bytes()
        .unwrap();
    bytes[24] ^= 0xff; // inne i första postens data
    let r = ModPack::from_pak_bytes(bytes);
    assert!(matches!(r, Err(ModError::Pak(_))), "{r:?}");
}
