//! A small Rust lexer for syntax colouring. Pure and line based: it needs no
//! parser, only the state that can run over a line break (block comments and
//! strings).
//!
//! Ranges count chars, like the editor's columns.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    /// String and char literals.
    String,
    Comment,
    Number,
    /// A capitalised name or a primitive type.
    Type,
    /// A name followed by `(`, or the name after `fn`.
    Function,
    /// A name followed by `!`, with the `!`.
    Macro,
    Lifetime,
    /// `#[...]` and `#![...]`.
    Attribute,
}

/// What a line leaves open for the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LexState {
    #[default]
    Code,
    /// Inside `/* */`, nested this deep.
    BlockComment(u32),
    /// Inside a `"` string.
    Str,
    /// Inside a raw string closed by `"` and this many `#`.
    RawStr(usize),
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];

const PRIMITIVES: &[&str] = &[
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64",
];

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Colours one line that starts in normal code.
pub fn highlight(line: &str) -> Vec<(Range<usize>, TokenKind)> {
    highlight_with(line, &mut LexState::default())
}

/// Colours one line; `state` is what the previous line left open and is
/// updated for the next.
pub fn highlight_with(line: &str, state: &mut LexState) -> Vec<(Range<usize>, TokenKind)> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut out: Vec<(Range<usize>, TokenKind)> = Vec::new();
    let mut push = |range: Range<usize>, kind: TokenKind| {
        if range.is_empty() {
            return;
        }
        if kind == TokenKind::Plain
            && let Some((last, TokenKind::Plain)) = out.last_mut()
        {
            last.end = range.end;
            return;
        }
        out.push((range, kind));
    };
    let mut i = 0;
    let mut after_fn = false;
    while i < n {
        // Continue what the previous line left open.
        match *state {
            LexState::BlockComment(depth) => {
                let (end, depth) = scan_block_comment(&chars, i, depth);
                push(i..end, TokenKind::Comment);
                *state = if depth == 0 {
                    LexState::Code
                } else {
                    LexState::BlockComment(depth)
                };
                i = end;
                continue;
            }
            LexState::Str => {
                let (end, closed) = scan_string(&chars, i);
                push(i..end, TokenKind::String);
                *state = if closed {
                    LexState::Code
                } else {
                    LexState::Str
                };
                i = end;
                continue;
            }
            LexState::RawStr(hashes) => {
                let (end, closed) = scan_raw(&chars, i, hashes);
                push(i..end, TokenKind::String);
                *state = if closed {
                    LexState::Code
                } else {
                    LexState::RawStr(hashes)
                };
                i = end;
                continue;
            }
            LexState::Code => {}
        }
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            push(i..n, TokenKind::Comment);
            i = n;
        } else if c == '/' && next == Some('*') {
            let (end, depth) = scan_block_comment(&chars, i + 2, 1);
            push(i..end, TokenKind::Comment);
            if depth > 0 {
                *state = LexState::BlockComment(depth);
            }
            i = end;
        } else if c == '"' {
            let (end, closed) = scan_string(&chars, i + 1);
            push(i..end, TokenKind::String);
            if !closed {
                *state = LexState::Str;
            }
            i = end;
        } else if c == 'r' && raw_string_start(&chars, i).is_some() {
            let hashes = raw_string_start(&chars, i).unwrap_or(0);
            let (end, closed) = scan_raw(&chars, i + 2 + hashes, hashes);
            push(i..end, TokenKind::String);
            if !closed {
                *state = LexState::RawStr(hashes);
            }
            i = end;
        } else if c == '\'' {
            let (end, kind) = scan_quote(&chars, i);
            push(i..end, kind);
            i = end;
        } else if c == '#' && matches!(next, Some('[') | Some('!')) {
            let end = scan_attribute(&chars, i);
            push(i..end, TokenKind::Attribute);
            i = end;
        } else if c.is_ascii_digit() {
            let end = scan_number(&chars, i);
            push(i..end, TokenKind::Number);
            i = end;
        } else if is_ident_start(c) {
            let mut end = i;
            while end < n && is_ident(chars[end]) {
                end += 1;
            }
            let word: String = chars[i..end].iter().collect();
            let is_macro = chars.get(end) == Some(&'!') && chars.get(end + 1) != Some(&'=');
            let kind = if is_macro {
                end += 1;
                TokenKind::Macro
            } else if KEYWORDS.contains(&word.as_str()) {
                TokenKind::Keyword
            } else if after_fn {
                TokenKind::Function
            } else if PRIMITIVES.contains(&word.as_str()) || word.starts_with(char::is_uppercase) {
                TokenKind::Type
            } else if chars.get(end) == Some(&'(') {
                TokenKind::Function
            } else {
                TokenKind::Plain
            };
            after_fn = word == "fn" && kind == TokenKind::Keyword;
            push(i..end, kind);
            i = end;
            continue;
        } else {
            push(i..i + 1, TokenKind::Plain);
            i += 1;
        }
        if !chars[i.saturating_sub(1)].is_whitespace() {
            after_fn = false;
        }
    }
    out
}

/// Scans a block comment body from `from` at nesting `depth`; returns the end
/// and the depth left.
fn scan_block_comment(chars: &[char], from: usize, mut depth: u32) -> (usize, u32) {
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            depth += 1;
            i += 2;
        } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return (i, 0);
            }
        } else {
            i += 1;
        }
    }
    (chars.len(), depth)
}

/// Scans a string body from `from`; returns the end (after the closing quote)
/// and whether it was closed on this line.
fn scan_string(chars: &[char], from: usize) -> (usize, bool) {
    let mut i = from;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '"' => return (i + 1, true),
            _ => i += 1,
        }
    }
    (chars.len(), false)
}

/// If a raw string starts at `i` (`r"` or `r#"`), the number of `#`.
fn raw_string_start(chars: &[char], i: usize) -> Option<usize> {
    if i > 0 && is_ident(chars[i - 1]) {
        return None;
    }
    let mut j = i + 1;
    while chars.get(j) == Some(&'#') {
        j += 1;
    }
    (chars.get(j) == Some(&'"')).then_some(j - i - 1)
}

fn scan_raw(chars: &[char], from: usize, hashes: usize) -> (usize, bool) {
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '"' && (1..=hashes).all(|k| chars.get(i + k) == Some(&'#')) {
            return (i + 1 + hashes, true);
        }
        i += 1;
    }
    (chars.len(), false)
}

/// A `'`: a char literal or a lifetime.
fn scan_quote(chars: &[char], i: usize) -> (usize, TokenKind) {
    match (chars.get(i + 1), chars.get(i + 2)) {
        (Some('\\'), _) => {
            let mut j = i + 3;
            while j < chars.len() && chars[j] != '\'' {
                j += 1;
            }
            ((j + 1).min(chars.len()), TokenKind::String)
        }
        (Some(c), Some('\'')) if *c != '\'' => (i + 3, TokenKind::String),
        (Some(c), _) if is_ident_start(*c) => {
            let mut j = i + 1;
            while j < chars.len() && is_ident(chars[j]) {
                j += 1;
            }
            (j, TokenKind::Lifetime)
        }
        _ => (i + 1, TokenKind::Plain),
    }
}

/// `#[...]` with nested brackets; to the end of the line if unclosed.
fn scan_attribute(chars: &[char], i: usize) -> usize {
    let mut depth = 0i32;
    let mut j = i;
    while j < chars.len() {
        match chars[j] {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    chars.len()
}

fn scan_number(chars: &[char], i: usize) -> usize {
    let hex = chars[i] == '0' && matches!(chars.get(i + 1), Some('x') | Some('b') | Some('o'));
    let mut j = i + 1;
    while j < chars.len() {
        let c = chars[j];
        let exponent_sign = !hex
            && matches!(c, '+' | '-')
            && matches!(chars[j - 1], 'e' | 'E')
            && chars.get(j + 1).is_some_and(char::is_ascii_digit);
        let decimal_point = c == '.' && !hex && chars.get(j + 1).is_some_and(char::is_ascii_digit);
        if c.is_alphanumeric() || c == '_' || exponent_sign || decimal_point {
            j += 1;
        } else {
            break;
        }
    }
    j
}
