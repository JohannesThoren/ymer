//! Templates for new components and systems, written to match how
//! `ymer_core::guest` modules declare them (see `examples/sandbox/src/lib.rs`):
//! `m.component(name, &[(field, FieldType)], default_json)` and
//! `m.system(id, name, &[reads], &[writes], |dt, rows| { ... })`.

use ymer_script::Description;

use super::source::{CodeEditor, INDENT, Pos, advance};

/// What a scaffold put into the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scaffold {
    /// The new component's or system's name (selected in the file).
    pub name: String,
    pub path: String,
}

/// The declaration of a component with one `f32` field, no indentation.
pub fn component_template(name: &str) -> String {
    format!("m.component(\"{name}\", &[(\"value\", FieldType::F32)], r#\"{{\"value\":0.0}}\"#);")
}

/// The declaration of a system that touches no component yet, no indentation.
pub fn system_template(id: u32, name: &str) -> String {
    format!(
        "// Runs every frame on the entities that have the components it lists.\n\
         m.system({id}, \"{name}\", &[], &[], |_dt, rows| {{\n\
         {pad}for _r in 0..rows.len() {{\n\
         {pad}{pad}// read and write fields through `rows`\n\
         {pad}}}\n\
         }});",
        pad = " ".repeat(INDENT)
    )
}

fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}{n}"))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

impl CodeEditor {
    /// Inserts a new component declaration at the cursor of the active file and
    /// selects its name. `schema` (if loaded) keeps the name unique.
    pub fn new_component(&mut self, schema: Option<&Description>) -> Result<Scaffold, String> {
        let name = unique("NewComponent", |n| {
            schema.is_some_and(|s| s.components.iter().any(|c| c.name == n))
                || self.mentions_literal(n)
        });
        self.insert_scaffold(&component_template(&name), &name)
    }

    /// Inserts a new system declaration with the next free id at the cursor of
    /// the active file and selects its name.
    pub fn new_system(&mut self, schema: Option<&Description>) -> Result<Scaffold, String> {
        let name = unique("new_system", |n| {
            schema.is_some_and(|s| s.systems.iter().any(|c| c.name == n))
                || self.mentions_literal(n)
        });
        let mut ids = self.used_system_ids();
        ids.extend(
            schema
                .iter()
                .flat_map(|s| s.systems.iter().map(|sys| sys.id)),
        );
        let id = ids.iter().max().map_or(0, |m| m + 1);
        self.insert_scaffold(&system_template(id, &name), &name)
    }

    /// Writes `template` (unindented) on its own lines at the cursor line,
    /// indented like the code around it, then selects `name` inside it.
    fn insert_scaffold(&mut self, template: &str, name: &str) -> Result<Scaffold, String> {
        let file = self.active_mut().ok_or("Open a source file first")?;
        let cursor = file.cursor();
        let blank = file.line(cursor.line).trim().is_empty();
        // Indent like the nearest code above (one level in after an opening brace).
        let context = (0..=cursor.line)
            .rev()
            .map(|l| file.line(l))
            .find(|l| !l.trim().is_empty());
        let indent = context.map_or(0, |l| {
            indent_of(l)
                + if l.trim_end().ends_with('{') {
                    INDENT
                } else {
                    0
                }
        });
        let pad = " ".repeat(indent);
        let body: String = template
            .lines()
            .map(|l| format!("{pad}{l}"))
            .collect::<Vec<_>>()
            .join("\n");
        let line_len = file.line(cursor.line).chars().count();
        let (start, text) = if blank {
            (
                Pos {
                    line: cursor.line,
                    col: 0,
                },
                body.clone(),
            )
        } else {
            (
                Pos {
                    line: cursor.line,
                    col: line_len,
                },
                format!("\n{body}"),
            )
        };
        let end = if blank {
            Pos {
                line: cursor.line,
                col: line_len,
            }
        } else {
            start
        };
        file.select_range(start, end);
        file.insert(&text);
        // Select the name, which sits inside quotes (or is the whole identifier).
        let at = text
            .find(&format!("\"{name}\""))
            .map(|i| i + 1)
            .ok_or("template has no name")?;
        let from = advance(start, &text[..at]);
        let to = advance(from, name);
        file.select_range(from, to);
        let path = file.path().to_string();
        Ok(Scaffold {
            name: name.to_string(),
            path,
        })
    }
}
