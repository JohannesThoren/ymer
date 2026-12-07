//! Renders the GUI editor to PNG files without a window.
//!
//!     cargo run -p ymer-editor --example editor_shot -- /tmp/editor-shots [project]

use std::path::PathBuf;

use anyhow::Result;
use ymer_editor::gui::{EditorState, render_png};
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
    Ok(())
}
