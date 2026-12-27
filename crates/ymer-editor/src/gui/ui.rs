//! The editor's UI as a `ymer-ui` document, built from [`EditorState`].
//!
//! Node ids used for interaction: `entity:<index>` (hierarchy rows),
//! `entity_add`, `entity_duplicate`, `entity_delete`, `save`, `play`, `export`,
//! `reload_code`, `open_project`, `close_project`, `edit:<Component>.<field>[.<element>]` (inspector input
//! widgets), `component_remove:<Component>` (header button), `add_component`
//! (dropdown), and in the Code section `code:<system>`, `code_near:<system>`,
//! `modcode:<mod-id>:<system>`, `modcode_near:<mod-id>:<system>`, `mod_error:<mod-id>`,
//! `code_status`, `tag:<Component>` and `unused:<Component>`. While playing
//! (E-26): `pause`, `step`, `live:<entity bits>` (live list rows), `live_search`,
//! `live_component`, `live_count`, `live_prev`, `live_next` and `live_scroll`.
//! The Project panel has `scene:<path>`, `ui:<path>`, `image:<path>`, `mod:<id>` and
//! `refresh_files`; a UI file shown has `ui_node:<index>` and `preview_close`.

use std::collections::HashMap;

use ymer_ui::prelude::*;
use ymer_ui::{Input, Key};

use super::build::{BuildRunner, CargoRunner};
use super::code::{SystemMatch, describe_system};
use super::code_ui::{CodeGrid, GUTTER_W, TEXT_PAD, code_center};
use super::edit::{EditKind, EditWidget, InspectorItem};
use super::live::{LIVE_PAGE, LiveEntity};
use super::preview::{Preview, UiPreview};
use super::source::{CodeEditor, Move, Pos};
use super::state::{EditorState, InspectorRow, PlayState};
use crate::settings::clamp_scale;

/// What the centre of the editor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// The hierarchy and the scene viewport.
    #[default]
    Scene,
    /// The module's Rust source: files, text editor, problems.
    Code,
}

/// Something the editor window has to do that a project cannot do itself:
/// leave the project for the welcome screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiRequest {
    /// The top bar's "Open..." button.
    Open,
    /// The top bar's "Close" button.
    Close,
}

/// Text typed into an inspector text field and not yet committed (by Enter or
/// by leaving the field), keyed by widget id.
type Drafts = HashMap<String, String>;

pub(crate) mod theme {
    use ymer_ui::Color;

    pub const BORDER: Color = Color::rgb(0.215, 0.230, 0.270);
    pub const BG: Color = Color::rgb(0.105, 0.115, 0.140);
    pub const PANEL: Color = Color::rgb(0.135, 0.148, 0.178);
    pub const HEADER: Color = Color::rgb(0.165, 0.180, 0.215);
    pub const SECTION: Color = Color::rgb(0.178, 0.195, 0.235);
    pub const VIEWPORT: Color = Color::rgb(0.080, 0.088, 0.108);
    pub const SELECTED: Color = Color::rgb(0.200, 0.300, 0.440);
    pub const TEXT: Color = Color::rgb(0.840, 0.860, 0.900);
    pub const DIM: Color = Color::rgb(0.550, 0.590, 0.670);
    pub const FAINT: Color = Color::rgb(0.420, 0.455, 0.530);
    pub const PLAY: Color = Color::rgb(0.200, 0.400, 0.300);
    pub const STOP: Color = Color::rgb(0.480, 0.250, 0.250);
    pub const BUTTON: Color = Color::rgb(0.215, 0.235, 0.285);
    pub const TAG_MODULE: Color = Color::rgb(0.470, 0.640, 0.800);
}

const TOP_BAR: f32 = 40.0;
const STATUS_BAR: f32 = 26.0;
const LEFT_PANEL: f32 = 240.0;
const RIGHT_PANEL: f32 = 320.0;
/// The Project panel under the hierarchy.
const FILES_PANEL: f32 = 270.0;
const HEADER_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 24.0;
/// The most input fields on one inspector line.
const WIDGETS_PER_ROW: usize = 4;
/// What the Step button advances a paused game by (one frame at 60 Hz, the
/// window's tick).
const STEP_DT: f32 = 1.0 / 60.0;

pub(super) fn text(size: f32, color: Color) -> Style {
    Style::default().with_font_size(size).with_color(color)
}

pub(super) fn panel_header(title: &str) -> Node {
    Node::panel()
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(HEADER_HEIGHT))
                .with_padding(Edges::symmetric(12.0, 0.0))
                .with_align(Align::Center)
                .with_background(theme::HEADER),
        )
        .with_child(Node::label(title).with_style(text(13.0, theme::DIM)))
}

pub(super) fn small_button(id: &str, label: &str, width: f32) -> Node {
    Node::button(id, label).with_style(
        Style::default()
            .with_size(Size::Fixed(width), Size::Fixed(20.0))
            .with_text_align(TextAlign::Center)
            .with_font_size(12.0)
            .with_color(theme::TEXT)
            .with_background(theme::BUTTON)
            .with_radius(3.0),
    )
}

fn hierarchy_header() -> Node {
    bar_header(
        "Hierarchy",
        vec![
            small_button("entity_add", "+", 24.0),
            small_button("entity_duplicate", "Dup", 38.0),
            small_button("entity_delete", "Del", 34.0),
        ],
    )
}

/// A panel's title with buttons at the right.
fn bar_header(title: &str, buttons: Vec<Node>) -> Node {
    Node::panel()
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(HEADER_HEIGHT))
                .with_padding(Edges::symmetric(12.0, 0.0))
                .with_gap(4.0)
                .with_align(Align::Center)
                .with_background(theme::HEADER),
        )
        .with_child(Node::label(title).with_style(text(13.0, theme::DIM)))
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
        .with_children(buttons)
}

fn hierarchy(state: &EditorState) -> Node {
    let rows = state.entities().iter().map(|e| {
        let selected = state.selected() == Some(e.index);
        let indent = if e.parent.is_some() { 24.0 } else { 12.0 };
        Node::button(format!("entity:{}", e.index), e.label()).with_style(
            Style::default()
                .with_size(Size::Fill, Size::Fixed(ROW_HEIGHT))
                .with_padding(Edges::new(indent, 8.0, 0.0, 0.0))
                .with_text_align(TextAlign::Middle)
                .with_font_size(13.0)
                .with_color(if selected { Color::WHITE } else { theme::TEXT })
                .with_background(if selected {
                    theme::SELECTED
                } else {
                    theme::PANEL
                }),
        )
    });
    Node::panel()
        .with_id("hierarchy")
        .with_style(
            Style::column()
                .with_size(Size::Fixed(LEFT_PANEL), Size::Fill)
                .with_background(theme::PANEL),
        )
        .with_child(hierarchy_header())
        .with_child(
            Node::scroll("hierarchy_scroll")
                .with_style(
                    Style::column()
                        .with_size(Size::Fill, Size::Fill)
                        .with_padding(Edges::symmetric(0.0, 4.0))
                        .with_clip(true),
                )
                .with_children(rows),
        )
}

/// A list row of the left panel that is a button.
fn list_row(id: String, label: String, indent: f32, size: f32, active: bool) -> Node {
    Node::button(id, label).with_style(
        Style::default()
            .with_size(Size::Fill, Size::Fixed(22.0))
            .with_padding(Edges::new(indent, 8.0, 0.0, 0.0))
            .with_text_align(TextAlign::Middle)
            .with_font_size(size)
            .with_clip(true)
            .with_color(if active { Color::WHITE } else { theme::TEXT })
            .with_background(if active {
                theme::SELECTED
            } else {
                theme::PANEL
            }),
    )
}

/// The project's scenes, UI files, mods and images.
fn project_panel(state: &EditorState) -> Node {
    let files = state.files();
    let shown = state.preview().map(Preview::path);
    let heading = |title: &str, count: usize| {
        Node::label(format!("{title} ({count})"))
            .with_style(text(12.0, theme::DIM).with_padding(Edges::new(12.0, 8.0, 6.0, 3.0)))
    };
    let mut rows = Vec::new();
    for (title, prefix, paths) in [("Scenes", "scene", &files.scenes), ("UI", "ui", &files.uis)] {
        rows.push(heading(title, paths.len()));
        for path in paths {
            let active = match shown {
                Some(shown) => shown == path,
                None => state.scene_path() == path,
            };
            rows.push(list_row(
                format!("{prefix}:{path}"),
                short_path(path),
                20.0,
                12.0,
                active,
            ));
        }
    }
    rows.push(heading("Mods in mods/", files.mods.len()));
    for m in &files.mods {
        rows.push(list_row(
            format!("mod:{}", m.id),
            m.id.clone(),
            20.0,
            12.0,
            false,
        ));
    }
    rows.push(heading("Images", files.images.len()));
    for path in &files.images {
        rows.push(list_row(
            format!("image:{path}"),
            short_path(path),
            20.0,
            12.0,
            shown == Some(path),
        ));
    }
    Node::panel()
        .with_id("project_panel")
        .with_style(
            Style::column()
                .with_size(Size::Fill, Size::Fixed(FILES_PANEL))
                .with_background(theme::PANEL),
        )
        .with_child(bar_header(
            "Project",
            vec![small_button("refresh_files", "Refresh", 56.0)],
        ))
        .with_child(
            Node::scroll("project_scroll")
                .with_style(
                    Style::column()
                        .with_size(Size::Fill, Size::Fill)
                        .with_clip(true),
                )
                .with_children(rows),
        )
}

/// `assets/ui/main.ui` as `ui/main.ui`, `assets/platform/3ds/ui/main.ui` as
/// `3ds: ui/main.ui` (the status bar has the whole path).
fn short_path(path: &str) -> String {
    let rest = path.split_once('/').map_or(path, |(_, rest)| rest);
    match rest
        .strip_prefix("platform/")
        .and_then(|r| r.split_once('/'))
    {
        Some((platform, rest)) => format!("{platform}: {rest}"),
        None => rest.to_string(),
    }
}

/// The hierarchy's place while a UI file or an image is shown.
fn preview_panel(preview: &Preview) -> Node {
    let (title, rows) = match preview {
        Preview::Ui(ui) => (
            "UI nodes",
            ui.nodes
                .iter()
                .enumerate()
                .map(|(i, node)| {
                    list_row(
                        format!("ui_node:{i}"),
                        node.label(),
                        12.0 + 12.0 * node.depth.min(8) as f32,
                        12.0,
                        ui.selected == Some(i),
                    )
                })
                .collect(),
        ),
        Preview::Image(_) => ("Image", Vec::new()),
    };
    Node::panel()
        .with_id("hierarchy")
        .with_style(
            Style::column()
                .with_size(Size::Fixed(LEFT_PANEL), Size::Fill)
                .with_background(theme::PANEL),
        )
        .with_child(bar_header(
            title,
            vec![small_button("preview_close", "Back to scene", 90.0)],
        ))
        .with_child(
            Node::scroll("ui_nodes_scroll")
                .with_style(
                    Style::column()
                        .with_size(Size::Fill, Size::Fill)
                        .with_padding(Edges::symmetric(0.0, 4.0))
                        .with_clip(true),
                )
                .with_children(rows),
        )
}

/// The left column: the scene's entities or a UI file's nodes, over the project's files.
fn left_column(state: &EditorState) -> Node {
    Node::panel()
        .with_style(
            Style::column()
                .with_size(Size::Fixed(LEFT_PANEL), Size::Fill)
                .with_gap(1.0)
                .with_background(theme::BORDER),
        )
        .with_child(match state.preview() {
            Some(preview) => preview_panel(preview),
            None => hierarchy(state),
        })
        .with_child(project_panel(state))
}

/// The hierarchy while a game plays: the running world's entities, filtered and paged.
fn live_hierarchy(state: &EditorState) -> Node {
    let list = state.live_list();
    let filter = state.live_filter().cloned().unwrap_or_default();
    let selected = state.live_selected();
    let count = if list.matched == list.total {
        format!("{} entities", list.total)
    } else {
        format!("{} of {} entities", list.matched, list.total)
    };
    let count = if list.matched > LIVE_PAGE {
        format!(
            "{count}, {}-{}",
            list.first + 1,
            list.first + list.rows.len()
        )
    } else {
        count
    };
    let field = |id: &str, value: &str, hint: &str| {
        Node::text_input(id, value)
            .with_placeholder(hint)
            .with_style(input_style())
    };
    let mut count_row = Node::panel()
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(ROW_HEIGHT))
                .with_gap(4.0)
                .with_align(Align::Center),
        )
        .with_child(
            Node::label(count)
                .with_id("live_count")
                .with_style(text(12.0, theme::DIM)),
        )
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        );
    if list.matched > LIVE_PAGE {
        count_row = count_row
            .with_child(small_button("live_prev", "<", 22.0))
            .with_child(small_button("live_next", ">", 22.0));
    }
    let filters = Node::panel()
        .with_style(
            Style::column()
                .with_size(Size::Fill, Size::Auto)
                .with_padding(Edges::new(8.0, 8.0, 6.0, 2.0))
                .with_gap(4.0),
        )
        .with_child(field("live_search", &filter.search, "Search name or id"))
        .with_child(field(
            "live_component",
            &filter.component,
            "Filter by component",
        ))
        .with_child(count_row);
    let rows = list
        .rows
        .iter()
        .map(|e| live_row(e, selected == Some(e.entity)));
    Node::panel()
        .with_id("hierarchy")
        .with_style(
            Style::column()
                .with_size(Size::Fixed(LEFT_PANEL), Size::Fill)
                .with_background(theme::PANEL),
        )
        .with_child(panel_header("Running world"))
        .with_child(filters)
        .with_child(
            // A page is longer than the panel: it scrolls (the wheel), and the
            // scroll position survives the rebuild every frame.
            Node::scroll("live_scroll")
                .with_style(
                    Style::column()
                        .with_size(Size::Fill, Size::Fill)
                        .with_padding(Edges::symmetric(0.0, 4.0))
                        .with_clip(true),
                )
                .with_children(rows),
        )
}

/// One live list row: the label, and the components in small text under it.
fn live_row(entity: &LiveEntity, selected: bool) -> Node {
    const LIVE_ROW: f32 = 34.0;
    Node::panel()
        .with_style(Style::stack().with_size(Size::Fill, Size::Fixed(LIVE_ROW)))
        .with_child(
            Node::button(format!("live:{}", entity.entity.to_bits()), entity.label()).with_style(
                Style::default()
                    .with_size(Size::Fill, Size::Fixed(LIVE_ROW))
                    .with_padding(Edges::new(12.0, 8.0, 3.0, 0.0))
                    .with_font_size(13.0)
                    .with_color(if selected { Color::WHITE } else { theme::TEXT })
                    .with_background(if selected {
                        theme::SELECTED
                    } else {
                        theme::PANEL
                    }),
            ),
        )
        .with_child(
            // Not hittable: a click on the summary selects the row under it.
            Node::label(format!("#{}  {}", entity.id, entity.summary())).with_style(Style {
                hit_test: false,
                ..text(11.0, theme::FAINT)
                    .with_size(Size::Fill, Size::Fixed(LIVE_ROW))
                    .with_padding(Edges::new(12.0, 8.0, 19.0, 0.0))
            }),
        )
}

fn viewport() -> Node {
    Node::panel()
        .with_id("viewport")
        .with_style(
            Style::column()
                .with_size(Size::Fill, Size::Fill)
                .with_padding(Edges::all(12.0))
                .with_background(theme::BG),
        )
        .with_child(
            // A 1 px frame: the outer panel is the border colour, the inner one the view.
            Node::panel()
                .with_style(
                    Style::column()
                        .with_size(Size::Fill, Size::Fill)
                        .with_padding(Edges::all(1.0))
                        .with_background(theme::BORDER),
                )
                .with_child(
                    // The rendered scene is blitted over this node (see `render_image`).
                    Node::panel().with_id("viewport_view").with_style(
                        Style::stack()
                            .with_size(Size::Fill, Size::Fill)
                            .with_background(theme::VIEWPORT),
                    ),
                ),
        )
}

fn inspector(state: &EditorState, drafts: &Drafts) -> Node {
    let mut body = Node::scroll("inspector_scroll").with_style(
        Style::column()
            .with_size(Size::Fill, Size::Fill)
            .with_clip(true),
    );
    let editable = state.play_state() == PlayState::Stopped;
    if state.play_state() == PlayState::Playing {
        return inspector_panel(live_inspector(body, state));
    }
    if let Some(preview) = state.preview() {
        return inspector_panel(match preview {
            Preview::Ui(ui) => ui_inspector(body, ui),
            Preview::Image(_) => body,
        });
    }
    match state.selected().and_then(|i| state.entities().get(i)) {
        None => {
            body = body.with_child(
                Node::label("Select an entity in the hierarchy")
                    .with_style(text(13.0, theme::FAINT).with_padding(Edges::all(12.0))),
            );
            body = module_overview(body, state);
        }
        Some(entity) => {
            body = body.with_child(
                Node::label(entity.label())
                    .with_id("inspector:title")
                    .with_style(
                        text(15.0, theme::TEXT).with_padding(Edges::new(12.0, 12.0, 10.0, 8.0)),
                    ),
            );
            if let Some(selected) = state.selected() {
                body = code_section(body, state, selected);
            }
            let mut component = String::new();
            {
                for item in state.inspector_items() {
                    match item {
                        InspectorItem::Component { name, dynamic } => {
                            component = name.clone();
                            body = body.with_child(component_header(&name, dynamic, editable));
                            if dynamic && state.component_is_unused(&name) {
                                body = body.with_child(unused_hint(&name));
                            }
                        }
                        InspectorItem::Static { name, value } => {
                            body = body.with_child(field_row(&component, &name, &value));
                        }
                        InspectorItem::Field { name, widgets } => {
                            body = body.with_child(edit_row(&component, &name, &widgets, drafts));
                        }
                    }
                }
                if let Some(selected) = state.selected() {
                    let addable = state.addable_components(selected);
                    if !addable.is_empty() {
                        body = body.with_child(add_row(addable));
                    }
                }
            }
        }
    }
    inspector_panel(body)
}

/// The selected node of a UI file, field by field as the file has them.
fn ui_inspector(body: Node, ui: &UiPreview) -> Node {
    let Some(node) = ui.selected.and_then(|i| ui.nodes.get(i)) else {
        return body.with_child(
            Node::label("Select a node in the list, or click one in the view")
                .with_style(text(13.0, theme::FAINT).with_padding(Edges::all(12.0))),
        );
    };
    body.with_child(
        Node::label(node.label())
            .with_id("inspector:title")
            .with_style(text(15.0, theme::TEXT).with_padding(Edges::new(12.0, 12.0, 10.0, 8.0))),
    )
    .with_child(section_header("ui_node_header", &node.kind, "read-only"))
    .with_children(
        node.fields
            .iter()
            .map(|(name, value)| field_row(&node.kind, name, value)),
    )
}

/// What the game module declares: its components and its systems (a click on a
/// system opens its source).
fn module_overview(mut body: Node, state: &EditorState) -> Node {
    let Some(schema) = state.module_schema() else {
        return body;
    };
    let row = |id: String, content: String, color: Color| {
        Node::button(id, content).with_style(
            text(12.0, color)
                .with_size(Size::Fill, Size::Fixed(20.0))
                .with_padding(Edges::new(12.0, 12.0, 0.0, 0.0))
                .with_text_align(TextAlign::Middle)
                .with_clip(true),
        )
    };
    body = body.with_child(section_header(
        "module_systems",
        "Game module: systems",
        &schema.systems.len().to_string(),
    ));
    for system in &schema.systems {
        body = body.with_child(row(
            format!("code:{}", system.name),
            system.name.clone(),
            theme::TEXT,
        ));
    }
    body = body.with_child(section_header(
        "module_components",
        "Game module: components",
        &schema.components.len().to_string(),
    ));
    for component in &schema.components {
        let fields: Vec<&str> = component.fields.iter().map(|f| f.name.as_str()).collect();
        body = body.with_child(row(
            format!("module_component:{}", component.name),
            format!("{}  {}", component.name, fields.join(", ")),
            theme::TEXT,
        ));
    }
    body
}

fn inspector_panel(body: Node) -> Node {
    Node::panel()
        .with_id("inspector")
        .with_style(
            Style::column()
                .with_size(Size::Fixed(RIGHT_PANEL), Size::Fill)
                .with_background(theme::PANEL),
        )
        .with_child(panel_header("Inspector"))
        .with_child(body)
}

/// The inspector while playing: the live selection's current values, read-only.
fn live_inspector(mut body: Node, state: &EditorState) -> Node {
    let Some(title) = state.live_title() else {
        return body.with_child(
            Node::label("Select an entity in the list, or click one in the view")
                .with_style(text(13.0, theme::FAINT).with_padding(Edges::all(12.0))),
        );
    };
    body = body.with_child(
        Node::label(title)
            .with_id("inspector:title")
            .with_style(text(15.0, theme::TEXT).with_padding(Edges::new(12.0, 12.0, 10.0, 8.0))),
    );
    if state.live_selection_despawned() {
        return body;
    }
    if let Some(index) = state.live_scene_index() {
        body = code_section(body, state, index);
    }
    let mut component = String::new();
    for row in state.inspector_rows() {
        match row {
            InspectorRow::Component { name, dynamic } => {
                component = name.clone();
                body = body.with_child(component_header(&name, dynamic, false));
                if dynamic && state.component_is_unused(&name) {
                    body = body.with_child(unused_hint(&name));
                }
            }
            InspectorRow::Field { name, value } => {
                body = body.with_child(field_row(&component, &name, &value));
            }
        }
    }
    body
}

/// The "Code" section: the module systems that run on the entity, those one
/// component short, or why there is nothing to show.
fn code_section(mut body: Node, state: &EditorState, selected: usize) -> Node {
    // Clickable: a game system's line opens its source; a mod system's or error line
    // (too long for the panel) shows its full text in the status bar.
    let line = |id: String, content: String, color: Color| {
        if id.starts_with("code:")
            || id.starts_with("code_near:")
            || id.starts_with("modcode")
            || id.starts_with("mod_error:")
        {
            Node::button(id, content).with_style(
                text(12.0, color)
                    .with_size(Size::Fill, Size::Fixed(22.0))
                    .with_padding(Edges::new(12.0, 12.0, 0.0, 0.0))
                    .with_text_align(TextAlign::Middle)
                    .with_clip(true),
            )
        } else {
            Node::label(content)
                .with_id(id)
                .with_style(text(12.0, color).with_padding(Edges::new(12.0, 12.0, 3.0, 3.0)))
        }
    };
    body = body.with_child(section_header(
        "code_header",
        "Code",
        "systems that run on this entity",
    ));
    if state.module_schema().is_none() {
        let text = match state.module_error() {
            Some(error) => format!("Code not loaded: {}", error.lines().next().unwrap_or("")),
            None => "Code not loaded. Press Reload code.".to_string(),
        };
        body = body.with_child(line("code_status".into(), text, theme::FAINT));
    }
    let mods_loaded = state.mod_schemas().values().any(|r| r.is_ok());
    if state.module_schema().is_some() || mods_loaded {
        // The game's systems open their source when clicked; a mod's are labels
        // (its source is not part of the project).
        let applying = state.entity_systems(selected);
        if applying.is_empty() {
            body = body.with_child(line(
                "code_none".into(),
                "No system runs on this entity".into(),
                theme::FAINT,
            ));
        }
        for system in &applying {
            body = body.with_child(line(
                system_id("code", system),
                describe_system(system),
                theme::TEXT,
            ));
        }
        for system in state.entity_systems_nearly(selected) {
            body = body.with_child(line(
                system_id("code_near", &system),
                code_line(&system, true),
                theme::FAINT,
            ));
        }
    }
    for (id, loaded) in state.mod_schemas() {
        if let Err(error) = loaded {
            body = body.with_child(line(
                format!("mod_error:{id}"),
                format!("mod {id}: {}", error.lines().next().unwrap_or("")),
                theme::FAINT,
            ));
        }
    }
    body
}

/// The text of a system's line: its description, or for a system one component
/// short, what it needs.
fn code_line(system: &SystemMatch, near: bool) -> String {
    if !near {
        return describe_system(system);
    }
    format!(
        "{}{} - needs {}",
        system
            .module
            .as_ref()
            .map_or(String::new(), |id| format!("{id}: ")),
        system.name,
        system.missing.join(", ")
    )
}

/// A system line's node id: `code:<name>` for the game's (clickable), and
/// `modcode:<mod-id>:<name>` for a mod's.
fn system_id(prefix: &str, system: &SystemMatch) -> String {
    match &system.module {
        None => format!("{prefix}:{}", system.name),
        Some(id) => format!("mod{prefix}:{id}:{}", system.name),
    }
}

fn section_header(id: &str, title: &str, note: &str) -> Node {
    Node::panel()
        .with_id(id)
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(26.0))
                .with_padding(Edges::symmetric(12.0, 0.0))
                .with_align(Align::Center)
                .with_background(theme::SECTION),
        )
        .with_child(Node::label(title).with_style(text(13.0, theme::TAG_MODULE)))
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
        .with_child(Node::label(note).with_style(text(11.0, theme::FAINT)))
}

fn unused_hint(component: &str) -> Node {
    Node::label("no system uses this component")
        .with_id(format!("unused:{component}"))
        .with_style(text(11.0, theme::FAINT).with_padding(Edges::new(12.0, 12.0, 4.0, 2.0)))
}

/// The "Add component" dropdown, listing what the entity lacks.
fn add_row(options: Vec<String>) -> Node {
    Node::panel()
        .with_id("add_row")
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(ROW_HEIGHT + 12.0))
                .with_padding(Edges::symmetric(12.0, 0.0))
                .with_align(Align::Center),
        )
        .with_child(
            Node::dropdown("add_component", options, None)
                .with_placeholder("Add component...")
                .with_style(input_style()),
        )
}

fn input_style() -> Style {
    Style::default()
        .with_size(Size::Fill, Size::Fixed(20.0))
        .with_padding(Edges::new(5.0, 3.0, 0.0, 0.0))
        .with_text_align(TextAlign::Middle)
        .with_font_size(12.0)
        .with_color(theme::TEXT)
        .with_background(theme::BG)
        .with_radius(3.0)
}

/// A field row with one input widget per element.
fn edit_row(component: &str, name: &str, widgets: &[EditWidget], drafts: &Drafts) -> Node {
    let id = format!("field:{component}.{name}");
    if widgets.len() <= WIDGETS_PER_ROW {
        return edit_line(component, name, widgets, drafts).with_id(id);
    }
    // A long list wraps; the name stands by its first line.
    let lines = widgets.chunks(WIDGETS_PER_ROW).enumerate();
    Node::panel()
        .with_id(id)
        .with_style(Style::column().with_size(Size::Fill, Size::Auto))
        .with_children(lines.map(|(i, line)| {
            let name = if i == 0 { name } else { "" };
            edit_line(component, name, line, drafts)
        }))
}

fn edit_line(component: &str, name: &str, widgets: &[EditWidget], drafts: &Drafts) -> Node {
    let mut row = Node::panel()
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(ROW_HEIGHT + 2.0))
                .with_padding(Edges::new(12.0, 12.0, 0.0, 0.0))
                .with_gap(3.0)
                .with_align(Align::Center),
        )
        .with_child(
            Node::label(name)
                .with_style(text(13.0, theme::DIM).with_size(Size::Fixed(78.0), Size::Auto)),
        );
    for widget in widgets {
        let id = format!("edit:{component}.{}", widget.path);
        if !widget.label.is_empty() {
            row = row.with_child(Node::label(widget.label.clone()).with_style(
                text(11.0, theme::FAINT).with_size(
                    Size::Fixed(if widget.label.len() > 1 { 15.0 } else { 8.0 }),
                    Size::Auto,
                ),
            ));
        }
        row = row.with_child(match &widget.kind {
            EditKind::Number { value, integer } => {
                let step = if *integer { 1.0 } else { 0.01 };
                Node::number(id, *value, step).with_style(input_style())
            }
            EditKind::Text(value) => {
                let shown = drafts.get(&id).unwrap_or(value).clone();
                Node::text_input(id, shown).with_style(input_style())
            }
            EditKind::Bool(checked) => Node::checkbox(id, "", *checked),
        });
    }
    row
}

fn component_header(name: &str, dynamic: bool, removable: bool) -> Node {
    // A mod's component is `<mod-id>/<Name>`; the game's module components are plain.
    let tag = match (dynamic, name.split_once('/')) {
        (false, _) => "engine".to_string(),
        (true, Some((id, _))) => format!("mod {id}"),
        (true, None) => "module".to_string(),
    };
    let header = Node::panel()
        .with_id(format!("component:{name}"))
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(26.0))
                .with_padding(Edges::symmetric(12.0, 0.0))
                .with_gap(8.0)
                .with_align(Align::Center)
                .with_background(theme::SECTION),
        )
        .with_child(Node::label(name).with_style(text(13.0, theme::TEXT)))
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
        .with_child(
            Node::label(tag.clone())
                .with_id(format!("tag:{name}"))
                .with_style(text(
                    11.0,
                    if dynamic {
                        theme::TAG_MODULE
                    } else {
                        theme::FAINT
                    },
                )),
        );
    if removable {
        header.with_child(small_button(&format!("component_remove:{name}"), "x", 20.0))
    } else {
        header
    }
}

fn field_row(component: &str, name: &str, value: &str) -> Node {
    Node::panel()
        .with_id(format!("field:{component}.{name}"))
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(ROW_HEIGHT + 2.0))
                .with_padding(Edges::new(12.0, 12.0, 0.0, 0.0))
                .with_align(Align::Center),
        )
        .with_child(
            Node::label(name)
                .with_style(text(13.0, theme::DIM).with_size(Size::Fixed(112.0), Size::Auto)),
        )
        .with_child(Node::label(value).with_style(text(13.0, theme::TEXT)))
}

fn top_bar(state: &EditorState, mode: Mode) -> Node {
    let title = if state.is_dirty() {
        format!("{} *", state.project().name)
    } else {
        state.project().name.clone()
    };
    let playing = state.play_state() == PlayState::Playing;
    let button = |id: &str, label: &str, color: Color| {
        Node::button(id, label).with_style(
            Style::default()
                .with_size(
                    Size::Fixed(if id == "reload_code" { 100.0 } else { 76.0 }),
                    Size::Fixed(26.0),
                )
                .with_text_align(TextAlign::Center)
                .with_font_size(13.0)
                .with_color(theme::TEXT)
                .with_background(color)
                .with_radius(3.0),
        )
    };
    Node::panel()
        .with_id("top_bar")
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(TOP_BAR))
                .with_padding(Edges::symmetric(14.0, 0.0))
                .with_gap(8.0)
                .with_align(Align::Center)
                .with_background(theme::PANEL),
        )
        .with_child(Node::label("Ymer").with_style(text(15.0, theme::TAG_MODULE)))
        .with_child(
            Node::label(title)
                .with_id("project_name")
                .with_style(text(15.0, theme::TEXT).with_padding(Edges::new(10.0, 0.0, 0.0, 0.0))),
        )
        .with_child(mode_button("mode_scene", "Scene", mode == Mode::Scene))
        .with_child(mode_button("mode_code", "Code", mode == Mode::Code))
        .with_child(button("open_project", "Open...", theme::BUTTON))
        .with_child(button("close_project", "Close", theme::BUTTON))
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
        .with_child(button("build", "Build", theme::BUTTON))
        .with_child(button("reload_code", "Reload code", theme::BUTTON))
        .with_child(button("save", "Save", theme::BUTTON))
        .with_children(if playing {
            vec![
                button(
                    "pause",
                    if state.is_paused() { "Resume" } else { "Pause" },
                    theme::BUTTON,
                ),
                button("step", "Step", theme::BUTTON),
            ]
        } else {
            Vec::new()
        })
        .with_child(button(
            "play",
            if playing { "Stop" } else { "Play" },
            if playing { theme::STOP } else { theme::PLAY },
        ))
        .with_child(button("export", "Export", theme::BUTTON))
}

/// One half of the Scene | Code switch.
fn mode_button(id: &str, label: &str, active: bool) -> Node {
    Node::button(id, label).with_style(
        Style::default()
            .with_size(Size::Fixed(64.0), Size::Fixed(26.0))
            .with_text_align(TextAlign::Center)
            .with_font_size(13.0)
            .with_color(if active { Color::WHITE } else { theme::DIM })
            .with_background(if active {
                theme::SELECTED
            } else {
                theme::BUTTON
            })
            .with_radius(3.0),
    )
}

fn status_bar(state: &EditorState) -> Node {
    Node::panel()
        .with_id("status_bar")
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(STATUS_BAR))
                .with_padding(Edges::symmetric(14.0, 0.0))
                .with_align(Align::Center)
                .with_background(theme::PANEL),
        )
        .with_child(
            Node::label(state.summary())
                .with_id("status")
                .with_style(text(12.0, theme::DIM)),
        )
}

/// Builds the whole editor UI for the current state.
pub fn build_document(state: &EditorState) -> Document {
    let code = CodeEditor::open(&state.project().module_crate_dir());
    build_document_with(state, &Drafts::new(), Mode::Scene, &code, CodeGrid::BASE)
}

fn build_document_with(
    state: &EditorState,
    drafts: &Drafts,
    mode: Mode,
    code: &CodeEditor,
    grid: CodeGrid,
) -> Document {
    // The root is the border colour and the panels sit 1 px apart, which gives
    // thin separators without a border on every node.
    Document::new(
        Node::panel()
            .with_style(
                Style::column()
                    .with_size(Size::Fill, Size::Fill)
                    .with_gap(1.0)
                    .with_background(theme::BORDER),
            )
            .with_child(top_bar(state, mode))
            .with_child(
                match mode {
                    Mode::Scene => Node::panel()
                        .with_style(
                            Style::row()
                                .with_size(Size::Fill, Size::Fill)
                                .with_gap(1.0)
                                .with_background(theme::BORDER),
                        )
                        .with_child(if state.play_state() == PlayState::Playing {
                            live_hierarchy(state)
                        } else {
                            left_column(state)
                        })
                        .with_child(viewport()),
                    // The hierarchy gives its room to the text; the inspector stays for its Code section.
                    Mode::Code => Node::panel()
                        .with_style(
                            Style::row()
                                .with_size(Size::Fill, Size::Fill)
                                .with_gap(1.0)
                                .with_background(theme::BORDER),
                        )
                        .with_child(code_center(state, code, grid)),
                }
                .with_child(inspector(state, drafts)),
            )
            .with_child(status_bar(state)),
    )
}

/// The editor state plus its UI document and pointer state.
pub struct EditorGui {
    state: EditorState,
    document: Document,
    ui: State,
    drafts: Drafts,
    mode: Mode,
    code: CodeEditor,
    runner: Box<dyn BuildRunner>,
    request: Option<GuiRequest>,
    /// UI scale: the document is built in logical pixels; this is the factor
    /// to physical pixels (see [`EditorGui::set_scale`]).
    scale: f32,
    grid: CodeGrid,
}

impl EditorGui {
    pub fn new(state: EditorState) -> Self {
        let code = CodeEditor::open(&state.project().module_crate_dir());
        let document =
            build_document_with(&state, &Drafts::new(), Mode::Scene, &code, CodeGrid::BASE);
        Self {
            state,
            document,
            ui: State::default(),
            drafts: Drafts::new(),
            mode: Mode::Scene,
            code,
            runner: Box::new(CargoRunner::default()),
            request: None,
            scale: 1.0,
            grid: CodeGrid::BASE,
        }
    }

    /// The UI scale (logical to physical pixels).
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Sets the UI scale. Everything else in the GUI is in logical pixels
    /// (window size / scale); the scale only decides the code text's grid
    /// ([`CodeGrid`]) and how the viewport is picked, and the renderer draws
    /// with the same factor.
    pub fn set_scale(&mut self, scale: f32) {
        let scale = clamp_scale(scale);
        if scale != self.scale {
            self.scale = scale;
            self.grid = CodeGrid::for_scale(scale);
            self.rebuild();
        }
    }

    /// The request a click on "Open..." or "Close" left, once. The window
    /// (see `EditorApp`) answers it; a bare `EditorGui` ignores it.
    pub fn take_request(&mut self) -> Option<GuiRequest> {
        self.request.take()
    }

    /// True when the scene or any source file has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.state.is_dirty() || !self.code.dirty_files().is_empty()
    }

    /// Builds with `runner` instead of cargo (tests, examples).
    pub fn with_runner(mut self, runner: impl BuildRunner + 'static) -> Self {
        self.runner = Box::new(runner);
        self
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Code {
            self.code.refresh_files();
        }
        self.drafts.clear();
        self.ui.focused = None;
        self.rebuild();
    }

    pub fn code(&self) -> &CodeEditor {
        &self.code
    }

    /// Mutable access to the source editor; call [`rebuild`](Self::rebuild) afterwards.
    pub fn code_mut(&mut self) -> &mut CodeEditor {
        &mut self.code
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    /// Mutable access for stepping the game between frames. Call
    /// [`EditorGui::rebuild`] afterwards if the status text changed.
    pub fn state_mut(&mut self) -> &mut EditorState {
        &mut self.state
    }

    /// Selects an entity and refreshes the document.
    pub fn select(&mut self, index: usize) {
        self.state.select(index);
        self.rebuild();
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Rebuilds the document from the state, keeping view state (scroll etc.).
    pub fn rebuild(&mut self) {
        let mut next =
            build_document_with(&self.state, &self.drafts, self.mode, &self.code, self.grid);
        next.carry_view_state_from(&self.document);
        self.document = next;
    }

    pub fn layout(&self, size: Vec2, text: &dyn TextMeasure) -> ymer_ui::LaidOut {
        layout(&self.document, Rect::new(0.0, 0.0, size.x, size.y), text)
    }

    pub fn rect_of(&self, id: &str, size: Vec2, text: &dyn TextMeasure) -> Option<Rect> {
        self.layout(size, text).rect(id)
    }

    /// Feeds one frame of input and applies what it did to the editor state.
    fn feed(&mut self, input: Input, size: Vec2, text: &dyn TextMeasure) -> Events {
        if self.sync_view(size, text) {
            self.code_changed();
        }
        self.wheel_over_code(&input, size, text);
        let laid_out = self.layout(size, text);
        let before = self.ui.focused.clone();
        let events = self
            .ui
            .update_measured(&mut self.document, &laid_out, &input, text);
        self.apply_events(&events, before);
        self.rebuild();
        events
    }

    fn apply_events(&mut self, events: &Events, focus_before: Option<String>) {
        for id in &events.clicked {
            self.apply_click(id);
        }
        for (id, text) in &events.texts {
            if id == "live_search" {
                self.state.set_live_search(text);
            } else if id == "live_component" {
                self.state.set_live_component(text);
            } else if id.starts_with("edit:") {
                self.drafts.insert(id.clone(), text.clone());
            }
        }
        for id in &events.changed {
            if id == "add_component" {
                if let Some(NodeValue::Index(Some(choice))) =
                    self.document.find(id).and_then(|n| n.value())
                {
                    self.add_chosen_component(choice);
                }
                continue;
            }
            if !id.starts_with("edit:") {
                continue;
            }
            // Read from the node: a drag frame returns before `events.values` is filled.
            match self.document.find(id).and_then(|n| n.value()) {
                Some(NodeValue::Number(n)) => self.edit_widget(id, &n.to_string(), true),
                Some(NodeValue::Bool(b)) => self.edit_widget(id, &b.to_string(), false),
                _ => {}
            }
        }
        // A text field commits on Enter and when it loses the focus.
        let mut commit: Vec<String> = events.submitted.clone();
        if let Some(previous) = focus_before
            && self.ui.focused.as_deref() != Some(previous.as_str())
        {
            commit.push(previous);
        }
        for id in commit {
            if let Some(text) = self.drafts.remove(&id) {
                self.edit_widget(&id, &text, false);
            }
        }
    }

    /// Adds the `choice`th entry of the "Add component" list to the selected entity.
    fn add_chosen_component(&mut self, choice: usize) {
        let Some(selected) = self.state.selected() else {
            return;
        };
        let Some(name) = self
            .state
            .addable_components(selected)
            .into_iter()
            .nth(choice)
        else {
            return;
        };
        // Errors reach the status bar from `add_component`.
        let _ = self.state.add_component(selected, &name);
    }

    /// Applies an inspector widget's value to the selected entity.
    fn edit_widget(&mut self, id: &str, text: &str, live: bool) {
        let Some(selected) = self.state.selected() else {
            return;
        };
        let Some((component, path)) = id.strip_prefix("edit:").and_then(|r| r.split_once('.'))
        else {
            return;
        };
        // Errors reach the status bar from `set_field`; the widget shows the kept value again.
        let _ = if live {
            self.state.set_field_live(selected, component, path, text)
        } else {
            self.state.set_field(selected, component, path, text)
        };
    }

    /// Simulates a press and release at `position` and applies what was clicked.
    /// A click in the viewport selects the sprite under it, or clears the selection.
    pub fn click_at(&mut self, position: Vec2, size: Vec2, text: &dyn TextMeasure) -> Events {
        let press = Pointer {
            position,
            down: true,
            pressed: true,
            ..Default::default()
        };
        self.feed(Input::from_pointer(press), size, text);
        let release = Pointer {
            position,
            released: true,
            ..Default::default()
        };
        let events = self.feed(Input::from_pointer(release), size, text);
        if let Some(pos) = self.code_pos_at(position, size, text) {
            self.ui.focused = None;
            if let Some(file) = self.code.active_mut() {
                file.set_cursor(pos, false);
            }
            self.code_changed();
        }
        self.pick_in_viewport(position, size, text);
        self.state.end_edit_group();
        self.rebuild();
        events
    }

    fn pick_in_viewport(&mut self, position: Vec2, size: Vec2, text: &dyn TextMeasure) {
        let playing = self.state.play_state() == PlayState::Playing;
        // A running game's own UI takes its clicks; paused, every click picks.
        if playing && !self.state.is_paused() && self.state.pointer_over_game_ui() {
            return;
        }
        let Some(view) = self.rect_of("viewport_view", size, text) else {
            return;
        };
        if !view.contains(position) {
            return;
        }
        // The image is rendered and blitted in physical pixels: at the rounded
        // corner, at the rounded size. Pick in that pixel space.
        let s = self.scale;
        let (w, h) = (
            (view.width * s).round() as u32,
            (view.height * s).round() as u32,
        );
        let (x, y) = (
            position.x * s - (view.x * s).round(),
            position.y * s - (view.y * s).round(),
        );
        if self.state.preview().is_some() {
            let node = self.state.pick_ui_node(x, y, w, h);
            self.state.select_ui_node(node);
            return;
        }
        if playing {
            match self.state.pick_live_at(x, y, w, h) {
                Some(entity) => self.state.select_live(entity),
                None => self.state.deselect(),
            }
            return;
        }
        match self.state.pick_at(x, y, w, h) {
            Some(index) => self.state.select(index),
            None => self.state.deselect(),
        }
    }

    /// The pointer moved to `position` (logical window pixels): the running game
    /// sees it in viewport pixels, as its window would, or off its window when the
    /// pointer is outside the viewport. Does nothing when no game plays.
    pub fn game_pointer(&mut self, position: Vec2, size: Vec2, text: &dyn TextMeasure) {
        if self.state.play_state() != PlayState::Playing {
            return;
        }
        let pixel = self.rect_of("viewport_view", size, text).and_then(|view| {
            // The image is drawn in physical pixels at the rounded corner and size,
            // as `pick_in_viewport` reads it.
            let s = self.scale;
            let (w, h) = ((view.width * s).round(), (view.height * s).round());
            self.state.set_play_view(w as u32, h as u32);
            let x = position.x * s - (view.x * s).round();
            let y = position.y * s - (view.y * s).round();
            (x >= 0.0 && y >= 0.0 && x < w && y < h).then(|| ymer_core::Vec2::new(x, y))
        });
        self.state.game_pointer(pixel);
    }

    /// The left mouse button for the running game (see [`EditorState::game_button`]).
    pub fn game_button(&mut self, pressed: bool) {
        self.state.game_button(pressed);
    }

    /// True when the editor takes the keyboard: a field has the focus, or keys go
    /// to the source editor. Key presses and text then do not reach a running game.
    pub fn keyboard_captured(&self) -> bool {
        self.ui.focused.is_some() || self.code_active()
    }

    /// Presses at `from`, moves to `to` in a few steps and releases there.
    pub fn drag(&mut self, from: Vec2, to: Vec2, size: Vec2, text: &dyn TextMeasure) {
        // A drag in the text view selects text.
        if let Some(start) = self.code_pos_at(from, size, text) {
            self.ui.focused = None;
            if let Some(file) = self.code.active_mut() {
                file.set_cursor(start, false);
            }
            // The end may lie outside the view; the nearest text position is used.
            let end = self.code_pos_clamped(to, size, text);
            if let (Some(end), Some(file)) = (end, self.code.active_mut()) {
                file.set_cursor(end, true);
            }
            self.code_changed();
            return;
        }
        let press = Pointer {
            position: from,
            down: true,
            pressed: true,
            ..Default::default()
        };
        self.feed(Input::from_pointer(press), size, text);
        const STEPS: u32 = 8;
        for i in 1..=STEPS {
            let position = from + (to - from) * (i as f32 / STEPS as f32);
            let held = Pointer {
                position,
                down: true,
                ..Default::default()
            };
            self.feed(Input::from_pointer(held), size, text);
        }
        let release = Pointer {
            position: to,
            released: true,
            ..Default::default()
        };
        self.feed(Input::from_pointer(release), size, text);
        self.state.end_edit_group();
    }

    fn pointer_input(&self) -> Input {
        Input::from_pointer(Pointer {
            position: self.ui.pointer_position(),
            ..Default::default()
        })
    }

    /// Turns the mouse wheel by `dy` pixels (positive scrolls the content down)
    /// with the pointer at `position`. Scrolls the panel or the text view under it.
    pub fn wheel(&mut self, position: Vec2, dy: f32, size: Vec2, text: &dyn TextMeasure) {
        let pointer = Pointer {
            position,
            scroll: Vec2::new(0.0, dy),
            ..Default::default()
        };
        self.feed(Input::from_pointer(pointer), size, text);
    }

    /// An editing key with modifiers. In the source editor `shift` extends the
    /// selection and `ctrl` moves by word; elsewhere it is [`press_key`](Self::press_key).
    pub fn key(&mut self, key: Key, shift: bool, ctrl: bool, size: Vec2, text: &dyn TextMeasure) {
        if self.code_active() {
            self.press_code_key(key, shift, ctrl);
        } else {
            self.press_key(key, size, text);
        }
    }

    /// Types characters into the focused field.
    pub fn type_text(&mut self, text: &str, size: Vec2, measure: &dyn TextMeasure) {
        if self.code_active() {
            if let Some(file) = self.code.active_mut() {
                file.insert(text);
            }
            self.code_changed();
            return;
        }
        let mut input = self.pointer_input();
        input.text = text.to_string();
        self.feed(input, size, measure);
    }

    /// Presses an editing key. In Scene mode with no field focused, Delete removes the
    /// selected entity.
    pub fn press_key(&mut self, key: Key, size: Vec2, measure: &dyn TextMeasure) {
        if self.code_active() {
            self.press_code_key(key, false, false);
            return;
        }
        if key == Key::Delete && self.ui.focused.is_none() && self.mode == Mode::Scene {
            if let Some(selected) = self.state.selected() {
                let _ = self.state.delete_entity(selected);
            }
            self.rebuild();
            return;
        }
        let mut input = self.pointer_input();
        input.keys.push(key);
        self.feed(input, size, measure);
        self.state.end_edit_group();
    }

    /// Handles Ctrl+Z (undo), Ctrl+Y and Ctrl+Shift+Z (redo), Ctrl+S (save the
    /// source files, then the scene), Ctrl+B (build) and Ctrl+D (duplicate).
    /// In Code mode undo and redo act on the text, and Ctrl+C, X, V and A copy,
    /// cut, paste and select all. Returns whether the combination is one of these.
    pub fn shortcut(&mut self, key: char, ctrl: bool, shift: bool) -> bool {
        if !ctrl {
            return false;
        }
        let code = self.mode == Mode::Code;
        match (key.to_ascii_lowercase(), shift) {
            ('z', false) if code => {
                if let Some(file) = self.code.active_mut() {
                    file.undo();
                }
            }
            ('y', _) | ('z', true) if code => {
                if let Some(file) = self.code.active_mut() {
                    file.redo();
                }
            }
            ('z', false) => {
                self.state.undo();
            }
            ('y', _) | ('z', true) => {
                self.state.redo();
            }
            ('s', _) => self.save_all(),
            ('b', _) => self.build(),
            ('c', _) if code => self.code.copy(),
            ('x', _) if code => self.code.cut(),
            ('v', _) if code => self.code.paste(),
            ('a', _) if code => {
                if let Some(file) = self.code.active_mut() {
                    file.select_all();
                }
            }
            ('d', _) if !code => {
                if let Some(selected) = self.state.selected() {
                    let _ = self.state.duplicate_entity(selected);
                }
            }
            _ => return false,
        }
        self.drafts.clear();
        self.code_changed();
        true
    }

    // ------------------------------------------------------------ code mode

    /// True when keys and typed text go to the source editor.
    fn code_active(&self) -> bool {
        self.mode == Mode::Code && self.ui.focused.is_none() && self.code.active().is_some()
    }

    /// Tells the source editor how many lines and columns the text view shows.
    /// Returns whether that changed.
    fn sync_view(&mut self, size: Vec2, text: &dyn TextMeasure) -> bool {
        if self.mode != Mode::Code {
            return false;
        }
        let Some(rect) = self.rect_of("code_view", size, text) else {
            return false;
        };
        let rows = (rect.height / self.grid.line_h).floor().max(1.0) as usize;
        let cols = ((rect.width - GUTTER_W - TEXT_PAD) / self.grid.char_w)
            .floor()
            .max(1.0) as usize;
        if rows == self.code.view_rows() && cols == self.code.view_cols() {
            return false;
        }
        self.code.set_view(rows, cols);
        true
    }

    /// Keeps the cursor in view and refreshes the document after a text change.
    fn code_changed(&mut self) {
        let (rows, cols) = (self.code.view_rows(), self.code.view_cols());
        if let Some(file) = self.code.active_mut() {
            file.ensure_visible(rows, cols);
        }
        self.rebuild();
    }

    /// The text position under `position`, if it is inside the text view.
    pub fn code_pos_at(&self, position: Vec2, size: Vec2, text: &dyn TextMeasure) -> Option<Pos> {
        let rect = self.rect_of("code_view", size, text)?;
        if !rect.contains(position) {
            return None;
        }
        self.code_pos_clamped(position, size, text)
    }

    /// Like [`code_pos_at`](Self::code_pos_at), but a position outside the view
    /// maps to the nearest line and column.
    fn code_pos_clamped(&self, position: Vec2, size: Vec2, text: &dyn TextMeasure) -> Option<Pos> {
        let rect = self.rect_of("code_view", size, text)?;
        let file = self.code.active()?;
        let row = ((position.y - rect.y) / self.grid.line_h).floor().max(0.0) as usize;
        let col = ((position.x - rect.x - GUTTER_W - TEXT_PAD) / self.grid.char_w + 0.5)
            .floor()
            .max(0.0) as usize;
        Some(Pos {
            line: file.scroll_line() + row,
            col: file.scroll_col() + col,
        })
    }

    /// Scrolls the text when the wheel turns over it.
    fn wheel_over_code(&mut self, input: &Input, size: Vec2, text: &dyn TextMeasure) {
        let wheel = input.pointer.scroll.y;
        if wheel == 0.0
            || self
                .code_pos_at(input.pointer.position, size, text)
                .is_none()
        {
            return;
        }
        let lines = (wheel / self.grid.line_h).round() as isize;
        let lines = if lines == 0 {
            wheel.signum() as isize
        } else {
            lines
        };
        self.scroll_code(lines);
    }

    /// Scrolls the text view by `lines` (negative is up).
    pub fn scroll_code(&mut self, lines: isize) {
        let rows = self.code.view_rows();
        if let Some(file) = self.code.active_mut() {
            file.scroll_by(lines, rows);
        }
        self.rebuild();
    }

    /// Presses an editing key in the source editor; `shift` extends the
    /// selection (Shift+Tab dedents), `ctrl` moves by word or to the document ends.
    pub fn press_code_key(&mut self, key: Key, shift: bool, ctrl: bool) {
        let Some(file) = self.code.active_mut() else {
            return;
        };
        let (word_left, word_right) = if ctrl {
            (Move::WordLeft, Move::WordRight)
        } else {
            (Move::Left, Move::Right)
        };
        match key {
            Key::SelectAll => file.select_all(),
            Key::Backspace => file.backspace(),
            Key::Delete => file.delete(),
            Key::Enter => file.newline(),
            Key::Tab if shift => file.dedent(),
            Key::Tab => file.tab(),
            Key::Left => file.move_cursor(word_left, shift),
            Key::Right => file.move_cursor(word_right, shift),
            Key::Up => file.move_cursor(Move::Up, shift),
            Key::Down => file.move_cursor(Move::Down, shift),
            Key::Home => file.move_cursor(if ctrl { Move::DocStart } else { Move::Home }, shift),
            Key::End => file.move_cursor(if ctrl { Move::DocEnd } else { Move::End }, shift),
            Key::Escape => {
                let at = file.cursor();
                file.set_cursor(at, false);
            }
        }
        self.code_changed();
    }

    /// A cursor movement the editing keys do not cover (PageUp, PageDown).
    pub fn code_move(&mut self, movement: Move, extend: bool) {
        if let Some(file) = self.code.active_mut() {
            file.move_cursor(movement, extend);
        }
        self.code_changed();
    }

    /// Saves the dirty source files, then the scene.
    pub fn save_all(&mut self) {
        let saved = match self.code.save_all() {
            Ok(n) => n,
            Err(err) => {
                self.state.set_status(err);
                return;
            }
        };
        let scene = self.state.save();
        if saved > 0 && scene.is_ok() {
            let files = if saved == 1 {
                "1 source file".to_string()
            } else {
                format!("{saved} source files")
            };
            self.state
                .set_status(format!("Saved {files} and the scene"));
        }
    }

    /// Saves the dirty source files so Play, Reload code and Export see what is
    /// on screen. A failure is reported in the status bar and returns false.
    fn save_sources(&mut self) -> bool {
        match self.code.save_all() {
            Ok(_) => true,
            Err(err) => {
                self.state.set_status(err);
                false
            }
        }
    }

    /// Starts the game (after saving the source files) or stops it.
    pub fn toggle_play(&mut self) {
        if self.state.play_state() == PlayState::Stopped && !self.save_sources() {
            return;
        }
        self.state.toggle_play();
    }

    /// Saves the source files, then loads the module's components and systems.
    pub fn reload_code(&mut self) {
        if self.state.play_state() == PlayState::Stopped && !self.save_sources() {
            return;
        }
        self.state.reload_module();
    }

    /// Saves the source files, then exports the game with the edited scene.
    pub fn export(&mut self) {
        if !self.save_sources() {
            return;
        }
        self.state.export();
    }

    /// Saves the dirty source files, builds the module and collects the
    /// compiler's messages into the Problems panel. A successful build reloads
    /// the module's components and systems.
    pub fn build(&mut self) {
        if self.state.play_state() == PlayState::Playing {
            self.state.set_status("Stop the game before building");
            return;
        }
        if let Err(err) = self.code.save_all() {
            self.state.set_status(err);
            return;
        }
        let outcome = self.runner.build(self.state.project());
        self.code.refresh_files();
        let (errors, warnings) = (outcome.error_count(), outcome.warning_count());
        let success = outcome.success;
        self.code.set_diagnostics(outcome.diagnostics);
        if success {
            match self.runner.artifact() {
                Some(wasm) => self.state.reload_module_from(&wasm),
                None => self.state.reload_module(),
            }
            let loaded = self.state.status().to_string();
            self.code.set_build_status("Build succeeded");
            self.state
                .set_status(format!("Build succeeded ({warnings} warnings) - {loaded}"));
        } else {
            self.code.set_build_status("Build failed");
            self.state.set_status(format!(
                "Build failed: {errors} errors, {warnings} warnings"
            ));
        }
        self.rebuild();
    }

    /// Opens the source of the system `name` in Code mode, the cursor on its registration.
    pub fn jump_to_system(&mut self, name: &str) {
        let Some((path, line, column)) = self.code.find_system(name) else {
            self.state
                .set_status(format!("No source found for system {name}"));
            return;
        };
        self.set_mode(Mode::Code);
        match self.code.open_at(&path, line, column) {
            Ok(()) => self.state.set_status(format!("{path}:{line}")),
            Err(err) => self.state.set_status(err),
        }
        self.code_changed();
    }

    /// Opens the file of problem `index` at its line.
    pub fn open_problem(&mut self, index: usize) {
        let Some(problem) = self.code.diagnostics().get(index).cloned() else {
            return;
        };
        let Some(file) = problem.file else {
            self.state.set_status(problem.message);
            return;
        };
        match self
            .code
            .open_at(&file, problem.line.max(1), problem.column.max(1))
        {
            Ok(()) => self.state.set_status(format!("{}:{}", file, problem.line)),
            Err(err) => self.state.set_status(err),
        }
        self.code_changed();
    }

    /// Puts the full text of a mod line of the Code section in the status bar.
    fn show_mod_line(&mut self, id: &str) {
        let Some(selected) = self.state.selected() else {
            return;
        };
        let text = if let Some(mod_id) = id.strip_prefix("mod_error:") {
            self.state
                .mod_errors()
                .into_iter()
                .find(|e| e.starts_with(&format!("mod {mod_id}: ")))
        } else {
            let (systems, near) = (
                self.state.entity_systems(selected),
                self.state.entity_systems_nearly(selected),
            );
            [("applying", systems), ("near", near)]
                .into_iter()
                .flat_map(|(kind, list)| list.into_iter().map(move |s| (kind, s)))
                .find(|(kind, s)| {
                    let prefix = if *kind == "applying" {
                        "code"
                    } else {
                        "code_near"
                    };
                    system_id(prefix, s) == id
                })
                .map(|(_, s)| code_line(&s, id.starts_with("modcode_near")))
        };
        if let Some(text) = text {
            self.state.set_status(text);
        }
    }

    /// Writes a game module (`Cargo.toml`, `src/lib.rs`) into a project that has none.
    fn create_module(&mut self) {
        let name = self.state.project().name.clone();
        match crate::project::scaffold_module(self.code.root(), &name) {
            Ok(_) => {
                self.code.refresh_files();
                if let Err(err) = self.code.open_file("src/lib.rs") {
                    self.state.set_status(err);
                } else {
                    self.state
                        .set_status("Created the game module; press Build to compile it");
                }
            }
            Err(err) => self.state.set_status(err.to_string()),
        }
    }

    /// Inserts a new component or system declaration at the cursor.
    fn scaffold(&mut self, component: bool) {
        let schema = self.state.module_schema().cloned();
        let result = if component {
            self.code.new_component(schema.as_ref())
        } else {
            self.code.new_system(schema.as_ref())
        };
        match result {
            Ok(done) => self.state.set_status(format!(
                "Added {} in {}; build to load it",
                done.name, done.path
            )),
            Err(err) => self.state.set_status(err),
        }
        self.code_changed();
    }

    fn apply_click(&mut self, id: &str) {
        if id == "open_project" {
            self.request = Some(GuiRequest::Open);
        } else if id == "close_project" {
            self.request = Some(GuiRequest::Close);
        } else if let Some(index) = id.strip_prefix("entity:").and_then(|n| n.parse().ok()) {
            self.state.select(index);
        } else if let Some(path) = id.strip_prefix("scene:") {
            // Errors reach the status bar from the state, here and below.
            self.drafts.clear();
            let _ = self.state.open_scene(path);
        } else if let Some(path) = id.strip_prefix("ui:") {
            let _ = self.state.open_ui(path);
        } else if let Some(path) = id.strip_prefix("image:") {
            let _ = self.state.open_image(path);
        } else if let Some(index) = id.strip_prefix("ui_node:").and_then(|n| n.parse().ok()) {
            self.state.select_ui_node(Some(index));
        } else if id == "preview_close" {
            self.state.close_preview();
        } else if id == "refresh_files" {
            self.state.refresh_files();
        } else if let Some(name) = id.strip_prefix("mod:") {
            let about = self.state.files().mods.iter().find(|m| m.id == name);
            if let Some(text) = about.map(|m| format!("Mod {}: {}", m.id, m.about)) {
                self.state.set_status(text);
            }
        } else if id == "mode_scene" {
            self.set_mode(Mode::Scene);
        } else if id == "mode_code" {
            self.set_mode(Mode::Code);
        } else if id == "build" {
            self.build();
        } else if id == "create_module" {
            self.create_module();
        } else if id == "new_component" {
            self.scaffold(true);
        } else if id == "new_system" {
            self.scaffold(false);
        } else if let Some(path) = id.strip_prefix("file:") {
            if let Err(err) = self.code.open_file(path) {
                self.state.set_status(err);
            }
        } else if let Some(index) = id.strip_prefix("tab:").and_then(|n| n.parse().ok()) {
            self.code.activate(index);
        } else if let Some(index) = id.strip_prefix("tab_close:").and_then(|n| n.parse().ok()) {
            if let Err(err) = self.code.close(index) {
                self.state
                    .set_status(format!("{err}; save it first (Ctrl+S)"));
            }
        } else if let Some(index) = id
            .strip_prefix("problem:")
            .and_then(|n| n.parse::<usize>().ok())
        {
            self.open_problem(index);
        } else if id.starts_with("modcode") || id.starts_with("mod_error:") {
            self.show_mod_line(id);
        } else if let Some(name) = id
            .strip_prefix("code:")
            .or_else(|| id.strip_prefix("code_near:"))
        {
            let name = name.to_string();
            self.jump_to_system(&name);
        } else if id == "play" {
            self.toggle_play();
        } else if id == "pause" {
            self.state.toggle_pause();
        } else if id == "step" {
            self.state.step_once(STEP_DT);
        } else if let Some(bits) = id.strip_prefix("live:").and_then(|n| n.parse::<u64>().ok()) {
            if let Some(entity) = bevy_ecs::entity::Entity::try_from_bits(bits) {
                self.state.select_live(entity);
            }
        } else if id == "live_prev" || id == "live_next" {
            let page = self.state.live_filter().map_or(0, |f| f.page);
            let page = if id == "live_next" {
                page + 1
            } else {
                page.saturating_sub(1)
            };
            self.state.live_page(page);
        } else if id == "reload_code" {
            self.reload_code();
        } else if let Some(name) = id.strip_prefix("component_remove:") {
            if let Some(selected) = self.state.selected() {
                let _ = self.state.remove_component(selected, name);
            }
        } else if id == "export" {
            self.export();
        } else if id == "save" {
            self.save_all();
        } else if id == "entity_add" {
            let _ = self.state.add_entity();
        } else if id == "entity_duplicate" {
            if let Some(selected) = self.state.selected() {
                let _ = self.state.duplicate_entity(selected);
            }
        } else if id == "entity_delete"
            && let Some(selected) = self.state.selected()
        {
            let _ = self.state.delete_entity(selected);
        }
    }

    /// The draw list for the current state, hover taken from `pointer`.
    pub fn draw(&mut self, size: Vec2, text: &dyn TextMeasure, pointer: Vec2) -> DrawList {
        if self.sync_view(size, text) {
            self.code_changed();
        }
        let laid_out = self.layout(size, text);
        self.ui.update(
            &mut self.document,
            &laid_out,
            Pointer {
                position: pointer,
                ..Default::default()
            },
        );
        draw_with(&self.document, &laid_out, &self.ui, text)
    }
}
