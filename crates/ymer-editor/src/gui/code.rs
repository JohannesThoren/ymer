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
    /// The mod id for a system of a mod module; `None` for the game's.
    pub module: Option<String>,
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

/// `movement - reads Velocity, writes Position`; a mod's system is prefixed with
/// its mod id: `bob-mod: bob - reads bob-mod/Phase, game:Position, writes Transform`.
pub fn describe_system(system: &SystemMatch) -> String {
    let text = describe_body(system);
    match &system.module {
        Some(id) => format!("{id}: {text}"),
        None => text,
    }
}

fn describe_body(system: &SystemMatch) -> String {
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

/// How a module's component names map to the names on an entity.
struct Naming<'a> {
    /// The mod id, `None` for the game module.
    module: Option<&'a str>,
    /// The module's own description.
    schema: &'a Description,
    /// The game's description, for `game:` references and the rule for systems
    /// without components (a mod's entity may hold game components).
    game: Option<&'a Description>,
}

impl Naming<'_> {
    /// The system's name for a component as it is written on the entity.
    fn entity_name(&self, name: &str) -> String {
        let Some(id) = self.module else {
            return name.to_string();
        };
        match name.strip_prefix(GAME_PREFIX) {
            Some(game) => game.to_string(),
            None if self.schema.component_index(name).is_some() => format!("{id}/{name}"),
            None => name.to_string(),
        }
    }

    /// How the component is shown: the entity name, except `game:` stays as written.
    fn display(&self, name: &str) -> String {
        if name.starts_with(GAME_PREFIX) {
            name.to_string()
        } else {
            self.entity_name(name)
        }
    }

    /// True when the entity component is a module component of any module.
    fn is_module_component(&self, name: &str) -> bool {
        match self.module {
            None => self.schema.component_index(name).is_some(),
            Some(_) => {
                name.contains('/') || self.game.is_some_and(|g| g.component_index(name).is_some())
            }
        }
    }
}

/// The prefix a mod module puts before the name of a game component.
pub const GAME_PREFIX: &str = "game:";

fn matches(naming: &Naming, entity_components: &[&str]) -> Vec<SystemMatch> {
    naming
        .schema
        .systems
        .iter()
        .map(|system| {
            let mut missing: Vec<String> = Vec::new();
            if system.reads.is_empty()
                && system.writes.is_empty()
                && !entity_components
                    .iter()
                    .any(|n| naming.is_module_component(n))
            {
                missing.push(ANY_MODULE_COMPONENT.to_string());
            }
            for name in system.reads.iter().chain(system.writes.iter()) {
                let shown = naming.display(name);
                if !entity_components.contains(&naming.entity_name(name).as_str())
                    && !missing.contains(&shown)
                {
                    missing.push(shown);
                }
            }
            SystemMatch {
                module: naming.module.map(String::from),
                id: system.id,
                name: system.name.clone(),
                reads: system.reads.iter().map(|n| naming.display(n)).collect(),
                writes: system.writes.iter().map(|n| naming.display(n)).collect(),
                missing,
            }
        })
        .collect()
}

/// The systems that run on an entity with these components, in schema order.
pub fn systems_for_entity(schema: &Description, entity_components: &[&str]) -> Vec<SystemMatch> {
    let naming = Naming {
        module: None,
        schema,
        game: Some(schema),
    };
    applying(&naming, entity_components)
}

/// The systems that would run on the entity if it had one more component
/// (`missing` names it), in schema order.
pub fn systems_needing_one(schema: &Description, entity_components: &[&str]) -> Vec<SystemMatch> {
    let naming = Naming {
        module: None,
        schema,
        game: Some(schema),
    };
    nearly(&naming, entity_components)
}

/// Like [`systems_for_entity`] for the module of mod `id`: its own component
/// `Name` is `<id>/<Name>` on the entity and `game:<Name>` is the game's `<Name>`.
/// `game` is the game's description, when loaded.
pub fn systems_for_mod(
    id: &str,
    schema: &Description,
    game: Option<&Description>,
    entity_components: &[&str],
) -> Vec<SystemMatch> {
    let naming = Naming {
        module: Some(id),
        schema,
        game,
    };
    applying(&naming, entity_components)
}

/// Like [`systems_needing_one`] for the module of mod `id`.
pub fn mod_systems_needing_one(
    id: &str,
    schema: &Description,
    game: Option<&Description>,
    entity_components: &[&str],
) -> Vec<SystemMatch> {
    let naming = Naming {
        module: Some(id),
        schema,
        game,
    };
    nearly(&naming, entity_components)
}

fn applying(naming: &Naming, entity_components: &[&str]) -> Vec<SystemMatch> {
    matches(naming, entity_components)
        .into_iter()
        .filter(SystemMatch::applies)
        .collect()
}

fn nearly(naming: &Naming, entity_components: &[&str]) -> Vec<SystemMatch> {
    matches(naming, entity_components)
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
