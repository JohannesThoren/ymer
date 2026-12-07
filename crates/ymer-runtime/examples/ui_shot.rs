//! Headless proof of module UI: loads the sandbox module, steps a few frames, clicks the HUD's
//! "Reset" button through the real layout and hit-test, steps again and writes a PNG.
//!
//!     CARGO_TARGET_DIR=/tmp/sandbox-target-ui cargo build --release \
//!         --target wasm32-unknown-unknown --manifest-path examples/sandbox/Cargo.toml
//!     cargo run -p ymer-runtime --example ui_shot -- [sandbox.wasm] [out.png]
//!
//! Layout, hit-testing and the draw list are the game's own (`run_ui_frame`); only the last
//! step, colouring pixels, is the ymer-ui example software canvas instead of the GPU.

#[path = "../../ymer-ui/examples/common/canvas.rs"]
mod canvas;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bevy_ecs::prelude::World;
use ymer_core::AssetSource;
use ymer_runtime::doc_host::run_ui_frame;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_ui::FontAtlas;
use ymer_ui::prelude::*;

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

const GAME_RON: &str = r#"GameManifest(
    format: 1,
    name: "Sandbox",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

const W: u32 = 640;
const H: u32 = 360;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let wasm = args.first().map_or_else(
        || PathBuf::from("/tmp/sandbox-target-ui/wasm32-unknown-unknown/release/sandbox.wasm"),
        PathBuf::from,
    );
    let out = args
        .get(1)
        .map_or("/tmp/ui-shots/sandbox_hud.png", String::as_str);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");

    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert(
        "scenes/main.scene".to_string(),
        std::fs::read(root.join("examples/sandbox/scenes/main.scene"))?,
    );
    files.insert("game.wasm".to_string(), std::fs::read(&wasm)?);
    let mut game = GameRuntime::load(Arc::new(MemSource(files)))?;
    game.set_ui_viewport([W as f32, H as f32]);

    let mut atlas = FontAtlas::from_font_bytes(
        std::fs::read(root.join("assets/fonts/DejaVuSans.ttf"))?,
        1024,
        1024,
    )?;
    let mut view = game.ui_view();
    let mut state = State::default();
    let mut world = World::new();
    let viewport = Rect::new(0.0, 0.0, W as f32, H as f32);

    // A few frames of half a second: the clock reads 2.5 s.
    for _ in 0..5 {
        game.step(0.5)?;
    }
    // Where is the button? Ask the real layout.
    let doc = game.ui_document().ok_or("the module shows no UI")?;
    let laid_out = layout(&doc, viewport, &atlas);
    let index = doc
        .root
        .walk()
        .position(|n| n.id == "reset")
        .ok_or("no reset button")?;
    let r = laid_out.nodes[index].rect;
    let at = Vec2::new(r.x + r.width / 2.0, r.y + r.height / 2.0);

    // Press and release on the button, then let the module see the click.
    let press = Pointer {
        position: at,
        down: true,
        pressed: true,
        ..Default::default()
    };
    let release = Pointer {
        position: at,
        released: true,
        ..Default::default()
    };
    run_ui_frame(&mut view, &mut state, &mut world, viewport, press, &atlas);
    run_ui_frame(&mut view, &mut state, &mut world, viewport, release, &atlas);
    assert_eq!(
        game.pending_ui_clicks(),
        ["reset"],
        "the click reached the view"
    );
    game.step(0.5)?;
    assert!(game.pending_ui_clicks().is_empty());

    // Draw the frame after the click, pointer resting off the button.
    let rest = Pointer {
        position: Vec2::new(W as f32 / 2.0, 40.0),
        ..Default::default()
    };
    let list = run_ui_frame(&mut view, &mut state, &mut world, viewport, rest, &atlas)
        .ok_or("nothing to draw")?;
    let mut canvas = canvas::Canvas::new(W, H, Color::rgb(0.09, 0.10, 0.13));
    canvas.run(&list, &mut atlas);
    if let Some(dir) = Path::new(out).parent() {
        std::fs::create_dir_all(dir)?;
    }
    canvas.save(out)?;
    println!("wrote {out}");
    Ok(())
}
