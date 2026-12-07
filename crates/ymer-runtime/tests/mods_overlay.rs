//! Mods som ett lager ovanpå spelets filer: skuggning, ordning, avvisning och skydd.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_mod::ModPack;
use ymer_pak::PakWriter;
use ymer_runtime::mods::{OverlayAssets, load_mods, load_mods_with, protected_paths, scan_mods};
use ymer_runtime::runner::{apply_mods, resolve_source};

struct Mem(HashMap<String, Vec<u8>>);

impl Mem {
    fn source(files: &[(&str, &str)]) -> Arc<dyn AssetSource> {
        Arc::new(Mem(files
            .iter()
            .map(|(p, c)| (p.to_string(), c.as_bytes().to_vec()))
            .collect()))
    }
}

impl AssetSource for Mem {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }
    fn list(&self, prefix: &str, ext: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .0
            .keys()
            .filter(|n| n.starts_with(prefix))
            .filter(|n| ext.is_empty() || n.ends_with(&format!(".{ext}")))
            .cloned()
            .collect();
        v.sort();
        v
    }
}

fn manifest(id: &str, extra: &str) -> Vec<u8> {
    format!(r#"{{"id":"{id}","version":"1.0.0","api":1,"name":"{id}"{extra}}}"#).into_bytes()
}

fn pack(id: &str, extra: &str, files: &[(&str, &str)]) -> ModPack {
    let mut v = vec![("mod.json".to_string(), manifest(id, extra))];
    v.extend(
        files
            .iter()
            .map(|(p, c)| (p.to_string(), c.as_bytes().to_vec())),
    );
    ModPack::from_files(v).unwrap()
}

fn write_pak(path: &Path, id: &str, extra: &str, files: &[(&str, &str)]) {
    pack(id, extra, files).to_pak_file(path).unwrap();
}

#[test]
fn mod_file_shadows_base_file() {
    let base = Mem::source(&[("data/a.ron", "base"), ("data/b.ron", "base")]);
    let o = OverlayAssets::new(base, vec![pack("m", "", &[("data/a.ron", "mod")])], &[]);
    assert_eq!(o.read("data/a.ron").unwrap(), b"mod");
    assert_eq!(o.read("data/b.ron").unwrap(), b"base");
    assert!(o.exists("data/a.ron"));
    assert!(o.read("data/none.ron").is_err());
}

#[test]
fn later_mod_id_wins_regardless_of_input_order() {
    let build = |order: [&str; 2]| {
        let base = Mem::source(&[("x.txt", "base")]);
        let mods = order
            .iter()
            .map(|id| pack(id, "", &[("x.txt", id)]))
            .collect();
        OverlayAssets::new(base, mods, &[])
    };
    assert_eq!(build(["a", "b"]).read("x.txt").unwrap(), b"b");
    assert_eq!(build(["b", "a"]).read("x.txt").unwrap(), b"b");
}

#[test]
fn list_merges_names_without_duplicates() {
    let base = Mem::source(&[("d/a.ron", "1"), ("d/b.ron", "1"), ("d/c.txt", "1")]);
    let o = OverlayAssets::new(
        base,
        vec![pack(
            "m",
            "",
            &[("d/b.ron", "2"), ("d/z.ron", "2"), ("e/q.ron", "2")],
        )],
        &[],
    );
    assert_eq!(o.list("d/", "ron"), vec!["d/a.ron", "d/b.ron", "d/z.ron"]);
    assert_eq!(o.list("", "ron").len(), 4);
}

#[test]
fn mod_json_is_metadata_not_a_game_file() {
    let base = Mem::source(&[("a.txt", "1")]);
    let o = OverlayAssets::new(base, vec![pack("m", "", &[])], &[]);
    assert!(!o.exists("mod.json"));
    assert!(o.list("", "json").is_empty());
}

#[test]
fn protected_files_cannot_be_shadowed() {
    let base = Mem::source(&[("game.ron", "real"), ("game.wasm", "real-wasm")]);
    let mods = vec![pack(
        "m",
        "",
        &[
            ("game.ron", "evil"),
            ("game.wasm", "evil"),
            ("ok.txt", "fine"),
        ],
    )];
    let protected = vec!["game.ron".to_string(), "game.wasm".to_string()];
    let o = OverlayAssets::new(base, mods, &protected);
    assert_eq!(o.read("game.ron").unwrap(), b"real");
    assert_eq!(o.read("game.wasm").unwrap(), b"real-wasm");
    assert_eq!(o.read("ok.txt").unwrap(), b"fine");
    assert_eq!(o.list("", "ron"), vec!["game.ron"]);
}

#[test]
fn protected_paths_are_the_manifest_and_the_module() {
    let m = ymer_runtime::manifest::GameManifest {
        format: 1,
        name: "G".into(),
        module: "bin/g.wasm".into(),
        start_scene: "s".into(),
    };
    let p = protected_paths(&m);
    assert!(p.contains(&"game.ron".to_string()));
    assert!(p.contains(&"bin/g.wasm".to_string()));
}

#[test]
fn wrong_game_mod_is_rejected_with_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    write_pak(&dir.path().join("a.pak"), "a", r#","game":"Other""#, &[]);
    write_pak(&dir.path().join("b.pak"), "b", r#","game":"Mine""#, &[]);
    write_pak(&dir.path().join("c.pak"), "c", "", &[]);
    let scan = scan_mods(dir.path(), "Mine", "1.0.0");
    let ids: Vec<_> = scan.packs.iter().map(|p| p.manifest.id.as_str()).collect();
    assert_eq!(ids, ["b", "c"]);
    assert_eq!(scan.problems.len(), 1);
    let (path, msg) = &scan.problems[0];
    assert!(path.ends_with("a.pak"));
    assert!(msg.contains("Other") && msg.contains("Mine"), "{msg}");
}

#[test]
fn min_engine_version_is_checked_by_simple_semver() {
    let dir = tempfile::tempdir().unwrap();
    write_pak(
        &dir.path().join("old.pak"),
        "old",
        r#","ymer":"0.1.0""#,
        &[],
    );
    write_pak(
        &dir.path().join("same.pak"),
        "same",
        r#","ymer":"0.2.0""#,
        &[],
    );
    write_pak(
        &dir.path().join("new.pak"),
        "new",
        r#","ymer":"0.10.0""#,
        &[],
    );
    write_pak(
        &dir.path().join("major.pak"),
        "major",
        r#","ymer":"1""#,
        &[],
    );
    let scan = scan_mods(dir.path(), "G", "0.2.0");
    let ids: Vec<_> = scan.packs.iter().map(|p| p.manifest.id.as_str()).collect();
    assert_eq!(ids, ["old", "same"]);
    assert_eq!(scan.problems.len(), 2);
    assert!(scan.problems.iter().all(|(_, m)| m.contains("0.2.0")));
}

#[test]
fn unparsable_ymer_version_is_a_bad_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = PakWriter::new();
    w.add("mod.json", manifest("x", r#","ymer":"banan""#));
    w.write(&dir.path().join("x.pak")).unwrap();
    let scan = scan_mods(dir.path(), "G", "0.2.0");
    assert!(scan.packs.is_empty());
    assert_eq!(scan.problems.len(), 1);
}

#[test]
fn empty_or_missing_mods_dir_gives_no_mods() {
    let dir = tempfile::tempdir().unwrap();
    assert!(load_mods(dir.path(), "G").is_empty()); // ingen mods/-mapp
    std::fs::create_dir(dir.path().join("mods")).unwrap();
    assert!(load_mods(dir.path(), "G").is_empty());
    let scan = scan_mods(&dir.path().join("mods"), "G", "1.0.0");
    assert!(scan.packs.is_empty() && scan.problems.is_empty());
}

#[test]
fn corrupt_pak_is_skipped_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("broken.pak"), b"not a pak at all").unwrap();
    write_pak(&dir.path().join("good.pak"), "good", "", &[("x.txt", "1")]);
    let scan = scan_mods(dir.path(), "G", "1.0.0");
    assert_eq!(scan.packs.len(), 1);
    assert_eq!(scan.problems.len(), 1);
    assert!(scan.problems[0].0.ends_with("broken.pak"));
    // Lastaren loggar och fortsätter.
    assert_eq!(load_mods_with(dir.path(), "G", "1.0.0").len(), 1);
}

#[test]
fn directory_mods_and_other_files_in_mods_dir() {
    let dir = tempfile::tempdir().unwrap();
    let m = dir.path().join("folder-mod");
    std::fs::create_dir_all(m.join("data")).unwrap();
    std::fs::write(m.join("mod.json"), manifest("folder", "")).unwrap();
    std::fs::write(m.join("data/a.ron"), "from folder").unwrap();
    std::fs::write(dir.path().join("readme.txt"), "ignored").unwrap();
    std::fs::create_dir(dir.path().join("not-a-mod")).unwrap(); // saknar mod.json
    write_pak(&dir.path().join("z.pak"), "zz", "", &[]);
    let scan = scan_mods(dir.path(), "G", "1.0.0");
    let ids: Vec<_> = scan.packs.iter().map(|p| p.manifest.id.as_str()).collect();
    assert_eq!(ids, ["folder", "zz"]);
    assert_eq!(scan.problems.len(), 1); // mappen utan mod.json
}

#[test]
fn duplicate_mod_id_keeps_the_first_and_reports_the_second() {
    let dir = tempfile::tempdir().unwrap();
    write_pak(&dir.path().join("a.pak"), "same", "", &[("x.txt", "a")]);
    write_pak(&dir.path().join("b.pak"), "same", "", &[("x.txt", "b")]);
    let scan = scan_mods(dir.path(), "G", "1.0.0");
    assert_eq!(scan.packs.len(), 1);
    assert_eq!(scan.problems.len(), 1);
}

// ------------------------------------------------------ runner-kopplingen

fn game_dir(dir: &Path) {
    std::fs::write(
        dir.join("game.ron"),
        r#"(format: 1, name: "Mine", module: "game.wasm", start_scene: "main")"#,
    )
    .unwrap();
    std::fs::write(dir.join("game.wasm"), "wasm").unwrap();
    std::fs::write(dir.join("hello.txt"), "base").unwrap();
}

#[test]
fn apply_mods_wires_exe_dir_mods_over_the_game() {
    let game = tempfile::tempdir().unwrap();
    game_dir(game.path());
    let exe = tempfile::tempdir().unwrap();
    std::fs::create_dir(exe.path().join("mods")).unwrap();
    write_pak(
        &exe.path().join("mods/m.pak"),
        "m",
        r#","game":"Mine""#,
        &[
            ("hello.txt", "mod"),
            ("game.wasm", "evil"),
            ("game.ron", "evil"),
        ],
    );
    write_pak(
        &exe.path().join("mods/other.pak"),
        "other",
        r#","game":"X""#,
        &[("hello.txt", "x")],
    );

    let (base, _) = resolve_source(Some(game.path()), exe.path()).unwrap();
    let (src, loaded) = apply_mods(base.clone(), exe.path(), false).unwrap();
    assert_eq!(loaded, ["m"]);
    assert_eq!(src.read("hello.txt").unwrap(), b"mod");
    assert_eq!(src.read("game.wasm").unwrap(), b"wasm");
    assert!(src.read_to_string("game.ron").unwrap().contains("Mine"));

    // --no-mods
    let (src, loaded) = apply_mods(base, exe.path(), true).unwrap();
    assert!(loaded.is_empty());
    assert_eq!(src.read("hello.txt").unwrap(), b"base");
}
