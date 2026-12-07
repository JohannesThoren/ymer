//! Renders the GUI editor to PNG files without a window.
//!
//!     cargo run -p ymer-editor --example editor_shot -- /tmp/editor-shots [project] [game.wasm]
//!
//! With a prebuilt game module (third argument, or the sandbox build in
//! `/tmp/sandbox-target-editor`) it also writes `editor_play0.png` (just after
//! pressing Play) and `editor_play60.png` (after 60 steps of 1/60 s), and
//! `editor_code.png` / `editor_code_added.png` (the inspector's Code section,
//! before and after adding a component that makes a system apply).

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

    edit_shot(&root, &out)?;

    let wasm = args.next().map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from("/tmp/sandbox-target-editor/wasm32-unknown-unknown/release/sandbox.wasm")
    });
    if wasm.is_file() {
        code_shots(&root, &wasm, &out)?;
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

/// `editor_edit.png`: an edited translation, an added entity and a selection
/// made by clicking in the viewport. Nothing is saved.
fn edit_shot(root: &std::path::Path, out: &std::path::Path) -> Result<()> {
    use ymer_ui::{MonospaceMetrics, Vec2};

    let mut gui = EditorGui::new(EditorState::open(Project::open(root)?)?);
    let (metrics, size) = (MonospaceMetrics::default(), Vec2::new(1280.0, 720.0));
    gui.select(0);
    let state = gui.state_mut();
    state
        .set_field(0, "Transform", "translation", "1.5, -1, 0")
        .map_err(anyhow::Error::msg)?;
    let added = state.add_entity().map_err(anyhow::Error::msg)?;
    state
        .set_field(added, "Name", "value", "New entity")
        .map_err(anyhow::Error::msg)?;
    gui.rebuild();
    // Select the marker (entity 2) by clicking its sprite.
    let view = gui.rect_of("viewport_view", size, &metrics).expect("viewport");
    let (w, h) = (view.width.round() as u32, view.height.round() as u32);
    let (x, y) = gui.state_mut().entity_pixel(2, w, h).expect("sprite");
    gui.click_at(Vec2::new(view.x.round() + x, view.y.round() + y), size, &metrics);
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_edit.png");
    image.save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}

/// `editor_code.png`: the Walker with the Code section. `editor_code_added.png`:
/// the Marker after giving it `Velocity`, which makes `movement` run on it.
/// Nothing is saved.
fn code_shots(root: &std::path::Path, wasm: &std::path::Path, out: &std::path::Path) -> Result<()> {
    let mut state = EditorState::open(Project::open(root)?)?.with_module_override(wasm);
    state.reload_module();
    println!("{}", state.status());
    let mut gui = EditorGui::new(state);
    gui.select(0);
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_code.png");
    image.save(&path)?;
    println!("wrote {}", path.display());

    let mut state = EditorState::open(Project::open(root)?)?.with_module_override(wasm);
    state.reload_module();
    let mut gui = EditorGui::new(state);
    gui.select(2);
    gui.state_mut().add_component(2, "Velocity").map_err(anyhow::Error::msg)?;
    gui.rebuild();
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_code_added.png");
    image.save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}
