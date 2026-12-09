//! The game runner: runs an exported Ymer game in a window.
//!
//! The runner *is* the engine; a game is data (a `game.ron` manifest, a wasm
//! module, scenes and assets). Updating the engine of a released game means
//! replacing this executable.

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use anyhow::Context;
    use ymer_runtime::game_runtime::{GameRuntime, ModState};
    use ymer_runtime::launch::{RunnerArgs, parse_runner_args};
    use ymer_runtime::runner::{DEFAULT_ARCHIVE, exe_dir, prepare_mods, resolve_source};
    use ymer_runtime::{App, AppConfig};

    const HELP: &str = "\
ymer-runner: run a Ymer game

USAGE:
    ymer-runner [--no-mods] [PATH] [--KEY VALUE | --KEY=VALUE | --KEY]...

ARGS:
    PATH    a .pak archive, or a directory containing game.ron (loose files).
            Without PATH, game.pak next to the executable is used.

            Mods in mods/ next to the executable (*.pak, or folders with
            mod.json) are layered over the game's files. Mods the game turned
            off are listed in saves/<game>.mods.json and skipped.

OPTIONS:
    --no-mods     do not load mods
    -h, --help    print this help

GAME ARGUMENTS:
    Every other --KEY is passed to the game (its module reads them with
    launch_arg). --KEY takes the next argument as its value unless that one
    starts with --; write --KEY= for an empty value before PATH.
";

    pub fn main() {
        let args = match parse_runner_args(std::env::args_os().skip(1)) {
            Ok(args) => args,
            Err(err) => {
                eprintln!("error: {err:#}\n\n{HELP}");
                std::process::exit(2);
            }
        };
        if args.help {
            print!("{HELP}");
            return;
        }
        if let Err(err) = run(args) {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
    }

    fn run(args: RunnerArgs) -> anyhow::Result<()> {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

        let exe = exe_dir();
        let (source, label) = resolve_source(args.path.as_deref(), &exe)?;
        // E-17: mods turned off by the game (`mods_set_enabled`) are listed but not loaded.
        let mods = prepare_mods(source, &exe, args.no_mods)?;
        log::info!("loading from {label} (default archive name: {DEFAULT_ARCHIVE})");

        let mut game = GameRuntime::load_with_mods(mods.source, &mods.packs)
            .context("could not load the game")?;
        game.set_mod_catalog(mods.catalog);
        if let Some(choices) = mods.choices {
            game.set_mod_choices(Box::new(choices));
        }
        for report in game.mod_status() {
            match &report.state {
                ModState::Loaded => log::info!("mod {}: module running", report.id),
                ModState::Disabled(why) => log::error!("{why}"),
            }
        }
        game.set_launch_args(args.launch);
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
