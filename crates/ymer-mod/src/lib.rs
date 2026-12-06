//! Mods och skriptvärd som API.
//!
//! Den här crate:n vet inget om en viss skriptmotor. [`ScriptHost`] är det spelkoden
//! pratar med; backends (QuickJS i wasmtime på native, webbläsarens JS på webben)
//! implementerar den. [`ModPack`] är ett allmänt modpaket: en mapp eller ett arkiv med
//! `mod.json` och filer, med en innehållshash som två spelare kan jämföra.
//!
//! Inget här känner till monster, rum eller något annat spelinnehåll.

use std::fmt;

#[cfg(feature = "art")]
mod art;
mod pack;

#[cfg(feature = "art")]
pub use art::{ArtError, ArtImage, MAX_IMAGES, MAX_SIDE, load_art};
pub use pack::{ModError, ModManifest, ModPack};

/// Gränser för ett enskilt skriptanrop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Körtidsbudget i motorns bränsleenheter (ungefär instruktioner). Slut ger [`ScriptError::Timeout`].
    pub fuel: u64,
    /// Högsta minne skriptet får växa till. Mer ger [`ScriptError::OutOfMemory`].
    pub memory_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            fuel: 50_000_000,
            memory_bytes: 32 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    /// Skriptet gick inte att kompilera eller läsa in.
    Load(String),
    /// Funktionen finns inte i något laddat skript.
    NoSuchFunction(String),
    /// Skriptet kastade ett undantag.
    Runtime(String),
    /// Bränslet tog slut (oändlig loop eller för tungt anrop).
    Timeout,
    /// Skriptet försökte använda mer minne än gränsen.
    OutOfMemory,
    /// Argumenten eller svaret var inte giltig JSON.
    InvalidJson(String),
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScriptError::Load(m) => write!(f, "skriptet kunde inte läsas in: {m}"),
            ScriptError::NoSuchFunction(n) => write!(f, "funktionen {n} finns inte"),
            ScriptError::Runtime(m) => write!(f, "skriptfel: {m}"),
            ScriptError::Timeout => write!(f, "skriptet tog för lång tid och avbröts"),
            ScriptError::OutOfMemory => write!(f, "skriptet använde för mycket minne och avbröts"),
            ScriptError::InvalidJson(m) => write!(f, "ogiltig JSON: {m}"),
        }
    }
}

impl std::error::Error for ScriptError {}

/// Det spelkoden pratar med. JSON in, JSON ut; inget delat tillstånd utöver skriptens egna globaler.
pub trait ScriptHost {
    /// Läser in ett skript (TypeScript eller JavaScript). Kan anropas flera gånger. Samma `name`
    /// ersätter det gamla skriptet; en senare export med samma funktionsnamn vinner. En
    /// backend får nollställa skriptens tillstånd vid `load`, så ladda allt före första `call`.
    /// Misslyckas `load` ska tidigare skript fortfarande gå att anropa.
    fn load(&mut self, name: &str, source: &str) -> Result<(), ScriptError>;

    /// Anropar den exporterade funktionen `function` med `args_json` tolkad som JSON och ger
    /// resultatet som JSON-text.
    fn call(&mut self, function: &str, args_json: &str) -> Result<String, ScriptError>;
}
