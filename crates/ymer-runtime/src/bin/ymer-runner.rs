//! The game runner: runs an exported Ymer game in a window.
//!
//! The runner *is* the engine; a game is data (a `game.ron` manifest, a wasm
//! module, scenes and assets). Updating the engine of a released game means
//! replacing this executable.

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::path::PathBuf;

    use anyhow::Context;
    use ymer_runtime::game_runtime::GameRuntime;
    use ymer_runtime::runner::{DEFAULT_ARCHIVE, exe_dir, resolve_source};
    use ymer_runtime::{App, AppConfig};

    const HELP: &str = "\
ymer-runner: run a Ymer game

USAGE:
    ymer-runner [PATH]

ARGS:
    PATH    a .pak archive, or a directory containing game.ron (loose files).
            Without PATH, game.pak next to the executable is used.

OPTIONS:
    -h, --help    print this help
";

    pub fn main() {
        let mut args = std::env::args_os().skip(1);
        let first = args.next();
        if let Some(a) = &first
            && (a == "-h" || a == "--help")
        {
            print!("{HELP}");
            return;
        }
        if args.next().is_some() {
            eprintln!("error: too many arguments\n\n{HELP}");
            std::process::exit(2);
        }
        if let Err(err) = run(first.map(PathBuf::from)) {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
    }

    fn run(arg: Option<PathBuf>) -> anyhow::Result<()> {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

        let (source, label) = resolve_source(arg.as_deref(), &exe_dir())?;
        log::info!("loading from {label} (default archive name: {DEFAULT_ARCHIVE})");

        let game = GameRuntime::load(source).context("could not load the game")?;
        let title = game.manifest().name.clone();
        log::info!("game: {title}, start scene {}", game.manifest().start_scene);

        App::new(AppConfig {
            title,
            width: 1280,
            height: 720,
        })
        .with_game(game)
        .run()
    }

}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    native::main();
}

// The runner is native-only; this keeps `cargo build --target wasm32` of the crate working.
#[cfg(target_arch = "wasm32")]
fn main() {}
