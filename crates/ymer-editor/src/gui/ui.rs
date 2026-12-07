//! The editor's UI as a `ymer-ui` document, built from [`EditorState`].
//!
//! Node ids used for interaction: `entity:<index>` (hierarchy rows),
//! `entity_add`, `entity_duplicate`, `entity_delete`, `save`, `play`, `export`,
//! `reload_code`, `edit:<Component>.<field>[.<element>]` (inspector input
//! widgets), `component_remove:<Component>` (header button), `add_component`
//! (dropdown), and in the Code section `code:<system>`, `code_near:<system>`,
//! `code_status` and `unused:<Component>`.

use std::collections::HashMap;

use ymer_ui::prelude::*;
use ymer_ui::{Input, Key};

use super::code::describe_system;
use super::edit::{EditKind, EditWidget, InspectorItem};
use super::state::{EditorState, InspectorRow, PlayState};

/// Text typed into an inspector text field and not yet committed (by Enter or
/// by leaving the field), keyed by widget id.
type Drafts = HashMap<String, String>;

mod theme {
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
const HEADER_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 24.0;

fn text(size: f32, color: Color) -> Style {
    Style::default().with_font_size(size).with_color(color)
}

fn panel_header(title: &str) -> Node {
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

fn small_button(id: &str, label: &str, width: f32) -> Node {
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
    Node::panel()
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(HEADER_HEIGHT))
                .with_padding(Edges::symmetric(12.0, 0.0))
                .with_gap(4.0)
                .with_align(Align::Center)
                .with_background(theme::HEADER),
        )
        .with_child(Node::label("Hierarchy").with_style(text(13.0, theme::DIM)))
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
        .with_child(small_button("entity_add", "+", 24.0))
        .with_child(small_button("entity_duplicate", "Dup", 38.0))
        .with_child(small_button("entity_delete", "Del", 34.0))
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
            Node::panel()
                .with_style(
                    Style::column()
                        .with_size(Size::Fill, Size::Fill)
                        .with_padding(Edges::symmetric(0.0, 4.0))
                        .with_clip(true),
                )
                .with_children(rows),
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
    match state.selected().and_then(|i| state.entities().get(i)) {
        None => {
            body = body.with_child(
                Node::label("Select an entity in the hierarchy")
                    .with_style(text(13.0, theme::FAINT).with_padding(Edges::all(12.0))),
            );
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
            if state.play_state() == PlayState::Playing {
                // The running world's values, read-only.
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
            } else {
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

/// The "Code" section: the module systems that run on the entity, those one
/// component short, or why there is nothing to show.
fn code_section(mut body: Node, state: &EditorState, selected: usize) -> Node {
    let line = |id: String, content: String, color: Color| {
        Node::label(content)
            .with_id(id)
            .with_style(text(12.0, color).with_padding(Edges::new(12.0, 12.0, 3.0, 3.0)))
    };
    body = body.with_child(section_header("code_header", "Code", "systems that run on this entity"));
    match state.module_schema() {
        None => {
            let text = match state.module_error() {
                Some(error) => format!("Code not loaded: {}", error.lines().next().unwrap_or("")),
                None => "Code not loaded. Press Reload code.".to_string(),
            };
            body = body.with_child(line("code_status".into(), text, theme::FAINT));
        }
        Some(_) => {
            let applying = state.entity_systems(selected);
            if applying.is_empty() {
                body = body.with_child(line(
                    "code_none".into(),
                    "No system runs on this entity".into(),
                    theme::FAINT,
                ));
            }
            for system in &applying {
                body = body.with_child(line(format!("code:{}", system.name), describe_system(system), theme::TEXT));
            }
            for system in state.entity_systems_nearly(selected) {
                let text = format!("{} - needs {}", system.name, system.missing.join(", "));
                body = body.with_child(line(format!("code_near:{}", system.name), text, theme::FAINT));
            }
        }
    }
    body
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
    let mut row = Node::panel()
        .with_id(format!("field:{component}.{name}"))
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
            row = row.with_child(
                Node::label(widget.label.clone())
                    .with_style(text(11.0, theme::FAINT).with_size(Size::Fixed(8.0), Size::Auto)),
            );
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
            Node::label(if dynamic { "module" } else { "engine" }).with_style(text(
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
                .with_style(text(13.0, theme::DIM).with_size(Size::Fixed(96.0), Size::Auto)),
        )
        .with_child(Node::label(value).with_style(text(13.0, theme::TEXT)))
}

fn top_bar(state: &EditorState) -> Node {
    let title = if state.is_dirty() {
        format!("{} *", state.project().name)
    } else {
        state.project().name.clone()
    };
    let playing = state.play_state() == PlayState::Playing;
    let button = |id: &str, label: &str, color: Color| {
        Node::button(id, label).with_style(
            Style::default()
                .with_size(Size::Fixed(if id == "reload_code" { 100.0 } else { 76.0 }), Size::Fixed(26.0))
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
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
        .with_child(button("reload_code", "Reload code", theme::BUTTON))
        .with_child(button("save", "Save", theme::BUTTON))
        .with_child(button(
            "play",
            if playing { "Stop" } else { "Play" },
            if playing { theme::STOP } else { theme::PLAY },
        ))
        .with_child(button("export", "Export", theme::BUTTON))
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
    build_document_with(state, &Drafts::new())
}

fn build_document_with(state: &EditorState, drafts: &Drafts) -> Document {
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
            .with_child(top_bar(state))
            .with_child(
                Node::panel()
                    .with_style(
                        Style::row()
                            .with_size(Size::Fill, Size::Fill)
                            .with_gap(1.0)
                            .with_background(theme::BORDER),
                    )
                    .with_child(hierarchy(state))
                    .with_child(viewport())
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
}

impl EditorGui {
    pub fn new(state: EditorState) -> Self {
        let document = build_document(&state);
        Self {
            state,
            document,
            ui: State::default(),
            drafts: Drafts::new(),
        }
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
        let mut next = build_document_with(&self.state, &self.drafts);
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
        let laid_out = self.layout(size, text);
        let before = self.ui.focused.clone();
        let events = self.ui.update_with(&mut self.document, &laid_out, &input);
        self.apply_events(&events, before);
        self.rebuild();
        events
    }

    fn apply_events(&mut self, events: &Events, focus_before: Option<String>) {
        for id in &events.clicked {
            self.apply_click(id);
        }
        for (id, text) in &events.texts {
            if id.starts_with("edit:") {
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
        let Some(selected) = self.state.selected() else { return };
        let Some(name) = self.state.addable_components(selected).into_iter().nth(choice) else {
            return;
        };
        // Errors reach the status bar from `add_component`.
        let _ = self.state.add_component(selected, &name);
    }

    /// Applies an inspector widget's value to the selected entity.
    fn edit_widget(&mut self, id: &str, text: &str, live: bool) {
        let Some(selected) = self.state.selected() else { return };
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
        let press = Pointer { position, down: true, pressed: true, ..Default::default() };
        self.feed(Input::from_pointer(press), size, text);
        let release = Pointer { position, released: true, ..Default::default() };
        let events = self.feed(Input::from_pointer(release), size, text);
        self.pick_in_viewport(position, size, text);
        self.state.end_edit_group();
        self.rebuild();
        events
    }

    fn pick_in_viewport(&mut self, position: Vec2, size: Vec2, text: &dyn TextMeasure) {
        if self.state.play_state() == PlayState::Playing {
            return;
        }
        let Some(view) = self.rect_of("viewport_view", size, text) else { return };
        if !view.contains(position) {
            return;
        }
        // The image is blitted at the rounded corner, at the rounded size.
        let (w, h) = (view.width.round() as u32, view.height.round() as u32);
        let (x, y) = (position.x - view.x.round(), position.y - view.y.round());
        match self.state.pick_at(x, y, w, h) {
            Some(index) => self.state.select(index),
            None => self.state.deselect(),
        }
    }

    /// Presses at `from`, moves to `to` in a few steps and releases there.
    pub fn drag(&mut self, from: Vec2, to: Vec2, size: Vec2, text: &dyn TextMeasure) {
        let press = Pointer { position: from, down: true, pressed: true, ..Default::default() };
        self.feed(Input::from_pointer(press), size, text);
        const STEPS: u32 = 8;
        for i in 1..=STEPS {
            let position = from + (to - from) * (i as f32 / STEPS as f32);
            let held = Pointer { position, down: true, ..Default::default() };
            self.feed(Input::from_pointer(held), size, text);
        }
        let release = Pointer { position: to, released: true, ..Default::default() };
        self.feed(Input::from_pointer(release), size, text);
        self.state.end_edit_group();
    }

    fn pointer_input(&self) -> Input {
        Input::from_pointer(Pointer { position: self.ui.pointer_position(), ..Default::default() })
    }

    /// Types characters into the focused field.
    pub fn type_text(&mut self, text: &str, size: Vec2, measure: &dyn TextMeasure) {
        let mut input = self.pointer_input();
        input.text = text.to_string();
        self.feed(input, size, measure);
    }

    /// Presses an editing key. With no field focused, Delete removes the
    /// selected entity.
    pub fn press_key(&mut self, key: Key, size: Vec2, measure: &dyn TextMeasure) {
        if key == Key::Delete && self.ui.focused.is_none() {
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

    /// Handles Ctrl+Z (undo), Ctrl+Y and Ctrl+Shift+Z (redo), Ctrl+S (save)
    /// and Ctrl+D (duplicate). Returns whether the combination is one of these.
    pub fn shortcut(&mut self, key: char, ctrl: bool, shift: bool) -> bool {
        if !ctrl {
            return false;
        }
        match (key.to_ascii_lowercase(), shift) {
            ('z', false) => {
                self.state.undo();
            }
            ('y', _) | ('z', true) => {
                self.state.redo();
            }
            ('s', _) => {
                let _ = self.state.save();
            }
            ('d', _) => {
                if let Some(selected) = self.state.selected() {
                    let _ = self.state.duplicate_entity(selected);
                }
            }
            _ => return false,
        }
        self.drafts.clear();
        self.rebuild();
        true
    }

    fn apply_click(&mut self, id: &str) {
        if let Some(index) = id.strip_prefix("entity:").and_then(|n| n.parse().ok()) {
            self.state.select(index);
        } else if id == "play" {
            self.state.toggle_play();
        } else if id == "reload_code" {
            self.state.reload_module();
        } else if let Some(name) = id.strip_prefix("component_remove:") {
            if let Some(selected) = self.state.selected() {
                let _ = self.state.remove_component(selected, name);
            }
        } else if id == "export" {
            self.state.export();
        } else if id == "save" {
            let _ = self.state.save();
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
