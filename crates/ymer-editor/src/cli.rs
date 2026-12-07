//! Command logic for the `ymer` binary, kept here so it can be tested
//! without spawning processes.

use crate::project::Project;
use anyhow::{Result, bail};
use std::path::Path;

pub const HELP: &str = "\
ymer - the Ymer game engine editor

Usage:
  ymer new <name>   Create a new project in ./<name>
  ymer init         Make the current directory a Ymer project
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
            if name.trim().is_empty()
                || name.contains(['/', '\\'])
                || name == "."
                || name == ".."
            {
                bail!("invalid project name {name:?}: use a plain directory name");
            }
            let root = cwd.join(name);
            Project::create(&root, name)?;
            Ok(format!("Created project '{name}' in {}\n", root.display()))
        }
        "init" => {
            no_more(rest)?;
            let project = Project::init(cwd)?;
            Ok(format!("Initialized project '{}' in {}\n", project.name, cwd.display()))
        }
        other => bail!("unknown command '{other}'\n\n{HELP}"),
    }
}

fn no_more(rest: &[String]) -> Result<()> {
    match rest.first() {
        Some(extra) => bail!("unexpected argument '{extra}'"),
        None => Ok(()),
    }
}
