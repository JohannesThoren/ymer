//! Skärmdumpar: omvandling av en avläst bild till PNG och filnamn som aldrig krockar.
//! Själva avläsningen sker i `ymer_render::Renderer`; den här modulen är ren och kan testas utan GPU.

use std::path::{Path, PathBuf};

/// Byter plats på röd och blå (swapchainen är ofta BGRA). Alfa behålls.
pub fn bgra_to_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    pixels
}

/// Kodar RGBA-pixlar (radvis, 4 byte per pixel) som PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<Vec<u8>> {
    let expected = width as usize * height as usize * 4;
    anyhow::ensure!(
        rgba.len() == expected,
        "fel storlek på bilden: {} byte, väntade {expected}",
        rgba.len()
    );
    let mut out = Vec::new();
    image::write_buffer_with_format(
        &mut std::io::Cursor::new(&mut out),
        rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )?;
    Ok(out)
}

/// `dir/screenshot-<sekunder>.png`; finns den redan (enligt `exists`) läggs `-2`, `-3` … till.
pub fn path_for(dir: &Path, unix_secs: u64, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(format!("screenshot-{unix_secs}.png"));
    if !exists(&first) {
        return first;
    }
    (2u32..)
        .map(|n| dir.join(format!("screenshot-{unix_secs}-{n}.png")))
        .find(|p| !exists(p))
        .expect("oändlig räknare")
}

/// Sparar en avläst bild i `dir` (skapas vid behov) och ger sökvägen. `bgra` säger om pixlarna
/// kommer från ett BGRA-mål.
#[cfg(not(target_arch = "wasm32"))]
pub fn save(
    dir: &Path,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    bgra: bool,
) -> anyhow::Result<PathBuf> {
    let rgba = if bgra { bgra_to_rgba(pixels) } else { pixels };
    let png = encode_png(width, height, &rgba)?;
    std::fs::create_dir_all(dir)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = path_for(dir, secs, |p| p.exists());
    std::fs::write(&path, png)?;
    Ok(path)
}
