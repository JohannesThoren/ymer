//! The graphical editor, first slice: a pure state model, a UI document built
//! from it with `ymer-ui`, and a software renderer that writes the result to a
//! PNG without a window or a GPU.

mod render;
mod state;
mod ui;

pub use render::{DEFAULT_FONT, render_image, render_png};
pub use state::{EditorState, EntityInfo, InspectorRow, PlayState};
pub use ui::{EditorGui, build_document};
