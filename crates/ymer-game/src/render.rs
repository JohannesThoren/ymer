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
    build(world, ViewSize::Aspect(aspect), assets, view_override, None)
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
    build(world, ViewSize::Pixels(width, height), assets, None, None)
}

/// Som [`build_render_list_sized`], men sprites och kameran ritas där de var `alpha` av vägen mellan
/// förra och senaste steget (se [`Interpolation`]). Med `alpha` 1 blir listan densamma.
pub fn build_render_list_interpolated(
    world: &mut World,
    width: u32,
    height: u32,
    assets: &Assets,
    interpolation: &Interpolation,
) -> RenderList {
    build(
        world,
        ViewSize::Pixels(width, height),
        assets,
        None,
        Some(interpolation),
    )
}

/// Längre än så här (i världsenheter) mellan två steg är ett hopp (ny rum, teleport), inte en rörelse:
/// då ritas den nya platsen direkt.
const MAX_BLEND_DISTANCE: f32 = 3.0;

/// Fast steg, fri ritning: platserna före steget, så att ritningen kan blanda mellan dem och
/// platserna efter. Gäller sprites och kameran; rutlager och UI står stilla eller är egna.
#[derive(Default)]
pub struct Interpolation {
    previous: bevy_ecs::entity::EntityHashMap<Vec3>,
    /// 0 är läget före senaste steget, 1 läget efter det.
    pub alpha: f32,
}

impl Interpolation {
    /// Minns var sprites och kameran står just nu (`GlobalTransform` som den var efter förra
    /// ritningen). Anropas före ett steg.
    pub fn snapshot(&mut self, world: &mut World) {
        self.previous.clear();
        let mut query = world.query_filtered::<(Entity, &GlobalTransform), Or<(
            With<ymer_core::Sprite>,
            With<Camera>,
        )>>();
        for (entity, global) in query.iter(world) {
            self.previous.insert(entity, global.translation());
        }
    }

    /// Glöm det som minnes: nästa ritning visar bara senaste läget.
    pub fn clear(&mut self) {
        self.previous.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.previous.is_empty()
    }

    /// Platsen att rita `entity` på.
    fn place(&self, entity: Entity, global: &GlobalTransform) -> Mat4 {
        let Some(before) = self.previous.get(&entity) else {
            return global.0;
        };
        let now = global.translation();
        let delta = now - *before;
        if self.alpha >= 1.0 || delta.length_squared() > MAX_BLEND_DISTANCE * MAX_BLEND_DISTANCE {
            return global.0;
        }
        let mut matrix = global.0;
        matrix.w_axis = (*before + delta * self.alpha.max(0.0)).extend(1.0);
        matrix
    }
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
    interpolation: Option<&Interpolation>,
) -> RenderList {
    let mut list = RenderList::default();

    let camera = active_camera(world).map(|(entity, camera, global)| {
        let global = match interpolation {
            Some(i) => GlobalTransform(i.place(entity, &global)),
            None => global,
        };
        (camera, global)
    });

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
    let mut query = world.query::<(Entity, &ymer_core::Sprite, &GlobalTransform)>();
    for (entity, sprite, global) in query.iter(world) {
        let placed = match interpolation {
            Some(i) => i.place(entity, global),
            None => global.0,
        };
        let scale = Mat4::from_scale(Vec3::new(sprite.size.x, sprite.size.y, 1.0));
        let transform = placed * scale;

        let distance = (placed.w_axis.truncate() - camera_position).length_squared();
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
    let mut items: Vec<DrawItem> = Vec::new();
    // Sorteringsnycklarna är små (djup, textur, plats i `items`); en sortering av hela ritobjekten
    // flyttade 130 byte per steg.
    let mut keys: Vec<(f32, u32, u32)> = Vec::new();
    for (layer, global) in query.iter(world) {
        if layer.columns == 0 || layer.rows == 0 {
            continue;
        }
        let depth = global.translation().z;
        let (cols, rows) = visible_cells(layer, view_proj * global.0);
        if cols.is_empty() || rows.is_empty() {
            continue;
        }
        let textures: Vec<TextureId> = layer.textures.iter().map(|t| assets.texture(t)).collect();
        items.reserve(cols.len() * rows.len());
        keys.reserve(cols.len() * rows.len());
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
                keys.push((depth, texture.0, items.len() as u32));
                items.push(DrawItem::new(quad, texture, transform, Color::WHITE));
            }
        }
    }
    tile_order(&keys)
        .into_iter()
        .map(|i| items[i as usize])
        .collect()
}

/// Rutornas ordning: djup (längst bort först), sedan textur, och i övrigt den ordning de kom i.
/// Nycklarna packas i ett `u64` (djupets bitar, textur, plats) och sorteras utan jämförelsefunktion;
/// stora listor och texturnummer över 16 bitar tar den långsammare vägen.
fn tile_order(keys: &[(f32, u32, u32)]) -> Vec<u32> {
    if keys.len() <= 0xffff && keys.iter().all(|k| k.1 <= 0xffff) {
        // f32 i `total_cmp`-ordning som heltal: negativa tal vänds, positiva får teckenbiten.
        let ordered = |d: f32| {
            let bits = d.to_bits();
            if bits >> 31 == 1 {
                !bits
            } else {
                bits | 0x8000_0000
            }
        };
        let mut packed: Vec<u64> = keys
            .iter()
            .map(|k| u64::from(ordered(k.0)) << 32 | u64::from(k.1) << 16 | u64::from(k.2))
            .collect();
        packed.sort_unstable();
        return packed.into_iter().map(|p| (p & 0xffff) as u32).collect();
    }
    tile_order_by_compare(keys)
}

fn tile_order_by_compare(keys: &[(f32, u32, u32)]) -> Vec<u32> {
    let mut sorted = keys.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    sorted.into_iter().map(|k| k.2).collect()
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

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn packed_tile_order_equals_the_comparison_sort() {
        // Djup med båda tecken, noll av båda slag, och många lika; texturer med upprepningar.
        let depths = [-3.5, -0.0, 0.0, 0.25, 1.0, 7.0, -1.0e-3];
        let mut state = 12345u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 8
        };
        for n in [0usize, 1, 5, 300, 4000] {
            let keys: Vec<(f32, u32, u32)> = (0..n)
                .map(|i| (depths[(next() % 7) as usize], next() % 40, i as u32))
                .collect();
            assert_eq!(tile_order(&keys), tile_order_by_compare(&keys), "n = {n}");
        }
    }
}
