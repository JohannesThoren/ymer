//! The graphical editor, first slice: a pure state model, a UI document built
//! from it with `ymer-ui`, and a software renderer that writes the result to a
//! PNG without a window or a GPU.

mod build;
mod code;
mod code_ui;
mod edit;
mod files;
mod highlight;
mod live;
mod play;
mod preview;
mod render;
mod scaffold;
mod source;
mod state;
mod ui;
mod viewport;

pub use build::{BuildOutcome, BuildRunner, CargoRunner, Diagnostic, Level, parse_cargo_json};
pub use code::{
    SystemMatch, component_is_used, describe_system, mod_systems_needing_one, systems_for_entity,
    systems_for_mod, systems_needing_one,
};
pub use code_ui::{CHAR_W, CODE_FONT_SIZE, CodeGrid, GUTTER_W, LINE_H, TEXT_PAD, token_color};
pub use edit::{EditKind, EditWidget, InspectorItem};
pub use files::{ModRow, ProjectFiles};
pub use highlight::{LexState, TokenKind, highlight, highlight_with};
pub use live::{LIVE_PAGE, LiveEntity, LiveFilter, LiveList};
pub use preview::{ImagePreview, Page, Preview, UiNodeInfo, UiPreview};
pub use render::{
    DEFAULT_FONT, MAX_FRAME_DIM, MONO_FONT, SoftRenderer, check_frame_size, render_gui,
    render_image, render_png,
};
pub use scaffold::{Scaffold, component_template, system_template};
pub use source::{CodeEditor, INDENT, Move, Pos, SourceFile};
pub use state::{EditorState, EntityInfo, InspectorRow, PlayState, RUNNER_NAME};
pub(crate) use ui::theme;
pub use ui::{EditorGui, GuiRequest, Mode, build_document};
pub use viewport::{Bounds, Pickable, pick, sprite_corners, view_to_world, world_to_view};
