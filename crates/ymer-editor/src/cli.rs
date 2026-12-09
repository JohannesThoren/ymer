//! Command logic for the `ymer` binary, kept here so it can be tested
//! without spawning processes.

use crate::export::{ExportOptions, export_game};
use crate::project::Project;
use crate::settings::{ScaleSetting, parse_scale};
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

pub const HELP: &str = "\
ymer - the Ymer game engine editor

Usage:
  ymer new <name>   Create a new project in ./<name>
  ymer init         Make the current directory a Ymer project
  ymer export [--out <dir>] [--runner <path>] [--module <wasm>]
                    Build the game and write the release layout
                    (default out: ./export; --module skips the cargo build)
  ymer edit [path]  Open the editor (path: a project directory or its project.ymer;
                    without one the editor asks which project to open)
  ymer              With no arguments: the same as `ymer edit`
  ymer --help       Show this help
";

/// What `args` ask the editor window to do: `Some` for `ymer` with no arguments
/// and for `ymer edit [path]` (the path is relative to `cwd`), `None` for every
/// other command, which [`run`] handles.
pub fn edit_target(args: &[String], cwd: &Path) -> Option<Result<Option<PathBuf>>> {
    match args.first().map(String::as_str) {
        None => Some(Ok(None)),
        Some("edit") => Some(match &args[1..] {
            [] => Ok(None),
            [path] => Ok(Some(cwd.join(path))),
            [_, extra, ..] => Err(anyhow::anyhow!("unexpected argument '{extra}'")),
        }),
        Some(_) => None,
    }
}

/// What `ymer-editor`'s command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorArgs {
    pub help: bool,
    /// The project directory or `project.ymer`, as typed.
    pub path: Option<PathBuf>,
    /// `--scale`, when given.
    pub scale: Option<ScaleSetting>,
}

/// Parses the arguments of `ymer-editor` (without the program name):
/// `[--scale <factor|auto>] [PATH]`, `-h`/`--help`. The error is the message to
/// print (the caller exits with status 2).
pub fn parse_editor_args(args: &[String]) -> Result<EditorArgs, String> {
    let mut parsed = EditorArgs {
        help: false,
        path: None,
        scale: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "-h" || arg == "--help" {
            parsed.help = true;
        } else if arg == "--scale" {
            let value = iter
                .next()
                .ok_or("--scale needs a value: a number from 0.5 to 4.0, or `auto`")?;
            parsed.scale = Some(parse_scale(value)?);
        } else if let Some(value) = arg.strip_prefix("--scale=") {
            parsed.scale = Some(parse_scale(value)?);
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("unknown option '{arg}'"));
        } else if parsed.path.replace(PathBuf::from(arg)).is_some() {
            return Err("too many arguments".to_string());
        }
    }
    Ok(parsed)
}

/// Runs one command. `args` excludes the program name. Returns the text to
/// print on success.
pub fn run(args: &[String], cwd: &Path) -> Result<String> {
    let Some(command) = args.first() else {
        return Ok(HELP.to_string());
    };
    let rest = &args[1..];
    match command.as_str() {
        "--help" | "-h" | "help" => Ok(HELP.to_string()),
        "new" => {
            let Some(name) = rest.first() else {
                bail!("missing project name\n\nUsage: ymer new <name>");
            };
            no_more(&rest[1..])?;
            validate_project_name(name)?;
            let root = cwd.join(name);
            Project::create(&root, name)?;
            Ok(format!("Created project '{name}' in {}\n", root.display()))
        }
        "init" => {
            no_more(rest)?;
            let project = Project::init(cwd)?;
            Ok(format!(
                "Initialized project '{}' in {}\n",
                project.name,
                cwd.display()
            ))
        }
        "export" => export(rest, cwd),
        "edit" => bail!("`ymer edit` opens a window and is started by the ymer binary"),
        other => bail!("unknown command '{other}'\n\n{HELP}"),
    }
}

/// A project name is also the directory `ymer new` and the editor's New project
/// form create, so it must be a plain directory name.
pub fn validate_project_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        bail!("invalid project name {name:?}: use a plain directory name");
    }
    Ok(())
}

fn no_more(rest: &[String]) -> Result<()> {
    match rest.first() {
        Some(extra) => bail!("unexpected argument '{extra}'"),
        None => Ok(()),
    }
}

fn export(rest: &[String], cwd: &Path) -> Result<String> {
    let (mut out, mut runner, mut module) = (None, None, None);
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        let slot = match arg.as_str() {
            "--out" => &mut out,
            "--runner" => &mut runner,
            "--module" => &mut module,
            other => bail!("unexpected argument '{other}'"),
        };
        match iter.next() {
            Some(value) => *slot = Some(cwd.join(value)),
            None => bail!("{arg} needs a value"),
        }
    }
    let project = Project::open(cwd)?;
    let runner = match runner {
        Some(path) => path,
        None => default_runner()?,
    };
    let out = out.unwrap_or_else(|| cwd.join("export"));
    export_game(&project, &runner, &out, &ExportOptions { module })?;
    Ok(format!(
        "Exported '{}' to {}\n",
        project.name,
        out.display()
    ))
}

/// The runner binary next to the `ymer` executable.
fn default_runner() -> Result<PathBuf> {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    if let Some(dir) = &dir {
        for name in ["ymer-runner"] {
            for file in [name.to_string(), format!("{name}.exe")] {
                let path = dir.join(file);
                if path.is_file() {
                    return Ok(path);
                }
            }
        }
    }
    bail!("no runner found next to the ymer executable; pass one with --runner <path>")
}
