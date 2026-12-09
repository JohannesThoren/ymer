//! Which module systems run on an entity. Pure: a schema and a list of
//! component names in, matches out.
//!
//! The rule is the one in `docs/abi.md`: a system's rows hold only entities
//! that have every component the system reads or writes, engine components
//! (`Transform`, `Sprite`) included. A system that names no component runs on
//! the entities that have at least one module component (the runtime feeds it
//! only entities with a `DynamicComponent`), not on plain entities.
//!
//! A system with several queries (E-6, E-7) runs on an entity when one of its
//! queries matches it: every component the query reads, writes or lists in
//! `with`, and none of its `without`. `optional` components are never needed.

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
    /// The query this match is about, for a system declared with named
    /// queries: the one that matches, or else the one closest to matching.
    /// `None` for a system of the plain reads/writes form.
    pub query: Option<String>,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    /// Components the query needs but does not pass (`with`, markers).
    pub with: Vec<String>,
    /// The components of the query the entity lacks. Empty when the system
    /// runs on the entity.
    pub missing: Vec<String>,
    /// The query's `without` components the entity has, which keep it out.
    pub excluded_by: Vec<String>,
}

impl SystemMatch {
    /// True when the system runs on the entity.
    pub fn applies(&self) -> bool {
        self.missing.is_empty() && self.excluded_by.is_empty()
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
    if !system.with.is_empty() {
        parts.push(format!("with {}", system.with.join(", ")));
    }
    let name = match &system.query {
        Some(query) => format!("{} ({query})", system.name),
        None => system.name.clone(),
    };
    if parts.is_empty() {
        format!("{name} - no components")
    } else {
        format!("{name} - {}", parts.join(", "))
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
            let named = system.queries.is_some();
            let candidates: Vec<SystemMatch> = system
                .queries()
                .iter()
                .map(|query| {
                    let mut missing: Vec<String> = Vec::new();
                    if query.reads.is_empty()
                        && query.writes.is_empty()
                        && query.with.is_empty()
                        && !entity_components
                            .iter()
                            .any(|n| naming.is_module_component(n))
                    {
                        missing.push(ANY_MODULE_COMPONENT.to_string());
                    }
                    let needed = query
                        .reads
                        .iter()
                        .chain(query.writes.iter())
                        .chain(query.with.iter())
                        .filter(|n| !query.optional.contains(n));
                    for name in needed {
                        let shown = naming.display(name);
                        if !entity_components.contains(&naming.entity_name(name).as_str())
                            && !missing.contains(&shown)
                        {
                            missing.push(shown);
                        }
                    }
                    let excluded_by = query
                        .without
                        .iter()
                        .filter(|n| entity_components.contains(&naming.entity_name(n).as_str()))
                        .map(|n| naming.display(n))
                        .collect();
                    let shown =
                        |names: &[String]| names.iter().map(|n| naming.display(n)).collect();
                    SystemMatch {
                        module: naming.module.map(String::from),
                        id: system.id,
                        name: system.name.clone(),
                        query: named.then(|| query.name.clone()),
                        reads: shown(&query.reads),
                        writes: shown(&query.writes),
                        with: shown(&query.with),
                        missing,
                        excluded_by,
                    }
                })
                .collect();
            // The query that matches, else the open one closest to matching.
            let best = candidates
                .iter()
                .position(SystemMatch::applies)
                .or_else(|| {
                    candidates
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.excluded_by.is_empty())
                        .min_by_key(|(i, c)| (c.missing.len(), *i))
                        .map(|(i, _)| i)
                })
                .unwrap_or(0);
            candidates
                .into_iter()
                .nth(best)
                .expect("a system has a query")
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
        .filter(|m| m.missing.len() == 1 && m.excluded_by.is_empty())
        .collect()
}

/// True when some system names the component (in any of its queries).
pub fn component_is_used(schema: &Description, component: &str) -> bool {
    schema.systems.iter().any(|s| {
        s.queries().iter().any(|q| {
            q.reads
                .iter()
                .chain(q.writes.iter())
                .chain(q.with.iter())
                .chain(q.without.iter())
                .chain(q.optional.iter())
                .any(|n| n == component)
        })
    })
}
