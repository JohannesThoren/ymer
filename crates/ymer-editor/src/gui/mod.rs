//! The graphical editor, first slice: a pure state model, a UI document built
//! from it with `ymer-ui`, and a software renderer that writes the result to a
//! PNG without a window or a GPU.

mod code;
mod edit;
mod render;
mod state;
mod ui;
mod viewport;

pub use render::{DEFAULT_FONT, render_gui, render_image, render_png};
pub use code::{SystemMatch, component_is_used, describe_system, systems_for_entity, systems_needing_one};
pub use edit::{EditKind, EditWidget, InspectorItem};
pub use viewport::{Bounds, Pickable, pick, sprite_corners, view_to_world, world_to_view};
pub use state::{EditorState, RUNNER_NAME, EntityInfo, InspectorRow, PlayState};
pub use ui::{EditorGui, build_document};
