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
use ymer_render_soft::SoftRenderer;
use ymer_runtime::build_render_list_with_view;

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
            Some(b) => Bounds { min: b.min.min(lo), max: b.max.max(hi) },
        });
    }
    bounds
}

/// An orthographic view that fits `bounds` with a margin; a fixed default
/// view when there is nothing to fit.
pub fn view_for(bounds: Option<Bounds>, aspect: f32) -> (Mat4, Vec3) {
    let (centre, height) = match bounds {
        Some(b) => {
            let size = b.max - b.min;
            let height = (size.y.max(size.x / aspect) * 1.25).max(2.0);
            ((b.min + b.max) * 0.5, height)
        }
        None => (Vec2::ZERO, 10.0),
    };
    let eye = Vec3::new(centre.x, centre.y, 10.0);
    let camera = Camera::orthographic_2d(height);
    (camera.projection(aspect) * Mat4::from_translation(eye).inverse(), eye)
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
    ensure!(width > 0 && height > 0, "the viewport has no area");
    propagate_transforms(world);

    let mut renderer = SoftRenderer::new(width, height);
    let mut assets = Assets::default();
    let cube = renderer.add_mesh(&primitives::cube(1.0), BUILTIN_CUBE);
    let plane = renderer.add_mesh(&primitives::plane(40.0), BUILTIN_PLANE);
    let quad = renderer.add_mesh(&primitives::quad(1.0), BUILTIN_QUAD);
    assets.register_mesh(BUILTIN_CUBE, cube);
    assets.register_mesh(BUILTIN_PLANE, plane);
    assets.register_mesh(BUILTIN_QUAD, quad);
    for name in source.list(texture_prefix, "png") {
        // A texture that fails to load falls back to white, like an unknown name.
        let Ok(bytes) = source.read(&name) else { continue };
        let Ok(png) = image::load_from_memory(&bytes) else { continue };
        let png = png.to_rgba8();
        let id = renderer.add_texture(png.as_raw(), png.width(), png.height(), &name);
        assets.register_texture(name, id);
    }

    let aspect = width as f32 / height as f32;
    let mut list =
        build_render_list_with_view(world, aspect, &assets, Some(view_for(bounds, aspect)));
    list.clear_color = CLEAR;
    renderer.render(&list)?;
    RgbaImage::from_raw(width, height, renderer.rgba8()).context("bad viewport image size")
}
