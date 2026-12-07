//! The editor's UI as a `ymer-ui` document, built from [`EditorState`].
//!
//! Node ids used for interaction: `entity:<index>` (hierarchy rows), `play`,
//! `export`.

use ymer_ui::prelude::*;

use super::state::{EditorState, InspectorRow, PlayState};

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
        .with_child(panel_header("Hierarchy"))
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
                    Node::panel()
                        .with_style(
                            Style::stack()
                                .with_size(Size::Fill, Size::Fill)
                                .with_background(theme::VIEWPORT),
                        )
                        .with_child(
                            Node::label("Viewport").with_style(
                                text(13.0, theme::DIM)
                                    .with_anchor(Anchor::TopLeft)
                                    .with_offset(Vec2::new(12.0, 10.0)),
                            ),
                        )
                        .with_child(
                            Node::label("Scene view will appear here")
                                .with_style(text(13.0, theme::FAINT).with_anchor(Anchor::Center)),
                        ),
                ),
        )
}

fn inspector(state: &EditorState) -> Node {
    let mut body = Node::panel().with_style(
        Style::column()
            .with_size(Size::Fill, Size::Fill)
            .with_clip(true),
    );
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
            let mut component = String::new();
            for row in state.inspector_rows() {
                match row {
                    InspectorRow::Component { name, dynamic } => {
                        component = name.clone();
                        body = body.with_child(component_header(&name, dynamic));
                    }
                    InspectorRow::Field { name, value } => {
                        body = body.with_child(field_row(&component, &name, &value));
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

fn component_header(name: &str, dynamic: bool) -> Node {
    Node::panel()
        .with_id(format!("component:{name}"))
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(26.0))
                .with_padding(Edges::symmetric(12.0, 0.0))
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
        )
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
    let playing = state.play_state() == PlayState::Playing;
    let button = |id: &str, label: &str, color: Color| {
        Node::button(id, label).with_style(
            Style::default()
                .with_size(Size::Fixed(76.0), Size::Fixed(26.0))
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
            Node::label(state.project().name.clone())
                .with_id("project_name")
                .with_style(text(15.0, theme::TEXT).with_padding(Edges::new(10.0, 0.0, 0.0, 0.0))),
        )
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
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
                    .with_child(inspector(state)),
            )
            .with_child(status_bar(state)),
    )
}

/// The editor state plus its UI document and pointer state.
pub struct EditorGui {
    state: EditorState,
    document: Document,
    ui: State,
}

impl EditorGui {
    pub fn new(state: EditorState) -> Self {
        let document = build_document(&state);
        Self {
            state,
            document,
            ui: State::default(),
        }
    }

    pub fn state(&self) -> &EditorState {
        &self.state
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
        let mut next = build_document(&self.state);
        next.carry_view_state_from(&self.document);
        self.document = next;
    }

    pub fn layout(&self, size: Vec2, text: &dyn TextMeasure) -> ymer_ui::LaidOut {
        layout(&self.document, Rect::new(0.0, 0.0, size.x, size.y), text)
    }

    pub fn rect_of(&self, id: &str, size: Vec2, text: &dyn TextMeasure) -> Option<Rect> {
        self.layout(size, text).rect(id)
    }

    /// Simulates a press and release at `position` and applies what was clicked.
    pub fn click_at(&mut self, position: Vec2, size: Vec2, text: &dyn TextMeasure) -> Events {
        let laid_out = self.layout(size, text);
        self.ui.update(
            &mut self.document,
            &laid_out,
            Pointer {
                position,
                down: true,
                pressed: true,
                ..Default::default()
            },
        );
        let events = self.ui.update(
            &mut self.document,
            &laid_out,
            Pointer {
                position,
                released: true,
                ..Default::default()
            },
        );
        for id in &events.clicked {
            self.apply_click(id);
        }
        self.rebuild();
        events
    }

    fn apply_click(&mut self, id: &str) {
        if let Some(index) = id.strip_prefix("entity:").and_then(|n| n.parse().ok()) {
            self.state.select(index);
        } else if id == "play" {
            self.state.toggle_play();
        } else if id == "export" {
            self.state.set_status("Export is not wired up yet");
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
