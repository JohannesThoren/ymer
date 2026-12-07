use ymer_runtime::manifest::{GameManifest, MANIFEST_FILE};

const SAMPLE: &str = r#"GameManifest(
    format: 1,
    name: "Example",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

#[test]
fn parses_a_manifest() {
    let m = GameManifest::from_ron(SAMPLE).unwrap();
    assert_eq!(m.name, "Example");
    assert_eq!(m.module, "game.wasm");
    assert_eq!(m.start_scene, "scenes/main.scene");
}

#[test]
fn round_trips_through_ron() {
    let m = GameManifest::from_ron(SAMPLE).unwrap();
    let again = GameManifest::from_ron(&m.to_ron().unwrap()).unwrap();
    assert_eq!(m, again);
}

#[test]
fn refuses_an_unknown_future_format_with_a_clear_message() {
    let err = GameManifest::from_ron(&SAMPLE.replace("format: 1", "format: 2")).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("format 2"), "{text}");
    assert!(text.contains(MANIFEST_FILE), "{text}");
}

#[test]
fn refuses_empty_name_or_module() {
    assert!(GameManifest::from_ron(&SAMPLE.replace("\"Example\"", "\"\"")).is_err());
    assert!(GameManifest::from_ron(&SAMPLE.replace("\"game.wasm\"", "\"\"")).is_err());
}

#[test]
fn reports_malformed_ron_with_the_file_name() {
    let err = GameManifest::from_ron("not ron").unwrap_err();
    assert!(err.to_string().contains(MANIFEST_FILE));
}
