//! E-35: plattformen spelet körs på, och dess egna filer.
//!
//! Ett spel kan ha en variant av en fil för en plattform (mindre bilder, en scen med en annan
//! kamera) under samma namn: `platform/3ds/<sökväg>` går före `<sökväg>`. Varianten får också ligga
//! i den översta katalogen, `<katalog>/platform/3ds/<resten>`, för `ymer export` packar projektets
//! kataloger (`assets/`, `scenes/`) var för sig: `assets/art/a.png` blir
//! `assets/platform/3ds/art/a.png`. Finns båda gäller den första formen.

use std::collections::BTreeSet;
use std::io;
use std::sync::Arc;

use ymer_core::AssetSource;

/// Plattformen (importen `platform`, `docs/abi.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Platform {
    /// Fönster på Windows, macOS eller Linux, eller headless. Har inga egna filer: spelets
    /// vanliga är skrivbordets.
    #[default]
    Native,
    Nintendo3ds,
}

impl Platform {
    /// Koden modulen ser.
    pub fn code(self) -> u32 {
        match self {
            Platform::Native => ymer_script::PLATFORM_NATIVE,
            Platform::Nintendo3ds => ymer_script::PLATFORM_3DS,
        }
    }

    /// Namnet i `platform/<namn>/`, om plattformen har egna filer.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Platform::Native => None,
            Platform::Nintendo3ds => Some("3ds"),
        }
    }

    /// `source` med plattformens egna filer först.
    pub fn assets(self, source: Arc<dyn AssetSource>) -> Arc<dyn AssetSource> {
        match self.name() {
            None => source,
            Some(_) => Arc::new(PlatformAssets::new(source, self)),
        }
    }
}

/// En källa där plattformens filer går före de vanliga (se modulen).
pub struct PlatformAssets {
    inner: Arc<dyn AssetSource>,
    /// `platform/3ds/`; tom om plattformen inte har egna filer.
    prefix: String,
}

impl PlatformAssets {
    pub fn new(inner: Arc<dyn AssetSource>, platform: Platform) -> Self {
        let prefix = platform
            .name()
            .map_or_else(String::new, |n| format!("platform/{n}/"));
        Self { inner, prefix }
    }

    /// Filen som `path` läses ur.
    fn resolve(&self, path: &str) -> String {
        if !self.prefix.is_empty() {
            let at_root = format!("{}{path}", self.prefix);
            if self.inner.exists(&at_root) {
                return at_root;
            }
            if let Some((top, rest)) = path.split_once('/') {
                let in_top = format!("{top}/{}{rest}", self.prefix);
                if self.inner.exists(&in_top) {
                    return in_top;
                }
            }
        }
        path.to_string()
    }

    /// Namnet som spelet använder för en fil i källan; `None` för en annan plattforms fil.
    fn game_name(&self, path: &str) -> Option<String> {
        let (top, rest) = match path.strip_prefix("platform/") {
            Some(_) => ("", path),
            None => match path.split_once('/') {
                Some((top, rest)) if rest.starts_with("platform/") => (top, rest),
                _ => return Some(path.to_string()),
            },
        };
        let name = rest
            .strip_prefix(self.prefix.as_str())
            .filter(|_| !self.prefix.is_empty())?;
        Some(if top.is_empty() {
            name.to_string()
        } else {
            format!("{top}/{name}")
        })
    }
}

impl AssetSource for PlatformAssets {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.inner.read(&self.resolve(path))
    }

    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        // Alla namn: en variant kan sakna vanlig fil och ligger under ett annat prefix.
        let names: BTreeSet<String> = self
            .inner
            .list("", extension)
            .iter()
            .filter_map(|p| self.game_name(p))
            .filter(|p| p.starts_with(prefix))
            .collect();
        names.into_iter().collect()
    }

    fn exists(&self, path: &str) -> bool {
        self.inner.exists(&self.resolve(path))
    }
}
