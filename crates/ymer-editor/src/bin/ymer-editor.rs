//! The Ymer editor window. Without a project it shows the welcome screen.

use std::process::ExitCode;

const HELP: &str = "\
ymer-editor: the Ymer game editor

USAGE:
    ymer-editor [--scale <FACTOR|auto>] [PATH]

ARGS:
    PATH    a project directory, or its project.ymer file.
            Without PATH (or when PATH is not a project) the editor shows
            a welcome screen where a project can be opened or created.

OPTIONS:
    --scale <FACTOR|auto>
                  UI scale, 0.5 to 4.0 (for example 1.5 or 2). `auto` (the
                  default) follows the screen's scaling. Overrides the
                  YMER_UI_SCALE environment variable and the saved setting.
    -h, --help    print this help

In the editor, Ctrl+= and Ctrl+- zoom the UI in steps of 0.25 (saved), Ctrl+0
goes back to `auto`.

The same editor starts with `ymer edit [PATH]` and with plain `ymer`.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match ymer_editor::cli::parse_editor_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("error: {message}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    if parsed.help {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    // A bad YMER_UI_SCALE is a usage error too, whatever the display.
    if let Err(message) = ymer_editor::settings::scale_from_env(|key| std::env::var_os(key)) {
        eprintln!("error: {message}");
        return ExitCode::from(2);
    }
    match ymer_editor::window::run_with(parsed.path, parsed.scale) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
