//! GameRuntime utan fönster, GPU och native nät, med den motor 3DS använder (wasmi, lat
//! översättning): Askr ur ett exporterat `game.pak` startar i rummet och kör bildrutor, och
//! världen ger en RenderList. Körs med
//! `cargo test -p ymer-game --no-default-features --features wasmi --test headless_askr`
//! (3DS-konfigurationen) och med standardfunktionerna.
//!
//! `YMER_GAME_PAK` pekar ut paketet; standard `<target>/tmp/askr-e9/flyttad/game.pak` (Askrs e2e
//! `e9_scenario` skriver det). Saknas det hoppas testet över med ett meddelande.

use std::path::PathBuf;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_game::game_runtime::GameRuntime;
use ymer_game::render::build_render_list_sized;
use ymer_gfx::Assets;
use ymer_pak::PakArchive;
use ymer_script::WasmEngine;

fn pak() -> Option<PakArchive> {
    let path = std::env::var_os("YMER_GAME_PAK")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target"))
                })
                .join("tmp/askr-e9/flyttad/game.pak")
        });
    let pak = PakArchive::open(&path).ok();
    if pak.is_none() {
        eprintln!("HOPPAR ÖVER: {} saknas", path.display());
    }
    pak
}

/// Paketet med startscenen bytt till rummet.
struct RunFirst(PakArchive);

impl AssetSource for RunFirst {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let bytes = self.0.read(path)?;
        if path == "game.ron" {
            return Ok(String::from_utf8_lossy(&bytes)
                .replace("scenes/menu.scene", "scenes/run.scene")
                .into_bytes());
        }
        Ok(bytes)
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0.list(prefix, extension)
    }
}

#[test]
fn askr_runs_headless_on_wasmi_and_gives_a_render_list() {
    let Some(pak) = pak() else { return };
    // 3DS-motorn när den är inbyggd, annars skrivbordets.
    let engine = if WasmEngine::WasmiLazy.available() {
        WasmEngine::WasmiLazy
    } else {
        WasmEngine::default()
    };
    let mut rt = GameRuntime::load_with_engine(Arc::new(RunFirst(pak)), &[], engine)
        .unwrap_or_else(|e| panic!("{e:#}"));
    for frame in 0..30 {
        rt.step(1.0 / 60.0)
            .unwrap_or_else(|e| panic!("bildruta {frame}: {e:#}"));
    }
    let world = rt.world_mut();
    let entities = world.query::<()>().iter(world).count();
    assert!(entities > 1000, "{entities} entiteter");
    let list = build_render_list_sized(rt.world_mut(), 400, 240, &Assets::default());
    assert!(!list.sprite_items.is_empty(), "inga sprites i RenderList");
}
