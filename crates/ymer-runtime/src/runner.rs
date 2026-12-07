//! Delarna av spelrunnern (`ymer-runner`) som går att testa utan fönster:
//! att hitta spelpaketet och att läsa in dess texturer och modeller i renderaren.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use ymer_core::AssetSource;
use ymer_mod::ModPack;
use ymer_pak::{LooseFiles, PakArchive};
use ymer_render::{Assets, Renderer};

use crate::manifest::{GameManifest, MANIFEST_FILE};
use crate::mods::{OverlayAssets, load_mods, protected_paths};

/// Arkivet som letas upp bredvid exe:n när inget argument ges.
pub const DEFAULT_ARCHIVE: &str = "game.pak";

/// Gör om kommandoradens argument till en tillgångskälla och en etikett för loggen.
///
/// - `None`: `game.pak` i `exe_dir`.
/// - en katalog: lösa filer, katalogen måste innehålla `game.ron`.
/// - annars: en `.pak`-fil.
pub fn resolve_source(
    arg: Option<&Path>,
    exe_dir: &Path,
) -> Result<(Arc<dyn AssetSource>, String)> {
    let Some(path) = arg else {
        let archive = exe_dir.join(DEFAULT_ARCHIVE);
        if !archive.is_file() {
            bail!(
                "no {DEFAULT_ARCHIVE} next to the executable ({}). \
                 Pass a .pak file or a game directory containing {MANIFEST_FILE}.",
                exe_dir.display()
            );
        }
        return open_pak(&archive);
    };
    if path.is_dir() {
        if !path.join(MANIFEST_FILE).is_file() {
            bail!(
                "{} is a directory but contains no {MANIFEST_FILE}",
                path.display()
            );
        }
        let label = format!("directory {}", path.display());
        return Ok((Arc::new(LooseFiles::new(path)), label));
    }
    if !path.exists() {
        bail!("{} does not exist", path.display());
    }
    open_pak(path)
}

fn open_pak(path: &Path) -> Result<(Arc<dyn AssetSource>, String)> {
    let archive =
        PakArchive::open(path).with_context(|| format!("could not open {}", path.display()))?;
    Ok((Arc::new(archive), format!("archive {}", path.display())))
}

/// Lägger mods från `mods/` i `exe_dir` ovanpå `base`. Spelnamnet läses ur `game.ron`.
/// Returnerar källan och id:n på de mods som laddades. Med `no_mods` (`--no-mods`) lämnas
/// `base` orörd och `game.ron` läses inte här.
pub fn apply_mods(
    base: Arc<dyn AssetSource>,
    exe_dir: &Path,
    no_mods: bool,
) -> Result<(Arc<dyn AssetSource>, Vec<String>)> {
    let (source, packs) = apply_mods_packs(base, exe_dir, no_mods)?;
    Ok((
        source,
        packs.iter().map(|p| p.manifest.id.clone()).collect(),
    ))
}

/// Som [`apply_mods`], men returnerar själva paketen. Skicka dem till
/// `GameRuntime::load_with_mods` så att mods med kod får sina moduler laddade.
pub fn apply_mods_packs(
    base: Arc<dyn AssetSource>,
    exe_dir: &Path,
    no_mods: bool,
) -> Result<(Arc<dyn AssetSource>, Vec<ModPack>)> {
    if no_mods {
        log::info!("mods disabled (--no-mods)");
        return Ok((base, Vec::new()));
    }
    let text = base
        .read_to_string(MANIFEST_FILE)
        .with_context(|| format!("could not read {MANIFEST_FILE}"))?;
    let manifest = GameManifest::from_ron(&text)?;
    let packs = load_mods(exe_dir, &manifest.name);
    if packs.is_empty() {
        return Ok((base, Vec::new()));
    }
    let ids: Vec<&str> = packs.iter().map(|p| p.manifest.id.as_str()).collect();
    log::info!("{} mod(s) loaded: {}", ids.len(), ids.join(", "));
    let overlay = OverlayAssets::new(base, packs.clone(), &protected_paths(&manifest));
    Ok((Arc::new(overlay), packs))
}

/// Läser alla PNG-texturer och `.glb`-modeller i `source` in i renderaren. Mesh- och
/// texturhandtag är körtidsdata, så det görs vid varje start; scenfilerna pekar med namn.
/// Returnerar (texturer, modeller).
pub fn load_game_assets(
    renderer: &mut Renderer,
    assets: &mut Assets,
    source: &dyn AssetSource,
) -> (usize, usize) {
    let textures = assets.load_textures_from(renderer, source, "");
    let mut models = 0;
    for name in source.list("", "glb") {
        match source
            .read(&name)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| {
                ymer_render::gltf_import::import_gltf_bytes(renderer, assets, &bytes, &name)
            }) {
            Ok(_) => models += 1,
            Err(err) => log::warn!("{name}: {err:#}"),
        }
    }
    log::info!("{textures} textures, {models} models");
    (textures, models)
}

/// Mappen bredvid runnern där spelens lagring (`storage_*`) hamnar: `saves/<spelets namn>/`.
pub const SAVES_DIR: &str = "saves";

/// Filbaserad lagring för spelet `game_name` under `saves/` i `exe_dir`. Går mappen inte att
/// skapa loggas ett fel och spelet får lagring i minnet i stället (inget sparas då).
pub fn open_storage(exe_dir: &Path, game_name: &str) -> Box<dyn crate::storage::Storage> {
    match crate::storage::FileStorage::for_game(exe_dir.join(SAVES_DIR), game_name) {
        Ok(storage) => Box::new(storage),
        Err(err) => {
            log::error!("saves are disabled, could not open the storage directory: {err}");
            Box::new(crate::storage::MemoryStorage::new())
        }
    }
}

/// Katalogen med den körande exe:n; `.` om den inte går att avgöra.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}
