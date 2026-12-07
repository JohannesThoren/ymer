//! The Rust lexer behind the syntax colouring: pure, line by line.

use std::ops::Range;

use ymer_editor::gui::{LexState, TokenKind, highlight, highlight_with};

/// The tokens of `line` as `(text, kind)`, skipping plain text.
fn kinds(line: &str) -> Vec<(String, TokenKind)> {
    let chars: Vec<char> = line.chars().collect();
    highlight(line)
        .into_iter()
        .filter(|(_, k)| *k != TokenKind::Plain)
        .map(|(r, k)| (chars[r].iter().collect(), k))
        .collect()
}

fn t(text: &str, kind: TokenKind) -> (String, TokenKind) {
    (text.to_string(), kind)
}

#[test]
fn the_ranges_cover_the_whole_line_without_gaps_or_overlap() {
    for line in [
        "",
        "fn init(m: &mut ModuleBuilder) {",
        "    let s = \"a // b\"; // done",
        "x = 0x1F + 1_000.5e3 - 'c' as u8;",
        "/* open",
        "é ü \"ö\" // å",
    ] {
        let tokens = highlight(line);
        let mut next = 0;
        for (range, _) in &tokens {
            assert_eq!(range.start, next, "gap or overlap in {line:?}: {tokens:?}");
            assert!(range.end > range.start, "empty range in {line:?}");
            next = range.end;
        }
        assert_eq!(next, line.chars().count(), "{line:?}");
    }
}

#[test]
fn adjacent_plain_text_is_one_token() {
    assert_eq!(highlight("a + b"), vec![(0..5, TokenKind::Plain)]);
    assert!(highlight("").is_empty());
}

#[test]
fn keywords_are_found_whole_words_only() {
    assert_eq!(
        kinds("fn main() { let mut x = 1; }"),
        [
            t("fn", TokenKind::Keyword),
            t("main", TokenKind::Function),
            t("let", TokenKind::Keyword),
            t("mut", TokenKind::Keyword),
            t("1", TokenKind::Number),
        ]
    );
    // `format` and `letter` contain keywords but are not.
    assert_eq!(kinds("letter format_x"), []);
    assert_eq!(
        kinds("self Self true"),
        [
            t("self", TokenKind::Keyword),
            t("Self", TokenKind::Keyword),
            t("true", TokenKind::Keyword),
        ]
    );
}

#[test]
fn strings_include_escapes_and_hide_comment_markers() {
    assert_eq!(
        kinds(r#"let a = "x \" // y";"#),
        [
            t("let", TokenKind::Keyword),
            t(r#""x \" // y""#, TokenKind::String)
        ]
    );
}

#[test]
fn raw_strings_and_chars() {
    assert_eq!(
        kinds(r##"r#"{"a":1}"#"##),
        [t(r##"r#"{"a":1}"#"##, TokenKind::String)]
    );
    assert_eq!(
        kinds("let c = 'x'; let q = '\\'';"),
        [
            t("let", TokenKind::Keyword),
            t("'x'", TokenKind::String),
            t("let", TokenKind::Keyword),
            t("'\\''", TokenKind::String),
        ]
    );
}

#[test]
fn lifetimes_are_not_chars() {
    assert_eq!(
        kinds("fn f<'a>(x: &'a str)"),
        [
            t("fn", TokenKind::Keyword),
            t("f", TokenKind::Function),
            t("'a", TokenKind::Lifetime),
            t("'a", TokenKind::Lifetime),
            t("str", TokenKind::Type),
        ]
    );
}

#[test]
fn line_comments_run_to_the_end() {
    assert_eq!(
        kinds("let x = 1; // fn \"not\" 2"),
        [
            t("let", TokenKind::Keyword),
            t("1", TokenKind::Number),
            t("// fn \"not\" 2", TokenKind::Comment),
        ]
    );
    assert_eq!(kinds("/// docs"), [t("/// docs", TokenKind::Comment)]);
}

#[test]
fn numbers_in_several_notations() {
    assert_eq!(
        kinds("0xFF 1_000 3.14 2e10 1.5f32 7u8"),
        [
            t("0xFF", TokenKind::Number),
            t("1_000", TokenKind::Number),
            t("3.14", TokenKind::Number),
            t("2e10", TokenKind::Number),
            t("1.5f32", TokenKind::Number),
            t("7u8", TokenKind::Number),
        ]
    );
    // A digit inside an identifier is not a number; a range's dots are not decimals.
    assert_eq!(
        kinds("x1 0..3"),
        [t("0", TokenKind::Number), t("3", TokenKind::Number)]
    );
}

#[test]
fn capitalised_identifiers_are_types_and_calls_are_functions() {
    assert_eq!(
        kinds("ModuleBuilder::new(x)"),
        [
            t("ModuleBuilder", TokenKind::Type),
            t("new", TokenKind::Function),
        ]
    );
    assert_eq!(
        kinds("Vec<f32>"),
        [t("Vec", TokenKind::Type), t("f32", TokenKind::Type)]
    );
    // A capitalised call (a tuple struct) stays a type.
    assert_eq!(
        kinds("Some(1)"),
        [t("Some", TokenKind::Type), t("1", TokenKind::Number)]
    );
}

#[test]
fn macros_and_attributes() {
    assert_eq!(
        kinds("println!(\"hi\")"),
        [
            t("println!", TokenKind::Macro),
            t("\"hi\"", TokenKind::String)
        ]
    );
    assert_eq!(
        kinds("ymer_core::declare_module!(init, ui);"),
        [t("declare_module!", TokenKind::Macro),]
    );
    assert_eq!(
        kinds("#[derive(Debug)]"),
        [t("#[derive(Debug)]", TokenKind::Attribute)]
    );
}

#[test]
fn block_comments_continue_over_lines() {
    let mut state = LexState::default();
    let first = highlight_with("let a = 1; /* start", &mut state);
    assert_eq!(first.last().map(|(_, k)| *k), Some(TokenKind::Comment));
    assert_ne!(state, LexState::default());
    let middle = highlight_with("still comment fn \"x\"", &mut state);
    assert_eq!(middle, vec![(0..20, TokenKind::Comment)]);
    let end = highlight_with("end */ let b = 2;", &mut state);
    assert_eq!(end[0], (0..6, TokenKind::Comment));
    assert!(
        end.iter()
            .any(|(r, k)| *k == TokenKind::Keyword && *r == (7..10))
    );
    assert_eq!(state, LexState::default());
}

#[test]
fn nested_block_comments_count_their_depth() {
    let mut state = LexState::default();
    highlight_with("/* a /* b */", &mut state);
    assert_ne!(state, LexState::default());
    highlight_with("*/", &mut state);
    assert_eq!(state, LexState::default());
}

#[test]
fn a_multi_line_string_carries_over() {
    let mut state = LexState::default();
    let first = highlight_with("let s = \"abc", &mut state);
    assert_eq!(first.last().map(|(_, k)| *k), Some(TokenKind::String));
    let second = highlight_with("def\" + 1", &mut state);
    assert_eq!(second[0], (0..4, TokenKind::String));
    assert_eq!(state, LexState::default());
}

#[test]
fn ranges_count_chars_not_bytes() {
    let tokens: Vec<(Range<usize>, TokenKind)> = highlight("\"åäö\" fn");
    assert_eq!(tokens[0], (0..5, TokenKind::String));
    assert_eq!(tokens.last().unwrap(), &(6..8, TokenKind::Keyword));
}
