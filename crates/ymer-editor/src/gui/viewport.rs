//! The viewport: renders an ECS world with the CPU backend into an image.
//!
//! The editor uses its own camera, never one from the scene, and the same
//! code draws the edited scene and the playing runtime's world.

use std::collections::HashSet;

use anyhow::{Context, Result, ensure};
use bevy_ecs::prelude::*;
use image::RgbaImage;
use ymer_core::{
    AssetSource, BUILTIN_CUBE, BUILTIN_PLANE, BUILTIN_QUAD, Camera, Color, GlobalTransform, Mat4,
    MeshInstance, Sprite, TileLayer, Vec2, Vec3, propagate_transforms,
};
use ymer_gfx::{Backend, primitives};
use ymer_render::Assets;
use ymer_render_soft::{SoftRenderer, TextureFilter};
use ymer_runtime::ui_backend::UiBackend;
use ymer_runtime::{build_render_list_sized, build_render_list_with_view};
use ymer_ui::{Command, Document, DrawList, FontAtlas, Rect, State, TextMeasure};

use super::preview::{self, Page, PageText};

/// What the viewport clears to where nothing is drawn.
pub const CLEAR: Color = Color::rgb(0.006, 0.007, 0.011);

/// The thin line around a UI page.
const PAGE_EDGE: ymer_ui::Color = ymer_ui::Color::rgb(0.16, 0.17, 0.2);

/// World-space rectangle the view must show (centre and size on the XY plane).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Vec2,
    pub max: Vec2,
}

/// The size, before its transform, of what an entity draws in the plane: a
/// sprite's, or a tile layer's columns x rows (a cell is 1 x 1).
pub fn flat_size(sprite: Option<&Sprite>, layer: Option<&TileLayer>) -> Option<Vec2> {
    sprite
        .map(|s| s.size)
        .or_else(|| layer.map(|l| Vec2::new(l.columns as f32, l.rows as f32)))
}

/// The XY extent of every sprite and tile layer in the world, or `None` without any.
/// Expects up to date `GlobalTransform`s.
pub fn sprite_bounds(world: &mut World) -> Option<Bounds> {
    let mut bounds: Option<Bounds> = None;
    let mut query = world.query::<(Option<&Sprite>, Option<&TileLayer>, &GlobalTransform)>();
    for (sprite, layer, global) in query.iter(world) {
        let Some(size) = flat_size(sprite, layer) else {
            continue;
        };
        let centre = global.translation();
        // Sprite sizes are scaled by the transform's own scale in the render list.
        let half = Vec2::new(
            size.x * global.0.x_axis.truncate().length(),
            size.y * global.0.y_axis.truncate().length(),
        ) * 0.5;
        let lo = Vec2::new(centre.x, centre.y) - half;
        let hi = Vec2::new(centre.x, centre.y) + half;
        bounds = Some(match bounds {
            None => Bounds { min: lo, max: hi },
            Some(b) => Bounds {
                min: b.min.min(lo),
                max: b.max.max(hi),
            },
        });
    }
    bounds
}

/// Centre and visible height (world units) of the editor camera for `bounds`;
/// a fixed default view when there is nothing to fit.
fn view_frame(bounds: Option<Bounds>, aspect: f32) -> (Vec2, f32) {
    match bounds {
        Some(b) => {
            let size = b.max - b.min;
            let height = (size.y.max(size.x / aspect) * 1.25).max(2.0);
            ((b.min + b.max) * 0.5, height)
        }
        None => (Vec2::ZERO, 10.0),
    }
}

/// An orthographic view that fits `bounds` with a margin; a fixed default
/// view when there is nothing to fit.
pub fn view_for(bounds: Option<Bounds>, aspect: f32) -> (Mat4, Vec3) {
    let (centre, height) = view_frame(bounds, aspect);
    let eye = Vec3::new(centre.x, centre.y, 10.0);
    let camera = Camera::orthographic_2d(height);
    (
        camera.projection(aspect) * Mat4::from_translation(eye).inverse(),
        eye,
    )
}

/// The world XY position under pixel `pixel` (origin top left, y down) of a
/// `width` x `height` viewport that shows `bounds`.
pub fn view_to_world(bounds: Option<Bounds>, width: u32, height: u32, pixel: Vec2) -> Vec2 {
    let aspect = width as f32 / height.max(1) as f32;
    let (centre, h) = view_frame(bounds, aspect);
    Vec2::new(
        centre.x + (pixel.x / width.max(1) as f32 - 0.5) * h * aspect,
        centre.y - (pixel.y / height.max(1) as f32 - 0.5) * h,
    )
}

/// The inverse of [`view_to_world`].
pub fn world_to_view(bounds: Option<Bounds>, width: u32, height: u32, world: Vec2) -> Vec2 {
    let aspect = width as f32 / height.max(1) as f32;
    let (centre, h) = view_frame(bounds, aspect);
    Vec2::new(
        ((world.x - centre.x) / (h * aspect) + 0.5) * width as f32,
        (0.5 - (world.y - centre.y) / h) * height as f32,
    )
}

/// A sprite as the picker sees it: its entity, unscaled size and global matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pickable {
    pub index: usize,
    pub size: Vec2,
    pub world: Mat4,
}

/// The entity whose sprite covers `point` (world XY). The nearest sprite
/// (largest z) wins; among equals the later entity, which is drawn on top.
pub fn pick(items: &[Pickable], point: Vec2) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for item in items {
        if item.world.determinant().abs() < 1e-12 {
            continue;
        }
        let z = item.world.w_axis.z;
        let local = item
            .world
            .inverse()
            .transform_point3(Vec3::new(point.x, point.y, z));
        if local.x.abs() <= item.size.x * 0.5 && local.y.abs() <= item.size.y * 0.5 {
            match best {
                Some((best_z, _)) if best_z > z => {}
                _ => best = Some((z, item.index)),
            }
        }
    }
    best.map(|(_, index)| index)
}

/// The four corners of a sprite's rectangle in world XY.
pub fn sprite_corners(size: Vec2, world: Mat4) -> [Vec2; 4] {
    let (hx, hy) = (size.x * 0.5, size.y * 0.5);
    [(-hx, hy), (hx, hy), (hx, -hy), (-hx, -hy)].map(|(x, y)| {
        let p = world.transform_point3(Vec3::new(x, y, 0.0));
        Vec2::new(p.x, p.y)
    })
}

/// How the viewport looks at the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ViewMode {
    /// The editor's own camera, fitted to these bounds.
    Fit(Option<Bounds>),
    /// The world's active camera (the game's view while playing); the editor's
    /// fitted view when the world has none.
    GameCamera(Option<Bounds>),
}

/// The running game's UI as the viewport draws it.
pub struct GameUiLook<'a> {
    pub document: &'a Document,
    /// Hover and pressed state from the last UI frame (see `doc_host`).
    pub state: &'a State,
    /// The game's UI font (`game.ron`'s `ui_font`, or the engine's).
    pub font: &'a [u8],
    /// Viewport pixels per UI point: the UI is laid out in
    /// `width / scale` x `height / scale` points.
    pub scale: f32,
}

/// Screens of UI drawn at their own shape on top of the world (see `preview`).
pub struct PagesLook<'a> {
    pub pages: &'a [Page],
    pub font: &'a [u8],
    /// Fills each page, for a view with nothing behind the UI.
    pub backdrop: Option<Color>,
}

/// Which textures are loaded for a frame.
pub enum Textures<'a> {
    /// These, read beforehand (see [`read_textures`]).
    Loaded(&'a [(String, RgbaImage)]),
    /// Those the world and the pages name, read from the source now.
    Used(&'a dyn AssetSource),
}

/// The pictures called `names`. One that cannot be read is left out and is drawn
/// white, like an unknown name.
pub fn read_textures(source: &dyn AssetSource, names: Vec<String>) -> Vec<(String, RgbaImage)> {
    names
        .into_iter()
        .filter_map(|name| {
            let bytes = source.read(&name).ok()?;
            let png = image::load_from_memory(&bytes).ok()?.to_rgba8();
            Some((name, png))
        })
        .collect()
}

/// How a running game presents itself, as `GameRuntime::render_image` draws it:
/// `game.ron`'s clear colour and texture filter, and the module's UI on top.
pub struct GameLook<'a> {
    pub clear: Color,
    pub filter: Option<TextureFilter>,
    pub ui: Option<GameUiLook<'a>>,
    pub pages: Option<PagesLook<'a>>,
    pub textures: Textures<'a>,
}

/// The textures the world's components name, and the pages'.
fn used_textures(world: &mut World, look: &GameLook) -> Vec<String> {
    let mut names = HashSet::new();
    names.extend(
        world
            .query::<&Sprite>()
            .iter(world)
            .map(|s| s.texture.clone()),
    );
    names.extend(
        world
            .query::<&MeshInstance>()
            .iter(world)
            .map(|m| m.texture.clone()),
    );
    for layer in world.query::<&TileLayer>().iter(world) {
        names.extend(layer.textures.iter().cloned());
    }
    if let Some(look) = &look.pages {
        preview::images_of(look.pages, &mut names);
    }
    names.remove("");
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort();
    names
}

/// Renders `world` at `width` x `height`, cleared and filtered as `look` says, with
/// `look.ui` and `look.pages` drawn last in screen space. Updates `GlobalTransform` first, so the world may
/// have changed since.
pub fn render_frame(
    world: &mut World,
    mode: ViewMode,
    width: u32,
    height: u32,
    look: &GameLook,
) -> Result<RgbaImage> {
    ensure!(width > 0 && height > 0, "the viewport has no area");
    propagate_transforms(world);

    let mut renderer = SoftRenderer::new(width, height);
    if let Some(filter) = look.filter {
        renderer.set_texture_filter(filter);
    }
    let mut assets = Assets::default();
    let cube = renderer.add_mesh(&primitives::cube(1.0), BUILTIN_CUBE);
    let plane = renderer.add_mesh(&primitives::plane(40.0), BUILTIN_PLANE);
    let quad = renderer.add_mesh(&primitives::quad(1.0), BUILTIN_QUAD);
    assets.register_mesh(BUILTIN_CUBE, cube);
    assets.register_mesh(BUILTIN_PLANE, plane);
    assets.register_mesh(BUILTIN_QUAD, quad);
    let read;
    let textures = match look.textures {
        Textures::Loaded(textures) => textures,
        Textures::Used(source) => {
            read = read_textures(source, used_textures(world, look));
            &read
        }
    };
    for (name, png) in textures {
        let id = renderer.add_texture(png.as_raw(), png.width(), png.height(), name);
        assets.register_texture(name.clone(), id);
    }

    let aspect = width as f32 / height as f32;
    let view = match mode {
        ViewMode::GameCamera(_) if ymer_runtime::active_camera(world).is_some() => None,
        ViewMode::Fit(bounds) | ViewMode::GameCamera(bounds) => Some(view_for(bounds, aspect)),
    };
    // E-34: through the game's camera the list is built for the viewport's pixels, so the
    // camera's pixel perfect mode (snapping, scale, letterbox) looks as in the runner.
    let mut list = match view {
        None => build_render_list_sized(world, width, height, &assets),
        Some(_) => build_render_list_with_view(world, aspect, &assets, view),
    };
    list.clear_color = look.clear;
    if let Some(ui) = &look.ui {
        // As `GameRuntime::render_image`: lay out, draw, `build` rasterises the
        // glyphs, `upload` puts them in the atlas texture.
        match FontAtlas::from_font_bytes(ui.font.to_vec(), 1024, 1024) {
            Ok(atlas) => {
                let mut backend = UiBackend::new(atlas, &mut renderer, &assets);
                let scale = if ui.scale > 0.0 { ui.scale } else { 1.0 };
                let points = Rect::new(0.0, 0.0, width as f32 / scale, height as f32 / scale);
                let draw = {
                    let metrics: &dyn TextMeasure = backend.atlas();
                    let laid_out = ymer_ui::layout(ui.document, points, metrics);
                    ymer_ui::draw_with(ui.document, &laid_out, ui.state, metrics)
                };
                let items = backend.build(&draw, &assets, scale);
                backend.upload(&mut renderer);
                list.ui_items.extend(items);
            }
            // The font was checked when play started; keep the world if it fails now.
            Err(err) => eprintln!("viewport: the game's UI font: {err}"),
        }
    }
    if let Some(look) = &look.pages {
        let (corners, scale) = preview::frames(look.pages, width, height);
        let atlas = FontAtlas::from_font_bytes(look.font.to_vec(), 1024, 1024)
            .map_err(|err| anyhow::anyhow!("the game's UI font: {err}"))?;
        let mut backend = UiBackend::new(atlas, &mut renderer, &assets);
        let min = look.pages.iter().map(|p| p.min_text).fold(0.0, f32::max);
        if min > 0.0 {
            backend.set_low_res(min * scale);
        }
        for (page, corner) in look.pages.iter().zip(corners) {
            let at = corner * (1.0 / scale);
            let frame = Rect::new(at.x, at.y, page.size.x, page.size.y);
            let mut draw = DrawList::default();
            if let Some(color) = look.backdrop {
                let line = 1.0 / scale;
                let mut fill = |rect: Rect, color: ymer_ui::Color| {
                    let command = Command::Rect {
                        rect,
                        color,
                        radius: 0.0,
                    };
                    draw.push(Rect::EVERYTHING, command);
                };
                fill(
                    Rect::new(
                        at.x - line,
                        at.y - line,
                        page.size.x + 2.0 * line,
                        page.size.y + 2.0 * line,
                    ),
                    PAGE_EDGE,
                );
                fill(frame, ymer_ui::Color::rgb(color.r, color.g, color.b));
            }
            {
                let laid_out = page.lay_out(at, backend.atlas());
                let text = PageText {
                    atlas: backend.atlas(),
                    min: page.min_text,
                };
                let ui = ymer_ui::draw_with(&page.document, &laid_out, &State::default(), &text);
                for item in ui.commands {
                    // A node outside its screen is cut off, not drawn on the next one.
                    draw.push(item.clip.intersect(frame), item.command);
                }
            }
            list.ui_items.extend(backend.build(&draw, &assets, scale));
        }
        backend.upload(&mut renderer);
    }
    renderer.render(&list)?;
    RgbaImage::from_raw(width, height, renderer.rgba8()).context("bad viewport image size")
}

#[cfg(test)]
mod tests {
    //! E-34: the Play view draws a pixel perfect camera as the runner does.

    use super::*;
    use ymer_core::Transform;

    /// A pixel camera (16 px per unit, design view 33.75 units = 540 px, integer mode) at a
    /// subpixel position, and a white 1 x 1 sprite whose top left corner is at (2, 2).
    fn world() -> World {
        let mut world = World::new();
        world.spawn((
            Camera {
                orthographic: true,
                ortho_height: 33.75,
                pixels_per_unit: 16,
                z_near: 0.1,
                z_far: 100.0,
                ..Camera::default()
            },
            Transform::from_xyz(0.52, 0.0, 10.0),
            GlobalTransform::default(),
        ));
        world.spawn((
            Sprite::new("", 1.0, 1.0),
            Transform::from_xyz(2.5, 1.5, 0.0),
            GlobalTransform::default(),
        ));
        world
    }

    #[test]
    fn the_play_view_snaps_scales_and_letterboxes_a_pixel_camera() {
        let mut world = world();
        let (w, h) = (1000, 600);
        let look = GameLook {
            clear: CLEAR,
            filter: None,
            ui: None,
            pages: None,
            textures: Textures::Loaded(&[]),
        };
        let mode = ViewMode::GameCamera(None);
        let img = render_frame(&mut world, mode, w, h, &look).unwrap();
        let white: Vec<(u32, u32)> = img
            .enumerate_pixels()
            .filter(|(_, _, p)| p.0 == [255, 255, 255, 255])
            .map(|(x, y, _)| (x, y))
            .collect();
        // The camera snaps to 8 px (0.5 units); the sprite's corner is 32 px right of it and
        // 32 px above the window's centre: whole pixels, exactly 16 x 16 of them.
        assert_eq!(white.len(), 16 * 16);
        assert_eq!(white[0], (500 + 32 - 8, 300 - 32));
        // Integer mode, N = 1: 540 rows of game area and 30 rows of clear colour above and below,
        // where the world is not drawn (the sprite would not reach there anyway, so check
        // that the projection still covers the whole window: the same as the runner's).
        let (_, camera, global) = ymer_runtime::active_camera(&mut world).unwrap();
        assert_eq!(
            super::super::live::game_view_proj(&mut world, None, w, h),
            camera.view_projection(global.0, w as f32, h as f32)
        );
        let list = build_render_list_sized(&mut world, w, h, &Assets::default());
        assert_eq!(list.scissor, Some([0, 30, 1000, 540]));
    }
}
