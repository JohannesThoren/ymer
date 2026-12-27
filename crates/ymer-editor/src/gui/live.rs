//! E-26: the live view of a running game: the running world's entities (what
//! the module spawned, not the scene) for the hierarchy, the selected entity's
//! current values for the inspector, and picking through the game's camera.
//! Everything here only reads the world; nothing is written back to the scene.

use bevy_ecs::prelude::{Entity, With, Without, World};
use bevy_ecs::resource::IsResource;
use bevy_ecs::world::EntityRef;
use ymer_core::{
    Camera, Collider, EntityName, GlobalTransform, Mat4, MeshInstance, RigidBody, Sprite,
    SpriteAnimation, TileLayer, Transform, Vec2, Vec3,
};
use ymer_scene::{DynamicComponent, TypeRegistry};

use super::state::{InspectorRow, raw_fields};
use super::viewport::{self, Bounds, Pickable};

/// The most rows the live list shows at once; the rest are on later pages.
pub const LIVE_PAGE: usize = 100;

/// One entity of the running world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveEntity {
    pub entity: Entity,
    /// The entity's index in the world (bevy's), which the list is sorted by.
    /// Not the id the module sees (that is handed out on first use and asking
    /// for it would hand one out).
    pub id: u32,
    pub name: Option<String>,
    /// Engine components first (registry names), then the module's, each in name order.
    pub components: Vec<String>,
}

impl LiveEntity {
    /// The `Name`, or `Entity <id>` without one.
    pub fn label(&self) -> String {
        match &self.name {
            Some(name) if !name.is_empty() => name.clone(),
            _ => format!("Entity {}", self.id),
        }
    }

    /// A short list of the components for the hierarchy row.
    pub fn summary(&self) -> String {
        const SHOWN: usize = 3;
        let mut text = self
            .components
            .iter()
            .filter(|c| c.as_str() != "Name")
            .take(SHOWN)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let rest = self
            .components
            .iter()
            .filter(|c| c.as_str() != "Name")
            .count()
            .saturating_sub(SHOWN);
        if rest > 0 {
            text.push_str(&format!(" +{rest}"));
        }
        text
    }
}

/// The search box, the component filter and the page of the live list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveFilter {
    /// Part of the label or the id, any case.
    pub search: String,
    /// Part of a component name, any case.
    pub component: String,
    pub page: usize,
}

/// One page of the running world's entities.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveList {
    /// Entities in the world (resources not counted).
    pub total: usize,
    /// Entities that pass the filters.
    pub matched: usize,
    /// Position of `rows[0]` among the matched entities.
    pub first: usize,
    pub rows: Vec<LiveEntity>,
}

/// Engine components by registry name, checked by type (cheap) rather than
/// read as RON. A registered engine type missing here is read instead.
type Has = fn(&EntityRef) -> bool;

const ENGINE: [(&str, Has); 9] = [
    ("Camera", |e| e.contains::<Camera>()),
    ("Collider", |e| e.contains::<Collider>()),
    ("MeshInstance", |e| e.contains::<MeshInstance>()),
    ("Name", |e| e.contains::<EntityName>()),
    ("RigidBody", |e| e.contains::<RigidBody>()),
    ("Sprite", |e| e.contains::<Sprite>()),
    ("SpriteAnimation", |e| e.contains::<SpriteAnimation>()),
    ("TileLayer", |e| e.contains::<TileLayer>()),
    ("Transform", |e| e.contains::<Transform>()),
];

fn component_names(world: &World, registry: &TypeRegistry, entity: Entity) -> Vec<String> {
    let Ok(e) = world.get_entity(entity) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for ty in registry.iter().filter(|t| !t.is_dynamic()) {
        let present = match ENGINE.iter().find(|(n, _)| *n == ty.name) {
            Some((_, has)) => has(&e),
            None => ty.read(world, entity).is_some(),
        };
        if present {
            names.push(ty.name.to_string());
        }
    }
    if let Some(dynamic) = e.get::<DynamicComponent>() {
        // Only the types this runtime registered (a stale entry has no reader).
        let mut module: Vec<String> = dynamic
            .names()
            .filter(|n| registry.get(n).is_some())
            .map(str::to_string)
            .collect();
        module.sort();
        names.extend(module);
    }
    names
}

/// Every entity of the running world, sorted by id; resources are left out.
fn all_entities(world: &World) -> Vec<(Entity, Option<String>)> {
    let mut all: Vec<(Entity, Option<String>)> = world
        .iter_entities()
        .filter(|e| !e.contains::<IsResource>())
        .map(|e| (e.id(), e.get::<EntityName>().map(|n| n.0.clone())))
        .collect();
    all.sort_by_key(|(e, _)| e.index_u32());
    all
}

/// The page of the running world that passes `filter`.
pub fn live_list(world: &World, registry: &TypeRegistry, filter: &LiveFilter) -> LiveList {
    let all = all_entities(world);
    let total = all.len();
    let search = filter.search.trim().to_lowercase();
    let component = filter.component.trim().to_lowercase();
    let mut matched: Vec<LiveEntity> = Vec::new();
    for (entity, name) in all {
        let id = entity.index_u32();
        let mut row = LiveEntity {
            entity,
            id,
            name,
            components: Vec::new(),
        };
        if !search.is_empty()
            && !row.label().to_lowercase().contains(&search)
            && !id.to_string().contains(&search)
        {
            continue;
        }
        if !component.is_empty() {
            row.components = component_names(world, registry, entity);
            if !row
                .components
                .iter()
                .any(|c| c.to_lowercase().contains(&component))
            {
                continue;
            }
        }
        matched.push(row);
    }
    let pages = matched.len().div_ceil(LIVE_PAGE).max(1);
    let first = filter.page.min(pages - 1) * LIVE_PAGE;
    let count = matched.len();
    let mut rows: Vec<LiveEntity> = matched.into_iter().skip(first).take(LIVE_PAGE).collect();
    // Only the rows shown need their components when no filter asked for them.
    for row in rows.iter_mut().filter(|r| r.components.is_empty()) {
        row.components = component_names(world, registry, row.entity);
    }
    LiveList {
        total,
        matched: count,
        first,
        rows,
    }
}

/// The entity's label, if it still exists.
pub fn label_of(world: &World, entity: Entity) -> Option<String> {
    let e = world.get_entity(entity).ok()?;
    let name = e.get::<EntityName>().map(|n| n.0.clone());
    Some(
        LiveEntity {
            entity,
            id: entity.index_u32(),
            name,
            components: Vec::new(),
        }
        .label(),
    )
}

/// The entity's components and their current values, engine components first,
/// then the module's, each group in name order. Empty when it does not exist.
pub fn entity_rows(world: &World, registry: &TypeRegistry, entity: Entity) -> Vec<InspectorRow> {
    if world.get_entity(entity).is_err() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for dynamic in [false, true] {
        let mut types: Vec<_> = registry
            .iter()
            .filter(|t| t.is_dynamic() == dynamic)
            .collect();
        types.sort_by_key(|t| t.name);
        for ty in types {
            let Some(raw) = ty.read(world, entity) else {
                continue;
            };
            rows.push(InspectorRow::Component {
                name: ty.name.to_string(),
                dynamic,
            });
            rows.extend(raw_fields(dynamic, raw.get_ron()));
        }
    }
    rows
}

/// The view-projection the viewport draws a running game with: the game's
/// active camera, or the editor's fitted view (`bounds`) without one. Expects
/// up to date `GlobalTransform`s.
pub fn game_view_proj(world: &mut World, bounds: Option<Bounds>, width: u32, height: u32) -> Mat4 {
    let aspect = width as f32 / height.max(1) as f32;
    match ymer_runtime::active_camera(world) {
        // E-34: the view that is drawn, pixel mode snapping included.
        Some((_, camera, global)) => camera.view_projection(global.0, width as f32, height as f32),
        None => viewport::view_for(bounds, aspect).0,
    }
}

/// The world XY point under `pixel` (origin top left) on the plane z = 0.
pub fn unproject(view_proj: Mat4, width: u32, height: u32, pixel: Vec2) -> Option<Vec2> {
    let inverse = view_proj.inverse();
    if !inverse.is_finite() {
        return None;
    }
    let ndc_x = 2.0 * pixel.x / width.max(1) as f32 - 1.0;
    let ndc_y = 1.0 - 2.0 * pixel.y / height.max(1) as f32;
    let near = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
    let far = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
    let dir = far - near;
    let point = if dir.z.abs() > 1e-6 * dir.length() {
        near + dir * (-near.z / dir.z)
    } else {
        near
    };
    point.is_finite().then(|| Vec2::new(point.x, point.y))
}

/// Where world point `p` lands in the viewport, in pixels.
pub fn project(view_proj: Mat4, width: u32, height: u32, p: Vec3) -> Vec2 {
    let ndc = view_proj.project_point3(p);
    Vec2::new(
        (ndc.x + 1.0) * 0.5 * width as f32,
        (1.0 - ndc.y) * 0.5 * height as f32,
    )
}

/// Every sprite and tile layer of the running world as the picker sees it, and the entity of
/// each (by `Pickable::index`). Expects up to date `GlobalTransform`s.
pub fn pickables(world: &mut World) -> (Vec<Pickable>, Vec<Entity>) {
    let mut query = world.query_filtered::<(
        Entity,
        Option<&Sprite>,
        Option<&TileLayer>,
        &GlobalTransform,
    ), (With<Transform>, Without<IsResource>)>();
    let mut found: Vec<(Entity, Vec2, Mat4)> = query
        .iter(world)
        .filter_map(|(e, sprite, layer, global)| {
            Some((e, viewport::flat_size(sprite, layer)?, global.0))
        })
        .collect();
    // Ties in z go to the later entity, as in the scene's picking.
    found.sort_by_key(|(e, _, _)| e.index_u32());
    let entities = found.iter().map(|(e, _, _)| *e).collect();
    let items = found
        .into_iter()
        .enumerate()
        .map(|(index, (_, size, world))| Pickable { index, size, world })
        .collect();
    (items, entities)
}
