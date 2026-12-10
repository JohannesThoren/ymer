//! E-5: `GameRuntime::render_image` draws the whole frame (world sprites plus the module's UI)
//! with the software renderer: no window, no GPU. WAT modules; honours `game.ron`'s
//! `clear_color`, `texture_filter` and `ui_font` (E-4).

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_runtime::game_runtime::GameRuntime;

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
        let mut out: Vec<String> = self
            .0
            .keys()
            .filter(|k| k.starts_with(prefix) && k.ends_with(extension))
            .cloned()
            .collect();
        out.sort();
        out
    }
}

const DESC: &str = r#"{"components":[],"systems":[]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A module without systems whose `ymer_ui` returns `tree` (empty: no UI).
fn module(tree: &str) -> Vec<u8> {
    let ui = if tree.is_empty() {
        "(i64.const 0)".to_string()
    } else {
        format!(
            "(i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {}))",
            tree.len()
        )
    };
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json}")
  (data (i32.const 2048) "{blob}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64) (i64.const 0))
  (func (export "ymer_ui") (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    {ui}))"#,
        json = esc(DESC.as_bytes()),
        blob = esc(tree.as_bytes()),
        jlen = DESC.len(),
    )
    .into_bytes()
}

/// An orthographic camera 10 units high at z=10, and a 4x4 sprite at the origin.
fn scene(texture: &str, color: &str) -> String {
    format!(
        r#"Scene(entities: [
  SceneEntity(id: 1, components: {{
    "Camera": (fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0, orthographic: true, ortho_height: 10.0),
    "Transform": (translation: (0.0, 0.0, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
  }}),
  SceneEntity(id: 2, components: {{
    "Sprite": (texture: "{texture}", size: (4.0, 4.0), color: {color}),
    "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
  }}),
])"#
    )
}

const WHITE: &str = "(r: 1.0, g: 1.0, b: 1.0, a: 1.0)";

fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    ymer_runtime::screenshot::encode_png(w, h, rgba).unwrap()
}

fn runtime(extra_manifest: &str, scene: &str, ui: &str, files: &[(&str, Vec<u8>)]) -> GameRuntime {
    let mut map = HashMap::new();
    map.insert(
        "game.ron".to_string(),
        format!(
            r#"GameManifest(format: 1, name: "Bild", module: "game.wasm",
                start_scene: "scenes/main.scene", {extra_manifest})"#
        )
        .into_bytes(),
    );
    map.insert("scenes/main.scene".to_string(), scene.as_bytes().to_vec());
    map.insert("game.wasm".to_string(), module(ui));
    for (name, bytes) in files {
        map.insert(name.to_string(), bytes.clone());
    }
    let mut rt = GameRuntime::load(Arc::new(MemSource(map))).unwrap();
    rt.step(0.016).unwrap();
    rt
}

fn px(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    img.get_pixel(x, y).0
}

#[test]
fn image_has_the_requested_size_and_the_manifest_clear_color() {
    let mut rt = runtime(
        "clear_color: (r: 1.0, g: 0.0, b: 0.0, a: 1.0)",
        "(entities: [])",
        "",
        &[],
    );
    let img = rt.render_image(80, 60);
    assert_eq!(img.dimensions(), (80, 60));
    assert_eq!(px(&img, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&img, 79, 59), [255, 0, 0, 255]);
}

#[test]
fn a_textured_sprite_from_the_game_package_is_drawn_through_the_camera() {
    // A 1x1 green texture on a white sprite: the centre is green, the corner is background.
    let green = png(1, 1, &[0, 255, 0, 255]);
    let mut rt = runtime(
        "clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0)",
        &scene("textures/green.png", WHITE),
        "",
        &[("textures/green.png", green)],
    );
    let img = rt.render_image(100, 100);
    let centre = px(&img, 50, 50);
    assert!(
        centre[1] > 100 && centre[0] < 30 && centre[2] < 30,
        "{centre:?}"
    );
    assert_eq!(px(&img, 2, 2), [0, 0, 0, 255]);
    // 4 of 10 units high: the sprite covers about 40 px around the centre.
    assert_ne!(px(&img, 50, 32), [0, 0, 0, 255]);
    assert_eq!(px(&img, 50, 25), [0, 0, 0, 255]);
}

#[test]
fn a_sprite_is_drawn_at_its_texture_colour_not_darkened_by_the_sun() {
    // E-32: flat 2D sprites are unlit, so a known texel comes back exactly (Nearest is the
    // headless default, and the sRGB round trip is lossless for 8-bit values).
    let texel = [200, 120, 40, 255];
    let mut rt = runtime(
        "clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0)",
        &scene("t/texel.png", WHITE),
        "",
        &[("t/texel.png", png(1, 1, &texel))],
    );
    let img = rt.render_image(100, 100);
    assert_eq!(px(&img, 50, 50), texel);

    // A white sprite without texture is white.
    let mut rt = runtime(
        "clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0)",
        &scene("", WHITE),
        "",
        &[],
    );
    assert_eq!(px(&rt.render_image(100, 100), 50, 50), [255, 255, 255, 255]);
}

#[test]
fn texture_filter_from_the_manifest_is_honoured() {
    // A 2x1 black/white texture stretched over the sprite: Nearest keeps two flat halves,
    // Linear gives a gradient in between.
    let bw = png(2, 1, &[0, 0, 0, 255, 255, 255, 255, 255]);
    let count_between = |filter: &str| {
        let mut rt = runtime(
            &format!("texture_filter: {filter}"),
            &scene("t/bw.png", WHITE),
            "",
            &[("t/bw.png", bw.clone())],
        );
        let img = rt.render_image(100, 100);
        // Distinct shades across the sprite's middle row, inside its 40 px.
        let mut shades: Vec<u8> = (34..66).map(|x| px(&img, x, 50)[0]).collect();
        shades.sort();
        shades.dedup();
        shades.len()
    };
    let nearest = count_between("Nearest");
    let linear = count_between("Linear");
    assert_eq!(nearest, 2, "nearest: two flat halves");
    assert!(linear >= 10, "linear had {linear} shades");
}

const PANEL: &str = r##"{"nodes":[
  {"kind":"panel","id":"p","anchor":"top_left","size":[40,30],"background":"#0000ffff"}]}"##;

#[test]
fn the_module_ui_is_drawn_over_the_world() {
    let mut rt = runtime(
        "clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0)",
        "(entities: [])",
        PANEL,
        &[],
    );
    assert!(rt.ui_document().is_some());
    let img = rt.render_image(100, 80);
    assert_eq!(px(&img, 10, 10), [0, 0, 255, 255], "panel at the top left");
    assert_eq!(px(&img, 60, 60), [0, 0, 0, 255], "background elsewhere");
}

/// Number of lit pixels in the label's area: text is drawn with the glyph atlas.
fn label_ink(rt: &mut GameRuntime) -> (usize, Vec<u8>) {
    let img = rt.render_image(200, 60);
    let mut lit = 0;
    let mut bytes = Vec::new();
    for y in 0..40 {
        for x in 0..200 {
            let p = px(&img, x, y);
            bytes.extend_from_slice(&p);
            if p[0] > 128 {
                lit += 1;
            }
        }
    }
    (lit, bytes)
}

const LABEL: &str = r##"{"nodes":[
  {"kind":"label","id":"l","text":"Åsa öl","anchor":"top_left","font_size":28,"color":"#ffffffff"}]}"##;

#[test]
fn text_is_drawn_with_the_ui_font_from_the_manifest() {
    let black = "clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0)";
    let (default_ink, default_pixels) =
        label_ink(&mut runtime(black, "(entities: [])", LABEL, &[]));
    assert!(
        default_ink > 40,
        "text is visible: {default_ink} lit pixels"
    );

    let mono = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/DejaVuSansMono.ttf"
    ))
    .unwrap();
    let (mono_ink, mono_pixels) = label_ink(&mut runtime(
        &format!(r#"{black}, ui_font: Some("fonts/mono.ttf")"#),
        "(entities: [])",
        LABEL,
        &[("fonts/mono.ttf", mono)],
    ));
    assert!(mono_ink > 40, "text is visible: {mono_ink} lit pixels");
    assert_ne!(
        default_pixels, mono_pixels,
        "a different font draws different glyphs"
    );
}

#[test]
fn render_image_does_not_change_the_game() {
    let mut rt = runtime("", &scene("", WHITE), PANEL, &[]);
    let a = rt.render_image(64, 48);
    let b = rt.render_image(64, 48);
    assert_eq!(a, b);
    rt.step(0.016).unwrap();
    assert!(rt.pending_ui_clicks().is_empty());
}
