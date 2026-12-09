//! Building the game module from the editor: a runner trait (so tests need no
//! cargo) and the parser for cargo's `--message-format=json` output.

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Arc;

use serde_json::Value;

use crate::export::{
    WASM_TARGET, install_module, module_crate_note, parse_wasm_artifact, run_cargo_build,
};
use crate::project::Project;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Note,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Note => "note",
        }
    }
}

/// One compiler message. `line` and `column` are one-based; `0` when the
/// message has no place. `file` is relative to the crate directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub level: Level,
    pub message: String,
    pub file: Option<String>,
    pub line: usize,
    pub column: usize,
}

impl Diagnostic {
    /// `src/lib.rs:12:5`, or empty when the message has no place.
    pub fn location(&self) -> String {
        match &self.file {
            Some(file) if self.line > 0 => format!("{file}:{}:{}", self.line, self.column),
            Some(file) => file.clone(),
            None => String::new(),
        }
    }
}

/// What a build produced.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuildOutcome {
    pub success: bool,
    pub diagnostics: Vec<Diagnostic>,
}

impl BuildOutcome {
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.level == Level::Warning)
            .count()
    }
}

/// Builds the project's game module. The editor owns one; tests give it a fake.
pub trait BuildRunner {
    fn build(&mut self, project: &Project) -> BuildOutcome;

    /// The `.wasm` the last successful [`build`](Self::build) produced, when
    /// the runner knows it. The editor loads that file instead of building a
    /// second time.
    fn artifact(&self) -> Option<PathBuf> {
        None
    }
}

/// How [`CargoRunner`] starts cargo in a crate directory.
type CargoCommand = Arc<dyn Fn(&Path) -> std::io::Result<Output> + Send + Sync>;

/// Runs `cargo build --release --target wasm32-unknown-unknown --message-format=json`
/// in the module's crate directory ([`Project::module_crate_dir`]; blocking, like
/// Play) and copies the `.wasm` to `game.module`.
#[derive(Default, Clone)]
pub struct CargoRunner {
    artifact: Option<PathBuf>,
    command: Option<CargoCommand>,
}

impl std::fmt::Debug for CargoRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CargoRunner")
            .field("artifact", &self.artifact)
            .field("command", &self.command.as_ref().map(|_| "custom"))
            .finish()
    }
}

impl CargoRunner {
    /// A runner that starts `command` (given the crate directory) instead of
    /// cargo; it must answer like `cargo build --message-format=json` (tests).
    pub fn with_command(
        command: impl Fn(&Path) -> std::io::Result<Output> + Send + Sync + 'static,
    ) -> Self {
        Self {
            artifact: None,
            command: Some(Arc::new(command)),
        }
    }
}

impl BuildRunner for CargoRunner {
    fn build(&mut self, project: &Project) -> BuildOutcome {
        self.artifact = None;
        let crate_dir = project.module_crate_dir();
        let manifest = crate_dir.join("Cargo.toml");
        if !manifest.is_file() {
            return failure(format!(
                "{} not found; the game module is a cargo package in {}. Open Code and press \"Create game module\"",
                manifest.display(),
                module_crate_note(project)
            ));
        }
        let output = match &self.command {
            Some(command) => command(&crate_dir),
            None => run_cargo_build(&crate_dir),
        };
        let output = match output {
            Ok(output) => output,
            Err(err) => return failure(format!("cannot run cargo: {err}")),
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut diagnostics = parse_cargo_json(&stdout);
        if !output.status.success() && !diagnostics.iter().any(|d| d.level == Level::Error) {
            // Cargo failed before rustc ran (a missing target, a bad manifest).
            let stderr = String::from_utf8_lossy(&output.stderr);
            let lines: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).collect();
            let tail = lines[lines.len().saturating_sub(6)..].join(" | ");
            diagnostics.push(Diagnostic {
                level: Level::Error,
                message: format!(
                    "cargo failed ({}): {tail}; if the {WASM_TARGET} target is missing, run `rustup target add {WASM_TARGET}`",
                    output.status
                ),
                file: None,
                line: 0,
                column: 0,
            });
        }
        let mut success = output.status.success();
        if success && let Some(built) = parse_wasm_artifact(&stdout, &manifest) {
            match install_module(project, &built) {
                Ok(installed) => self.artifact = Some(installed),
                Err(err) => {
                    success = false;
                    diagnostics.push(Diagnostic {
                        level: Level::Error,
                        message: format!("{err:#}"),
                        file: None,
                        line: 0,
                        column: 0,
                    });
                }
            }
        }
        BuildOutcome {
            success,
            diagnostics,
        }
    }

    fn artifact(&self) -> Option<PathBuf> {
        self.artifact.clone()
    }
}

fn failure(message: String) -> BuildOutcome {
    BuildOutcome {
        success: false,
        diagnostics: vec![Diagnostic {
            level: Level::Error,
            message,
            file: None,
            line: 0,
            column: 0,
        }],
    }
}

/// The compiler messages in cargo's JSON lines: the top-level error and
/// warning of each message with its primary span. The summary lines rustc
/// adds ("aborting due to ...", "1 warning emitted") are left out.
pub fn parse_cargo_json(output: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in output.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value["reason"] != "compiler-message" {
            continue;
        }
        let message = &value["message"];
        let level = match message["level"].as_str() {
            Some("error") | Some("error: internal compiler error") => Level::Error,
            Some("warning") => Level::Warning,
            Some("note") => Level::Note,
            _ => continue,
        };
        let text = message["message"].as_str().unwrap_or("").to_string();
        let spans = message["spans"].as_array().cloned().unwrap_or_default();
        let primary = spans
            .iter()
            .find(|s| s["is_primary"] == true)
            .or(spans.first());
        if primary.is_none() && is_summary(&text) {
            continue;
        }
        let (file, line, column) = match primary {
            Some(span) => (
                span["file_name"].as_str().map(|f| f.replace('\\', "/")),
                span["line_start"].as_u64().unwrap_or(0) as usize,
                span["column_start"].as_u64().unwrap_or(0) as usize,
            ),
            None => (None, 0, 0),
        };
        let message_text = match message["code"]["code"].as_str() {
            Some(code) => format!("{text} [{code}]"),
            None => text,
        };
        out.push(Diagnostic {
            level,
            message: message_text,
            file,
            line,
            column,
        });
    }
    out
}

fn is_summary(text: &str) -> bool {
    text.starts_with("aborting due to")
        || (text.ends_with(" emitted") && text.contains("warning"))
        || (text.ends_with(" emitted") && text.contains("error"))
}
