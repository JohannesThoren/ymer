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

// --- E-4: presentation -------------------------------------------------------------

use ymer_runtime::manifest::{TextureFilter, WindowSettings};

#[test]
fn presentation_fields_default_when_missing() {
    let m = GameManifest::from_ron(SAMPLE).unwrap();
    assert_eq!(
        m.window,
        WindowSettings {
            title: String::new(),
            width: 1280,
            height: 720,
            resizable: true,
        }
    );
    // An empty title means the game's name.
    assert_eq!(m.window_title(), "Example");
    assert_eq!(m.texture_filter, TextureFilter::Linear);
    assert_eq!(
        m.clear_color,
        ymer_render::RenderList::default().clear_color,
        "the default clear colour is the renderer's"
    );
    assert_eq!(m.ui_font, None);
}

const PRESENTATION: &str = r#"GameManifest(
    format: 1,
    name: "Askr",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
    window: (title: "Askr – dödens sal", width: 960, height: 540, resizable: false),
    texture_filter: Nearest,
    clear_color: (r: 0.1, g: 0.2, b: 0.3, a: 1.0),
    ui_font: Some("fonts/runic.ttf"),
)"#;

#[test]
fn presentation_fields_parse() {
    let m = GameManifest::from_ron(PRESENTATION).unwrap();
    assert_eq!(m.window.title, "Askr – dödens sal");
    assert_eq!(m.window_title(), "Askr – dödens sal");
    assert_eq!((m.window.width, m.window.height), (960, 540));
    assert!(!m.window.resizable);
    assert_eq!(m.texture_filter, TextureFilter::Nearest);
    assert_eq!(m.clear_color, ymer_core::Color::rgba(0.1, 0.2, 0.3, 1.0));
    assert_eq!(m.ui_font.as_deref(), Some("fonts/runic.ttf"));
    let again = GameManifest::from_ron(&m.to_ron().unwrap()).unwrap();
    assert_eq!(m, again);
}

#[test]
fn window_fields_are_optional_one_by_one() {
    let text = SAMPLE.replace("start_scene", "window: (height: 600),\n    start_scene");
    let m = GameManifest::from_ron(&text).unwrap();
    assert_eq!((m.window.width, m.window.height), (1280, 600));
    assert!(m.window.resizable);
}

#[test]
fn defaults_are_not_written_back() {
    // A manifest without presentation keeps its old form, so older runners still read it.
    let text = GameManifest::from_ron(SAMPLE).unwrap().to_ron().unwrap();
    for field in ["window", "texture_filter", "clear_color", "ui_font"] {
        assert!(!text.contains(field), "{field} in {text}");
    }
}

#[test]
fn unknown_fields_are_errors() {
    let text = SAMPLE.replace("start_scene", "fullscreen: true,\n    start_scene");
    let err = GameManifest::from_ron(&text).unwrap_err().to_string();
    assert!(err.contains("fullscreen"), "{err}");
    let text = SAMPLE.replace("start_scene", "window: (vsync: true),\n    start_scene");
    let err = GameManifest::from_ron(&text).unwrap_err().to_string();
    assert!(err.contains("vsync"), "{err}");
}

#[test]
fn zero_window_size_or_empty_font_is_refused() {
    let zero = SAMPLE.replace("start_scene", "window: (width: 0),\n    start_scene");
    let err = GameManifest::from_ron(&zero).unwrap_err().to_string();
    assert!(err.contains("width"), "{err}");
    let font = SAMPLE.replace("start_scene", "ui_font: Some(\" \"),\n    start_scene");
    let err = GameManifest::from_ron(&font).unwrap_err().to_string();
    assert!(err.contains("ui_font"), "{err}");
}

#[test]
fn format_stays_one() {
    assert_eq!(ymer_runtime::manifest::SUPPORTED_FORMAT, 1);
    assert!(GameManifest::from_ron(PRESENTATION).unwrap().format == 1);
}

#[test]
fn net_schemes_default_to_none_and_are_not_written_back() {
    let m = GameManifest::from_ron(SAMPLE).unwrap();
    assert!(m.net.is_empty(), "no network unless the game asks for it");
    assert!(!m.allows_scheme("ws"));
    assert!(!m.to_ron().unwrap().contains("net"));
    assert!(GameManifest::new("a", "b.wasm", "c.scene").net.is_empty());
}

#[test]
fn net_schemes_parse_and_round_trip() {
    let text = SAMPLE.replace(
        "start_scene",
        "net: [\"ws\", \"wss\", \"https\"],\n    start_scene",
    );
    let m = GameManifest::from_ron(&text).unwrap();
    assert_eq!(m.net, ["ws", "wss", "https"]);
    assert!(m.allows_scheme("ws") && m.allows_scheme("WSS") && m.allows_scheme("https"));
    assert!(!m.allows_scheme("http"));
    assert_eq!(GameManifest::from_ron(&m.to_ron().unwrap()).unwrap(), m);
}

#[test]
fn unknown_net_schemes_are_refused() {
    for bad in ["\"ftp\"", "\"WS\"", "\"\""] {
        let text = SAMPLE.replace("start_scene", &format!("net: [{bad}],\n    start_scene"));
        let err = GameManifest::from_ron(&text).unwrap_err().to_string();
        assert!(err.contains("net"), "{bad}: {err}");
    }
}
