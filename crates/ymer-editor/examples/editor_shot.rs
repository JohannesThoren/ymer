//! Renders the GUI editor to PNG files without a window.
//!
//!     cargo run -p ymer-editor --example editor_shot -- /tmp/editor-shots [project] [game.wasm]
//!
//! With a prebuilt game module (third argument, or the sandbox build in
//! `/tmp/sandbox-target-editor`) it also writes `editor_play0.png` (just after
//! pressing Play) and `editor_play60.png` (after 60 steps of 1/60 s).

use std::path::PathBuf;

use anyhow::Result;
use ymer_editor::gui::{EditorGui, EditorState, render_gui, render_png};
use ymer_editor::project::Project;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "editor-shots".to_string()));
    let root = args.next().map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox")
    });
    std::fs::create_dir_all(&out)?;

    let mut state = EditorState::open(Project::open(&root)?)?;
    state.select(0);
    let path = out.join("editor.png");
    render_png(state, 1280, 720, &path)?;
    println!("wrote {}", path.display());

    // A second shot with the entity that has the most components.
    let mut state = EditorState::open(Project::open(&root)?)?;
    state.select(1);
    let path = out.join("editor_entity1.png");
    render_png(state, 1280, 720, &path)?;
    println!("wrote {}", path.display());

    let wasm = args.next().map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from("/tmp/sandbox-target-editor/wasm32-unknown-unknown/release/sandbox.wasm")
    });
    if wasm.is_file() {
        let state = EditorState::open(Project::open(&root)?)?.with_module_override(&wasm);
        let mut gui = EditorGui::new(state);
        gui.select(0);
        gui.state_mut().play();
        let (next, image) = render_gui(gui, 1280, 720)?;
        gui = next;
        let path = out.join("editor_play0.png");
        image.save(&path)?;
        println!("wrote {}", path.display());

        for _ in 0..60 {
            gui.state_mut().step(1.0 / 60.0);
        }
        gui.rebuild();
        let (_, image) = render_gui(gui, 1280, 720)?;
        let path = out.join("editor_play60.png");
        image.save(&path)?;
        println!("wrote {}", path.display());
    } else {
        println!("no game module at {}; skipping the play shots", wasm.display());
    }
    Ok(())
}
