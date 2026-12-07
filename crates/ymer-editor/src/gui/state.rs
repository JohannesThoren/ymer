//! The editor's state, independent of any rendering.

use anyhow::{Context, Result};
use ymer_core::EntityName;
use ymer_scene::{Scene, SceneEntity};

use crate::project::Project;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayState {
    #[default]
    Stopped,
    Playing,
}

/// One row of the hierarchy panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityInfo {
    /// Position in the scene's entity list; this is what `select` takes.
    pub index: usize,
    /// The id stored in the scene file.
    pub id: u32,
    pub name: Option<String>,
    pub parent: Option<u32>,
}

impl EntityInfo {
    /// The entity's name, or `Entity <index>` when it has none.
    pub fn label(&self) -> String {
        match &self.name {
            Some(name) if !name.is_empty() => name.clone(),
            _ => format!("Entity {}", self.index),
        }
    }
}

/// One line of the inspector: a component header or one of its fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectorRow {
    /// `dynamic` is true for components registered by the game module.
    Component {
        name: String,
        dynamic: bool,
    },
    Field {
        name: String,
        value: String,
    },
}

pub struct EditorState {
    project: Project,
    scene: Scene,
    entities: Vec<EntityInfo>,
    selected: Option<usize>,
    play: PlayState,
    status: String,
}

impl EditorState {
    /// Opens the project's start scene from its real files.
    pub fn open(project: Project) -> Result<Self> {
        let path = project.root().join(&project.start_scene);
        let scene = Scene::load(&path)
            .with_context(|| format!("could not load the start scene {}", path.display()))?;
        let entities = scene
            .entities
            .iter()
            .enumerate()
            .map(|(index, e)| EntityInfo {
                index,
                id: e.id,
                name: entity_name(e),
                parent: e.parent,
            })
            .collect();
        Ok(Self {
            project,
            scene,
            entities,
            selected: None,
            play: PlayState::Stopped,
            status: "Ready".to_string(),
        })
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn entities(&self) -> &[EntityInfo] {
        &self.entities
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Selects the entity at `index`; an index outside the scene is ignored.
    pub fn select(&mut self, index: usize) {
        if index < self.entities.len() {
            self.selected = Some(index);
        }
    }

    pub fn play_state(&self) -> PlayState {
        self.play
    }

    pub fn toggle_play(&mut self) {
        self.play = match self.play {
            PlayState::Stopped => PlayState::Playing,
            PlayState::Playing => PlayState::Stopped,
        };
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn set_status(&mut self, text: impl Into<String>) {
        self.status = text.into();
    }

    /// Components and fields of the selected entity: engine components first,
    /// then the game module's, each group in name order. Empty with no selection.
    pub fn inspector_rows(&self) -> Vec<InspectorRow> {
        let Some(entity) = self.selected.and_then(|i| self.scene.entities.get(i)) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (dynamic, map) in [(false, &entity.components), (true, &entity.dynamic)] {
            for (name, raw) in map {
                rows.push(InspectorRow::Component {
                    name: name.clone(),
                    dynamic,
                });
                let fields = if dynamic {
                    json_fields(raw.get_ron())
                } else {
                    ron_fields(raw.get_ron())
                };
                rows.extend(
                    fields
                        .into_iter()
                        .map(|(name, value)| InspectorRow::Field { name, value }),
                );
            }
        }
        rows
    }

    /// Text for the status bar.
    pub fn summary(&self) -> String {
        let selection = match self.selected.and_then(|i| self.entities.get(i)) {
            Some(e) => e.label(),
            None => "nothing selected".to_string(),
        };
        format!(
            "{}  |  {} entities  |  {}  |  {}",
            self.status,
            self.entities.len(),
            selection,
            match self.play {
                PlayState::Stopped => "Stopped",
                PlayState::Playing => "Playing",
            }
        )
    }
}

fn entity_name(entity: &SceneEntity) -> Option<String> {
    let raw = entity.components.get("Name")?;
    ron::from_str::<EntityName>(raw.get_ron()).ok().map(|n| n.0)
}

// Raw values: dynamic components are stored as JSON text, engine components as RON.

fn json_fields(text: &str) -> Vec<(String, String)> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::Object(map)) => {
            map.iter().map(|(k, v)| (k.clone(), json_text(v))).collect()
        }
        Ok(other) => vec![("value".to_string(), json_text(&other))],
        Err(_) => vec![("value".to_string(), text.trim().to_string())],
    }
}

fn json_text(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(json_text).collect::<Vec<_>>().join(", ")
        ),
        other => other.to_string(),
    }
}

fn ron_fields(text: &str) -> Vec<(String, String)> {
    match ron::from_str::<ron::Value>(text) {
        Ok(ron::Value::Map(map)) => map
            .iter()
            .map(|(k, v)| (ron_text(k).trim_matches('"').to_string(), ron_text(v)))
            .collect(),
        // `("x")` is a newtype struct; RON's untyped value reads it as a one-element sequence.
        Ok(ron::Value::Seq(items)) if items.len() == 1 => {
            vec![("value".to_string(), ron_text(&items[0]))]
        }
        Ok(other) => vec![("value".to_string(), ron_text(&other))],
        Err(_) => vec![("value".to_string(), text.trim().to_string())],
    }
}

fn ron_text(value: &ron::Value) -> String {
    use ron::Value;
    match value {
        Value::Seq(items) => format!(
            "[{}]",
            items.iter().map(ron_text).collect::<Vec<_>>().join(", ")
        ),
        Value::Map(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", ron_text(k).trim_matches('"'), ron_text(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Unit => "()".to_string(),
        other => ron::to_string(other).unwrap_or_else(|_| "?".to_string()),
    }
}
