//! Command logic for the `ymer` binary, kept here so it can be tested
//! without spawning processes.

use crate::export::{ExportOptions, export_game};
use crate::project::Project;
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
  ymer --help       Show this help
";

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
            if name.trim().is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
                bail!("invalid project name {name:?}: use a plain directory name");
            }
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
        other => bail!("unknown command '{other}'\n\n{HELP}"),
    }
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
