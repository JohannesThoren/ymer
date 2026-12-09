//! The Ymer editor window. Without a project it shows the welcome screen.

use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
ymer-editor: the Ymer game editor

USAGE:
    ymer-editor [PATH]

ARGS:
    PATH    a project directory, or its project.ymer file.
            Without PATH (or when PATH is not a project) the editor shows
            a welcome screen where a project can be opened or created.

OPTIONS:
    -h, --help    print this help

The same editor starts with `ymer edit [PATH]` and with plain `ymer`.
";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args.len() > 1 {
        eprintln!("error: too many arguments\n\n{HELP}");
        return ExitCode::from(2);
    }
    let path = args.pop().map(PathBuf::from);
    match ymer_editor::window::run(path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
