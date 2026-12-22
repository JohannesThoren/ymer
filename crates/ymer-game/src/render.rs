//! Världen till en [`RenderList`]: det enda gränssnittet mellan ECS och en renderare. Ingen
//! backend ser en `World`; fönstret (wgpu), mjukvarurenderaren och 3DS-backenden ritar listan.

use bevy_ecs::prelude::*;
use ymer_core::{
    AssetSource, BUILTIN_CUBE, BUILTIN_PLANE, BUILTIN_QUAD, Camera, Color, GlobalTransform, Mat4,
    MeshId, MeshInstance, TextureId, TileLayer, Vec3,
};
use ymer_gfx::{Assets, Backend, DrawItem, RenderList, primitives};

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
    list.sprite_items = tile_items(world, list.view_proj, quad, assets);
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
    list.sprite_items
        .extend(sprites.into_iter().map(|(_, item)| item));

    list
}

/// E-16: rutlagrens synliga rutor, underst i bilden: lagren i djupordning, och inom samma djup
/// alla rutor med samma textur i följd (en backend kan rita dem i ett anrop).
fn tile_items(world: &mut World, view_proj: Mat4, quad: MeshId, assets: &Assets) -> Vec<DrawItem> {
    let mut query = world.query::<(&TileLayer, &GlobalTransform)>();
    let mut items: Vec<(f32, TextureId, DrawItem)> = Vec::new();
    for (layer, global) in query.iter(world) {
        if layer.columns == 0 || layer.rows == 0 {
            continue;
        }
        let textures: Vec<TextureId> = layer.textures.iter().map(|t| assets.texture(t)).collect();
        let depth = global.translation().z;
        let (cols, rows) = visible_cells(layer, view_proj * global.0);
        for row in rows {
            let start = (row * layer.columns) as usize;
            for col in cols.clone() {
                let cell = layer.cells.get(start + col as usize).copied().unwrap_or(0);
                let Some(&texture) = usize::from(cell)
                    .checked_sub(1)
                    .and_then(|i| textures.get(i))
                else {
                    continue;
                };
                let center = layer.cell_center(col, row);
                let mut transform = global.0;
                transform.w_axis = global.0.transform_point3(center.extend(0.0)).extend(1.0);
                items.push((
                    depth,
                    texture,
                    DrawItem::new(quad, texture, transform, Color::WHITE),
                ));
            }
        }
    }
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.0.cmp(&b.1.0)));
    items.into_iter().map(|(_, _, item)| item).collect()
}

/// Kolumnerna och raderna som kan synas: vyvolymens hörn räknas om till lagrets rymd och
/// rektangeln runt dem gäller (i 2D exakt vyn, annars i överkant). Går vyn inte att invertera
/// räknas alla rutor.
fn visible_cells(layer: &TileLayer, to_clip: Mat4) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
    let all = (0..layer.columns, 0..layer.rows);
    let from_clip = to_clip.inverse();
    let mut min = Vec3::INFINITY;
    let mut max = Vec3::NEG_INFINITY;
    for i in 0..8 {
        let bit = |b: i32| if i & b != 0 { 1.0 } else { 0.0 };
        let corner = Vec3::new(bit(1) * 2.0 - 1.0, bit(2) * 2.0 - 1.0, bit(4));
        let p = from_clip.project_point3(corner);
        if !p.is_finite() {
            return all;
        }
        min = min.min(p);
        max = max.max(p);
    }
    // Rutan `i` täcker [i, i + 1) räknat från lagrets kant.
    let range = |from: f32, to: f32, count: u32| {
        let clamp = |v: f32| v.clamp(0.0, count as f32) as u32;
        clamp(from.floor())..clamp(to.ceil())
    };
    let (w, h) = (layer.columns as f32 / 2.0, layer.rows as f32 / 2.0);
    (
        range(min.x + w, max.x + w, layer.columns),
        range(h - max.y, h - min.y, layer.rows),
    )
}

/// De inbyggda meshar (`Assets::new` gör samma sak mot wgpu) och spelets PNG-texturer,
/// uppladdade i `backend` (mjukvarurenderaren, 3DS).
pub fn load_assets(backend: &mut impl Backend, source: &dyn AssetSource) -> Assets {
    let mut assets = Assets::default();
    assets.register_mesh(
        BUILTIN_CUBE,
        backend.add_mesh(&primitives::cube(1.0), "cube"),
    );
    assets.register_mesh(
        BUILTIN_PLANE,
        backend.add_mesh(&primitives::plane(40.0), "plane"),
    );
    assets.register_mesh(
        BUILTIN_QUAD,
        backend.add_mesh(&primitives::quad(1.0), "quad"),
    );
    for name in source.list("", "png") {
        let decoded = source
            .read(&name)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| Ok(image::load_from_memory(&bytes)?.to_rgba8()));
        match decoded {
            Ok(img) => {
                let id = backend.add_texture(img.as_raw(), img.width(), img.height(), &name);
                assets.register_texture(name, id);
            }
            Err(err) => log::warn!("could not load {name}: {err}"),
        }
    }
    assets
}
