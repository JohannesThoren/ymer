//! The editor's state, independent of any rendering.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, ensure};
use bevy_ecs::prelude::{Entity, World};
use image::RgbaImage;
use ron::value::RawValue;
use ymer_core::{AssetSource, EntityName, GlobalTransform, Sprite, Transform, Vec2};
use ymer_pak::{LooseFiles, PakArchive};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_scene::{Scene, SceneEntity, TypeRegistry, register_builtin_types};
use ymer_script::{ComponentDesc, Description, FieldType, GameModule, Scalar};

use super::code::{self, SystemMatch};
use super::edit::{self, InspectorItem};
use super::viewport::{self, Bounds, Pickable};
use crate::export::{ExportOptions, build_module, export_game_with_scene, export_pak_with_scene};
use crate::project::Project;

/// The runner binary `export` looks for next to the editor executable.
pub const RUNNER_NAME: &str = "ymer-runner";

/// The most undo steps kept.
pub const HISTORY_LIMIT: usize = 200;

const PLAYING_MSG: &str = "Stop the game to edit the scene";

/// Engine components the editor can add to an entity.
const ENGINE_ADDABLE: [&str; 2] = ["Transform", "Sprite"];

/// One undoable change to the scene. Entities are addressed by their file id,
/// which stays valid while list positions shift.
enum Command {
    Edit {
        id: u32,
        component: String,
        dynamic: bool,
        /// `set_field`'s field path, to merge the steps of one drag.
        field: String,
        before: Box<RawValue>,
        after: Box<RawValue>,
    },
    /// Entities inserted at these positions (ascending).
    Insert(Vec<(usize, SceneEntity)>),
    /// Entities removed from these positions (ascending).
    Remove(Vec<(usize, SceneEntity)>),
    /// A component added (`before` is `None`) or removed (`after` is `None`).
    Presence {
        id: u32,
        component: String,
        dynamic: bool,
        before: Option<Box<RawValue>>,
        after: Option<Box<RawValue>>,
    },
}

fn clone_entity(e: &SceneEntity) -> SceneEntity {
    SceneEntity {
        id: e.id,
        parent: e.parent,
        components: e.components.clone(),
        dynamic: e.dynamic.clone(),
    }
}

fn clone_items(items: &[(usize, SceneEntity)]) -> Vec<(usize, SceneEntity)> {
    items.iter().map(|(i, e)| (*i, clone_entity(e))).collect()
}

/// Values compared as RON/JSON data, so formatting differences do not count.
fn same_value(a: &RawValue, b: &RawValue) -> bool {
    match (
        ron::from_str::<ron::Value>(a.get_ron()),
        ron::from_str::<ron::Value>(b.get_ron()),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.get_ron() == b.get_ron(),
    }
}

/// A running game: the loaded runtime and the temporary game directory it reads from.
struct Playing {
    runtime: GameRuntime,
    /// The runtime entity of each scene entity (by scene position), when the
    /// two could be matched at load.
    entities: Option<Vec<Entity>>,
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
    /// Module components are left out; they have no picture.
    edit_world: World,
    /// The `edit_world` entity of each scene entity, by scene position.
    edit_entities: Vec<Entity>,
    undo: Vec<Command>,
    redo: Vec<Command>,
    /// Undo depth at the last save/load; `None` once it is out of reach.
    saved_at: Option<usize>,
    /// The last undo step may still absorb edits of the same field (a drag).
    group_open: bool,
    playing: Option<Playing>,
    module_override: Option<PathBuf>,
    runner_override: Option<PathBuf>,
    /// The game module's components and systems, loaded without playing.
    schema: Option<Description>,
    /// Why the last `reload_module` failed.
    module_error: Option<String>,
}

impl EditorState {
    /// Opens the project's start scene from its real files.
    pub fn open(project: Project) -> Result<Self> {
        let path = project.root().join(&project.start_scene);
        let mut scene = Scene::load(&path)
            .with_context(|| format!("could not load the start scene {}", path.display()))?;
        let mut status = "Ready".to_string();
        let (edit_world, edit_entities) = match edit_world(&mut scene) {
            Ok(built) => built,
            Err(err) => {
                status = format!("Scene view: {err:#}");
                (World::new(), Vec::new())
            }
        };
        let entities = entity_infos(&scene);
        Ok(Self {
            project,
            scene,
            entities,
            selected: None,
            play: PlayState::Stopped,
            status,
            edit_world,
            edit_entities,
            undo: Vec::new(),
            redo: Vec::new(),
            saved_at: Some(0),
            group_open: false,
            playing: None,
            module_override: None,
            runner_override: None,
            schema: None,
            module_error: None,
        })
    }

    /// Uses `schema` as the game module's description (tests, examples)
    /// instead of loading the module.
    pub fn with_module_schema(mut self, schema: Description) -> Self {
        self.schema = Some(schema);
        self.module_error = None;
        self
    }

    /// The game module's components and systems, once loaded by
    /// [`reload_module`](Self::reload_module). `None` before that and after a failure.
    pub fn module_schema(&self) -> Option<&Description> {
        self.schema.as_ref()
    }

    /// Why the module could not be loaded, after a failed reload.
    pub fn module_error(&self) -> Option<&str> {
        self.module_error.as_deref()
    }

    /// Loads the module's description without starting a game: the override if
    /// there is one, otherwise the project's module built with cargo (the build
    /// blocks the caller, like Play). A failure clears the schema, is kept in
    /// [`module_error`](Self::module_error) and shown in the status bar; it never panics.
    pub fn reload_module(&mut self) {
        self.reload(None);
    }

    /// Like [`reload_module`](Self::reload_module), but loads `built`, the
    /// `.wasm` a build just produced, instead of building again. A module
    /// override still takes precedence.
    pub fn reload_module_from(&mut self, built: &Path) {
        self.reload(Some(built));
    }

    fn reload(&mut self, built: Option<&Path>) {
        if self.play == PlayState::Playing {
            self.status = "Stop the game to reload the code".to_string();
            return;
        }
        match self.load_schema(built) {
            Ok(schema) => {
                let plural =
                    |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
                self.status = format!(
                    "Code loaded: {}, {}",
                    plural(schema.components.len(), "component"),
                    plural(schema.systems.len(), "system")
                );
                self.schema = Some(schema);
                self.module_error = None;
            }
            Err(err) => {
                let text = format!("{err:#}");
                self.status = format!("Code: {text}");
                self.schema = None;
                self.module_error = Some(text);
            }
        }
    }

    fn load_schema(&self, built: Option<&Path>) -> Result<Description> {
        let path = match (&self.module_override, built) {
            (Some(path), _) => path.clone(),
            (None, Some(built)) => built.to_path_buf(),
            (None, None) => {
                self.project.game.as_ref().ok_or_else(|| {
                    anyhow!("the project has no game module; add `game` to project.ymer")
                })?;
                build_module(&self.project)?
            }
        };
        let bytes = std::fs::read(&path)
            .with_context(|| format!("cannot read the game module {}", path.display()))?;
        let module = GameModule::load(&bytes)
            .with_context(|| format!("cannot load the game module {}", path.display()))?;
        let schema = module.description().clone();
        check_schema_names(&schema)?;
        Ok(schema)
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

    /// Clears the selection.
    pub fn deselect(&mut self) {
        self.selected = None;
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
                self.project.game.as_ref().ok_or_else(|| {
                    anyhow!("the project has no game module; add `game` to project.ymer")
                })?;
                build_module(&self.project)?
            }
        };
        let dir = tempfile::tempdir().context("cannot create a temporary game directory")?;
        let pak = dir.path().join("game.pak");
        // The edited scene replaces the start scene's file, saved or not.
        let scene_path = self.project.start_scene.clone();
        let scene_text = self.scene.to_ron()?;
        export_pak_with_scene(
            &self.project,
            &module,
            &pak,
            Some((&scene_path, scene_text.into_bytes())),
        )?;
        let source: Arc<dyn AssetSource> = Arc::new(PakArchive::open(&pak)?);
        let runtime = GameRuntime::load(source)?;
        let entities = match_runtime_entities(&runtime, self.scene.entities.len());
        Ok(Playing {
            runtime,
            entities,
            steps: 0,
            _dir: dir,
        })
    }

    /// Discards the running game and returns to the edited scene.
    pub fn stop(&mut self) {
        self.playing = None;
        self.group_open = false;
        self.play = PlayState::Stopped;
        self.status = "Stopped".to_string();
    }

    /// Advances the running game by `dt` seconds; does nothing when stopped.
    /// A failing system stops the game and reports in the status text.
    pub fn step(&mut self, dt: f32) {
        let Some(playing) = self.playing.as_mut() else {
            return;
        };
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
        let options = ExportOptions {
            module: self.module_override.clone(),
        };
        // The edited scene replaces the start scene's file, saved or not, as in Play.
        let scene = match self.scene.to_ron() {
            Ok(text) => (self.project.start_scene.clone(), text.into_bytes()),
            Err(err) => {
                self.status = format!("Export failed: {err:#}");
                return;
            }
        };
        let result = export_game_with_scene(
            &self.project,
            &runner,
            &out,
            &options,
            Some((&scene.0, scene.1)),
        );
        self.status = match result {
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
                viewport::render_world(
                    &mut self.edit_world,
                    &source,
                    &prefix,
                    bounds,
                    width,
                    height,
                )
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

    /// What the inspector shows: the running world's values while playing,
    /// otherwise the edited scene's. Engine components first, then the game
    /// module's, each group in name order. Empty with no selection.
    pub fn inspector_rows(&self) -> Vec<InspectorRow> {
        if self.play == PlayState::Playing {
            return self.live_rows();
        }
        self.scene_rows()
    }

    /// The selected entity's values in the edited scene (not the running game).
    pub fn scene_rows(&self) -> Vec<InspectorRow> {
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
                rows.extend(raw_fields(dynamic, raw.get_ron()));
            }
        }
        rows
    }

    /// The selected entity's values in the running world, in the same shape.
    fn live_rows(&self) -> Vec<InspectorRow> {
        let Some(playing) = &self.playing else {
            return Vec::new();
        };
        let Some(entity) = self
            .selected
            .and_then(|i| playing.entities.as_ref()?.get(i).copied())
        else {
            // The entities could not be matched; the edited values are the best there is.
            return self.scene_rows();
        };
        let world = playing.runtime.world();
        let mut rows = Vec::new();
        for dynamic in [false, true] {
            let mut types: Vec<_> = playing
                .runtime
                .registry()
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

    /// The selected entity as editable items (empty while playing: the
    /// inspector is read-only then).
    pub fn inspector_items(&self) -> Vec<InspectorItem> {
        if self.play == PlayState::Playing {
            return Vec::new();
        }
        let Some(entity) = self.selected.and_then(|i| self.scene.entities.get(i)) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for (name, raw) in &entity.components {
            items.push(InspectorItem::Component {
                name: name.clone(),
                dynamic: false,
            });
            match edit::engine_items(name, raw) {
                Some(fields) => items.extend(fields),
                None => items.extend(raw_fields(false, raw.get_ron()).into_iter().filter_map(
                    |row| match row {
                        InspectorRow::Field { name, value } => {
                            Some(InspectorItem::Static { name, value })
                        }
                        _ => None,
                    },
                )),
            }
        }
        for (name, raw) in &entity.dynamic {
            items.push(InspectorItem::Component {
                name: name.clone(),
                dynamic: true,
            });
            items.extend(edit::dynamic_items(raw));
        }
        items
    }

    // ------------------------------------------------------------ editing

    /// Sets one field of a component of the entity at `entity_index` from text.
    /// `field` is a field name, optionally with an element (`translation.1`);
    /// `Transform` also takes `rotation_euler` (degrees) and `Name` the field
    /// `value`. On error the scene is unchanged and the status bar shows the text.
    pub fn set_field(
        &mut self,
        entity_index: usize,
        component: &str,
        field: &str,
        value: &str,
    ) -> Result<(), String> {
        self.apply_field(entity_index, component, field, value, false)
    }

    /// Like [`set_field`](Self::set_field), but consecutive edits of the same
    /// field (dragging a number) form one undo step until `end_edit_group`.
    pub fn set_field_live(
        &mut self,
        entity_index: usize,
        component: &str,
        field: &str,
        value: &str,
    ) -> Result<(), String> {
        self.apply_field(entity_index, component, field, value, true)
    }

    /// Ends a drag: the next edit starts a new undo step.
    pub fn end_edit_group(&mut self) {
        self.group_open = false;
    }

    fn fail<T>(&mut self, message: impl Into<String>) -> Result<T, String> {
        let message = message.into();
        self.status = message.clone();
        Err(message)
    }

    fn apply_field(
        &mut self,
        entity_index: usize,
        component: &str,
        field: &str,
        value: &str,
        coalesce: bool,
    ) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        let Some(entity) = self.scene.entities.get(entity_index) else {
            return self.fail(format!("there is no entity {entity_index}"));
        };
        let id = entity.id;
        let (dynamic, after) =
            match edit::edited_component(entity, component, field, value, self.schema.as_ref()) {
                Ok(edited) => edited,
                Err(err) => return self.fail(err),
            };
        let map = if dynamic {
            &entity.dynamic
        } else {
            &entity.components
        };
        let before = map[component].clone();
        if same_value(&before, &after) {
            return Ok(());
        }
        let merged = coalesce
            && self.group_open
            && matches!(self.undo.last(), Some(Command::Edit { id: i, component: c, field: f, .. })
                if *i == id && c == component && f == field);
        if merged {
            if let Some(Command::Edit { after: slot, .. }) = self.undo.last_mut() {
                *slot = after.clone();
            }
            self.redo.clear();
        } else {
            self.push(Command::Edit {
                id,
                component: component.to_string(),
                dynamic,
                field: field.to_string(),
                before,
                after: after.clone(),
            });
        }
        self.group_open = coalesce;
        let entity = &mut self.scene.entities[entity_index];
        let map = if dynamic {
            &mut entity.dynamic
        } else {
            &mut entity.components
        };
        map.insert(component.to_string(), after);
        self.refresh();
        Ok(())
    }

    fn push(&mut self, command: Command) {
        self.redo.clear();
        if self.saved_at.is_some_and(|m| m > self.undo.len()) {
            self.saved_at = None;
        }
        self.undo.push(command);
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
            self.saved_at = self.saved_at.and_then(|m| m.checked_sub(1));
        }
    }

    /// Rebuilds everything derived from the scene.
    fn refresh(&mut self) {
        match edit_world(&mut self.scene) {
            Ok((world, entities)) => {
                self.edit_world = world;
                self.edit_entities = entities;
            }
            Err(err) => {
                self.edit_world = World::new();
                self.edit_entities = Vec::new();
                self.status = format!("Scene view: {err:#}");
            }
        }
        self.entities = entity_infos(&self.scene);
        if self.selected.is_some_and(|i| i >= self.entities.len()) {
            self.selected = None;
        }
    }

    fn next_id(&self) -> u32 {
        self.scene
            .entities
            .iter()
            .map(|e| e.id)
            .max()
            .map_or(1, |m| m + 1)
    }

    /// Adds an entity named `Entity <position>` with a default Transform, and selects it.
    pub fn add_entity(&mut self) -> Result<usize, String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        let index = self.scene.entities.len();
        let mut entity = SceneEntity {
            id: self.next_id(),
            parent: None,
            components: Default::default(),
            dynamic: Default::default(),
        };
        let name = RawValue::from_rust(&EntityName(format!("Entity {index}")))
            .map_err(|e| e.to_string())?;
        let transform = RawValue::from_rust(&Transform::IDENTITY).map_err(|e| e.to_string())?;
        entity.components.insert("Name".into(), name);
        entity.components.insert("Transform".into(), transform);
        self.insert_items(vec![(index, entity)]);
        self.selected = Some(index);
        Ok(index)
    }

    /// Copies the entity and its children to the end of the list and selects the copy.
    pub fn duplicate_entity(&mut self, index: usize) -> Result<usize, String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        if index >= self.scene.entities.len() {
            return self.fail(format!("there is no entity {index}"));
        }
        let family = self.subtree(index);
        let start = self.scene.entities.len();
        let first_id = self.next_id();
        let new_id = |old: u32| {
            family
                .iter()
                .position(|i| self.scene.entities[*i].id == old)
                .map(|k| first_id + k as u32)
        };
        let items: Vec<(usize, SceneEntity)> = family
            .iter()
            .enumerate()
            .map(|(k, &i)| {
                let mut copy = clone_entity(&self.scene.entities[i]);
                copy.id = first_id + k as u32;
                if k > 0 {
                    copy.parent = copy.parent.and_then(new_id);
                }
                if k == 0
                    && let Some(name) = entity_name(&copy)
                    && let Ok(raw) = RawValue::from_rust(&EntityName(format!("{name} (copy)")))
                {
                    copy.components.insert("Name".into(), raw);
                }
                (start + k, copy)
            })
            .collect();
        self.insert_items(items);
        self.selected = Some(start);
        Ok(start)
    }

    /// Deletes the entity and its children.
    pub fn delete_entity(&mut self, index: usize) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        if index >= self.scene.entities.len() {
            return self.fail(format!("there is no entity {index}"));
        }
        let mut family = self.subtree(index);
        family.sort_unstable();
        let items: Vec<(usize, SceneEntity)> = family
            .iter()
            .map(|&i| (i, clone_entity(&self.scene.entities[i])))
            .collect();
        self.remove_items(&items);
        self.push(Command::Remove(items));
        self.group_open = false;
        self.refresh();
        self.selected = None;
        Ok(())
    }

    /// The entity at `index` first, then its descendants in list order.
    fn subtree(&self, index: usize) -> Vec<usize> {
        let mut ids = vec![self.scene.entities[index].id];
        let mut family = vec![index];
        for (i, e) in self.scene.entities.iter().enumerate() {
            if i != index && e.parent.is_some_and(|p| ids.contains(&p)) {
                ids.push(e.id);
                family.push(i);
            }
        }
        // A child listed before its parent is found by a second pass.
        loop {
            let before = family.len();
            for (i, e) in self.scene.entities.iter().enumerate() {
                if !family.contains(&i) && e.parent.is_some_and(|p| ids.contains(&p)) {
                    ids.push(e.id);
                    family.push(i);
                }
            }
            if family.len() == before {
                return family;
            }
        }
    }

    fn insert_items(&mut self, items: Vec<(usize, SceneEntity)>) {
        for (i, e) in clone_items(&items) {
            self.scene
                .entities
                .insert(i.min(self.scene.entities.len()), e);
        }
        self.push(Command::Insert(items));
        self.group_open = false;
        self.refresh();
    }

    fn remove_items(&mut self, items: &[(usize, SceneEntity)]) {
        for (i, _) in items.iter().rev() {
            if *i < self.scene.entities.len() {
                self.scene.entities.remove(*i);
            }
        }
    }

    // --------------------------------------------------------- components

    /// The names of the entity's components: engine ones, then the module's.
    pub fn entity_component_names(&self, entity_index: usize) -> Vec<String> {
        self.scene
            .entities
            .get(entity_index)
            .map_or_else(Vec::new, |e| {
                e.components
                    .keys()
                    .chain(e.dynamic.keys())
                    .cloned()
                    .collect()
            })
    }

    /// The module systems that run on the entity (empty without a schema).
    pub fn entity_systems(&self, entity_index: usize) -> Vec<SystemMatch> {
        let names = self.entity_component_names(entity_index);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.schema
            .as_ref()
            .map_or_else(Vec::new, |s| code::systems_for_entity(s, &names))
    }

    /// The module systems that would run on the entity with one more component.
    pub fn entity_systems_nearly(&self, entity_index: usize) -> Vec<SystemMatch> {
        let names = self.entity_component_names(entity_index);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.schema
            .as_ref()
            .map_or_else(Vec::new, |s| code::systems_needing_one(s, &names))
    }

    /// True for a module component that no system reads or writes. False for
    /// engine components and when no schema is loaded.
    pub fn component_is_unused(&self, component: &str) -> bool {
        self.schema.as_ref().is_some_and(|s| {
            s.component_index(component).is_some() && !code::component_is_used(s, component)
        })
    }

    /// The components the entity lacks and could get: `Transform` and `Sprite`,
    /// then the module's, in schema order.
    pub fn addable_components(&self, entity_index: usize) -> Vec<String> {
        let Some(entity) = self.scene.entities.get(entity_index) else {
            return Vec::new();
        };
        let lacks = |name: &str| {
            !entity.components.contains_key(name) && !entity.dynamic.contains_key(name)
        };
        let engine = ENGINE_ADDABLE
            .iter()
            .copied()
            .filter(|n| lacks(n))
            .map(String::from);
        let module = self
            .schema
            .iter()
            .flat_map(|s| s.components.iter())
            .map(|c| c.name.as_str())
            .filter(|n| lacks(n))
            .map(String::from);
        engine.chain(module).collect()
    }

    /// Gives the entity a component: `Transform` and `Sprite` with their engine
    /// defaults, a module component with the default from the module's schema
    /// (load it first with `reload_module`). Undoable.
    pub fn add_component(&mut self, entity_index: usize, name: &str) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        let Some(entity) = self.scene.entities.get(entity_index) else {
            return self.fail(format!("there is no entity {entity_index}"));
        };
        if entity.components.contains_key(name) || entity.dynamic.contains_key(name) {
            let label = self.entities[entity_index].label();
            return self.fail(format!("{label} already has {name}"));
        }
        let id = entity.id;
        let (dynamic, value) = match name {
            "Transform" => (
                false,
                RawValue::from_rust(&Transform::IDENTITY).map_err(|e| e.to_string())?,
            ),
            "Sprite" => (
                false,
                RawValue::from_rust(&Sprite::default()).map_err(|e| e.to_string())?,
            ),
            _ => {
                let Some(schema) = &self.schema else {
                    return self.fail(format!(
                        "cannot add {name}: the game module is not loaded; press Reload code"
                    ));
                };
                let Some(desc) = schema.component_index(name).map(|i| &schema.components[i]) else {
                    return self.fail(format!("the game module has no component named {name}"));
                };
                match default_raw(desc) {
                    Ok(raw) => (true, raw),
                    Err(err) => return self.fail(err),
                }
            }
        };
        self.change_presence(entity_index, id, name, dynamic, None, Some(value));
        let label = self.entities[entity_index].label();
        self.status = format!("Added {name} to {label}");
        Ok(())
    }

    /// Takes a component off the entity. Undoable; the values come back with undo.
    pub fn remove_component(&mut self, entity_index: usize, name: &str) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        let Some(entity) = self.scene.entities.get(entity_index) else {
            return self.fail(format!("there is no entity {entity_index}"));
        };
        let id = entity.id;
        let (dynamic, before) = match (entity.components.get(name), entity.dynamic.get(name)) {
            (Some(raw), _) => (false, raw.clone()),
            (None, Some(raw)) => (true, raw.clone()),
            (None, None) => {
                let label = self.entities[entity_index].label();
                return self.fail(format!("{label} has no component {name}"));
            }
        };
        self.change_presence(entity_index, id, name, dynamic, Some(before), None);
        let label = self.entities[entity_index].label();
        self.status = format!("Removed {name} from {label}");
        Ok(())
    }

    fn change_presence(
        &mut self,
        entity_index: usize,
        id: u32,
        name: &str,
        dynamic: bool,
        before: Option<Box<RawValue>>,
        after: Option<Box<RawValue>>,
    ) {
        let entity = &mut self.scene.entities[entity_index];
        let map = if dynamic {
            &mut entity.dynamic
        } else {
            &mut entity.components
        };
        match &after {
            Some(value) => map.insert(name.to_string(), value.clone()),
            None => map.remove(name),
        };
        self.push(Command::Presence {
            id,
            component: name.to_string(),
            dynamic,
            before,
            after,
        });
        self.group_open = false;
        self.refresh();
    }

    pub fn can_undo(&self) -> bool {
        self.play == PlayState::Stopped && !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.play == PlayState::Stopped && !self.redo.is_empty()
    }

    /// Undo steps currently kept (at most [`HISTORY_LIMIT`]).
    pub fn history_len(&self) -> usize {
        self.undo.len()
    }

    /// Undoes the last change; false when there is nothing to undo (or the game runs).
    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        let command = self.undo.pop().expect("checked above");
        self.group_open = false;
        self.run(&command, false);
        self.redo.push(command);
        true
    }

    /// Redoes the last undone change.
    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        let command = self.redo.pop().expect("checked above");
        self.group_open = false;
        self.run(&command, true);
        self.undo.push(command);
        true
    }

    /// Applies `command` forwards or backwards.
    fn run(&mut self, command: &Command, forward: bool) {
        match command {
            Command::Edit {
                id,
                component,
                dynamic,
                before,
                after,
                ..
            } => {
                let value = if forward { after } else { before }.clone();
                if let Some(entity) = self.scene.entities.iter_mut().find(|e| e.id == *id) {
                    let map = if *dynamic {
                        &mut entity.dynamic
                    } else {
                        &mut entity.components
                    };
                    map.insert(component.clone(), value);
                }
                self.refresh();
            }
            Command::Presence {
                id,
                component,
                dynamic,
                before,
                after,
            } => {
                let value = if forward { after } else { before }.clone();
                if let Some(entity) = self.scene.entities.iter_mut().find(|e| e.id == *id) {
                    let map = if *dynamic {
                        &mut entity.dynamic
                    } else {
                        &mut entity.components
                    };
                    match value {
                        Some(value) => map.insert(component.clone(), value),
                        None => map.remove(component),
                    };
                }
                self.refresh();
            }
            Command::Insert(items) | Command::Remove(items) => {
                let insert = matches!(command, Command::Insert(_)) == forward;
                if insert {
                    for (i, e) in clone_items(items) {
                        self.scene
                            .entities
                            .insert(i.min(self.scene.entities.len()), e);
                    }
                    self.refresh();
                    self.selected = items.first().map(|(i, _)| *i);
                } else {
                    self.remove_items(items);
                    self.refresh();
                    self.selected = None;
                }
            }
        }
    }

    /// True when the scene differs from what was last saved or loaded.
    pub fn is_dirty(&self) -> bool {
        self.saved_at != Some(self.undo.len())
    }

    /// Writes the edited scene to the project's start scene file.
    pub fn save(&mut self) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        let path = self.project.root().join(&self.project.start_scene);
        if let Err(err) = self.scene.save(&path) {
            return self.fail(format!("Save failed: {err:#}"));
        }
        self.saved_at = Some(self.undo.len());
        self.group_open = false;
        self.status = format!("Saved {}", path.display());
        Ok(())
    }

    // ------------------------------------------------------------ viewport

    fn pickables(&mut self) -> Vec<Pickable> {
        ymer_core::propagate_transforms(&mut self.edit_world);
        let mut items = Vec::new();
        for (index, entity) in self.edit_entities.iter().enumerate() {
            let e = self.edit_world.entity(*entity);
            if let (Some(sprite), Some(global)) = (e.get::<Sprite>(), e.get::<GlobalTransform>()) {
                items.push(Pickable {
                    index,
                    size: sprite.size,
                    world: global.0,
                });
            }
        }
        items
    }

    /// The entity whose sprite is under pixel (`x`, `y`) of the `width` x
    /// `height` viewport. Nothing while the game plays.
    pub fn pick_at(&mut self, x: f32, y: f32, width: u32, height: u32) -> Option<usize> {
        if self.play == PlayState::Playing || width == 0 || height == 0 {
            return None;
        }
        let items = self.pickables();
        let bounds = self.view_bounds();
        viewport::pick(
            &items,
            viewport::view_to_world(bounds, width, height, Vec2::new(x, y)),
        )
    }

    /// Where the entity's sprite centre is in the viewport image, in pixels.
    pub fn entity_pixel(&mut self, index: usize, width: u32, height: u32) -> Option<(f32, f32)> {
        let item = self.pickables().into_iter().find(|p| p.index == index)?;
        let bounds = self.view_bounds();
        let c = item.world.w_axis;
        let p = viewport::world_to_view(bounds, width, height, Vec2::new(c.x, c.y));
        Some((p.x, p.y))
    }

    /// The selected sprite's corners in viewport pixels, for the selection frame.
    pub fn selection_outline(&mut self, width: u32, height: u32) -> Option<[(f32, f32); 4]> {
        if self.play == PlayState::Playing {
            return None;
        }
        let selected = self.selected?;
        let item = self.pickables().into_iter().find(|p| p.index == selected)?;
        let bounds = self.view_bounds();
        Some(viewport::sprite_corners(item.size, item.world).map(|c| {
            let p = viewport::world_to_view(bounds, width, height, c);
            (p.x, p.y)
        }))
    }

    /// Text for the status bar.
    pub fn summary(&self) -> String {
        let selection = match self.selected.and_then(|i| self.entities.get(i)) {
            Some(e) => e.label(),
            None => "nothing selected".to_string(),
        };
        format!(
            "{}  |  {} entities{}  |  {}  |  {}",
            self.status,
            self.entities.len(),
            if self.is_dirty() { " *" } else { "" },
            selection,
            match self.play {
                PlayState::Stopped => "Stopped".to_string(),
                PlayState::Playing => format!("Playing ({} steps)", self.steps()),
            }
        )
    }
}

/// Spawns the scene's engine components into a fresh world, and returns the
/// entity of each scene entity by position. Components from the game module
/// are skipped: they need the module's schema, which only play loads.
/// Component and field names end up as keys in scene files and in the
/// inspector's dotted field paths, so they are limited to `[A-Za-z0-9_]`.
fn check_schema_names(schema: &Description) -> Result<()> {
    let valid = |name: &str| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    for component in &schema.components {
        ensure!(
            valid(&component.name),
            "the module's component name {:?} is invalid; use only A-Z, a-z, 0-9 and _",
            component.name
        );
        for field in &component.fields {
            ensure!(
                valid(&field.name),
                "the module's field name {:?} in component {} is invalid; use only A-Z, a-z, 0-9 and _",
                field.name,
                component.name
            );
        }
    }
    Ok(())
}

fn edit_world(scene: &mut Scene) -> Result<(World, Vec<Entity>)> {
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
    let mapping = result?;
    let entities = scene.entities.iter().map(|e| mapping[&e.id]).collect();
    Ok((world, entities))
}

/// A new module component's value: the schema's default, or zeros of the declared types.
fn default_raw(desc: &ComponentDesc) -> Result<Box<RawValue>, String> {
    use serde_json::{Map, Value};
    let zero = |scalar: Scalar| match scalar {
        Scalar::F32 => Value::from(0.0),
        Scalar::I32 | Scalar::U32 => Value::from(0),
        Scalar::Bool => Value::Bool(false),
    };
    let value = match &desc.default {
        Value::Object(_) => desc.default.clone(),
        _ => Value::Object(
            desc.fields
                .iter()
                .map(|f| {
                    let v = match f.ty {
                        FieldType::Scalar(s) => zero(s),
                        FieldType::Array(s, n) => Value::Array(vec![zero(s); n as usize]),
                    };
                    (f.name.clone(), v)
                })
                .collect::<Map<_, _>>(),
        ),
    };
    let text = serde_json::to_string(&value).map_err(|e| e.to_string())?;
    RawValue::from_ron(&text)
        .map(ToOwned::to_owned)
        .map_err(|e| format!("cannot write the default of {}: {e}", desc.name))
}

fn entity_infos(scene: &Scene) -> Vec<EntityInfo> {
    scene
        .entities
        .iter()
        .enumerate()
        .map(|(index, e)| EntityInfo {
            index,
            id: e.id,
            name: entity_name(e),
            parent: e.parent,
        })
        .collect()
}

/// Pairs the scene's entities with the runtime's by spawn order, right after
/// load. `None` when the counts differ (the module spawned something at load).
fn match_runtime_entities(runtime: &GameRuntime, expected: usize) -> Option<Vec<Entity>> {
    let world = runtime.world();
    let mut found: Vec<Entity> = world
        .iter_entities()
        .map(|e| e.id())
        .filter(|e| {
            runtime
                .registry()
                .iter()
                .any(|t| t.read(world, *e).is_some())
        })
        .collect();
    found.sort_by_key(|e| e.to_bits());
    (found.len() == expected).then_some(found)
}

fn raw_fields(dynamic: bool, text: &str) -> Vec<InspectorRow> {
    let fields = if dynamic {
        json_fields(text)
    } else {
        ron_fields(text)
    };
    fields
        .into_iter()
        .map(|(name, value)| InspectorRow::Field { name, value })
        .collect()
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
