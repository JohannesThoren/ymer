//! The documents of the screens that are not a project: the welcome screen
//! (start page and New project form) and the "Discard changes?" question.

use ymer_ui::prelude::*;

use super::{APP_NAME, NewProjectForm, Welcome};
use crate::gui::theme;
use crate::recents::Recents;

pub const OPEN_DIALOG: &str = "welcome_open";
pub const NEW_PROJECT: &str = "welcome_new";
pub const PATH_INPUT: &str = "path_input";
pub const OPEN_PATH: &str = "path_open";
pub const NEW_NAME: &str = "new_name";
pub const NEW_FOLDER: &str = "new_folder";
pub const NEW_CREATE: &str = "new_create";
pub const NEW_CANCEL: &str = "new_cancel";
pub const CONFIRM_SAVE: &str = "confirm_save";
pub const CONFIRM_DISCARD: &str = "confirm_discard";
pub const CONFIRM_CANCEL: &str = "confirm_cancel";

const CARD_WIDTH: f32 = 560.0;
const ERROR: Color = Color::rgb(0.90, 0.48, 0.46);

fn text(size: f32, color: Color) -> Style {
    Style::default().with_font_size(size).with_color(color)
}

fn button(id: &str, label: &str, width: f32, color: Color) -> Node {
    Node::button(id, label).with_style(
        Style::default()
            .with_size(Size::Fixed(width), Size::Fixed(30.0))
            .with_text_align(TextAlign::Center)
            .with_font_size(13.0)
            .with_color(theme::TEXT)
            .with_background(color)
            .with_radius(3.0),
    )
}

fn input(id: &str, value: &str, placeholder: &str) -> Node {
    Node::text_input(id, value)
        .with_placeholder(placeholder)
        .with_style(
            Style::default()
                .with_size(Size::Fill, Size::Fixed(30.0))
                .with_padding(Edges::new(8.0, 4.0, 0.0, 0.0))
                .with_text_align(TextAlign::Middle)
                .with_font_size(13.0)
                .with_color(theme::TEXT)
                .with_background(theme::BG)
                .with_radius(3.0),
        )
}

fn row() -> Node {
    Node::panel().with_style(
        Style::row()
            .with_size(Size::Fill, Size::Fixed(30.0))
            .with_gap(8.0)
            .with_align(Align::Center),
    )
}

fn heading(label: &str) -> Node {
    Node::label(label)
        .with_style(text(12.0, theme::DIM).with_padding(Edges::new(0.0, 0.0, 10.0, 0.0)))
}

/// The page: a dark background and one card in the middle.
fn page(card: Node) -> Document {
    Document::new(
        Node::panel()
            .with_style(
                Style::column()
                    .with_size(Size::Fill, Size::Fill)
                    .with_align(Align::Center)
                    .with_justify(Justify::Center)
                    .with_background(theme::BG),
            )
            .with_child(card),
    )
}

fn card() -> Node {
    Node::panel().with_id("card").with_style(
        Style::column()
            .with_size(Size::Fixed(CARD_WIDTH), Size::Auto)
            .with_padding(Edges::all(28.0))
            .with_gap(8.0)
            .with_background(theme::PANEL)
            .with_radius(6.0),
    )
}

fn status_line(welcome: &Welcome) -> Node {
    let looks_like_error = welcome.status.starts_with("Not a Ymer project")
        || welcome.status.starts_with("Cannot")
        || welcome.status.starts_with("Path does not")
        || welcome.status.starts_with("Enter ")
        || welcome.status.starts_with("invalid");
    let color = if looks_like_error { ERROR } else { theme::DIM };
    Node::label(welcome.status.clone())
        .with_id("status")
        .with_style(
            text(12.0, color)
                .with_size(Size::Fill, Size::Fixed(18.0))
                .with_padding(Edges::new(0.0, 0.0, 4.0, 0.0)),
        )
}

pub fn welcome_document(welcome: &Welcome, recents: &Recents) -> Document {
    let title = Node::label(APP_NAME)
        .with_id("title")
        .with_style(text(30.0, theme::TAG_MODULE));
    let card = match &welcome.form {
        Some(form) => new_project_card(card().with_child(title), welcome, form),
        None => start_card(card().with_child(title), welcome, recents),
    };
    page(card)
}

fn start_card(card: Node, welcome: &Welcome, recents: &Recents) -> Node {
    let mut card = card
        .with_child(
            Node::label("No project is open. Open a project to start.")
                .with_id("message")
                .with_style(text(15.0, theme::TEXT).with_padding(Edges::new(0.0, 0.0, 0.0, 10.0))),
        )
        .with_child(
            row()
                .with_child(button(
                    OPEN_DIALOG,
                    "Open project...",
                    150.0,
                    theme::SELECTED,
                ))
                .with_child(button(NEW_PROJECT, "New project...", 150.0, theme::BUTTON)),
        )
        .with_child(heading("Project folder or project.ymer path"))
        .with_child(
            row()
                .with_child(input(
                    PATH_INPUT,
                    &welcome.path_text,
                    "/path/to/project  (Enter opens)",
                ))
                .with_child(button(OPEN_PATH, "Open", 80.0, theme::PLAY)),
        )
        .with_child(status_line(welcome))
        .with_child(heading("Recent projects"));
    if recents.entries().is_empty() {
        card = card.with_child(
            Node::label("No recent projects yet.")
                .with_id("no_recents")
                .with_style(text(13.0, theme::FAINT)),
        );
    }
    for (index, path) in recents.entries().iter().enumerate() {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let label = format!("{name}    {}", path.display());
        card = card.with_child(
            Node::button(format!("recent:{index}"), label).with_style(
                Style::default()
                    .with_size(Size::Fill, Size::Fixed(28.0))
                    .with_padding(Edges::new(10.0, 4.0, 0.0, 0.0))
                    .with_text_align(TextAlign::Middle)
                    .with_font_size(13.0)
                    .with_color(theme::TEXT)
                    .with_background(theme::SECTION)
                    .with_radius(3.0),
            ),
        );
    }
    card
}

fn new_project_card(card: Node, welcome: &Welcome, form: &NewProjectForm) -> Node {
    let folder = form.folder.trim_end_matches(['/', '\\']);
    let name = form.name.trim();
    let target = if name.is_empty() {
        format!("Creates a new project folder inside {folder}")
    } else {
        format!("Creates {folder}/{name}")
    };
    card.with_child(
        Node::label("New project")
            .with_id("message")
            .with_style(text(15.0, theme::TEXT).with_padding(Edges::new(0.0, 0.0, 0.0, 10.0))),
    )
    .with_child(heading("Name"))
    .with_child(input(NEW_NAME, &form.name, "my-game"))
    .with_child(heading("Folder"))
    .with_child(input(NEW_FOLDER, &form.folder, "/path/to/folder"))
    .with_child(
        Node::label(target)
            .with_id("new_target")
            .with_style(text(12.0, theme::FAINT).with_padding(Edges::new(0.0, 0.0, 6.0, 0.0))),
    )
    .with_child(status_line(welcome))
    .with_child(
        row()
            .with_child(button(NEW_CREATE, "Create", 110.0, theme::PLAY))
            .with_child(button(NEW_CANCEL, "Cancel", 110.0, theme::BUTTON)),
    )
}

/// "Discard changes?" with Save, Discard and Cancel.
pub fn confirm_document(project: &str) -> Document {
    page(
        card()
            .with_child(
                Node::label("Discard changes?")
                    .with_id("confirm_title")
                    .with_style(text(22.0, theme::TEXT)),
            )
            .with_child(
                Node::label(format!(
                    "{project} has unsaved changes. Save them, discard them, or cancel."
                ))
                .with_id("confirm_message")
                .with_style(text(13.0, theme::DIM).with_padding(Edges::new(0.0, 0.0, 0.0, 12.0))),
            )
            .with_child(
                row()
                    .with_child(button(CONFIRM_SAVE, "Save", 110.0, theme::PLAY))
                    .with_child(button(CONFIRM_DISCARD, "Discard", 110.0, theme::STOP))
                    .with_child(button(CONFIRM_CANCEL, "Cancel", 110.0, theme::BUTTON)),
            ),
    )
}
