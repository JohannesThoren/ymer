//! The pure source model: files of the module crate, tabs, text buffer,
//! selection, clipboard, undo/redo and saving. No window, no cargo.

use std::path::Path;

use ymer_editor::gui::{CodeEditor, Move, Pos, SourceFile};

fn file(text: &str) -> SourceFile {
    SourceFile::from_text("src/lib.rs", text)
}

fn p(line: usize, col: usize) -> Pos {
    Pos { line, col }
}

fn crate_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(src.join("systems")).unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"g\"\n").unwrap();
    std::fs::write(src.join("lib.rs"), "mod systems;\nfn init() {}\n").unwrap();
    std::fs::write(src.join("systems/mod.rs"), "pub fn a() {}\n").unwrap();
    std::fs::write(src.join("readme.txt"), "not rust").unwrap();
    dir
}

// ------------------------------------------------------------ the buffer

#[test]
fn text_round_trips_with_and_without_a_trailing_newline() {
    assert_eq!(file("a\nb\n").text(), "a\nb\n");
    assert_eq!(file("a\nb").text(), "a\nb");
    assert_eq!(file("").text(), "");
    assert_eq!(file("a\nb\n").line_count(), 3);
    assert_eq!(file("a\nb\n").line(1), "b");
}

#[test]
fn crlf_files_keep_their_line_endings_on_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w.rs");
    std::fs::write(&path, "a\r\nb\r\n").unwrap();
    let mut f = SourceFile::load(dir.path(), "w.rs").unwrap();
    assert_eq!(f.line(0), "a");
    f.insert("x");
    f.save(dir.path()).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"xa\r\nb\r\n");
}

#[test]
fn typing_inserts_at_the_cursor_and_moves_it() {
    let mut f = file("fn main() {}");
    f.set_cursor(p(0, 3), false);
    f.insert("go");
    assert_eq!(f.text(), "fn gomain() {}");
    assert_eq!(f.cursor(), p(0, 5));
}

#[test]
fn inserting_text_with_newlines_splits_lines() {
    let mut f = file("ab");
    f.set_cursor(p(0, 1), false);
    f.insert("1\n2\n3");
    assert_eq!(f.text(), "a1\n2\n3b");
    assert_eq!(f.cursor(), p(2, 1));
}

#[test]
fn newline_splits_the_line_and_keeps_the_indentation() {
    let mut f = file("    let x = 1;");
    f.set_cursor(p(0, 9), false);
    f.newline();
    assert_eq!(f.text(), "    let x\n     = 1;");
    assert_eq!(f.cursor(), p(1, 4));
}

#[test]
fn newline_after_an_opening_brace_indents_one_level_more() {
    let mut f = file("fn a() {");
    f.set_cursor(p(0, 8), false);
    f.newline();
    assert_eq!(f.text(), "fn a() {\n    ");
    assert_eq!(f.cursor(), p(1, 4));
}

#[test]
fn backspace_deletes_before_the_cursor_and_joins_lines() {
    let mut f = file("ab\ncd");
    f.set_cursor(p(0, 2), false);
    f.backspace();
    assert_eq!(f.text(), "a\ncd");
    f.set_cursor(p(1, 0), false);
    f.backspace();
    assert_eq!(f.text(), "acd");
    assert_eq!(f.cursor(), p(0, 1));
    // At the very start nothing happens.
    f.set_cursor(p(0, 0), false);
    f.backspace();
    assert_eq!(f.text(), "acd");
}

#[test]
fn delete_removes_the_next_char_and_joins_at_line_end() {
    let mut f = file("ab\ncd");
    f.set_cursor(p(0, 0), false);
    f.delete();
    assert_eq!(f.text(), "b\ncd");
    f.set_cursor(p(0, 1), false);
    f.delete();
    assert_eq!(f.text(), "bcd");
    f.set_cursor(p(0, 3), false);
    f.delete();
    assert_eq!(f.text(), "bcd");
}

#[test]
fn typing_or_deleting_with_a_selection_replaces_it() {
    let mut f = file("hello world");
    f.set_cursor(p(0, 0), false);
    f.set_cursor(p(0, 5), true);
    assert_eq!(f.selected_text().as_deref(), Some("hello"));
    f.insert("bye");
    assert_eq!(f.text(), "bye world");
    assert_eq!(f.selected_text(), None);

    f.set_cursor(p(0, 0), false);
    f.set_cursor(p(0, 4), true);
    f.backspace();
    assert_eq!(f.text(), "world");
    assert_eq!(f.cursor(), p(0, 0));
}

#[test]
fn tab_inserts_four_spaces() {
    let mut f = file("x");
    f.set_cursor(p(0, 0), false);
    f.tab();
    assert_eq!(f.text(), "    x");
    assert_eq!(f.cursor(), p(0, 4));
}

#[test]
fn tab_with_a_multi_line_selection_indents_and_shift_tab_dedents() {
    let mut f = file("a\nb\nc");
    f.set_cursor(p(0, 0), false);
    f.set_cursor(p(1, 1), true);
    f.tab();
    assert_eq!(f.text(), "    a\n    b\nc");
    f.dedent();
    assert_eq!(f.text(), "a\nb\nc");
    // Dedent never removes more than four spaces or non-spaces.
    let mut f = file("      x\n  y\nz");
    f.set_cursor(p(0, 0), false);
    f.set_cursor(p(2, 0), true);
    f.dedent();
    assert_eq!(f.text(), "  x\ny\nz");
}

// ------------------------------------------------------------ movement

#[test]
fn arrows_move_across_lines_and_clamp() {
    let mut f = file("abc\nd\nefgh");
    f.set_cursor(p(0, 3), false);
    f.move_cursor(Move::Right, false);
    assert_eq!(f.cursor(), p(1, 0));
    f.move_cursor(Move::Left, false);
    assert_eq!(f.cursor(), p(0, 3));
    f.move_cursor(Move::Down, false);
    assert_eq!(f.cursor(), p(1, 1));
    f.move_cursor(Move::Down, false);
    // The wanted column (3) comes back on a long enough line.
    assert_eq!(f.cursor(), p(2, 3));
    f.move_cursor(Move::Down, false);
    assert_eq!(f.cursor(), p(2, 4));
    f.move_cursor(Move::Up, false);
    f.move_cursor(Move::Up, false);
    f.move_cursor(Move::Up, false);
    assert_eq!(f.cursor(), p(0, 0));
}

#[test]
fn home_goes_to_the_first_non_blank_then_to_column_zero() {
    let mut f = file("    code();");
    f.set_cursor(p(0, 8), false);
    f.move_cursor(Move::Home, false);
    assert_eq!(f.cursor(), p(0, 4));
    f.move_cursor(Move::Home, false);
    assert_eq!(f.cursor(), p(0, 0));
    f.move_cursor(Move::End, false);
    assert_eq!(f.cursor(), p(0, 11));
}

#[test]
fn page_and_document_moves() {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut f = file(&text);
    f.set_page_rows(20);
    f.set_cursor(p(0, 0), false);
    f.move_cursor(Move::PageDown, false);
    assert_eq!(f.cursor().line, 20);
    f.move_cursor(Move::PageUp, false);
    assert_eq!(f.cursor().line, 0);
    f.move_cursor(Move::DocEnd, false);
    assert_eq!(f.cursor(), p(100, 0));
    f.move_cursor(Move::DocStart, false);
    assert_eq!(f.cursor(), p(0, 0));
}

#[test]
fn word_moves_skip_identifiers_and_punctuation() {
    let mut f = file("let foo_bar = 12;");
    f.set_cursor(p(0, 0), false);
    f.move_cursor(Move::WordRight, false);
    assert_eq!(f.cursor(), p(0, 3));
    f.move_cursor(Move::WordRight, false);
    assert_eq!(f.cursor(), p(0, 11));
    f.move_cursor(Move::WordLeft, false);
    assert_eq!(f.cursor(), p(0, 4));
}

// ------------------------------------------------------------ selection

#[test]
fn moving_with_extend_builds_a_selection_and_a_plain_move_clears_it() {
    let mut f = file("abc\ndef");
    f.set_cursor(p(0, 1), false);
    f.move_cursor(Move::Right, true);
    f.move_cursor(Move::Down, true);
    assert_eq!(f.selection(), Some((p(0, 1), p(1, 2))));
    assert_eq!(f.selected_text().as_deref(), Some("bc\nde"));
    f.move_cursor(Move::Left, false);
    assert_eq!(f.selection(), None);
}

#[test]
fn a_selection_made_backwards_is_ordered() {
    let mut f = file("abcdef");
    f.set_cursor(p(0, 4), false);
    f.set_cursor(p(0, 1), true);
    assert_eq!(f.selection(), Some((p(0, 1), p(0, 4))));
    assert_eq!(f.cursor(), p(0, 1));
}

#[test]
fn select_all_covers_the_whole_text() {
    let mut f = file("a\nbc");
    f.select_all();
    assert_eq!(f.selected_text().as_deref(), Some("a\nbc"));
}

#[test]
fn set_cursor_clamps_to_the_text() {
    let mut f = file("ab\ncd");
    f.set_cursor(p(9, 9), false);
    assert_eq!(f.cursor(), p(1, 2));
    f.set_cursor(p(0, 9), false);
    assert_eq!(f.cursor(), p(0, 2));
}

// ------------------------------------------------------------ clipboard

#[test]
fn copy_cut_and_paste_use_the_internal_clipboard() {
    let dir = crate_dir();
    let mut ed = CodeEditor::open(dir.path());
    ed.open_file("src/lib.rs").unwrap();
    let f = ed.active_mut().unwrap();
    f.set_cursor(p(0, 0), false);
    f.set_cursor(p(0, 3), true);
    ed.copy();
    assert_eq!(ed.clipboard(), "mod");
    ed.cut();
    assert_eq!(ed.active().unwrap().line(0), " systems;");
    assert_eq!(ed.clipboard(), "mod");
    let f = ed.active_mut().unwrap();
    f.set_cursor(p(1, 0), false);
    ed.paste();
    assert_eq!(ed.active().unwrap().line(1), "modfn init() {}");
    // Copy with no selection keeps the old clipboard.
    ed.copy();
    assert_eq!(ed.clipboard(), "mod");
}

// ------------------------------------------------------------ undo

#[test]
fn undo_and_redo_restore_text_and_cursor() {
    let mut f = file("abc");
    f.set_cursor(p(0, 3), false);
    f.insert("d");
    f.set_cursor(p(0, 0), false);
    f.insert("X");
    assert_eq!(f.text(), "Xabcd");
    assert!(f.undo());
    assert_eq!(f.text(), "abcd");
    assert_eq!(f.cursor(), p(0, 0));
    assert!(f.undo());
    assert_eq!(f.text(), "abc");
    assert!(!f.undo());
    assert!(f.redo());
    assert!(f.redo());
    assert_eq!(f.text(), "Xabcd");
    assert!(!f.redo());
}

#[test]
fn consecutive_typing_is_one_undo_step_but_moving_breaks_it() {
    let mut f = file("");
    for c in "hello".chars() {
        f.insert(&c.to_string());
    }
    f.set_cursor(p(0, 5), false);
    f.insert("!");
    assert_eq!(f.text(), "hello!");
    f.undo();
    assert_eq!(f.text(), "hello");
    f.undo();
    assert_eq!(f.text(), "");
}

#[test]
fn undo_reverts_a_selection_replacement_and_a_newline_join() {
    let mut f = file("one two\nthree");
    f.set_cursor(p(0, 0), false);
    f.set_cursor(p(0, 3), true);
    f.insert("1");
    assert_eq!(f.text(), "1 two\nthree");
    f.undo();
    assert_eq!(f.text(), "one two\nthree");
    f.set_cursor(p(1, 0), false);
    f.backspace();
    assert_eq!(f.text(), "one twothree");
    f.undo();
    assert_eq!(f.text(), "one two\nthree");
    assert_eq!(f.cursor(), p(1, 0));
}

#[test]
fn a_new_edit_clears_the_redo_stack() {
    let mut f = file("a");
    f.set_cursor(p(0, 1), false);
    f.insert("b");
    f.undo();
    f.insert("c");
    assert!(!f.redo());
    assert_eq!(f.text(), "ac");
}

// ------------------------------------------------------------ dirty / save

#[test]
fn dirty_follows_edits_undo_and_save() {
    let dir = crate_dir();
    let mut ed = CodeEditor::open(dir.path());
    ed.open_file("src/lib.rs").unwrap();
    assert!(!ed.active().unwrap().is_dirty());
    let f = ed.active_mut().unwrap();
    f.set_cursor(p(0, 0), false);
    f.insert("// hi\n");
    assert!(f.is_dirty());
    f.undo();
    assert!(!f.is_dirty());
    f.redo();
    assert!(f.is_dirty());
    f.save(dir.path()).unwrap();
    assert!(!f.is_dirty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("src/lib.rs")).unwrap(),
        "// hi\nmod systems;\nfn init() {}\n"
    );
    // Typing right after a save is dirty again and not merged into the saved step.
    f.insert("x");
    assert!(f.is_dirty());
    f.undo();
    assert!(!f.is_dirty());
}

#[test]
fn save_all_writes_only_dirty_files() {
    let dir = crate_dir();
    let mut ed = CodeEditor::open(dir.path());
    ed.open_file("src/lib.rs").unwrap();
    ed.open_file("src/systems/mod.rs").unwrap();
    ed.active_mut().unwrap().insert("// edited\n");
    assert_eq!(ed.dirty_files(), ["src/systems/mod.rs"]);
    let lib = dir.path().join("src/lib.rs");
    let before = std::fs::metadata(&lib).unwrap().modified().unwrap();
    assert_eq!(ed.save_all().unwrap(), 1);
    assert!(ed.dirty_files().is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("src/systems/mod.rs")).unwrap(),
        "// edited\npub fn a() {}\n"
    );
    assert_eq!(std::fs::metadata(&lib).unwrap().modified().unwrap(), before);
    assert_eq!(ed.save_all().unwrap(), 0);
}

// ------------------------------------------------------------ the file list and tabs

#[test]
fn the_file_list_holds_the_rust_files_under_src_sorted() {
    let dir = crate_dir();
    let ed = CodeEditor::open(dir.path());
    assert_eq!(ed.files(), ["src/lib.rs", "src/systems/mod.rs"]);
    assert_eq!(ed.root(), dir.path());
}

#[test]
fn a_crate_without_src_has_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let ed = CodeEditor::open(dir.path());
    assert!(ed.files().is_empty());
    assert!(ed.active().is_none());
}

#[test]
fn opening_a_file_adds_a_tab_and_reopening_activates_it() {
    let dir = crate_dir();
    let mut ed = CodeEditor::open(dir.path());
    ed.open_file("src/lib.rs").unwrap();
    ed.open_file("src/systems/mod.rs").unwrap();
    assert_eq!(ed.tabs().len(), 2);
    assert_eq!(ed.active_index(), Some(1));
    ed.open_file("src/lib.rs").unwrap();
    assert_eq!(ed.tabs().len(), 2);
    assert_eq!(ed.active_index(), Some(0));
    assert_eq!(ed.active().unwrap().path(), "src/lib.rs");
    assert!(ed.open_file("src/missing.rs").is_err());
}

#[test]
fn only_files_inside_src_can_be_opened() {
    let dir = crate_dir();
    let mut ed = CodeEditor::open(dir.path());
    assert!(ed.open_file("../outside.rs").is_err());
    assert!(ed.open_file("Cargo.toml").is_err());
}

#[test]
fn closing_a_clean_tab_activates_a_neighbour_and_a_dirty_one_is_refused() {
    let dir = crate_dir();
    let mut ed = CodeEditor::open(dir.path());
    ed.open_file("src/lib.rs").unwrap();
    ed.open_file("src/systems/mod.rs").unwrap();
    ed.active_mut().unwrap().insert("x");
    assert!(ed.close(1).is_err());
    assert_eq!(ed.tabs().len(), 2);
    ed.close_discard(1);
    assert_eq!(ed.tabs().len(), 1);
    assert_eq!(ed.active_index(), Some(0));
    ed.close(0).unwrap();
    assert!(ed.active().is_none());
    // The discarded edit never reached the disk.
    ed.open_file("src/systems/mod.rs").unwrap();
    assert_eq!(ed.active().unwrap().text(), "pub fn a() {}\n");
}

#[test]
fn open_at_places_the_cursor_on_a_one_based_line_and_column() {
    let dir = crate_dir();
    let mut ed = CodeEditor::open(dir.path());
    ed.open_at("src/lib.rs", 2, 4).unwrap();
    assert_eq!(ed.active().unwrap().cursor(), p(1, 3));
    // Out of range lines clamp.
    ed.open_at("src/lib.rs", 99, 99).unwrap();
    assert_eq!(ed.active().unwrap().cursor(), p(2, 0));
}

#[test]
fn scrolling_follows_the_cursor() {
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let mut f = file(&text);
    f.set_cursor(p(150, 0), false);
    f.ensure_visible(30, 80);
    assert!(f.scroll_line() <= 150 && 150 < f.scroll_line() + 30);
    f.set_cursor(p(0, 0), false);
    f.ensure_visible(30, 80);
    assert_eq!(f.scroll_line(), 0);
    f.scroll_by(5, 30);
    assert_eq!(f.scroll_line(), 5);
    f.scroll_by(-50, 30);
    assert_eq!(f.scroll_line(), 0);
    f.scroll_by(10_000, 30);
    assert_eq!(f.scroll_line(), 201 - 30);
}

#[test]
fn files_outside_the_root_path_helper_is_relative() {
    let dir = crate_dir();
    let ed = CodeEditor::open(dir.path());
    assert!(Path::new(ed.files()[0].as_str()).is_relative());
}
