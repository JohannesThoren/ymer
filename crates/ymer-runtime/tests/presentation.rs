//! E-4: the presentation fields of `game.ron` reach the window and renderer settings.
//! Pure functions; no window, no GPU.

use std::collections::HashMap;

use ymer_core::{AssetSource, Color};
use ymer_runtime::AppConfig;
use ymer_runtime::manifest::GameManifest;
use ymer_runtime::presentation::{DEFAULT_FONT, ui_font_bytes};

#[derive(Default)]
struct MemSource(HashMap<String, Vec<u8>>);

impl AssetSource for MemSource {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0
            .keys()
            .filter(|k| k.starts_with(prefix) && k.ends_with(extension))
            .cloned()
            .collect()
    }
}

fn manifest(extra: &str) -> GameManifest {
    GameManifest::from_ron(&format!(
        r#"GameManifest(format: 1, name: "Spel", module: "game.wasm", start_scene: "s.scene", {extra})"#
    ))
    .unwrap()
}

#[test]
fn app_config_follows_the_manifest() {
    let m = manifest(
        r#"window: (title: "Fönster", width: 640, height: 360, resizable: false),
           texture_filter: Nearest, clear_color: (r: 0.5, g: 0.25, b: 0.0, a: 1.0)"#,
    );
    let config = AppConfig::for_game(&m);
    assert_eq!(config.title, "Fönster");
    assert_eq!((config.width, config.height), (640, 360));
    assert!(!config.resizable);
    assert_eq!(config.texture_filter, ymer_render::TextureFilter::Nearest);
    assert_eq!(config.clear_color, Some(Color::rgba(0.5, 0.25, 0.0, 1.0)));
}

#[test]
fn app_config_defaults_match_the_old_runner() {
    let config = AppConfig::for_game(&manifest(""));
    assert_eq!(config.title, "Spel", "an empty title is the game's name");
    assert_eq!((config.width, config.height), (1280, 720));
    assert!(config.resizable);
    assert_eq!(config.texture_filter, ymer_render::TextureFilter::Linear);
    assert_eq!(
        config.clear_color,
        Some(ymer_render::RenderList::default().clear_color)
    );
    // An app without a game keeps the renderer's own settings.
    let plain = AppConfig::default();
    assert!(plain.resizable);
    assert_eq!(plain.clear_color, None);
}

fn dejavu_mono() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/DejaVuSansMono.ttf"
    ))
    .unwrap()
}

#[test]
fn ui_font_is_read_from_the_game_package() {
    let mono = dejavu_mono();
    let mut files = HashMap::new();
    files.insert("fonts/mono.ttf".to_string(), mono.clone());
    let source = MemSource(files);
    let font = ui_font_bytes(&manifest(r#"ui_font: Some("fonts/mono.ttf")"#), &source);
    assert_eq!(font, mono);
}

#[test]
fn without_ui_font_the_engine_font_is_used() {
    let font = ui_font_bytes(&manifest(""), &MemSource::default());
    assert_eq!(font, DEFAULT_FONT);
}

#[test]
fn a_missing_or_broken_ui_font_falls_back_to_the_engine_font() {
    let mut files = HashMap::new();
    files.insert("fonts/broken.ttf".to_string(), b"not a font".to_vec());
    let source = MemSource(files);
    let missing = ui_font_bytes(&manifest(r#"ui_font: Some("fonts/none.ttf")"#), &source);
    assert_eq!(missing, DEFAULT_FONT);
    let broken = ui_font_bytes(&manifest(r#"ui_font: Some("fonts/broken.ttf")"#), &source);
    assert_eq!(broken, DEFAULT_FONT);
}
