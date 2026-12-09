//! En liten mjukvaruritare, delad av exemplen.
//!
//! Precis tillräckligt för att visa att ritlistan är fullständig: fyllda
//! rektanglar och glyfer ur atlasen, alfablandade. Ingen antialiasing på
//! kanterna och ingen rundning – radien ignoreras med flit, för att hålla
//! exemplen läsbara.

use ymer_ui::prelude::*;
use ymer_ui::{Command, FontAtlas};

pub struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<[f32; 4]>,
    /// Ytan nuvarande kommando får rita inom.
    clip: Rect,
    /// Texturer att slå upp bilder i, efter namn. Saknas en rityts en platta i tintfärgen.
    pub textures: std::collections::HashMap<String, image::RgbaImage>,
}

impl Canvas {
    pub fn new(width: u32, height: u32, background: Color) -> Self {
        Self {
            width,
            height,
            pixels: vec![background.to_array(); (width * height) as usize],
            clip: Rect::EVERYTHING,
            textures: Default::default(),
        }
    }

    fn blend(&mut self, x: i64, y: i64, color: Color, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return;
        }
        // Klippet gäller per pixel. Enklare än att skära figurer, och för
        // en mjukvaruritare kostar det ingenting.
        if !self
            .clip
            .contains(Vec2::new(x as f32 + 0.5, y as f32 + 0.5))
        {
            return;
        }
        let alpha = (color.a * coverage).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        let index = (y as u32 * self.width + x as u32) as usize;
        let dst = self.pixels[index];
        self.pixels[index] = [
            dst[0] + (color.r - dst[0]) * alpha,
            dst[1] + (color.g - dst[1]) * alpha,
            dst[2] + (color.b - dst[2]) * alpha,
            1.0,
        ];
    }

    fn fill(&mut self, rect: Rect, color: Color) {
        for y in rect.y.floor() as i64..rect.bottom().ceil() as i64 {
            for x in rect.x.floor() as i64..rect.right().ceil() as i64 {
                self.blend(x, y, color, 1.0);
            }
        }
    }

    pub fn run(&mut self, list: &DrawList, atlas: &mut FontAtlas) {
        for item in &list.commands {
            self.clip = item.clip;
            match &item.command {
                Command::Rect { rect, color, .. } => self.fill(*rect, *color),
                Command::Image { rect, source, tint } => {
                    self.image(*rect, source, [0.0, 0.0, 1.0, 1.0], *tint)
                }
                Command::ImagePart {
                    rect,
                    source,
                    uv,
                    tint,
                } => self.image(*rect, source, *uv, *tint),
                Command::Text {
                    rect,
                    text,
                    size,
                    color,
                    align,
                } => self.text(*rect, text, *size, *color, *align, atlas),
            }
        }
    }

    /// Ritar en textur (eller delen `uv`) över `rect`, närmaste granne. Utan textur: en platta i tinten.
    fn image(&mut self, rect: Rect, source: &str, uv: [f32; 4], tint: Color) {
        let Some(img) = self.textures.get(source).cloned() else {
            return self.fill(rect, tint);
        };
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        for y in rect.y.floor() as i64..rect.bottom().ceil() as i64 {
            for x in rect.x.floor() as i64..rect.right().ceil() as i64 {
                let u = ((x as f32 + 0.5 - rect.x) / rect.width).clamp(0.0, 0.9999);
                let v = ((y as f32 + 0.5 - rect.y) / rect.height).clamp(0.0, 0.9999);
                let tx = ((uv[0] + u * uv[2]) * iw) as u32;
                let ty = ((uv[1] + v * uv[3]) * ih) as u32;
                let p = img
                    .get_pixel(tx.min(img.width() - 1), ty.min(img.height() - 1))
                    .0;
                let c = Color::rgba(
                    p[0] as f32 / 255.0 * tint.r,
                    p[1] as f32 / 255.0 * tint.g,
                    p[2] as f32 / 255.0 * tint.b,
                    p[3] as f32 / 255.0 * tint.a,
                );
                self.blend(x, y, c, 1.0);
            }
        }
    }

    /// Samma tolkning av `align` som motorns ritare (`ymer-runtime`): `Middle` och `Center`
    /// centrerar raderna i höjdled, `Center` även varje rad i sidled.
    fn text(
        &mut self,
        rect: Rect,
        text: &str,
        size: f32,
        color: Color,
        align: TextAlign,
        atlas: &mut FontAtlas,
    ) {
        let line_height = atlas.measure("M", size).y;
        let mut pen_y = rect.y + atlas.ascent(size);
        if matches!(align, TextAlign::Middle | TextAlign::Center) {
            let lines = text.split('\n').count() as f32;
            pen_y += ((rect.height - line_height * lines) / 2.0).max(0.0);
        }

        for line in text.split('\n') {
            let mut pen_x = rect.x;
            if align == TextAlign::Center {
                pen_x += ((rect.width - atlas.measure(line, size).x) / 2.0).max(0.0);
            }
            for ch in line.chars() {
                let Some(glyph) = atlas.glyph(ch, size) else {
                    continue;
                };
                if !glyph.atlas.is_empty() {
                    let (aw, _) = atlas.size();
                    let pixels = atlas.pixels();
                    for gy in 0..glyph.atlas.height as u32 {
                        for gx in 0..glyph.atlas.width as u32 {
                            let sx = glyph.atlas.x as u32 + gx;
                            let sy = glyph.atlas.y as u32 + gy;
                            let coverage = pixels[(sy * aw + sx) as usize] as f32 / 255.0;
                            self.blend(
                                (pen_x + glyph.offset.x) as i64 + gx as i64,
                                (pen_y + glyph.offset.y) as i64 + gy as i64,
                                color,
                                coverage,
                            );
                        }
                    }
                }
                pen_x += glyph.advance;
            }
            pen_y += line_height;
        }
    }

    pub fn save(&self, path: &str) -> Result<(), Box<dyn std::error::Error>> {
        let mut bytes = Vec::with_capacity(self.pixels.len() * 4);
        for pixel in &self.pixels {
            for channel in pixel {
                bytes.push((channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        image::RgbaImage::from_raw(self.width, self.height, bytes)
            .ok_or("fel bildstorlek")?
            .save(path)?;
        Ok(())
    }
}
