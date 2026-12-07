//! The editor's state, independent of any rendering.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use bevy_ecs::prelude::World;
use image::RgbaImage;
use ymer_core::{AssetSource, EntityName, Time};
use ymer_pak::{LooseFiles, PakArchive};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_scene::{Scene, SceneEntity, TypeRegistry, register_builtin_types};

use super::viewport::{self, Bounds};
use crate::export::{ExportOptions, build_module, export_game, export_pak};
use crate::project::Project;

/// The runner binary `export` looks for next to the editor executable.
pub const RUNNER_NAME: &str = "ymer-runner";

/// A running game: the loaded runtime and the temporary game directory it reads from.
struct Playing {
    runtime: GameRuntime,
    steps: u32,
    // Declared last so the directory outlives the runtime's open pak.
    _dir: tempfile::TempDir,
}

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
    /// The edited scene's engine components as an ECS world, for the viewport.
    /// Module components are left out; the editor does not load the module.
    edit_world: World,
    playing: Option<Playing>,
    module_override: Option<PathBuf>,
    runner_override: Option<PathBuf>,
}

impl EditorState {
    /// Opens the project's start scene from its real files.
    pub fn open(project: Project) -> Result<Self> {
        let path = project.root().join(&project.start_scene);
        let mut scene = Scene::load(&path)
            .with_context(|| format!("could not load the start scene {}", path.display()))?;
        let mut status = "Ready".to_string();
        let edit_world = match edit_world(&mut scene) {
            Ok(world) => world,
            Err(err) => {
                status = format!("Scene view: {err:#}");
                World::new()
            }
        };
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
            status,
            edit_world,
            playing: None,
            module_override: None,
            runner_override: None,
        })
    }

    /// Play and export use this prebuilt module instead of building the
    /// project's cargo package (tests and examples).
    pub fn with_module_override(mut self, module: impl AsRef<Path>) -> Self {
        self.module_override = Some(module.as_ref().to_path_buf());
        self
    }

    /// Export uses this runner instead of `ymer-runner` next to the editor.
    pub fn with_runner(mut self, runner: impl AsRef<Path>) -> Self {
        self.runner_override = Some(runner.as_ref().to_path_buf());
        self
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
        match self.play {
            PlayState::Stopped => self.play(),
            PlayState::Playing => self.stop(),
        }
    }

    /// Builds the game module (or takes the override), writes a temporary game
    /// directory and loads it. Synchronous: the build blocks the caller.
    /// Failures end up in the status text and leave the editor stopped.
    pub fn play(&mut self) {
        if self.play == PlayState::Playing {
            return;
        }
        match self.start_play() {
            Ok(playing) => {
                self.playing = Some(playing);
                self.play = PlayState::Playing;
                self.status = "Game started".to_string();
            }
            Err(err) => self.status = format!("Play failed: {err:#}"),
        }
    }

    fn start_play(&self) -> Result<Playing> {
        let module = match &self.module_override {
            Some(path) => path.clone(),
            None => {
                self.project
                    .game
                    .as_ref()
                    .ok_or_else(|| anyhow!("the project has no game module; add `game` to project.ymer"))?;
                build_module(&self.project)?
            }
        };
        let dir = tempfile::tempdir().context("cannot create a temporary game directory")?;
        let pak = dir.path().join("game.pak");
        export_pak(&self.project, &module, &pak)?;
        let source: Arc<dyn AssetSource> = Arc::new(PakArchive::open(&pak)?);
        let runtime = GameRuntime::load(source)?;
        Ok(Playing { runtime, steps: 0, _dir: dir })
    }

    /// Discards the running game and returns to the edited scene.
    pub fn stop(&mut self) {
        self.playing = None;
        self.play = PlayState::Stopped;
        self.status = "Stopped".to_string();
    }

    /// Advances the running game by `dt` seconds; does nothing when stopped.
    /// A failing system stops the game and reports in the status text.
    pub fn step(&mut self, dt: f32) {
        let Some(playing) = self.playing.as_mut() else { return };
        playing
            .runtime
            .world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(dt.max(0.0)));
        match playing.runtime.step(dt) {
            Ok(()) => playing.steps += 1,
            Err(err) => {
                self.stop();
                self.status = format!("Play stopped: {err:#}");
            }
        }
    }

    /// The running game, while playing.
    pub fn runtime(&self) -> Option<&GameRuntime> {
        self.playing.as_ref().map(|p| &p.runtime)
    }

    /// Steps taken since play started.
    pub fn steps(&self) -> u32 {
        self.playing.as_ref().map_or(0, |p| p.steps)
    }

    /// Exports the game to `<project>/export`. The runner is the override or
    /// `ymer-runner` next to the editor executable.
    pub fn export(&mut self) {
        let runner = self.runner_override.clone().or_else(|| {
            let beside = std::env::current_exe().ok()?.parent()?.join(RUNNER_NAME);
            beside.is_file().then_some(beside)
        });
        let Some(runner) = runner else {
            self.status = "Export needs ymer-runner next to the editor".to_string();
            return;
        };
        let out = self.project.root().join("export");
        let options = ExportOptions { module: self.module_override.clone() };
        self.status = match export_game(&self.project, &runner, &out, &options) {
            Ok(()) => format!("Exported to {}", out.display()),
            Err(err) => format!("Export failed: {err:#}"),
        };
    }

    /// Renders what the viewport shows: the running game while playing, else
    /// the edited scene.
    pub fn render_viewport(&mut self, width: u32, height: u32) -> Result<RgbaImage> {
        let prefix = self.project.textures_dir.clone();
        let bounds = self.view_bounds();
        match self.playing.as_mut() {
            Some(playing) => {
                let source = Arc::clone(playing.runtime.source());
                viewport::render_world(
                    playing.runtime.world_mut(),
                    source.as_ref(),
                    &prefix,
                    bounds,
                    width,
                    height,
                )
            }
            None => {
                let source = LooseFiles::new(self.project.root());
                viewport::render_world(&mut self.edit_world, &source, &prefix, bounds, width, height)
            }
        }
    }

    /// The view fits the edited scene and stays put while playing, so motion shows.
    fn view_bounds(&mut self) -> Option<Bounds> {
        ymer_core::propagate_transforms(&mut self.edit_world);
        viewport::sprite_bounds(&mut self.edit_world)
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
                PlayState::Stopped => "Stopped".to_string(),
                PlayState::Playing => format!("Playing ({} steps)", self.steps()),
            }
        )
    }
}

/// Spawns the scene's engine components into a fresh world. Components from
/// the game module are skipped: they need the module's schema, which only play loads.
fn edit_world(scene: &mut Scene) -> Result<World> {
    let mut registry = TypeRegistry::new();
    register_builtin_types(&mut registry);
    let stash: Vec<_> = scene
        .entities
        .iter_mut()
        .map(|e| std::mem::take(&mut e.dynamic))
        .collect();
    let mut world = World::new();
    let result = scene.spawn_into(&mut world, &registry);
    for (entity, dynamic) in scene.entities.iter_mut().zip(stash) {
        entity.dynamic = dynamic;
    }
    result?;
    Ok(world)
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
