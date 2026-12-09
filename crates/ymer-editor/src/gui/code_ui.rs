//! The centre of Code mode as `ymer-ui` nodes: file list, tabs, the text view
//! (line numbers, highlighted tokens, selection, caret) and the Problems panel.
//!
//! The text view is one clipped stack of absolutely placed nodes, one label
//! per token, on a fixed grid: a column is [`CHAR_W`] px, a line [`LINE_H`] px.
//! Text is drawn in a monospace font at [`CODE_FONT_SIZE`], which the software
//! renderer maps to the bundled mono font, so columns line up with the grid.

use ymer_ui::prelude::*;

use super::build::Level;
use super::highlight::{LexState, TokenKind, highlight_with};
use super::source::{CodeEditor, Pos, SourceFile};
use super::state::EditorState;
use super::ui::{panel_header, small_button, text, theme};

/// Font size of the code text. The renderer draws text of exactly this size in the mono font.
pub const CODE_FONT_SIZE: f32 = 15.47;
/// Width of one column, in px. DejaVu Sans Mono is 0.602 em wide and the font size is a
/// line height (1.164 em), so 15.47 gives 8 px.
pub const CHAR_W: f32 = 8.0;
/// Height of one line, in px.
pub const LINE_H: f32 = 18.0;
/// The code text's grid in logical pixels, for one UI scale: the column width
/// and the line height are whole physical pixels (`advance_px`, `line_px`), so
/// the monospace text stays exactly on its grid when the UI is scaled. At
/// scale 1 it is [`CHAR_W`] x [`LINE_H`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CodeGrid {
    pub char_w: f32,
    pub line_h: f32,
}

impl CodeGrid {
    pub const BASE: Self = Self {
        char_w: CHAR_W,
        line_h: LINE_H,
    };

    /// The grid for `scale`: the base cell in physical pixels, rounded to whole
    /// pixels, and back to logical pixels.
    pub fn for_scale(scale: f32) -> Self {
        let scale = scale.max(0.01);
        Self {
            char_w: (CHAR_W * scale).round().max(1.0) / scale,
            line_h: (LINE_H * scale).round().max(1.0) / scale,
        }
    }

    /// The column width in physical pixels.
    pub fn advance_px(&self, scale: f32) -> u32 {
        (self.char_w * scale).round().max(1.0) as u32
    }

    /// The line height in physical pixels.
    pub fn line_px(&self, scale: f32) -> u32 {
        (self.line_h * scale).round().max(1.0) as u32
    }
}

/// Width of the line number gutter, in px.
pub const GUTTER_W: f32 = 54.0;
/// Space between the gutter and the first column, in px.
pub const TEXT_PAD: f32 = 8.0;

const FILES_W: f32 = 190.0;
const PROBLEMS_H: f32 = 150.0;
const TAB_BAR_H: f32 = 30.0;

mod colors {
    use ymer_ui::Color;

    pub const TEXT: Color = Color::rgb(0.840, 0.860, 0.900);
    pub const KEYWORD: Color = Color::rgb(0.790, 0.560, 0.860);
    pub const STRING: Color = Color::rgb(0.640, 0.810, 0.540);
    pub const COMMENT: Color = Color::rgb(0.420, 0.480, 0.560);
    pub const NUMBER: Color = Color::rgb(0.930, 0.720, 0.470);
    pub const TYPE: Color = Color::rgb(0.450, 0.790, 0.810);
    pub const FUNCTION: Color = Color::rgb(0.560, 0.730, 0.960);
    pub const MACRO: Color = Color::rgb(0.920, 0.630, 0.540);
    pub const LIFETIME: Color = Color::rgb(0.870, 0.720, 0.460);
    pub const ATTRIBUTE: Color = Color::rgb(0.620, 0.650, 0.520);
    pub const SELECTION: Color = Color::rgba(0.250, 0.420, 0.700, 0.55);
    pub const CURRENT_LINE: Color = Color::rgba(1.0, 1.0, 1.0, 0.045);
    pub const CARET: Color = Color::rgb(0.950, 0.950, 0.980);
    pub const ERROR: Color = Color::rgb(0.920, 0.380, 0.380);
    pub const WARNING: Color = Color::rgb(0.930, 0.760, 0.380);
    pub const NOTE: Color = Color::rgb(0.560, 0.700, 0.900);
    pub const GUTTER: Color = Color::rgb(0.095, 0.105, 0.128);
}

/// The colour of a token kind.
pub fn token_color(kind: TokenKind) -> Color {
    match kind {
        TokenKind::Plain => colors::TEXT,
        TokenKind::Keyword => colors::KEYWORD,
        TokenKind::String => colors::STRING,
        TokenKind::Comment => colors::COMMENT,
        TokenKind::Number => colors::NUMBER,
        TokenKind::Type => colors::TYPE,
        TokenKind::Function => colors::FUNCTION,
        TokenKind::Macro => colors::MACRO,
        TokenKind::Lifetime => colors::LIFETIME,
        TokenKind::Attribute => colors::ATTRIBUTE,
    }
}

fn level_color(level: Level) -> Color {
    match level {
        Level::Error => colors::ERROR,
        Level::Warning => colors::WARNING,
        Level::Note => colors::NOTE,
    }
}

/// Style of a node that only decorates: it never takes the click.
fn ghost(style: Style) -> Style {
    Style {
        hit_test: false,
        ..style
    }
}

/// A node `size` big at `offset` inside the text stack.
fn placed(offset: Vec2, width: f32, height: f32) -> Style {
    ghost(
        Style::default()
            .with_size(Size::Fixed(width), Size::Fixed(height))
            .with_offset(offset),
    )
}

fn code_label(content: String, color: Color, x: f32, y: f32, cols: usize, grid: CodeGrid) -> Node {
    Node::label(content).with_style(
        placed(Vec2::new(x, y), cols as f32 * grid.char_w, grid.line_h)
            .with_font_size(CODE_FONT_SIZE)
            .with_color(color)
            .with_text_align(TextAlign::Middle),
    )
}

fn slice(chars: &[char], from: usize, to: usize) -> String {
    chars[from.min(chars.len())..to.min(chars.len())]
        .iter()
        .collect()
}

/// The text view of `file`: `rows` lines from its scroll position, `cols` columns wide.
pub fn text_view(
    file: &SourceFile,
    rows: usize,
    cols: usize,
    diagnostics: &[(usize, Level)],
    grid: CodeGrid,
) -> Node {
    let (char_w, line_h) = (grid.char_w, grid.line_h);
    let mut view = Node::panel().with_id("code_view").with_style(
        Style::stack()
            .with_size(Size::Fill, Size::Fill)
            .with_clip(true)
            .with_background(theme::BG),
    );
    view = view.with_child(
        Node::panel().with_style(ghost(
            Style::default()
                .with_size(Size::Fixed(GUTTER_W), Size::Fill)
                .with_background(colors::GUTTER),
        )),
    );
    let first = file.scroll_line();
    let last = (first + rows + 1).min(file.line_count());
    let scroll_col = file.scroll_col();
    let text_x = GUTTER_W + TEXT_PAD;
    let col_x = |col: usize| text_x + (col as f32 - scroll_col as f32) * char_w;

    // The lex state at the first visible line comes from the lines above.
    let mut state = LexState::default();
    for line in 0..first.min(file.line_count()) {
        highlight_with(file.line(line), &mut state);
    }
    let cursor = file.cursor();
    let selection = file.selection();
    for line in first..last {
        let y = (line - first) as f32 * line_h;
        let chars: Vec<char> = file.line(line).chars().collect();
        if line == cursor.line && selection.is_none() {
            view = view.with_child(
                Node::panel().with_style(ghost(
                    Style::default()
                        .with_size(Size::Fill, Size::Fixed(line_h))
                        .with_offset(Vec2::new(GUTTER_W, y))
                        .with_background(colors::CURRENT_LINE),
                )),
            );
        }
        if let Some((start, end)) = selection
            && line >= start.line
            && line <= end.line
        {
            let from = if line == start.line { start.col } else { 0 };
            // A selection that runs past the line end also covers the line break.
            let to = if line == end.line {
                end.col
            } else {
                chars.len() + 1
            };
            if to > from {
                let x0 = col_x(from).max(text_x);
                let x1 = col_x(to).max(text_x);
                if x1 > x0 {
                    view = view.with_child(
                        Node::panel().with_style(ghost(
                            Style::default()
                                .with_size(Size::Fixed(x1 - x0), Size::Fixed(line_h))
                                .with_offset(Vec2::new(x0, y))
                                .with_background(colors::SELECTION),
                        )),
                    );
                }
            }
        }
        if let Some((_, level)) = diagnostics
            .iter()
            .filter(|(l, _)| *l == line)
            .min_by_key(|(_, l)| *l as u8)
        {
            view = view.with_child(
                Node::panel().with_style(ghost(
                    Style::default()
                        .with_size(Size::Fixed(3.0), Size::Fixed(line_h - 2.0))
                        .with_offset(Vec2::new(1.0, y + 1.0))
                        .with_background(level_color(*level)),
                )),
            );
        }
        view = view.with_child(code_label(
            format!("{:>5}", line + 1),
            if line == cursor.line {
                colors::TEXT
            } else {
                theme::FAINT
            },
            0.0,
            y,
            6,
            grid,
        ));
        for (range, kind) in highlight_with(file.line(line), &mut state) {
            let (from, to) = (
                range.start.max(scroll_col),
                range.end.min(scroll_col + cols + 1),
            );
            if from >= to {
                continue;
            }
            let content = slice(&chars, from, to);
            if content.trim().is_empty() {
                continue;
            }
            view = view.with_child(code_label(
                content,
                token_color(kind),
                col_x(from),
                y,
                to - from,
                grid,
            ));
        }
    }
    if cursor.line >= first && cursor.line < last && cursor.col >= scroll_col {
        view = view.with_child(
            Node::panel().with_id("code_caret").with_style(ghost(
                Style::default()
                    .with_size(Size::Fixed(2.0), Size::Fixed(line_h - 2.0))
                    .with_offset(Vec2::new(
                        col_x(cursor.col),
                        (cursor.line - first) as f32 * line_h + 1.0,
                    ))
                    .with_background(colors::CARET),
            )),
        );
    }
    view
}

fn file_list(code: &CodeEditor) -> Node {
    let rows = code.files().iter().map(|path| {
        let active = code.active().is_some_and(|f| f.path() == path);
        let dirty = code.tabs().iter().any(|t| t.path() == path && t.is_dirty());
        let shown = path.strip_prefix("src/").unwrap_or(path);
        let label = if dirty {
            format!("{shown} *")
        } else {
            shown.to_string()
        };
        Node::button(format!("file:{path}"), label).with_style(
            Style::default()
                .with_size(Size::Fill, Size::Fixed(24.0))
                .with_padding(Edges::new(12.0, 8.0, 0.0, 0.0))
                .with_text_align(TextAlign::Middle)
                .with_font_size(13.0)
                .with_clip(true)
                .with_color(if active { Color::WHITE } else { theme::TEXT })
                .with_background(if active {
                    theme::SELECTED
                } else {
                    theme::PANEL
                }),
        )
    });
    let mut body = Node::scroll("files_scroll").with_style(
        Style::column()
            .with_size(Size::Fill, Size::Fill)
            .with_clip(true)
            .with_padding(Edges::symmetric(0.0, 4.0)),
    );
    if !code.root().join("Cargo.toml").is_file() {
        body = body
            .with_child(
                Node::label("This project has no game module yet.")
                    .with_id("module_missing")
                    .with_style(text(12.0, theme::FAINT).with_padding(Edges::all(12.0))),
            )
            .with_child(small_button("create_module", "Create game module", 150.0));
    } else if code.files().is_empty() {
        body = body.with_child(
            Node::label("No Rust files in src/")
                .with_id("files_empty")
                .with_style(text(12.0, theme::FAINT).with_padding(Edges::all(12.0))),
        );
    }
    Node::panel()
        .with_id("file_list")
        .with_style(
            Style::column()
                .with_size(Size::Fixed(FILES_W), Size::Fill)
                .with_background(theme::PANEL),
        )
        .with_child(panel_header("Files"))
        .with_child(body.with_children(rows))
}

fn tab_bar(code: &CodeEditor) -> Node {
    let mut bar = Node::panel().with_id("tab_bar").with_style(
        Style::row()
            .with_size(Size::Fill, Size::Fixed(TAB_BAR_H))
            .with_padding(Edges::symmetric(6.0, 0.0))
            .with_gap(2.0)
            .with_align(Align::Center)
            .with_clip(true)
            .with_background(theme::HEADER),
    );
    for (i, tab) in code.tabs().iter().enumerate() {
        let active = code.active_index() == Some(i);
        let label = if tab.is_dirty() {
            format!("{} *", tab.name())
        } else {
            tab.name().to_string()
        };
        let width = (label.chars().count() as f32 * 7.5 + 22.0).max(70.0);
        bar = bar
            .with_child(
                Node::button(format!("tab:{i}"), label).with_style(
                    Style::default()
                        .with_size(Size::Fixed(width), Size::Fixed(24.0))
                        .with_text_align(TextAlign::Center)
                        .with_font_size(12.0)
                        .with_color(if active { Color::WHITE } else { theme::DIM })
                        .with_background(if active {
                            theme::SELECTED
                        } else {
                            theme::SECTION
                        })
                        .with_radius(3.0),
                ),
            )
            .with_child(small_button(&format!("tab_close:{i}"), "x", 18.0));
    }
    bar = bar.with_child(
        Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
    );
    if let Some(file) = code.active() {
        let Pos { line, col } = file.cursor();
        bar = bar.with_child(
            Node::label(format!("Ln {}, Col {}", line + 1, col + 1))
                .with_id("code_pos")
                .with_style(text(11.0, theme::FAINT).with_padding(Edges::new(0.0, 8.0, 0.0, 0.0))),
        );
    }
    bar.with_child(small_button("new_component", "New component", 112.0))
        .with_child(small_button("new_system", "New system", 88.0))
}

fn editor_panel(code: &CodeEditor, grid: CodeGrid) -> Node {
    let diagnostics: Vec<(usize, Level)> = match code.active() {
        Some(file) => code
            .diagnostics()
            .iter()
            .filter(|d| d.line > 0 && d.file.as_deref() == Some(file.path()))
            .map(|d| (d.line - 1, d.level))
            .collect(),
        None => Vec::new(),
    };
    let body = match code.active() {
        Some(file) => text_view(file, code.view_rows(), code.view_cols(), &diagnostics, grid),
        None => Node::panel()
            .with_id("code_empty")
            .with_style(
                Style::column()
                    .with_size(Size::Fill, Size::Fill)
                    .with_padding(Edges::all(16.0))
                    .with_background(theme::BG),
            )
            .with_child(
                Node::label("Open a file from the list").with_style(text(13.0, theme::FAINT)),
            ),
    };
    Node::panel()
        .with_id("code_editor")
        .with_style(
            Style::column()
                .with_size(Size::Fill, Size::Fill)
                .with_gap(1.0)
                .with_background(theme::BORDER),
        )
        .with_child(tab_bar(code))
        .with_child(body)
}

fn problems(code: &CodeEditor) -> Node {
    let diagnostics = code.diagnostics();
    let count = |level: Level| diagnostics.iter().filter(|d| d.level == level).count();
    let (errors, warnings) = (count(Level::Error), count(Level::Warning));
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let summary = if diagnostics.is_empty() {
        code.build_status().to_string()
    } else {
        format!(
            "{}, {}",
            plural(errors, "error"),
            plural(warnings, "warning")
        )
    };
    let header = Node::panel()
        .with_id("problems_header")
        .with_style(
            Style::row()
                .with_size(Size::Fill, Size::Fixed(26.0))
                .with_padding(Edges::symmetric(12.0, 0.0))
                .with_align(Align::Center)
                .with_background(theme::HEADER),
        )
        .with_child(Node::label("Problems").with_style(text(13.0, theme::DIM)))
        .with_child(
            Node::spacer().with_style(Style::default().with_size(Size::Fill, Size::Fixed(1.0))),
        )
        .with_child(
            Node::label(summary)
                .with_id("problems_summary")
                .with_style(text(12.0, theme::FAINT)),
        );
    let mut list = Node::scroll("problems_scroll").with_style(
        Style::column()
            .with_size(Size::Fill, Size::Fill)
            .with_clip(true),
    );
    if diagnostics.is_empty() {
        list = list.with_child(
            Node::label("No problems")
                .with_id("problems_none")
                .with_style(
                    text(12.0, theme::FAINT).with_padding(Edges::new(12.0, 12.0, 6.0, 4.0)),
                ),
        );
    }
    for (i, d) in diagnostics.iter().enumerate() {
        let place = d.location();
        let line = if place.is_empty() {
            format!("{:<7} {}", d.level.label(), d.message)
        } else {
            format!("{:<7} {place}  {}", d.level.label(), d.message)
        };
        list = list.with_child(
            Node::button(format!("problem:{i}"), line).with_style(
                Style::default()
                    .with_size(Size::Fill, Size::Fixed(22.0))
                    .with_padding(Edges::new(12.0, 8.0, 0.0, 0.0))
                    .with_text_align(TextAlign::Middle)
                    .with_font_size(CODE_FONT_SIZE)
                    .with_clip(true)
                    .with_color(level_color(d.level))
                    .with_background(theme::PANEL),
            ),
        );
    }
    Node::panel()
        .with_id("problems")
        .with_style(
            Style::column()
                .with_size(Size::Fill, Size::Fixed(PROBLEMS_H))
                .with_background(theme::PANEL),
        )
        .with_child(header)
        .with_child(list)
}

/// Everything between the top bar and the inspector in Code mode.
pub fn code_center(_state: &EditorState, code: &CodeEditor, grid: CodeGrid) -> Node {
    Node::panel()
        .with_id("code_center")
        .with_style(
            Style::column()
                .with_size(Size::Fill, Size::Fill)
                .with_gap(1.0)
                .with_background(theme::BORDER),
        )
        .with_child(
            Node::panel()
                .with_style(
                    Style::row()
                        .with_size(Size::Fill, Size::Fill)
                        .with_gap(1.0)
                        .with_background(theme::BORDER),
                )
                .with_child(file_list(code))
                .with_child(editor_panel(code, grid)),
        )
        .with_child(problems(code))
}
