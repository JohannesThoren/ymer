//! The viewport: renders an ECS world with the CPU backend into an image.
//!
//! The editor uses its own camera, never one from the scene, and the same
//! code draws the edited scene and the playing runtime's world.

use anyhow::{Context, Result, ensure};
use bevy_ecs::prelude::*;
use image::RgbaImage;
use ymer_core::{
    AssetSource, BUILTIN_CUBE, BUILTIN_PLANE, BUILTIN_QUAD, Camera, Color, GlobalTransform, Mat4,
    Sprite, Vec2, Vec3, propagate_transforms,
};
use ymer_gfx::{Backend, primitives};
use ymer_render::Assets;
use ymer_render_soft::{SoftRenderer, TextureFilter};
use ymer_runtime::build_render_list_with_view;
use ymer_runtime::ui_backend::UiBackend;
use ymer_ui::{Document, FontAtlas, Rect, State, TextMeasure};

/// What the viewport clears to where nothing is drawn.
pub const CLEAR: Color = Color::rgb(0.006, 0.007, 0.011);

/// World-space rectangle the view must show (centre and size on the XY plane).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Vec2,
    pub max: Vec2,
}

/// The XY extent of every sprite in the world, or `None` without sprites.
/// Expects up to date `GlobalTransform`s.
pub fn sprite_bounds(world: &mut World) -> Option<Bounds> {
    let mut bounds: Option<Bounds> = None;
    let mut query = world.query::<(&Sprite, &GlobalTransform)>();
    for (sprite, global) in query.iter(world) {
        let centre = global.translation();
        // Sprite sizes are scaled by the transform's own scale in the render list.
        let half = Vec2::new(
            sprite.size.x * global.0.x_axis.truncate().length(),
            sprite.size.y * global.0.y_axis.truncate().length(),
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

/// Renders `world` at `width` x `height`. `source` supplies the textures
/// (every `.png` under `texture_prefix`, named by path as in scene files).
/// Updates `GlobalTransform` first, so the world may have changed since.
pub fn render_world(
    world: &mut World,
    source: &dyn AssetSource,
    texture_prefix: &str,
    bounds: Option<Bounds>,
    width: u32,
    height: u32,
) -> Result<RgbaImage> {
    render_world_with(
        world,
        source,
        texture_prefix,
        ViewMode::Fit(bounds),
        width,
        height,
    )
}

/// [`render_world`] with a choice of camera.
pub fn render_world_with(
    world: &mut World,
    source: &dyn AssetSource,
    texture_prefix: &str,
    mode: ViewMode,
    width: u32,
    height: u32,
) -> Result<RgbaImage> {
    let look = GameLook {
        clear: CLEAR,
        filter: None,
        ui: None,
    };
    render_frame(world, source, texture_prefix, mode, width, height, &look)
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

/// How a running game presents itself, as `GameRuntime::render_image` draws it:
/// `game.ron`'s clear colour and texture filter, and the module's UI on top.
pub struct GameLook<'a> {
    pub clear: Color,
    pub filter: Option<TextureFilter>,
    pub ui: Option<GameUiLook<'a>>,
}

/// Renders the world like [`render_world_with`], cleared and filtered as `look`
/// says, with `look.ui` drawn last in screen space.
pub fn render_frame(
    world: &mut World,
    source: &dyn AssetSource,
    texture_prefix: &str,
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
    for name in source.list(texture_prefix, "png") {
        // A texture that fails to load falls back to white, like an unknown name.
        let Ok(bytes) = source.read(&name) else {
            continue;
        };
        let Ok(png) = image::load_from_memory(&bytes) else {
            continue;
        };
        let png = png.to_rgba8();
        let id = renderer.add_texture(png.as_raw(), png.width(), png.height(), &name);
        assets.register_texture(name, id);
    }

    let aspect = width as f32 / height as f32;
    let view = match mode {
        ViewMode::GameCamera(_) if ymer_runtime::active_camera(world).is_some() => None,
        ViewMode::Fit(bounds) | ViewMode::GameCamera(bounds) => Some(view_for(bounds, aspect)),
    };
    let mut list = build_render_list_with_view(world, aspect, &assets, view);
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
    renderer.render(&list)?;
    RgbaImage::from_raw(width, height, renderer.rgba8()).context("bad viewport image size")
}
