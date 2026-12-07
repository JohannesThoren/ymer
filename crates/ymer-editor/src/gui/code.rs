//! Which module systems run on an entity. Pure: a schema and a list of
//! component names in, matches out.
//!
//! The rule is the one in `docs/abi.md`: a system's rows hold only entities
//! that have every component the system reads or writes, engine components
//! (`Transform`, `Sprite`) included. A system that names no component runs on
//! the entities that have at least one module component (the runtime feeds it
//! only entities with a `DynamicComponent`), not on plain entities.

use ymer_script::Description;

/// What a system without components lacks on an entity without module components.
const ANY_MODULE_COMPONENT: &str = "a module component";

/// One system and how it relates to an entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemMatch {
    pub id: u32,
    pub name: String,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    /// The components of the system the entity lacks. Empty when the system
    /// runs on the entity.
    pub missing: Vec<String>,
}

impl SystemMatch {
    /// True when the system runs on the entity.
    pub fn applies(&self) -> bool {
        self.missing.is_empty()
    }
}

/// `movement - reads Velocity, writes Position`.
pub fn describe_system(system: &SystemMatch) -> String {
    let mut parts = Vec::new();
    if !system.reads.is_empty() {
        parts.push(format!("reads {}", system.reads.join(", ")));
    }
    if !system.writes.is_empty() {
        parts.push(format!("writes {}", system.writes.join(", ")));
    }
    if parts.is_empty() {
        format!("{} - no components", system.name)
    } else {
        format!("{} - {}", system.name, parts.join(", "))
    }
}

fn matches(schema: &Description, entity_components: &[&str]) -> Vec<SystemMatch> {
    schema
        .systems
        .iter()
        .map(|system| {
            let mut missing: Vec<String> = Vec::new();
            if system.reads.is_empty()
                && system.writes.is_empty()
                && !entity_components
                    .iter()
                    .any(|n| schema.component_index(n).is_some())
            {
                missing.push(ANY_MODULE_COMPONENT.to_string());
            }
            for name in system.reads.iter().chain(system.writes.iter()) {
                if !entity_components.contains(&name.as_str()) && !missing.contains(name) {
                    missing.push(name.clone());
                }
            }
            SystemMatch {
                id: system.id,
                name: system.name.clone(),
                reads: system.reads.clone(),
                writes: system.writes.clone(),
                missing,
            }
        })
        .collect()
}

/// The systems that run on an entity with these components, in schema order.
pub fn systems_for_entity(schema: &Description, entity_components: &[&str]) -> Vec<SystemMatch> {
    matches(schema, entity_components)
        .into_iter()
        .filter(SystemMatch::applies)
        .collect()
}

/// The systems that would run on the entity if it had one more component
/// (`missing` names it), in schema order.
pub fn systems_needing_one(schema: &Description, entity_components: &[&str]) -> Vec<SystemMatch> {
    matches(schema, entity_components)
        .into_iter()
        .filter(|m| m.missing.len() == 1)
        .collect()
}

/// True when some system reads or writes the component.
pub fn component_is_used(schema: &Description, component: &str) -> bool {
    schema.systems.iter().any(|s| {
        s.reads
            .iter()
            .chain(s.writes.iter())
            .any(|n| n == component)
    })
}
