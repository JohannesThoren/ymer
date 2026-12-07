//! Mods som datapaket.
//!
//! [`ModPack`] är ett allmänt modpaket: en mapp eller ett arkiv med `mod.json` och
//! filer, med en innehållshash som två spelare kan jämföra. En mod byter data,
//! scener och tillgångar, inte spelmodulen.
//!
//! Inget här känner till något enskilt spels innehåll.

#[cfg(feature = "art")]
mod art;
mod pack;

#[cfg(feature = "art")]
pub use art::{ArtError, ArtImage, MAX_IMAGES, MAX_SIDE, load_art};
pub use pack::{ModError, ModManifest, ModPack};
