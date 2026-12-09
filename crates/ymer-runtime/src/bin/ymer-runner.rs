//! The game runner: runs an exported Ymer game in a window.
//!
//! The runner *is* the engine; a game is data (a `game.ron` manifest, a wasm
//! module, scenes and assets). Updating the engine of a released game means
//! replacing this executable.

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::path::PathBuf;

    use anyhow::Context;
    use ymer_runtime::game_runtime::{GameRuntime, ModState};
    use ymer_runtime::runner::{DEFAULT_ARCHIVE, apply_mods_packs, exe_dir, resolve_source};
    use ymer_runtime::{App, AppConfig};

    const HELP: &str = "\
ymer-runner: run a Ymer game

USAGE:
    ymer-runner [--no-mods] [PATH]

ARGS:
    PATH    a .pak archive, or a directory containing game.ron (loose files).
            Without PATH, game.pak next to the executable is used.

            Mods in mods/ next to the executable (*.pak, or folders with
            mod.json) are layered over the game's files.

OPTIONS:
    --no-mods     do not load mods
    -h, --help    print this help
";

    pub fn main() {
        let mut args: Vec<_> = std::env::args_os().skip(1).collect();
        let no_mods = args.iter().any(|a| a == "--no-mods");
        args.retain(|a| a != "--no-mods");
        let mut args = args.into_iter();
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
        if let Err(err) = run(first.map(PathBuf::from), no_mods) {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
    }

    fn run(arg: Option<PathBuf>, no_mods: bool) -> anyhow::Result<()> {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

        let exe = exe_dir();
        let (source, label) = resolve_source(arg.as_deref(), &exe)?;
        let (source, mods) = apply_mods_packs(source, &exe, no_mods)?;
        log::info!("loading from {label} (default archive name: {DEFAULT_ARCHIVE})");

        let mut game =
            GameRuntime::load_with_mods(source, &mods).context("could not load the game")?;
        for report in game.mod_status() {
            match &report.state {
                ModState::Loaded => log::info!("mod {}: module running", report.id),
                ModState::Disabled(why) => log::error!("{why}"),
            }
        }
        game.set_storage(ymer_runtime::runner::open_storage(
            &exe,
            &game.manifest().name,
        ));
        log::info!(
            "game: {}, start scene {}",
            game.manifest().name,
            game.manifest().start_scene
        );

        // Fönster, texturfilter, bakgrund och UI-typsnitt kommer ur game.ron (E-4).
        App::new(AppConfig::for_game(game.manifest()))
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
