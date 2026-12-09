//! A small software renderer for the UI draw list, so the editor can be shown
//! as an image without a window or a GPU.

use anyhow::{Result, anyhow};
use image::RgbaImage;
use ymer_ui::prelude::*;
use ymer_ui::{Command, FontAtlas};

use super::state::{EditorState, PlayState};
use super::ui::EditorGui;

/// The font bundled with the repository (DejaVu Sans, see `assets/fonts/LICENSE.md`).
pub const DEFAULT_FONT: &[u8] = include_bytes!("../../../../assets/fonts/DejaVuSans.ttf");

/// The monospace font for source code (DejaVu Sans Mono, same licence).
pub const MONO_FONT: &[u8] = include_bytes!("../../../../assets/fonts/DejaVuSansMono.ttf");

/// The frame drawn around the selected entity in the viewport.
const SELECTION: Color = Color::rgb(0.95, 0.72, 0.25);

struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<[f32; 4]>,
    clip: Rect,
}

impl Canvas {
    fn new(width: u32, height: u32, background: Color) -> Self {
        Self {
            width,
            height,
            pixels: vec![background.to_array(); (width * height) as usize],
            clip: Rect::EVERYTHING,
        }
    }

    fn blend(&mut self, x: i64, y: i64, color: Color, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return;
        }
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
        let dst = &mut self.pixels[(y as u32 * self.width + x as u32) as usize];
        dst[0] += (color.r - dst[0]) * alpha;
        dst[1] += (color.g - dst[1]) * alpha;
        dst[2] += (color.b - dst[2]) * alpha;
        dst[3] = 1.0;
    }

    fn fill(&mut self, rect: Rect, color: Color, radius: f32) {
        let r = radius.min(rect.width / 2.0).min(rect.height / 2.0);
        for y in rect.y.floor() as i64..rect.bottom().ceil() as i64 {
            for x in rect.x.floor() as i64..rect.right().ceil() as i64 {
                let mut coverage = 1.0;
                if r > 0.5 {
                    // Distance into the nearest rounded corner, if any.
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let cx = px.clamp(rect.x + r, rect.right() - r);
                    let cy = py.clamp(rect.y + r, rect.bottom() - r);
                    let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                    coverage = (r - d + 0.5).clamp(0.0, 1.0);
                }
                self.blend(x, y, color, coverage);
            }
        }
    }

    /// Copies `image` opaquely to (`x`, `y`).
    fn blit(&mut self, image: &RgbaImage, x: i64, y: i64) {
        for (px, py, pixel) in image.enumerate_pixels() {
            let (dx, dy) = (x + px as i64, y + py as i64);
            if dx < 0 || dy < 0 || dx >= self.width as i64 || dy >= self.height as i64 {
                continue;
            }
            let dst = &mut self.pixels[(dy as u32 * self.width + dx as u32) as usize];
            *dst = [
                pixel[0] as f32 / 255.0,
                pixel[1] as f32 / 255.0,
                pixel[2] as f32 / 255.0,
                1.0,
            ];
        }
    }

    /// A line `thickness` px wide.
    fn line(&mut self, from: (f32, f32), to: (f32, f32), color: Color, thickness: f32) {
        let steps = ((to.0 - from.0).abs().max((to.1 - from.1).abs()).ceil() as i64).max(1);
        let half = thickness / 2.0;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            self.fill(
                Rect::new(x - half, y - half, thickness, thickness),
                color,
                0.0,
            );
        }
    }

    fn text(
        &mut self,
        rect: Rect,
        text: &str,
        size: f32,
        color: Color,
        align: TextAlign,
        atlas: &mut FontAtlas,
    ) {
        let measured = atlas.measure(text, size);
        let (dx, dy) = match align {
            TextAlign::Start => (0.0, 0.0),
            TextAlign::Center => (
                (rect.width - measured.x) / 2.0,
                (rect.height - measured.y) / 2.0,
            ),
            TextAlign::Middle => (0.0, (rect.height - measured.y) / 2.0),
        };
        let mut pen_x = (rect.x + dx).round();
        let pen_y = (rect.y + dy).round() + atlas.ascent(size);
        for ch in text.chars() {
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
    }

    fn run(&mut self, list: &DrawList, atlas: &mut FontAtlas, mono: &mut Option<FontAtlas>) {
        for item in &list.commands {
            self.clip = item.clip;
            match &item.command {
                Command::Rect {
                    rect,
                    color,
                    radius,
                } => self.fill(*rect, *color, *radius),
                Command::Text {
                    rect,
                    text,
                    size,
                    color,
                    align,
                } => match mono {
                    // Source code text is drawn in the monospace font so columns line up.
                    Some(mono) if (*size - super::code_ui::CODE_FONT_SIZE).abs() < 0.01 => {
                        self.text(*rect, text, *size, *color, *align, mono)
                    }
                    _ => self.text(*rect, text, *size, *color, *align, atlas),
                },
                // The editor uses no textures yet.
                Command::Image { rect, tint, .. } | Command::ImagePart { rect, tint, .. } => {
                    self.fill(*rect, *tint, 0.0)
                }
            }
        }
    }

    fn into_image(self) -> Result<RgbaImage> {
        let mut bytes = Vec::with_capacity(self.pixels.len() * 4);
        for pixel in &self.pixels {
            for channel in pixel {
                bytes.push((channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        RgbaImage::from_raw(self.width, self.height, bytes).ok_or_else(|| anyhow!("bad image size"))
    }
}

/// Software rendering with the fonts loaded once, so a window can redraw
/// without rebuilding the glyph atlases every frame.
pub struct SoftRenderer {
    atlas: FontAtlas,
    mono: Option<FontAtlas>,
}

impl SoftRenderer {
    pub fn new() -> Result<Self> {
        let atlas = FontAtlas::from_font_bytes(DEFAULT_FONT.to_vec(), 1024, 1024)
            .map_err(|e| anyhow!("could not load the font: {e}"))?;
        let mono = FontAtlas::from_font_bytes(MONO_FONT.to_vec(), 512, 512).ok();
        Ok(Self { atlas, mono })
    }

    /// Measures text with the same font the pixels are drawn with; layout and
    /// hit testing must use this.
    pub fn measure(&self) -> &FontAtlas {
        &self.atlas
    }

    /// Draws a plain UI draw list (the welcome screen, dialogs) on the editor background.
    pub fn render_list(&mut self, list: &DrawList, width: u32, height: u32) -> Result<RgbaImage> {
        let mut canvas = Canvas::new(width, height, Color::rgb(0.1, 0.1, 0.12));
        canvas.run(list, &mut self.atlas, &mut self.mono);
        canvas.into_image()
    }

    /// Renders `gui` at `width` x `height`; `pointer` (window coordinates, or
    /// off-screen) decides what is hovered.
    pub fn render_gui(
        &mut self,
        gui: &mut EditorGui,
        width: u32,
        height: u32,
        pointer: Vec2,
    ) -> Result<RgbaImage> {
        let atlas = &mut self.atlas;
        let size = Vec2::new(width as f32, height as f32);
        // The caller may have changed the state through `state_mut`.
        gui.rebuild();

        // The scene is rendered first so a failure can reach the status bar.
        let view = gui.rect_of("viewport_view", size, atlas);
        let mut scene = None;
        if let Some(view) = view {
            match gui
                .state_mut()
                .render_viewport(view.width.round() as u32, view.height.round() as u32)
            {
                Ok(image) => scene = Some(image),
                Err(err) => {
                    gui.state_mut().set_status(format!("Viewport: {err:#}"));
                    gui.rebuild();
                }
            }
        }

        let list = gui.draw(size, atlas, pointer);
        let mut canvas = Canvas::new(width, height, Color::rgb(0.1, 0.1, 0.12));
        canvas.run(&list, atlas, &mut self.mono);

        // The scene goes into the viewport node, with a small tag on top of it.
        if let (Some(view), Some(scene)) = (view, scene) {
            canvas.blit(&scene, view.x.round() as i64, view.y.round() as i64);
            canvas.clip = Rect::EVERYTHING;
            let playing = gui.state().play_state() == PlayState::Playing;
            let (tag, color) = if playing {
                ("Playing", Color::rgb(0.45, 0.80, 0.60))
            } else {
                ("Scene", Color::rgb(0.62, 0.66, 0.74))
            };
            let rect = Rect::new(view.x + 12.0, view.y + 8.0, 200.0, 18.0);
            canvas.text(rect, tag, 13.0, color, TextAlign::Start, atlas);

            // A thin frame around the selected sprite.
            let (w, h) = (view.width.round() as u32, view.height.round() as u32);
            if let Some(corners) = gui.state_mut().selection_outline(w, h) {
                canvas.clip = view;
                let (ox, oy) = (view.x.round(), view.y.round());
                for i in 0..4 {
                    let (a, b) = (corners[i], corners[(i + 1) % 4]);
                    canvas.line((a.0 + ox, a.1 + oy), (b.0 + ox, b.1 + oy), SELECTION, 1.5);
                }
                canvas.clip = Rect::EVERYTHING;
            }
        }
        canvas.into_image()
    }
}

/// Renders the editor for `state` at `width` x `height`, with the bundled font.
pub fn render_image(state: EditorState, width: u32, height: u32) -> Result<(EditorGui, RgbaImage)> {
    render_gui(EditorGui::new(state), width, height)
}

/// Renders an existing GUI (keeping its state, e.g. a running game).
pub fn render_gui(mut gui: EditorGui, width: u32, height: u32) -> Result<(EditorGui, RgbaImage)> {
    let image = SoftRenderer::new()?.render_gui(&mut gui, width, height, Vec2::new(-1.0, -1.0))?;
    Ok((gui, image))
}

/// Renders the editor and writes it as a PNG.
pub fn render_png(
    state: EditorState,
    width: u32,
    height: u32,
    path: &std::path::Path,
) -> Result<EditorGui> {
    let (gui, image) = render_image(state, width, height)?;
    image.save(path)?;
    Ok(gui)
}
