//! A small software renderer for the UI draw list, so the editor can be shown
//! as an image without a window or a GPU.

use anyhow::{Result, anyhow};
use image::RgbaImage;
use ymer_ui::prelude::*;
use ymer_ui::{Command, FontAtlas};

use super::code_ui::CodeGrid;
use super::state::{EditorState, PlayState};
use super::ui::EditorGui;
use crate::settings::clamp_scale;

/// The font bundled with the repository (DejaVu Sans, see `assets/fonts/LICENSE.md`).
pub const DEFAULT_FONT: &[u8] = include_bytes!("../../../../assets/fonts/DejaVuSans.ttf");

/// The monospace font for source code (DejaVu Sans Mono, same licence).
pub const MONO_FONT: &[u8] = include_bytes!("../../../../assets/fonts/DejaVuSansMono.ttf");

/// The largest frame, per side, that is drawn: the GPU texture limit most
/// devices have, and 8192 x 8192 software pixels is already about 1 GB.
pub const MAX_FRAME_DIM: u32 = 8192;

/// Checks that a frame of `width` x `height` physical pixels can be drawn.
pub fn check_frame_size(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(anyhow!("the window has no area ({width}x{height})"));
    }
    if width > MAX_FRAME_DIM || height > MAX_FRAME_DIM {
        return Err(anyhow!(
            "the window is too large to draw: {width}x{height} pixels (the limit is \
             {MAX_FRAME_DIM}x{MAX_FRAME_DIM}); make the window smaller or lower the UI scale"
        ));
    }
    Ok(())
}

/// The frame drawn around the selected entity in the viewport.
const SELECTION: Color = Color::rgb(0.95, 0.72, 0.25);

/// The glyph atlases: the UI font (proportional) and the code font (mono).
struct Fonts {
    atlas: FontAtlas,
    mono: Option<FontAtlas>,
}

impl Fonts {
    fn load() -> Result<Self> {
        // Big enough for every size the UI uses at the largest scale.
        let atlas = FontAtlas::from_font_bytes(DEFAULT_FONT.to_vec(), 2048, 2048)
            .map_err(|e| anyhow!("could not load the font: {e}"))?;
        let mono = FontAtlas::from_font_bytes(MONO_FONT.to_vec(), 1024, 1024).ok();
        Ok(Self { atlas, mono })
    }
}

/// A logical coordinate in physical pixels, to the nearest whole pixel (a
/// half goes up, with a small margin so that float noise cannot make equal
/// halves round differently from row to row).
fn snap(value: f32) -> f32 {
    (value + 0.5001).floor()
}

/// A logical rectangle in whole physical pixels. Large rectangles keep both
/// edges rounded (neighbours stay glued together); thin ones (borders,
/// separators, the caret) keep a width of at least one pixel.
fn snap_rect(rect: Rect, scale: f32) -> Rect {
    if scale == 1.0 {
        // Keeps the unscaled drawing as it always was.
        return rect;
    }
    let x = snap(rect.x * scale);
    let y = snap(rect.y * scale);
    let edge = |pos: f32, len: f32, start: f32| {
        if len > 0.0 && len * scale <= 3.0 {
            start + snap(len * scale).max(1.0)
        } else {
            snap((pos + len) * scale)
        }
    };
    Rect::new(
        x,
        y,
        edge(rect.x, rect.width, x) - x,
        edge(rect.y, rect.height, y) - y,
    )
}

/// The size, in physical pixels, at which the code font is drawn so that its
/// advance is exactly the grid's column width at `scale`.
pub(crate) fn mono_size_px(scale: f32) -> f32 {
    super::code_ui::CODE_FONT_SIZE * CodeGrid::BASE.advance_px(scale) as f32
        / super::code_ui::CHAR_W
}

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
                    let cx = px.max(rect.x + r).min(rect.right() - r);
                    let cy = py.max(rect.y + r).min(rect.bottom() - r);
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

    /// Draws `text` in `rect` (physical pixels) at `size` physical pixels.
    /// With `grid` (the code font) every character advances by exactly that
    /// many whole pixels, so columns stay on the grid.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        rect: Rect,
        text: &str,
        size: f32,
        color: Color,
        align: TextAlign,
        atlas: &mut FontAtlas,
        grid: Option<u32>,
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
                            (pen_x + glyph.offset.x).floor() as i64 + gx as i64,
                            (pen_y + glyph.offset.y).floor() as i64 + gy as i64,
                            color,
                            coverage,
                        );
                    }
                }
            }
            pen_x += grid.map_or(glyph.advance, |advance| advance as f32);
        }
    }

    /// Draws a list laid out in logical pixels at `scale` physical pixels per
    /// logical one: rectangles snap to whole physical pixels, text is
    /// rasterised at `size * scale`, and the code font is put on the whole-pixel
    /// grid of [`CodeGrid`].
    fn run(&mut self, list: &DrawList, fonts: &mut Fonts, scale: f32) {
        for item in &list.commands {
            self.clip = snap_rect(item.clip, scale);
            match &item.command {
                Command::Rect {
                    rect,
                    color,
                    radius,
                } => self.fill(snap_rect(*rect, scale), *color, radius * scale),
                Command::Text {
                    rect,
                    text,
                    size,
                    color,
                    align,
                } => {
                    let rect = snap_rect(*rect, scale);
                    match &mut fonts.mono {
                        // Source code text is drawn in the monospace font so columns line up.
                        Some(mono) if (*size - super::code_ui::CODE_FONT_SIZE).abs() < 0.01 => {
                            let advance = CodeGrid::BASE.advance_px(scale);
                            let size = mono_size_px(scale);
                            self.text(rect, text, size, *color, *align, mono, Some(advance))
                        }
                        _ => self.text(
                            rect,
                            text,
                            size * scale,
                            *color,
                            *align,
                            &mut fonts.atlas,
                            None,
                        ),
                    }
                }
                // The editor uses no textures yet.
                Command::Image { rect, tint, .. } | Command::ImagePart { rect, tint, .. } => {
                    self.fill(snap_rect(*rect, scale), *tint, 0.0)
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
    fonts: Fonts,
    scale: f32,
}

impl SoftRenderer {
    pub fn new() -> Result<Self> {
        Ok(Self {
            fonts: Fonts::load()?,
            scale: 1.0,
        })
    }

    /// The UI scale: physical pixels per logical pixel (default 1). Draw lists
    /// and GUIs are laid out in logical pixels; frames are physical.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Sets the UI scale (clamped to the allowed range). A change starts the
    /// glyph atlases afresh, so the sizes of the old scale do not fill them.
    pub fn set_scale(&mut self, scale: f32) {
        let scale = clamp_scale(scale);
        if scale != self.scale {
            self.scale = scale;
            if let Ok(fonts) = Fonts::load() {
                self.fonts = fonts;
            }
        }
    }

    /// The size, in physical pixels, the code font is drawn at for `scale`
    /// (its advance is then the grid's whole-pixel column width).
    pub fn mono_size_px(scale: f32) -> f32 {
        mono_size_px(scale)
    }

    /// Measures text with the same font the pixels are drawn with, in logical
    /// pixels (sizes are logical too); layout and hit testing must use this.
    pub fn measure(&self) -> &FontAtlas {
        &self.fonts.atlas
    }

    /// Draws a plain UI draw list (the welcome screen, dialogs) laid out in
    /// logical pixels, on the editor background, into a frame of `width` x
    /// `height` physical pixels.
    pub fn render_list(&mut self, list: &DrawList, width: u32, height: u32) -> Result<RgbaImage> {
        check_frame_size(width, height)?;
        let mut canvas = Canvas::new(width, height, Color::rgb(0.1, 0.1, 0.12));
        canvas.run(list, &mut self.fonts, self.scale);
        canvas.into_image()
    }

    /// Renders `gui` into a frame of `width` x `height` physical pixels (the
    /// layout is `width / scale` x `height / scale` logical pixels); `pointer`
    /// (logical window coordinates, or off-screen) decides what is hovered.
    pub fn render_gui(
        &mut self,
        gui: &mut EditorGui,
        width: u32,
        height: u32,
        pointer: Vec2,
    ) -> Result<RgbaImage> {
        check_frame_size(width, height)?;
        let scale = self.scale;
        gui.set_scale(scale);
        let atlas = &mut self.fonts.atlas;
        let size = Vec2::new(width as f32 / scale, height as f32 / scale);
        // The caller may have changed the state through `state_mut`.
        gui.rebuild();

        // The scene is rendered first so a failure can reach the status bar. It
        // is drawn at the physical size of its place, so it is never stretched.
        let view = gui.rect_of("viewport_view", size, atlas);
        let physical_view = view.map(|v| {
            (
                snap(v.x * scale) as i64,
                snap(v.y * scale) as i64,
                snap(v.width * scale).max(0.0) as u32,
                snap(v.height * scale).max(0.0) as u32,
            )
        });
        let mut scene = None;
        if let Some((_, _, w, h)) = physical_view {
            match gui.state_mut().render_viewport(w, h) {
                Ok(image) => scene = Some(image),
                Err(err) => {
                    gui.state_mut().set_status(format!("Viewport: {err:#}"));
                    gui.rebuild();
                }
            }
        }

        let list = gui.draw(size, atlas, pointer);
        let mut canvas = Canvas::new(width, height, Color::rgb(0.1, 0.1, 0.12));
        canvas.run(&list, &mut self.fonts, scale);
        let atlas = &mut self.fonts.atlas;

        // The scene goes into the viewport node, with a small tag on top of it.
        if let (Some((x, y, w, h)), Some(scene)) = (physical_view, scene) {
            canvas.blit(&scene, x, y);
            canvas.clip = Rect::EVERYTHING;
            let playing = gui.state().play_state() == PlayState::Playing;
            let view_tag = gui.state().view_tag();
            let (tag, color) = if playing && gui.state().is_paused() {
                ("Paused", Color::rgb(0.90, 0.75, 0.40))
            } else if playing {
                ("Playing", Color::rgb(0.45, 0.80, 0.60))
            } else {
                (view_tag.as_str(), Color::rgb(0.62, 0.66, 0.74))
            };
            // While playing the tag sits in the bottom corner, off the game's own
            // UI, which is usually anchored at the top.
            let tag_y = if playing {
                y as f32 + h as f32 - 26.0 * scale
            } else {
                y as f32 + 8.0 * scale
            };
            let rect = Rect::new(x as f32 + 12.0 * scale, tag_y, 200.0 * scale, 18.0 * scale);
            canvas.text(
                rect,
                tag,
                13.0 * scale,
                color,
                TextAlign::Start,
                atlas,
                None,
            );

            // A thin frame around the selected sprite.
            if let Some(corners) = gui.state_mut().selection_outline(w, h) {
                canvas.clip = Rect::new(x as f32, y as f32, w as f32, h as f32);
                let (ox, oy) = (x as f32, y as f32);
                for i in 0..4 {
                    let (a, b) = (corners[i], corners[(i + 1) % 4]);
                    canvas.line(
                        (a.0 + ox, a.1 + oy),
                        (b.0 + ox, b.1 + oy),
                        SELECTION,
                        1.5 * scale,
                    );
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A rounded rectangle whose width is twice the radius (a pill or a circle) can have
    /// `x + r` a hair above `right - r` after float rounding. That used to panic in
    /// `f32::clamp` (min > max).
    #[test]
    fn filling_a_pill_shaped_rect_does_not_panic_for_any_rounding() {
        let mut canvas = Canvas::new(8, 8, Color::rgb(0.0, 0.0, 0.0));
        let mut mismatches = 0;
        for i in 0..4000 {
            let x = 1000.0 + i as f32 * 0.0137;
            let width = 6.0 + (i % 97) as f32 * 0.0311;
            let rect = Rect {
                x,
                y: 2.0,
                width,
                height: width,
            };
            let r = width / 2.0;
            if rect.x + r > rect.right() - r {
                mismatches += 1;
            }
            canvas.fill(rect, Color::rgb(1.0, 1.0, 1.0), 100.0);
        }
        assert!(mismatches > 0, "the test never hit the rounding case");
    }
}
