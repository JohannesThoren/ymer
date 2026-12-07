//! Mods ovanpå ett spel: ett lager av `ModPack`-filer över spelets tillgångskälla.
//!
//! - En modfil skuggar spelets fil med samma sökväg. Mods läggs i id-ordning, så den
//!   med sist sorterat id vinner; ordningen beror alltså inte på filsystemet.
//! - `list` slår ihop namnen (utan dubbletter, sorterade).
//! - `game.ron` och spelmodulen går aldrig att skugga (se [`protected_paths`]), och
//!   modets egen `mod.json` är metadata, inte en spelfil.
//! - Mods hittas i `mods/` bredvid runnern: `*.pak` och mappar med `mod.json`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_mod::ModPack;

use crate::manifest::{GameManifest, MANIFEST_FILE};

/// Motorversionen mods jämförs mot (`ymer`-fältet i `mod.json`).
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Mappen bredvid runnern där mods ligger.
pub const MODS_DIR: &str = "mods";

/// Filer ett mod aldrig får byta: spelmanifestet och spelmodulen. Ett mod byter data och
/// kan lägga till en egen modul (`module` i `mod.json`), men kan aldrig ersätta spelets.
pub fn protected_paths(manifest: &GameManifest) -> Vec<String> {
    vec![MANIFEST_FILE.to_string(), manifest.module.clone()]
}

/// Spelets filer med mods ovanpå.
pub struct OverlayAssets {
    base: Arc<dyn AssetSource>,
    /// Sökväg -> innehåll, redan avgjort mellan mods.
    files: HashMap<String, Vec<u8>>,
}

impl OverlayAssets {
    /// `mods` sorteras på id; senare id vinner. Filer i `protected` och `mod.json`
    /// ignoreras (med en varning i loggen).
    pub fn new(base: Arc<dyn AssetSource>, mut mods: Vec<ModPack>, protected: &[String]) -> Self {
        mods.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        let protected: HashSet<&str> = protected.iter().map(String::as_str).collect();
        let mut files = HashMap::new();
        for pack in mods {
            for (path, content) in pack.files {
                if path == "mod.json" {
                    continue;
                }
                if protected.contains(path.as_str()) {
                    log::warn!(
                        "mod {}: {path} is protected and is ignored",
                        pack.manifest.id
                    );
                    continue;
                }
                files.insert(path, content);
            }
        }
        Self { base, files }
    }
}

impl AssetSource for OverlayAssets {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        match self.files.get(path) {
            Some(bytes) => Ok(bytes.clone()),
            None => self.base.read(path),
        }
    }

    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        let dotted = format!(".{extension}");
        let mut names: BTreeSet<String> = self.base.list(prefix, extension).into_iter().collect();
        names.extend(
            self.files
                .keys()
                .filter(|n| n.starts_with(prefix))
                .filter(|n| extension.is_empty() || n.ends_with(&dotted))
                .cloned(),
        );
        names.into_iter().collect()
    }

    fn exists(&self, path: &str) -> bool {
        self.files.contains_key(path) || self.base.exists(path)
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod scan {
    use super::*;

    /// Resultatet av att läsa en modkatalog: de mods som gick att använda, och en rad per
    /// sak som hoppades över (sökväg, orsak).
    #[derive(Debug, Default)]
    pub struct ModScan {
        pub packs: Vec<ModPack>,
        pub problems: Vec<(std::path::PathBuf, String)>,
    }

    /// Läser `dir` (`*.pak` och mappar med `mod.json`, i namnordning). Trasiga mods, mods för
    /// ett annat spel eller en för ny motor och dubbletter av id hamnar i `problems`.
    pub fn scan_mods(dir: &std::path::Path, game: &str, engine_version: &str) -> ModScan {
        let mut scan = ModScan::default();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return scan; // ingen mods-mapp är normalt
        };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        let mut ids = HashSet::new();
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            if name.as_deref().is_some_and(|n| n.starts_with('.')) {
                continue;
            }
            let loaded = if path.is_dir() {
                ModPack::from_dir(&path)
            } else if path.extension().is_some_and(|e| e == "pak") {
                ModPack::from_pak_file(&path)
            } else {
                continue; // annat i mappen (readme m.m.)
            };
            let result = loaded
                .and_then(|p| p.check_compat(game, engine_version).map(|()| p))
                .map_err(|e| e.to_string())
                .and_then(|p| {
                    if ids.insert(p.manifest.id.clone()) {
                        Ok(p)
                    } else {
                        Err(format!("mod id {:?} is already loaded", p.manifest.id))
                    }
                });
            match result {
                Ok(pack) => scan.packs.push(pack),
                Err(msg) => scan.problems.push((path, msg)),
            }
        }
        scan
    }

    /// Som [`load_mods`] men med egen modkatalog och motorversion (för tester).
    pub fn load_mods_with(
        mods_dir: &std::path::Path,
        game: &str,
        engine_version: &str,
    ) -> Vec<ModPack> {
        let scan = scan_mods(mods_dir, game, engine_version);
        for (path, msg) in &scan.problems {
            log::error!("skipping mod {}: {msg}", path.display());
        }
        for p in &scan.packs {
            log::info!(
                "mod {} {} ({:016x})",
                p.manifest.id,
                p.manifest.version,
                p.hash()
            );
        }
        scan.packs
    }

    /// Mods för spelet `game_name` i `mods/` bredvid runnern. Mods som inte går att läsa eller
    /// inte passar loggas som fel och hoppas över; en trasig mod stoppar aldrig spelet.
    pub fn load_mods(exe_dir: &std::path::Path, game_name: &str) -> Vec<ModPack> {
        load_mods_with(&exe_dir.join(MODS_DIR), game_name, ENGINE_VERSION)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use scan::{ModScan, load_mods, load_mods_with, scan_mods};
