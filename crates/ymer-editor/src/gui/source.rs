//! The module's Rust source as a pure model: the crate's files, open tabs and
//! a text buffer with cursor, selection and its own undo history (separate
//! from the scene's). Nothing here knows about windows, widgets or cargo.
//!
//! Positions are `(line, col)` with `col` counted in chars, both zero-based.

use std::path::{Component, Path, PathBuf};

use super::build::Diagnostic;

/// One indentation level. A Tab key press inserts this many spaces.
pub const INDENT: usize = 4;

/// A place in a text: zero-based line and char column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

/// A cursor movement; `extend` (shift held) keeps the anchor and grows the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    DocStart,
    DocEnd,
    WordLeft,
    WordRight,
}

/// One undoable text change: `removed` at `at` was replaced by `inserted`.
#[derive(Debug, Clone)]
struct Edit {
    at: Pos,
    removed: String,
    inserted: String,
    cursor_before: Pos,
    anchor_before: Option<Pos>,
    cursor_after: Pos,
    anchor_after: Option<Pos>,
}

/// The position after `text` has been written starting at `start`.
pub(crate) fn advance(start: Pos, text: &str) -> Pos {
    let mut pos = start;
    for ch in text.chars() {
        if ch == '\n' {
            pos.line += 1;
            pos.col = 0;
        } else {
            pos.col += 1;
        }
    }
    pos
}

fn byte_index(line: &str, col: usize) -> usize {
    line.char_indices().nth(col).map_or(line.len(), |(i, _)| i)
}

fn char_len(line: &str) -> usize {
    line.chars().count()
}

fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum CharClass {
    Space,
    Word,
    Other,
}

fn class(c: char) -> CharClass {
    if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Other
    }
}

/// One source file in a tab: text, cursor, selection, history, scroll.
#[derive(Debug, Clone)]
pub struct SourceFile {
    path: String,
    lines: Vec<String>,
    crlf: bool,
    cursor: Pos,
    anchor: Option<Pos>,
    /// The column Up/Down try to return to.
    want_col: Option<usize>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// Undo depth at the last save/load; `None` once it is out of reach.
    saved_at: Option<usize>,
    /// The last undo step may absorb the next typed char.
    group_open: bool,
    page_rows: usize,
    scroll_line: usize,
    scroll_col: usize,
}

impl SourceFile {
    /// A file with this (project relative) `path` and `text`; nothing is read or written.
    pub fn from_text(path: &str, text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let text = text.replace("\r\n", "\n");
        Self {
            path: path.to_string(),
            lines: text.split('\n').map(str::to_string).collect(),
            crlf,
            cursor: Pos::default(),
            anchor: None,
            want_col: None,
            undo: Vec::new(),
            redo: Vec::new(),
            saved_at: Some(0),
            group_open: false,
            page_rows: 20,
            scroll_line: 0,
            scroll_col: 0,
        }
    }

    /// Reads `<root>/<path>`.
    pub fn load(root: &Path, path: &str) -> Result<Self, String> {
        let full = root.join(path);
        let bytes =
            std::fs::read(&full).map_err(|e| format!("cannot read {}: {e}", full.display()))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("{path} is not valid UTF-8"))?;
        Ok(Self::from_text(path, &text))
    }

    /// Writes the text to `<root>/<path>` and marks the file clean.
    pub fn save(&mut self, root: &Path) -> Result<(), String> {
        let full = root.join(&self.path);
        std::fs::write(&full, self.saved_text())
            .map_err(|e| format!("cannot write {}: {e}", full.display()))?;
        self.saved_at = Some(self.undo.len());
        self.group_open = false;
        Ok(())
    }

    fn saved_text(&self) -> String {
        let text = self.text();
        if self.crlf {
            text.replace('\n', "\r\n")
        } else {
            text
        }
    }

    /// The path relative to the crate directory, with `/` separators.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The last path component.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line `index` without its line ending; empty past the end.
    pub fn line(&self, index: usize) -> &str {
        self.lines.get(index).map_or("", String::as_str)
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_at != Some(self.undo.len())
    }

    pub fn cursor(&self) -> Pos {
        self.cursor
    }

    /// The selection as an ordered `(start, end)`, if there is one.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some(if anchor < self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        })
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.text_between(start, end))
    }

    fn clamp(&self, pos: Pos) -> Pos {
        let line = pos.line.min(self.lines.len() - 1);
        Pos {
            line,
            col: pos.col.min(char_len(&self.lines[line])),
        }
    }

    fn text_between(&self, start: Pos, end: Pos) -> String {
        if start.line == end.line {
            let line = &self.lines[start.line];
            return line[byte_index(line, start.col)..byte_index(line, end.col)].to_string();
        }
        let first = &self.lines[start.line];
        let mut out = first[byte_index(first, start.col)..].to_string();
        for line in &self.lines[start.line + 1..end.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        let last = &self.lines[end.line];
        out.push_str(&last[..byte_index(last, end.col)]);
        out
    }

    // ------------------------------------------------------------ cursor

    /// Puts the cursor at `pos` (clamped). With `extend` the selection grows
    /// from where it was; otherwise it is cleared.
    pub fn set_cursor(&mut self, pos: Pos, extend: bool) {
        let pos = self.clamp(pos);
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = pos;
        self.want_col = None;
        self.group_open = false;
    }

    /// Selects `start..end` with the cursor at `end`.
    pub fn select_range(&mut self, start: Pos, end: Pos) {
        self.set_cursor(start, false);
        self.set_cursor(end, true);
    }

    pub fn select_all(&mut self) {
        let last = self.lines.len() - 1;
        self.select_range(
            Pos::default(),
            Pos {
                line: last,
                col: char_len(&self.lines[last]),
            },
        );
    }

    /// How many lines PageUp and PageDown move.
    pub fn set_page_rows(&mut self, rows: usize) {
        self.page_rows = rows.max(1);
    }

    pub fn move_cursor(&mut self, movement: Move, extend: bool) {
        // A plain Left/Right collapses a selection to its edge.
        if !extend && let Some((start, end)) = self.selection() {
            match movement {
                Move::Left => return self.set_cursor(start, false),
                Move::Right => return self.set_cursor(end, false),
                _ => {}
            }
        }
        let Pos { line, col } = self.cursor;
        let last = self.lines.len() - 1;
        let mut keep_want = false;
        let target = match movement {
            Move::Left if col > 0 => Pos { line, col: col - 1 },
            Move::Left if line > 0 => Pos {
                line: line - 1,
                col: char_len(&self.lines[line - 1]),
            },
            Move::Left => self.cursor,
            Move::Right if col < char_len(&self.lines[line]) => Pos { line, col: col + 1 },
            Move::Right if line < last => Pos {
                line: line + 1,
                col: 0,
            },
            Move::Right => self.cursor,
            Move::Up | Move::Down | Move::PageUp | Move::PageDown => {
                let want = self.want_col.unwrap_or(col);
                let to = match movement {
                    Move::Up => line.checked_sub(1),
                    Move::Down => (line < last).then_some(line + 1),
                    Move::PageUp => Some(line.saturating_sub(self.page_rows)),
                    _ => Some((line + self.page_rows).min(last)),
                };
                keep_want = true;
                match to {
                    Some(l) => Pos {
                        line: l,
                        col: want.min(char_len(&self.lines[l])),
                    },
                    // Up on the first line goes to its start, Down on the last to its end.
                    None if movement == Move::Up => Pos { line: 0, col: 0 },
                    None => Pos {
                        line,
                        col: char_len(&self.lines[line]),
                    },
                }
            }
            Move::Home => {
                let first = leading_spaces(&self.lines[line]);
                Pos {
                    line,
                    col: if col == first { 0 } else { first },
                }
            }
            Move::End => Pos {
                line,
                col: char_len(&self.lines[line]),
            },
            Move::DocStart => Pos::default(),
            Move::DocEnd => Pos {
                line: last,
                col: char_len(&self.lines[last]),
            },
            Move::WordLeft => self.word_left(),
            Move::WordRight => self.word_right(),
        };
        let want = if keep_want {
            Some(self.want_col.unwrap_or(col))
        } else {
            None
        };
        self.set_cursor(target, extend);
        self.want_col = want;
    }

    fn word_left(&self) -> Pos {
        let Pos { line, col } = self.cursor;
        if col == 0 {
            return if line > 0 {
                Pos {
                    line: line - 1,
                    col: char_len(&self.lines[line - 1]),
                }
            } else {
                self.cursor
            };
        }
        let chars: Vec<char> = self.lines[line].chars().collect();
        let mut i = col;
        while i > 0 && class(chars[i - 1]) == CharClass::Space {
            i -= 1;
        }
        if i > 0 {
            let kind = class(chars[i - 1]);
            while i > 0 && class(chars[i - 1]) == kind {
                i -= 1;
            }
        }
        Pos { line, col: i }
    }

    fn word_right(&self) -> Pos {
        let Pos { line, col } = self.cursor;
        let chars: Vec<char> = self.lines[line].chars().collect();
        if col >= chars.len() {
            return if line + 1 < self.lines.len() {
                Pos {
                    line: line + 1,
                    col: 0,
                }
            } else {
                self.cursor
            };
        }
        let mut i = col;
        while i < chars.len() && class(chars[i]) == CharClass::Space {
            i += 1;
        }
        if i < chars.len() {
            let kind = class(chars[i]);
            while i < chars.len() && class(chars[i]) == kind {
                i += 1;
            }
        }
        Pos { line, col: i }
    }

    // ------------------------------------------------------------ editing

    /// Replaces `start..end` with `text` and records it.
    fn apply(&mut self, mut edit: Edit) {
        self.splice(edit.at, &edit.removed, &edit.inserted);
        if !self.redo.is_empty() {
            if self.saved_at.is_some_and(|d| d > self.undo.len()) {
                self.saved_at = None;
            }
            self.redo.clear();
        }
        edit.cursor_after = self.clamp(edit.cursor_after);
        self.cursor = edit.cursor_after;
        self.anchor = edit.anchor_after;
        self.want_col = None;
        self.undo.push(edit);
    }

    /// Writes `inserted` over `removed` (which must be the text at `at`).
    fn splice(&mut self, at: Pos, removed: &str, inserted: &str) {
        let end = advance(at, removed);
        let head = self.lines[at.line][..byte_index(&self.lines[at.line], at.col)].to_string();
        let tail = self.lines[end.line][byte_index(&self.lines[end.line], end.col)..].to_string();
        let middle = format!("{head}{inserted}{tail}");
        let new_lines: Vec<String> = middle.split('\n').map(str::to_string).collect();
        self.lines.splice(at.line..=end.line, new_lines);
    }

    /// Replaces the range with `text`, leaving the cursor after it.
    fn replace(&mut self, start: Pos, end: Pos, text: &str) {
        let removed = self.text_between(start, end);
        let after = advance(start, text);
        self.apply(Edit {
            at: start,
            removed,
            inserted: text.to_string(),
            cursor_before: self.cursor,
            anchor_before: self.anchor,
            cursor_after: after,
            anchor_after: None,
        });
        self.group_open = false;
    }

    fn delete_selection(&mut self) -> bool {
        match self.selection() {
            Some((start, end)) => {
                self.replace(start, end, "");
                true
            }
            None => false,
        }
    }

    /// The selection, or an empty range at the cursor: what typing replaces.
    fn target_range(&self) -> (Pos, Pos) {
        self.selection().unwrap_or((self.cursor, self.cursor))
    }

    /// Types `text` over the selection. A run of single typed chars is one undo step.
    pub fn insert(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if text.is_empty() {
            return;
        }
        let single = text.chars().count() == 1 && text != "\n";
        let had_selection = self.selection().is_some();
        let can_merge = single
            && !had_selection
            && self.group_open
            && self.undo.last().is_some_and(|top| {
                top.removed.is_empty() && advance(top.at, &top.inserted) == self.cursor
            });
        if can_merge {
            let at = self.cursor;
            self.splice(at, "", &text);
            let after = advance(at, &text);
            if let Some(top) = self.undo.last_mut() {
                top.inserted.push_str(&text);
                top.cursor_after = after;
            }
            self.cursor = after;
            self.anchor = None;
            self.want_col = None;
            return;
        }
        let (start, end) = self.target_range();
        self.replace(start, end, &text);
        self.group_open = single && !had_selection;
    }

    /// Splits the line at the cursor, keeping its indentation (one level more
    /// after an opening brace).
    pub fn newline(&mut self) {
        let (start, end) = self.target_range();
        let text = &self.lines[start.line];
        let before = &text[..byte_index(text, start.col)];
        let mut indent = leading_spaces(before);
        if before.trim_end().ends_with('{') {
            indent += INDENT;
        }
        self.replace(start, end, &format!("\n{}", " ".repeat(indent)));
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        let Pos { line, col } = self.cursor;
        let start = if col > 0 {
            Pos { line, col: col - 1 }
        } else if line > 0 {
            Pos {
                line: line - 1,
                col: char_len(&self.lines[line - 1]),
            }
        } else {
            return;
        };
        self.replace(start, self.cursor, "");
    }

    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        let Pos { line, col } = self.cursor;
        let end = if col < char_len(&self.lines[line]) {
            Pos { line, col: col + 1 }
        } else if line + 1 < self.lines.len() {
            Pos {
                line: line + 1,
                col: 0,
            }
        } else {
            return;
        };
        self.replace(self.cursor, end, "");
    }

    /// The lines a block indent/dedent touches: the selected ones, or the cursor's.
    fn block_lines(&self) -> (usize, usize) {
        match self.selection() {
            Some((start, end)) => {
                let last = if end.col == 0 && end.line > start.line {
                    end.line - 1
                } else {
                    end.line
                };
                (start.line, last)
            }
            None => (self.cursor.line, self.cursor.line),
        }
    }

    /// Rewrites whole lines `first..=last` in one undo step, moving the cursor
    /// and anchor columns by what their line changed.
    fn rewrite_lines(&mut self, first: usize, last: usize, new: Vec<String>, shifts: Vec<isize>) {
        let start = Pos {
            line: first,
            col: 0,
        };
        let end = Pos {
            line: last,
            col: char_len(&self.lines[last]),
        };
        let shift = |pos: Pos| -> Pos {
            if pos.line < first || pos.line > last {
                return pos;
            }
            let delta = shifts[pos.line - first];
            Pos {
                line: pos.line,
                col: (pos.col as isize + delta).max(0) as usize,
            }
        };
        let (cursor_after, anchor_after) = (shift(self.cursor), self.anchor.map(shift));
        let removed = self.text_between(start, end);
        self.apply(Edit {
            at: start,
            removed,
            inserted: new.join("\n"),
            cursor_before: self.cursor,
            anchor_before: self.anchor,
            cursor_after,
            anchor_after,
        });
        self.group_open = false;
    }

    /// Inserts four spaces; with a selection over several lines, indents them.
    pub fn tab(&mut self) {
        match self.selection() {
            Some((start, end)) if start.line != end.line => {
                let (first, last) = self.block_lines();
                let pad = " ".repeat(INDENT);
                let new = (first..=last)
                    .map(|l| {
                        if self.lines[l].is_empty() {
                            String::new()
                        } else {
                            format!("{pad}{}", self.lines[l])
                        }
                    })
                    .collect();
                let shifts = (first..=last)
                    .map(|l| {
                        if self.lines[l].is_empty() {
                            0
                        } else {
                            INDENT as isize
                        }
                    })
                    .collect();
                self.rewrite_lines(first, last, new, shifts);
            }
            _ => {
                let (start, end) = self.target_range();
                self.replace(start, end, &" ".repeat(INDENT));
            }
        }
    }

    /// Removes up to four leading spaces from the selected lines (or the cursor's line).
    pub fn dedent(&mut self) {
        let (first, last) = self.block_lines();
        let removed: Vec<usize> = (first..=last)
            .map(|l| leading_spaces(&self.lines[l]).min(INDENT))
            .collect();
        if removed.iter().all(|n| *n == 0) {
            return;
        }
        let new = (first..=last)
            .map(|l| self.lines[l][removed[l - first]..].to_string())
            .collect();
        let shifts = removed.iter().map(|n| -(*n as isize)).collect();
        self.rewrite_lines(first, last, new, shifts);
    }

    /// Removes the selection and returns it (for cut).
    pub fn take_selection(&mut self) -> Option<String> {
        let text = self.selected_text()?;
        self.delete_selection();
        Some(text)
    }

    // ------------------------------------------------------------ history

    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.undo.pop() else {
            return false;
        };
        let inserted_end = advance(edit.at, &edit.inserted);
        let now = self.text_between(edit.at, inserted_end);
        self.splice(edit.at, &now, &edit.removed);
        self.cursor = self.clamp(edit.cursor_before);
        self.anchor = edit.anchor_before.map(|a| self.clamp(a));
        self.redo.push(edit);
        self.group_open = false;
        self.want_col = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        self.splice(edit.at, &edit.removed, &edit.inserted);
        self.cursor = self.clamp(edit.cursor_after);
        self.anchor = edit.anchor_after.map(|a| self.clamp(a));
        self.undo.push(edit);
        self.group_open = false;
        self.want_col = None;
        true
    }

    // ------------------------------------------------------------ scrolling

    pub fn scroll_line(&self) -> usize {
        self.scroll_line
    }

    pub fn scroll_col(&self) -> usize {
        self.scroll_col
    }

    /// Scrolls the least that shows the cursor in a `rows` x `cols` window.
    pub fn ensure_visible(&mut self, rows: usize, cols: usize) {
        let (rows, cols) = (rows.max(1), cols.max(1));
        let Pos { line, col } = self.cursor;
        if line < self.scroll_line {
            self.scroll_line = line;
        } else if line >= self.scroll_line + rows {
            self.scroll_line = line + 1 - rows;
        }
        if col < self.scroll_col {
            self.scroll_col = col;
        } else if col >= self.scroll_col + cols {
            self.scroll_col = col + 1 - cols;
        }
    }

    /// Scrolls so the cursor line sits about a third from the top.
    pub fn center_cursor(&mut self, rows: usize) {
        self.scroll_line = self.cursor.line.saturating_sub(rows.max(1) / 3);
    }

    /// Scrolls by `lines` (negative is up), keeping the window inside the text.
    pub fn scroll_by(&mut self, lines: isize, rows: usize) {
        let max = self.lines.len().saturating_sub(rows.max(1));
        self.scroll_line = (self.scroll_line as isize + lines).clamp(0, max as isize) as usize;
    }
}

// ================================================================== editor

/// The module crate's source files, the open tabs and the clipboard.
#[derive(Debug, Clone)]
pub struct CodeEditor {
    root: PathBuf,
    files: Vec<String>,
    tabs: Vec<SourceFile>,
    active: Option<usize>,
    clipboard: String,
    diagnostics: Vec<Diagnostic>,
    build_status: String,
    rows: usize,
    cols: usize,
}

fn collect_rust_files(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = format!("{prefix}/{name}");
        let path = entry.path();
        // `DirEntry::file_type` does not follow symlinks, so a link (and with it
        // a link loop) is neither a directory nor a file here and is skipped.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_rust_files(&path, &rel, out);
        } else if kind.is_file() && name.ends_with(".rs") {
            out.push(rel);
        }
    }
}

impl CodeEditor {
    /// The editor for the crate in `root`; lists `src/**/*.rs`, opens nothing.
    pub fn open(root: &Path) -> Self {
        let mut editor = Self {
            root: root.to_path_buf(),
            files: Vec::new(),
            tabs: Vec::new(),
            active: None,
            clipboard: String::new(),
            diagnostics: Vec::new(),
            build_status: String::new(),
            rows: 30,
            cols: 80,
        };
        editor.refresh_files();
        editor
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Scans `src` again (a build or a new file may have changed it).
    pub fn refresh_files(&mut self) {
        let mut files = Vec::new();
        collect_rust_files(&self.root.join("src"), "src", &mut files);
        files.sort();
        self.files = files;
    }

    /// The crate's Rust files, relative to its directory, sorted.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    pub fn tabs(&self) -> &[SourceFile] {
        &self.tabs
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active(&self) -> Option<&SourceFile> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    pub fn active_mut(&mut self) -> Option<&mut SourceFile> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    pub fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = Some(index);
        }
    }

    fn check_path(path: &str) -> Result<(), String> {
        let p = Path::new(path);
        let inside = p.starts_with("src")
            && p.extension().is_some_and(|e| e == "rs")
            && p.components().all(|c| matches!(c, Component::Normal(_)));
        if inside {
            Ok(())
        } else {
            Err(format!("{path} is not a Rust file under src/"))
        }
    }

    /// Opens `path` in a tab, or activates its tab.
    pub fn open_file(&mut self, path: &str) -> Result<(), String> {
        Self::check_path(path)?;
        if let Some(index) = self.tabs.iter().position(|t| t.path() == path) {
            self.active = Some(index);
            return Ok(());
        }
        let file = SourceFile::load(&self.root, path)?;
        self.tabs.push(file);
        self.active = Some(self.tabs.len() - 1);
        Ok(())
    }

    /// Opens `path` with the cursor on a one-based `line` and `column`
    /// (as compilers report them) and scrolls to it.
    pub fn open_at(&mut self, path: &str, line: usize, column: usize) -> Result<(), String> {
        self.open_file(path)?;
        let (rows, cols) = (self.rows, self.cols);
        if let Some(file) = self.active_mut() {
            file.set_cursor(
                Pos {
                    line: line.saturating_sub(1),
                    col: column.saturating_sub(1),
                },
                false,
            );
            file.center_cursor(rows);
            file.ensure_visible(rows, cols);
        }
        Ok(())
    }

    /// Closes a tab; refuses one with unsaved changes.
    pub fn close(&mut self, index: usize) -> Result<(), String> {
        match self.tabs.get(index) {
            None => Ok(()),
            Some(tab) if tab.is_dirty() => Err(format!("{} has unsaved changes", tab.path())),
            Some(_) => {
                self.close_discard(index);
                Ok(())
            }
        }
    }

    /// Closes a tab and drops its unsaved changes.
    pub fn close_discard(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > index => Some(a - 1),
            Some(a) if a == index => Some(index.min(self.tabs.len() - 1)),
            other => other,
        };
    }

    /// The paths of the tabs with unsaved changes.
    pub fn dirty_files(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|t| t.is_dirty())
            .map(|t| t.path().to_string())
            .collect()
    }

    /// Saves every dirty tab; returns how many were written.
    pub fn save_all(&mut self) -> Result<usize, String> {
        let root = self.root.clone();
        let mut saved = 0;
        for tab in self.tabs.iter_mut().filter(|t| t.is_dirty()) {
            tab.save(&root)?;
            saved += 1;
        }
        Ok(saved)
    }

    // ------------------------------------------------------------ clipboard

    pub fn clipboard(&self) -> &str {
        &self.clipboard
    }

    pub fn copy(&mut self) {
        if let Some(text) = self.active().and_then(SourceFile::selected_text) {
            self.clipboard = text;
        }
    }

    pub fn cut(&mut self) {
        if let Some(text) = self.active_mut().and_then(SourceFile::take_selection) {
            self.clipboard = text;
        }
    }

    pub fn paste(&mut self) {
        let text = self.clipboard.clone();
        if let Some(file) = self.active_mut() {
            file.insert(&text);
        }
    }

    // ------------------------------------------------------------ view size

    /// How many lines and columns the text view shows; set by the GUI.
    pub fn set_view(&mut self, rows: usize, cols: usize) {
        self.rows = rows.max(1);
        self.cols = cols.max(1);
        let rows = self.rows;
        for tab in &mut self.tabs {
            tab.set_page_rows(rows.saturating_sub(1));
        }
    }

    pub fn view_rows(&self) -> usize {
        self.rows
    }

    pub fn view_cols(&self) -> usize {
        self.cols
    }

    // ------------------------------------------------------------ diagnostics

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// A short line about the last build ("Build succeeded"), empty before the first.
    pub fn build_status(&self) -> &str {
        &self.build_status
    }

    pub fn set_build_status(&mut self, text: &str) {
        self.build_status = text.to_string();
    }

    pub fn set_diagnostics(&mut self, diagnostics: Vec<Diagnostic>) {
        self.diagnostics = diagnostics;
    }

    // ------------------------------------------------------------ search

    /// The text of `path`: the open buffer if there is one, else the disk.
    fn text_of(&self, path: &str) -> Option<String> {
        match self.tabs.iter().find(|t| t.path() == path) {
            Some(tab) => Some(tab.text()),
            None => std::fs::read_to_string(self.root.join(path)).ok(),
        }
    }

    /// Where the system `name` is written: first the registration
    /// (`m.system(id, "name", ...)`, the name may sit on a later line), else
    /// `fn name`. Returns the path and the one-based line and column.
    pub fn find_system(&self, name: &str) -> Option<(String, usize, usize)> {
        let quoted = format!("\"{name}\"");
        let function = format!("fn {name}");
        let mut fallback = None;
        for path in &self.files {
            let Some(text) = self.text_of(path) else {
                continue;
            };
            let lines: Vec<&str> = text.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                if let Some(at) = line.find(&quoted) {
                    let near = lines[i.saturating_sub(2)..=i]
                        .iter()
                        .any(|l| l.contains(".system(") || l.contains(".system_queries("));
                    if near {
                        return Some((path.clone(), i + 1, char_len(&line[..at]) + 1));
                    }
                }
                if fallback.is_none()
                    && let Some(at) = line.find(&function)
                {
                    let after = line[at + function.len()..].chars().next();
                    let boundary = !after.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    let before = line[..at].chars().next_back();
                    let start = !before.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    if boundary && start {
                        fallback = Some((path.clone(), i + 1, char_len(&line[..at]) + 4));
                    }
                }
            }
        }
        fallback
    }

    /// Every number used as a system id (`.system(<id>,`) in the source.
    pub fn used_system_ids(&self) -> Vec<u32> {
        let mut ids = Vec::new();
        for path in &self.files {
            let Some(text) = self.text_of(path) else {
                continue;
            };
            for part in text.split(".system(").skip(1) {
                let digits: String = part
                    .trim_start()
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                if let Ok(id) = digits.parse() {
                    ids.push(id);
                }
            }
        }
        ids
    }

    /// True when `"name"` appears as a string literal in any source file.
    pub fn mentions_literal(&self, name: &str) -> bool {
        let quoted = format!("\"{name}\"");
        self.files
            .iter()
            .filter_map(|p| self.text_of(p))
            .any(|t| t.contains(&quoted))
    }
}
