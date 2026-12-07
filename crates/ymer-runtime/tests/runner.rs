use std::path::Path;

use ymer_pak::PakWriter;
use ymer_runtime::runner::resolve_source;

fn pak_with_manifest(path: &Path) {
    let mut w = PakWriter::new();
    w.add("game.ron", b"x".to_vec());
    w.write(path).unwrap();
}

#[test]
fn no_argument_without_game_pak_is_a_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = resolve_source(None, dir.path()).err().unwrap().to_string();
    assert!(err.contains("game.pak"), "{err}");
    assert!(err.contains(&dir.path().display().to_string()), "{err}");
}

#[test]
fn no_argument_uses_game_pak_next_to_the_exe() {
    let dir = tempfile::tempdir().unwrap();
    pak_with_manifest(&dir.path().join("game.pak"));
    let (source, label) = resolve_source(None, dir.path()).unwrap();
    assert!(source.exists("game.ron"));
    assert!(label.contains("game.pak"), "{label}");
}

#[test]
fn explicit_pak_path() {
    let dir = tempfile::tempdir().unwrap();
    let pak = dir.path().join("other.pak");
    pak_with_manifest(&pak);
    let (source, label) = resolve_source(Some(&pak), Path::new("/nowhere")).unwrap();
    assert_eq!(source.read("game.ron").unwrap(), b"x");
    assert!(label.contains("other.pak"), "{label}");
}

#[test]
fn directory_with_game_ron_is_loose_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("game.ron"), "x").unwrap();
    let (source, label) = resolve_source(Some(dir.path()), Path::new("/nowhere")).unwrap();
    assert!(source.exists("game.ron"));
    assert!(label.contains("directory"), "{label}");
}

#[test]
fn directory_without_game_ron_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = resolve_source(Some(dir.path()), dir.path())
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("game.ron"), "{err}");
}

#[test]
fn missing_path_and_corrupt_pak_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.pak");
    let err = resolve_source(Some(&missing), dir.path())
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("nope.pak"), "{err}");

    let bad = dir.path().join("bad.pak");
    std::fs::write(&bad, b"not a pak").unwrap();
    let err = format!(
        "{:#}",
        resolve_source(Some(&bad), dir.path()).err().unwrap()
    );
    assert!(err.contains("bad.pak"), "{err}");
}
