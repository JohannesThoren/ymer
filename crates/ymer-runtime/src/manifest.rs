//! Spelmanifestet `game.ron`: det `GameRuntime` läser för att ladda ett spel.
//! Editorns export genererar filen från `project.ymer`; runtimen känner inte
//! till projekt.

use serde::{Deserialize, Serialize};

pub const MANIFEST_FILE: &str = "game.ron";
/// Den formatversion den här runtimen förstår.
pub const SUPPORTED_FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameManifest {
    pub format: u32,
    pub name: String,
    /// Sökväg till spelmodulen (`.wasm`) i spelpaketet.
    pub module: String,
    pub start_scene: String,
}

impl GameManifest {
    pub fn from_ron(text: &str) -> anyhow::Result<Self> {
        let manifest: Self =
            ron::from_str(text).map_err(|err| anyhow::anyhow!("{MANIFEST_FILE}: {err}"))?;
        anyhow::ensure!(
            manifest.format == SUPPORTED_FORMAT,
            "{MANIFEST_FILE}: format {} stöds inte (den här runtimen kan format {SUPPORTED_FORMAT})",
            manifest.format
        );
        anyhow::ensure!(
            !manifest.name.trim().is_empty(),
            "{MANIFEST_FILE}: name saknas"
        );
        anyhow::ensure!(
            !manifest.module.trim().is_empty(),
            "{MANIFEST_FILE}: module saknas"
        );
        Ok(manifest)
    }

    pub fn to_ron(&self) -> anyhow::Result<String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|err| anyhow::anyhow!("{MANIFEST_FILE}: {err}"))
    }
}
