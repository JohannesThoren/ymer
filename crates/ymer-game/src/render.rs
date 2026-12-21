//! Världen till en [`RenderList`]: det enda gränssnittet mellan ECS och en renderare. Ingen
//! backend ser en `World`; fönstret (wgpu), mjukvarurenderaren och 3DS-backenden ritar listan.

use bevy_ecs::prelude::*;
use ymer_core::{Camera, GlobalTransform, Mat4, MeshInstance, Vec3};
use ymer_gfx::{Assets, DrawItem, RenderList};

/// Kameran som ritas: högst `priority` vinner; vid lika den första frågan ger, som innan
/// prioriteten fanns (E-3). `screen_to_world` (E-14) går genom samma kamera.
pub fn active_camera(world: &mut World) -> Option<(Entity, Camera, GlobalTransform)> {
    let mut query = world.query::<(Entity, &Camera, &GlobalTransform)>();
    query.iter(world).fold(
        None,
        |best: Option<(Entity, Camera, GlobalTransform)>, (entity, camera, global)| match best {
            Some((_, b, _)) if b.priority >= camera.priority => best,
            _ => Some((entity, *camera, *global)),
        },
    )
}

/// Plockar ut allt ritbart ur världen. Det här är gränssnittet mellan ECS
/// och GPU – renderaren ser aldrig en `World`.
///
/// Bara bildkvoten är känd här, så kamerans pixelperfekta läge (E-34) används inte; fönstret,
/// `render_image` och editorns Play-vy använder [`build_render_list_sized`].
pub fn build_render_list(world: &mut World, aspect: f32, assets: &Assets) -> RenderList {
    build_render_list_with_view(world, aspect, assets, None)
}

/// Som `build_render_list`, men med möjlighet att rendera genom en annan
/// vy än scenens kamera. Editorn använder det för sin egen vykamera, så
/// att den aldrig behöver röra kameraentiteten i scenen.
pub fn build_render_list_with_view(
    world: &mut World,
    aspect: f32,
    assets: &Assets,
    view_override: Option<(Mat4, Vec3)>,
) -> RenderList {
    build(world, ViewSize::Aspect(aspect), assets, view_override)
}

/// E-34: som `build_render_list` för en bild på `width` x `height` pixlar. Med kamerans
/// `pixels_per_unit` satt snappas kameran till hela skärmpixlar, designvyn skalas med
/// kamerans `scale_mode` och `RenderList::scissor` blir spelytan (kanterna är clear-färgen).
/// Med `pixels_per_unit` 0 blir listan densamma som `build_render_list(width / height)`.
pub fn build_render_list_sized(
    world: &mut World,
    width: u32,
    height: u32,
    assets: &Assets,
) -> RenderList {
    build(world, ViewSize::Pixels(width, height), assets, None)
}

#[derive(Clone, Copy)]
enum ViewSize {
    Aspect(f32),
    Pixels(u32, u32),
}

fn build(
    world: &mut World,
    size: ViewSize,
    assets: &Assets,
    view_override: Option<(Mat4, Vec3)>,
) -> RenderList {
    let mut list = RenderList::default();

    let camera = active_camera(world).map(|(_, camera, global)| (camera, global));

    match (view_override, camera) {
        (Some((view_proj, _)), _) => list.view_proj = view_proj,
        (None, Some((camera, global))) => match size {
            // Vyn är kamerans världstransform inverterad.
            ViewSize::Aspect(aspect) => {
                list.view_proj = camera.projection(aspect) * global.0.inverse();
            }
            ViewSize::Pixels(w, h) => {
                list.view_proj = camera.view_projection(global.0, w as f32, h as f32);
                list.scissor = camera
                    .pixel_view(w, h)
                    .map(|v| v.area)
                    .filter(|&area| area != [0, 0, w, h]);
            }
        },
        (None, None) => log::warn!("ingen kamera i världen – renderar från origo"),
    }

    let mut query = world.query::<(&MeshInstance, &GlobalTransform)>();
    for (instance, global) in query.iter(world) {
        list.items.push(DrawItem::new(
            // Namnen slås upp här, en gång per frame och entitet.
            assets.mesh(&instance.mesh),
            assets.texture(&instance.texture),
            global.0,
            instance.color,
        ));
    }

    // --- sprites ---------------------------------------------------------
    // Kvadraten är 1x1, så storleken blir en skalning ovanpå entitetens
    // egen transform. Det gör att en sprite kan vara barn till något och
    // ärva rotation som vanligt.
    let quad = assets.mesh(ymer_core::BUILTIN_QUAD);
    let camera_position = camera
        .map(|(_, global)| global.translation())
        .unwrap_or(Vec3::ZERO);

    let mut sprites: Vec<(f32, DrawItem)> = Vec::new();
    let mut query = world.query::<(&ymer_core::Sprite, &GlobalTransform)>();
    for (sprite, global) in query.iter(world) {
        let scale = Mat4::from_scale(Vec3::new(sprite.size.x, sprite.size.y, 1.0));
        let transform = global.0 * scale;

        let distance = (global.translation() - camera_position).length_squared();
        sprites.push((
            distance,
            DrawItem {
                mesh: quad,
                texture: assets.texture(&sprite.texture),
                transform,
                color: sprite.color,
                uv_transform: sprite.uv_transform(),
            },
        ));
    }

    // Bakifrån och fram: genomskinlighet blandas bara rätt om det som är
    // längst bort ritas först. Sorteringen sker här, inte i renderaren,
    // eftersom det är här kamerans position är känd.
    sprites.sort_by(|a, b| b.0.total_cmp(&a.0));
    list.sprite_items = sprites.into_iter().map(|(_, item)| item).collect();

    list
}
