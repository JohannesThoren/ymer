//! Grafik i modpaket: varje `art/<namn>.png` är en namngiven bild. Spelet registrerar bilderna som
//! texturer under sina namn. Allmänt format, inget här vet något om spelets innehåll.
//!
//! Regler:
//! - Namnet är sökvägen under `art/` utan `.png`, t.ex. `art/ui/panel.png` → `ui/panel`.
//!   Tecken: a–z, 0–9, `_`, `-` och `/` mellan led; inga tomma led.
//! - Bredd och höjd är hela multiplar av cellstorleken, högst [`MAX_SIDE`] px.
//! - Alla färgtyper blir RGBA8. Andra filer under `art/` lämnas åt någon annan.
//! - Senare paket skriver över tidigare bilder med samma namn (en omskinning), på den tidigare
//!   bildens plats i ordningen.

use crate::ModPack;

/// Högsta bredd eller höjd i pixlar.
pub const MAX_SIDE: u32 = 1024;
/// Högsta antal bilder totalt.
pub const MAX_IMAGES: usize = 1024;
const MAX_NAME: usize = 64;

/// En bild ur ett modpaket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtImage {
    pub name: String,
    /// RGBA8, rad för rad.
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl ArtImage {
    /// Antal rutor på bredden för cellstorleken `cell`.
    pub fn columns(&self, cell: u32) -> u32 {
        self.width / cell.max(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtError(pub String);

fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME
        && !name.is_empty()
        && name.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        })
}

/// Alla `art/*.png` i paketen, i ordningen de först förekommer. Bilderna måste vara hela
/// multiplar av `cell` px.
pub fn load_art(packs: &[&ModPack], cell: u32) -> Result<Vec<ArtImage>, ArtError> {
    let mut out: Vec<ArtImage> = Vec::new();
    for pack in packs {
        let id = &pack.manifest.id;
        for (path, bytes) in pack.files_with_ext("png") {
            let Some(name) = path
                .strip_prefix("art/")
                .and_then(|p| p.strip_suffix(".png"))
            else {
                continue;
            };
            let bad = |m: String| Err(ArtError(format!("{id}: {path}: {m}")));
            if !valid_name(name) {
                return bad("ogiltigt namn (a–z, 0–9, _ och - i led avdelade med /)".into());
            }
            let img = match image::load_from_memory_with_format(bytes, image::ImageFormat::Png) {
                Ok(i) => i.to_rgba8(),
                Err(e) => return bad(format!("ingen giltig PNG: {e}")),
            };
            let (w, h) = img.dimensions();
            if w > MAX_SIDE || h > MAX_SIDE {
                return bad(format!("{w}×{h} px är större än {MAX_SIDE}"));
            }
            if cell == 0 || w % cell != 0 || h % cell != 0 {
                return bad(format!("{w}×{h} px är inte hela multiplar av {cell}"));
            }
            let new = ArtImage {
                name: name.to_string(),
                rgba: img.into_raw(),
                width: w,
                height: h,
            };
            match out.iter_mut().find(|i| i.name == new.name) {
                Some(slot) => *slot = new,
                None => {
                    if out.len() >= MAX_IMAGES {
                        return bad(format!("fler än {MAX_IMAGES} bilder"));
                    }
                    out.push(new);
                }
            }
        }
    }
    Ok(out)
}
