//! E-33: en markörkomponent i bevy per modulkomponent.
//!
//! Alla modulkomponenter på en entitet bor i en enda [`DynamicComponent`], så för bevy ser en
//! entitet med `Player` likadan ut som en med `Tile`: samma arketyp. Därför får varje namn i
//! `DynamicComponent` också en tom bevy-komponent (en markör, registrerad vid körning med
//! namnet `ymer::module::<namn>`). Då hamnar entiteterna i arketyper efter vilka
//! modulkomponenter de har, och en fråga kan välja arketyper i stället för att titta i varje
//! entitet (se `ymer-runtime`, `run_one`).
//!
//! Markörerna hålls i takt med `DynamicComponent` av:
//! - krokar på `DynamicComponent` (insättning, ersättning, borttagning, despawn),
//! - `ComponentType::write`/`insert_default`/`remove` i registret, som ändrar på plats.
//!
//! Den som själv lägger till eller tar bort ett namn i en befintlig `DynamicComponent` via
//! `get_mut` måste anropa [`sync_module_markers`] efteråt.
//!
//! Namn till id hålls i en tabell per värld utanför världen: en resurs är en entitet i bevy
//! 0.19 och skulle synas i spelets entitetsräkning.

use std::alloc::Layout;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::{Mutex, OnceLock};

use bevy_ecs::component::{ComponentCloneBehavior, ComponentDescriptor, ComponentId, StorageType};
use bevy_ecs::lifecycle::HookContext;
use bevy_ecs::prelude::*;
use bevy_ecs::ptr::OwningPtr;
use bevy_ecs::world::{DeferredWorld, WorldId};

use crate::DynamicComponent;

type Table = HashMap<WorldId, HashMap<String, ComponentId>>;

fn table() -> std::sync::MutexGuard<'static, Table> {
    static TABLE: OnceLock<Mutex<Table>> = OnceLock::new();
    TABLE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Markörens id för modulkomponenten `name` i `world`; registreras första gången.
pub fn module_marker(world: &mut World, name: &str) -> ComponentId {
    let key = world.id();
    if let Some(&id) = table().get(&key).and_then(|m| m.get(name)) {
        return id;
    }
    // SAFETY: markören är en nollstor typ utan data och utan drop; layouten är `()`s.
    let descriptor = unsafe {
        ComponentDescriptor::new_with_layout(
            format!("ymer::module::{name}"),
            StorageType::Table,
            Layout::new::<()>(),
            None,
            true,
            ComponentCloneBehavior::Default,
            None,
        )
    };
    let id = world.register_component_with_descriptor(descriptor);
    table().entry(key).or_default().insert(name.to_string(), id);
    id
}

/// Ger `entity` exakt de markörer som dess `DynamicComponent` har namn för. En entitet som
/// inte längre finns hoppas över.
pub fn sync_module_markers(world: &mut World, entity: Entity) {
    let Ok(e) = world.get_entity(entity) else {
        return;
    };
    let names: Vec<String> = e
        .get::<DynamicComponent>()
        .map(|dc| dc.names().map(str::to_string).collect())
        .unwrap_or_default();
    let wanted: Vec<ComponentId> = names.iter().map(|n| module_marker(world, n)).collect();
    let known: Vec<ComponentId> = table()
        .get(&world.id())
        .map(|m| m.values().copied().collect())
        .unwrap_or_default();
    let e = world.entity(entity);
    let mut add: Vec<ComponentId> = wanted
        .iter()
        .copied()
        .filter(|&id| !e.contains_id(id))
        .collect();
    let remove: Vec<ComponentId> = known
        .into_iter()
        .filter(|&id| e.contains_id(id) && !wanted.contains(&id))
        .collect();
    let mut e = world.entity_mut(entity);
    if !remove.is_empty() {
        e.remove_by_ids(&remove);
    }
    if !add.is_empty() {
        add.sort();
        // SAFETY: id:na kommer från den här världen (`module_marker`) och är nollstora
        // markörer; en hängande men justerad pekare är en giltig `()`.
        unsafe {
            let ptrs = add
                .iter()
                .map(|_| OwningPtr::new(NonNull::<u8>::dangling()));
            e.insert_by_ids(&add, ptrs);
        }
    }
}

/// Krok på `DynamicComponent`: synka markörerna när världen är klar med ändringen.
pub(crate) fn on_dynamic_changed(mut world: DeferredWorld, ctx: HookContext) {
    let entity = ctx.entity;
    world
        .commands()
        .queue(move |world: &mut World| sync_module_markers(world, entity));
}
