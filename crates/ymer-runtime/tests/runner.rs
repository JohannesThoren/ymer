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

// ------------------------------------------------------------ E-18: launch arguments

use std::ffi::OsString;
use ymer_runtime::launch::{LaunchArgs, RunnerArgs, parse_runner_args};

fn parse(args: &[&str]) -> anyhow::Result<RunnerArgs> {
    parse_runner_args(args.iter().map(OsString::from))
}

#[test]
fn runner_args_split_path_runner_flags_and_game_args() {
    let a = parse(&[
        "--level",
        "forest-2",
        "game/",
        "--fullscreen",
        "--name=Åsa",
        "--no-mods",
    ])
    .unwrap();
    assert_eq!(a.path.as_deref(), Some(Path::new("game/")));
    assert!(a.no_mods);
    assert!(!a.help);
    assert_eq!(a.launch.get("level"), Some("forest-2"));
    assert_eq!(
        a.launch.get("fullscreen"),
        Some(""),
        "a flag before another --key"
    );
    assert_eq!(a.launch.get("name"), Some("Åsa"));
    assert_eq!(
        a.launch.get("no-mods"),
        None,
        "the runner's own flag is not a game arg"
    );
    assert_eq!(a.launch.get("missing"), None);
}

#[test]
fn runner_args_last_value_wins_and_a_trailing_flag_is_empty() {
    let a = parse(&["--seed", "1", "--seed=2", "--debug"]).unwrap();
    assert_eq!(a.path, None);
    assert_eq!(a.launch.get("seed"), Some("2"));
    assert_eq!(a.launch.get("debug"), Some(""));
}

#[test]
fn runner_args_errors() {
    let err = parse(&["a", "b"]).unwrap_err().to_string();
    assert!(err.contains("too many"), "{err}");
    let err = parse(&["--bad key", "x"]).unwrap_err().to_string();
    assert!(err.contains("bad key"), "{err}");
    let err = parse(&["-x"]).unwrap_err().to_string();
    assert!(err.contains("-x"), "{err}");
    assert!(parse(&["--help"]).unwrap().help);
    assert!(parse(&["-h"]).unwrap().help);
}

#[test]
fn launch_args_from_a_query_string() {
    let a = LaunchArgs::from_query("?level=forest%2D2&name=%C3%85sa+B&flag&bad%20key=1");
    assert_eq!(a.get("level"), Some("forest-2"));
    assert_eq!(a.get("name"), Some("Åsa B"));
    assert_eq!(a.get("flag"), Some(""));
    assert_eq!(a.get("bad key"), None, "invalid keys are dropped");
    let mut b = LaunchArgs::default();
    b.set("x", "1").unwrap();
    assert!(b.set("-x", "1").is_err());
    assert_eq!(b.get("x"), Some("1"));
}
