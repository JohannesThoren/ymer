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

/// E-17: ett mod som modulen ser genom `mods_list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModInfo {
    pub id: String,
    pub version: String,
    /// [`ModPack::digest`].
    pub digest: [u8; 32],
    /// Laddat i den här körningen (filerna ligger ovanpå spelets, modulen körs).
    pub active: bool,
    /// Valet för nästa laddning (`mods_set_enabled`); från början lika med `active`.
    pub enabled: bool,
}

impl ModInfo {
    /// Ett mod ur paketet; `enabled` blir `active`.
    pub fn of(pack: &ModPack, active: bool) -> ModInfo {
        ModInfo {
            id: pack.manifest.id.clone(),
            version: pack.manifest.version.clone(),
            digest: pack.digest(),
            active,
            enabled: active,
        }
    }
}

/// E-17: antalet aktiva mods och SHA-256 över dem i id-ordning: för varje mod id:ts längd
/// (`u64` little-endian), id:t och modets [`ModPack::digest`]. Ordningen i `mods` (och därmed
/// filsystemets) spelar ingen roll; inaktiva mods räknas inte. Inga aktiva mods ger SHA-256
/// av ingenting.
pub fn mods_digest(mods: &[ModInfo]) -> (u32, [u8; 32]) {
    use sha2::{Digest, Sha256};
    let mut active: Vec<&ModInfo> = mods.iter().filter(|m| m.active).collect();
    active.sort_by(|a, b| a.id.cmp(&b.id));
    let mut h = Sha256::new();
    for m in &active {
        h.update((m.id.len() as u64).to_le_bytes());
        h.update(m.id.as_bytes());
        h.update(m.digest);
    }
    (active.len() as u32, h.finalize().into())
}

/// E-17: svaret på `mods_list`: en JSON-lista sorterad efter id med `id`, `version`,
/// `digest` (64 hexsiffror, gemener), `active` och `enabled`.
pub fn mods_list_json(mods: &[ModInfo]) -> String {
    let mut sorted: Vec<&ModInfo> = mods.iter().collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    let list: Vec<serde_json::Value> = sorted
        .into_iter()
        .map(|m| {
            let digest: String = m.digest.iter().map(|b| format!("{b:02x}")).collect();
            serde_json::json!({
                "id": m.id,
                "version": m.version,
                "digest": digest,
                "active": m.active,
                "enabled": m.enabled,
            })
        })
        .collect();
    serde_json::Value::Array(list).to_string()
}

/// E-17: var valet från `mods_set_enabled` sparas. Runnern använder [`FileModChoices`];
/// `GameRuntime` har [`MemoryModChoices`] tills värden sätter en annan.
pub trait ModChoices: Send {
    /// Sparar att modet `id` ska (eller inte ska) laddas nästa gång.
    fn set_enabled(&mut self, id: &str, on: bool) -> Result<(), String>;
}

/// Val som bara hålls i minnet (inget överlever processen).
#[derive(Clone, Debug, Default)]
pub struct MemoryModChoices {
    pub settings: ModSettings,
}

impl ModChoices for MemoryModChoices {
    fn set_enabled(&mut self, id: &str, on: bool) -> Result<(), String> {
        self.settings.set_enabled(id, on);
        Ok(())
    }
}

/// E-17: vilka mods spelaren har stängt av. Ett mod som inte nämns är på, så ett nytt mod i
/// `mods/` laddas utan att någon behöver slå på det.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModSettings {
    #[serde(default)]
    pub disabled: BTreeSet<String>,
}

impl ModSettings {
    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }

    pub fn set_enabled(&mut self, id: &str, on: bool) {
        if on {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_string());
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod settings_file {
    use super::*;
    use std::path::{Path, PathBuf};

    impl ModSettings {
        /// Läser inställningarna; en fil som saknas ger standard (allt på), en trasig fil
        /// loggas och ger också standard.
        pub fn load(path: &Path) -> ModSettings {
            match std::fs::read(path) {
                Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|err| {
                    log::error!("{}: ignored, not mod settings: {err}", path.display());
                    ModSettings::default()
                }),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => ModSettings::default(),
                Err(err) => {
                    log::error!("{}: ignored: {err}", path.display());
                    ModSettings::default()
                }
            }
        }

        /// Skriver inställningarna atomiskt (temporär fil, sedan namnbyte); mappen skapas.
        pub fn save(&self, path: &Path) -> std::io::Result<()> {
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, json).and_then(|()| std::fs::rename(&tmp, path))
        }
    }

    /// E-17: runnerns val, sparat i en fil (`saves/<spel>.mods.json`) vid varje ändring.
    #[derive(Debug)]
    pub struct FileModChoices {
        path: PathBuf,
        settings: ModSettings,
    }

    impl FileModChoices {
        /// Valen i `path` (en fil som saknas betyder att allt är på).
        pub fn open(path: impl Into<PathBuf>) -> FileModChoices {
            let path = path.into();
            let settings = ModSettings::load(&path);
            FileModChoices { path, settings }
        }

        pub fn settings(&self) -> &ModSettings {
            &self.settings
        }

        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl ModChoices for FileModChoices {
        fn set_enabled(&mut self, id: &str, on: bool) -> Result<(), String> {
            let mut next = self.settings.clone();
            next.set_enabled(id, on);
            if next == self.settings {
                return Ok(());
            }
            next.save(&self.path)
                .map_err(|err| format!("{}: {err}", self.path.display()))?;
            self.settings = next;
            Ok(())
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use settings_file::FileModChoices;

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
