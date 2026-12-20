//! Modpaket: en mapp med filer plus `mod.json`, med säkra sökvägar och en innehållshash.
//!
//! Själva innehållet (skript, rum, bilder) tolkas av spelet; här kontrolleras bara
//! manifestet, att sökvägarna är säkra och att alla sidor kan jämföra paketet via hashen.

use serde::Deserialize;
use std::collections::HashSet;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModManifest {
    pub id: String,
    pub version: String,
    /// Vilken version av spelets mod-API paketet är skrivet för. Minst 1.
    pub api: u32,
    pub name: String,
    /// Spelet modet är skrivet för: måste vara lika med `name` i spelets `game.ron`.
    /// Utan fältet passar modet alla spel.
    #[serde(default)]
    pub game: Option<String>,
    /// Lägsta motorversion (`1`, `1.2` eller `1.2.3`; förledet `-rc1` och `+bygge` ignoreras).
    #[serde(default)]
    pub ymer: Option<String>,
    /// Sökväg till modets egen wasm-modul (samma ABI som spelmodulen), om modet har kod.
    /// Filen måste finnas i paketet. Utan fältet är modet bara data.
    #[serde(default)]
    pub module: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ModError {
    MissingManifest,
    BadManifest(String),
    UnsafePath(String),
    DuplicatePath(String),
    Symlink(String),
    Io(String),
    /// Kunde inte skriva paketet till disk.
    Write(String),
    /// Trasigt eller ogiltigt .pak-arkiv.
    Pak(String),
    /// Modet passar inte det här spelet eller den här motorversionen.
    Incompatible(String),
}

impl fmt::Display for ModError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModError::MissingManifest => write!(f, "paketet saknar mod.json"),
            ModError::BadManifest(m) => write!(f, "ogiltig mod.json: {m}"),
            ModError::UnsafePath(p) => write!(f, "osäker sökväg i paketet: {p:?}"),
            ModError::DuplicatePath(p) => write!(f, "sökvägen finns två gånger: {p:?}"),
            ModError::Symlink(p) => write!(f, "symboliska länkar tillåts inte: {p:?}"),
            ModError::Io(m) => write!(f, "kunde inte läsa paketet: {m}"),
            ModError::Write(m) => write!(f, "kunde inte skriva paketet: {m}"),
            ModError::Pak(m) => write!(f, "ogiltigt .pak-arkiv: {m}"),
            ModError::Incompatible(m) => write!(f, "modet passar inte: {m}"),
        }
    }
}

impl std::error::Error for ModError {}

#[derive(Debug, Clone)]
pub struct ModPack {
    pub manifest: ModManifest,
    /// Sorterade på sökväg (UTF-8, `/` som skiljetecken, relativa).
    pub files: Vec<(String, Vec<u8>)>,
}

/// Filer och mappar som operativsystem och versionshantering lägger till av sig själva
/// (`.DS_Store`, `.git`, `Thumbs.db`, `desktop.ini`). De hör inte till modet, och skulle
/// annars ge samma mod olika hash på olika datorer.
#[cfg(not(target_arch = "wasm32"))]
fn is_os_junk(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.')
        || name.eq_ignore_ascii_case("thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
}

/// En sökväg är säker om den är relativ, har `/` som skiljetecken och inga tomma, `.`- eller `..`-delar.
fn is_safe_path(p: &str) -> bool {
    if p.is_empty() || p.contains('\\') || p.contains(':') || p.contains('\0') {
        return false;
    }
    p.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// `major[.minor[.patch]]`, med valfritt `-förled` eller `+bygge` som ignoreras.
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let mut next = |required: bool| match parts.next() {
        Some(p) => p.parse::<u64>().ok().map(Some),
        None if required => None,
        None => Some(None),
    };
    let major = next(true)??;
    let minor = next(false)?.unwrap_or(0);
    let patch = next(false)?.unwrap_or(0);
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn validate_manifest(m: &ModManifest) -> Result<(), ModError> {
    let bad = |s: &str| Err(ModError::BadManifest(s.to_string()));
    if m.id.is_empty() {
        return bad("id är tomt");
    }
    if !m
        .id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return bad("id får bara ha a–z (små), 0–9, _ och -");
    }
    if m.api == 0 {
        return bad("api måste vara minst 1");
    }
    if let Some(v) = &m.ymer
        && parse_version(v).is_none()
    {
        return bad("ymer måste vara en version som 1, 1.2 eller 1.2.3");
    }
    Ok(())
}

impl ModPack {
    pub fn from_files(mut files: Vec<(String, Vec<u8>)>) -> Result<ModPack, ModError> {
        let mut seen = HashSet::new();
        for (path, _) in &files {
            if !is_safe_path(path) {
                return Err(ModError::UnsafePath(path.clone()));
            }
            if !seen.insert(path.clone()) {
                return Err(ModError::DuplicatePath(path.clone()));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let raw = files
            .iter()
            .find(|(p, _)| p == "mod.json")
            .ok_or(ModError::MissingManifest)?;
        let manifest: ModManifest =
            serde_json::from_slice(&raw.1).map_err(|e| ModError::BadManifest(e.to_string()))?;
        validate_manifest(&manifest)?;
        if let Some(module) = &manifest.module {
            if !is_safe_path(module) {
                return Err(ModError::BadManifest(format!(
                    "module {module:?} är ingen säker sökväg"
                )));
            }
            if !files.iter().any(|(p, _)| p == module) {
                return Err(ModError::BadManifest(format!(
                    "module {module:?} finns inte i paketet"
                )));
            }
        }
        Ok(ModPack { manifest, files })
    }

    /// Kontrollerar att modet passar spelet `game` och motorversionen `engine_version`
    /// (`game` måste vara lika med modets `game`, och motorn minst modets `ymer`).
    /// Fält som saknas i `mod.json` kontrolleras inte.
    pub fn check_compat(&self, game: &str, engine_version: &str) -> Result<(), ModError> {
        let m = &self.manifest;
        if let Some(wanted) = &m.game
            && wanted != game
        {
            return Err(ModError::Incompatible(format!(
                "{} är skrivet för spelet {wanted:?}, inte {game:?}",
                m.id
            )));
        }
        if let Some(min) = &m.ymer {
            let (Some(need), Some(have)) = (parse_version(min), parse_version(engine_version))
            else {
                return Err(ModError::Incompatible(format!(
                    "{}: kan inte jämföra versionerna {min:?} och {engine_version:?}",
                    m.id
                )));
            };
            if have < need {
                return Err(ModError::Incompatible(format!(
                    "{} kräver Ymer {min} eller nyare, men motorn är {engine_version}",
                    m.id
                )));
            }
        }
        Ok(())
    }

    /// Läser ett modpaket ur ett .pak-arkiv i minnet. Samma kontroller som `from_files`.
    #[cfg(any(feature = "pak", feature = "pak-pure"))]
    pub fn from_pak_bytes(bytes: Vec<u8>) -> Result<ModPack, ModError> {
        let pak =
            ymer_pak::PakArchive::from_bytes(bytes).map_err(|e| ModError::Pak(e.to_string()))?;
        let files = pak.read_all().map_err(|e| ModError::Pak(e.to_string()))?;
        ModPack::from_files(files)
    }

    /// Läser ett modpaket ur en .pak-fil.
    #[cfg(all(any(feature = "pak", feature = "pak-pure"), not(target_arch = "wasm32")))]
    pub fn from_pak_file(path: &std::path::Path) -> Result<ModPack, ModError> {
        let bytes = std::fs::read(path).map_err(|e| ModError::Io(e.to_string()))?;
        ModPack::from_pak_bytes(bytes)
    }

    /// Paketet som .pak. Samma innehåll ger samma bytes.
    #[cfg(any(feature = "pak", feature = "pak-pure"))]
    pub fn to_pak_bytes(&self) -> Result<Vec<u8>, ModError> {
        let mut w = ymer_pak::PakWriter::new();
        for (path, content) in &self.files {
            w.add(path.clone(), content.clone());
        }
        w.to_bytes().map_err(|e| ModError::Pak(e.to_string()))
    }

    #[cfg(all(any(feature = "pak", feature = "pak-pure"), not(target_arch = "wasm32")))]
    pub fn to_pak_file(&self, path: &std::path::Path) -> Result<(), ModError> {
        let bytes = self.to_pak_bytes()?;
        let fail = |e: std::io::Error| ModError::Write(format!("{}: {e}", path.display()));
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        std::fs::write(path, bytes).map_err(fail)
    }

    /// Läser en mapp rekursivt. Symboliska länkar avvisas.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_dir(path: &std::path::Path) -> Result<ModPack, ModError> {
        fn walk(
            root: &std::path::Path,
            dir: &std::path::Path,
            out: &mut Vec<(String, Vec<u8>)>,
        ) -> Result<(), ModError> {
            let io = |e: std::io::Error| ModError::Io(e.to_string());
            for entry in std::fs::read_dir(dir).map_err(io)? {
                let entry = entry.map_err(io)?;
                let p = entry.path();
                let rel = p
                    .strip_prefix(root)
                    .map_err(|e| ModError::Io(e.to_string()))?;
                let name = rel
                    .components()
                    .map(|c| c.as_os_str().to_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| ModError::UnsafePath(rel.display().to_string()))?
                    .join("/");
                if is_os_junk(&entry.file_name()) {
                    continue;
                }
                let kind = entry.file_type().map_err(io)?;
                if kind.is_symlink() {
                    return Err(ModError::Symlink(name));
                } else if kind.is_dir() {
                    walk(root, &p, out)?;
                } else if kind.is_file() {
                    out.push((name, std::fs::read(&p).map_err(io)?));
                }
            }
            Ok(())
        }
        let mut files = Vec::new();
        walk(path, path, &mut files)?;
        ModPack::from_files(files)
    }

    /// SHA-256 över sorterade (sökväg, längd, innehåll). Längderna hindrar att gränsen mellan
    /// två filer flyttas utan att hashen ändras. Det här är det som ska jämföras när
    /// någon ska lita på att två spelare har samma mod.
    pub fn digest(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for (path, content) in &self.files {
            h.update((path.len() as u64).to_le_bytes());
            h.update(path.as_bytes());
            h.update((content.len() as u64).to_le_bytes());
            h.update(content);
        }
        h.finalize().into()
    }

    /// Första åtta byten av `digest()`, som tal. Kort att skicka och visa; samma innehåll ger
    /// alltid samma värde.
    pub fn hash(&self) -> u64 {
        let d = self.digest();
        u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
    }

    /// Filer vars namn slutar på `.ext`, i sökvägsordning.
    pub fn files_with_ext<'a>(
        &'a self,
        ext: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a [u8])> + 'a {
        self.files
            .iter()
            .filter(move |(p, _)| {
                p.rsplit_once('.')
                    .is_some_and(|(stem, e)| !stem.is_empty() && e == ext)
            })
            .map(|(p, c)| (p.as_str(), c.as_slice()))
    }
}
