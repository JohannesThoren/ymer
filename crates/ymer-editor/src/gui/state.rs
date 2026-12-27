//! The editor's state, independent of any rendering.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, ensure};
use bevy_ecs::prelude::{Entity, World};
use image::RgbaImage;
use ron::value::RawValue;
use ymer_core::{AssetSource, EntityName, GlobalTransform, Sprite, TileLayer, Transform, Ui, Vec2};
use ymer_mod::ModPack;
use ymer_pak::PakArchive;
use ymer_render_soft::TextureFilter as SoftFilter;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::game_ui::{anchor_of, parse_ui_file_anchored};
use ymer_runtime::manifest::{GameManifest, TextureFilter};
use ymer_runtime::presentation::ui_font_bytes;
use ymer_runtime::runner::apply_mods_packs;
use ymer_scene::{Scene, SceneEntity, TypeRegistry, register_builtin_types};
use ymer_script::{ComponentDesc, Description, FieldType, GameModule, Scalar};

use super::code::{self, GAME_PREFIX, SystemMatch};
use super::edit::{self, InspectorItem};
use super::files::{self, GameFiles, ProjectFiles};
use super::live::{self, LiveFilter, LiveList};
use super::play::{self, PlayInput};
use super::preview::{self, ImagePreview, Page, Preview, UiPreview};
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
    /// The UI frame, pointer, held keys and viewport size the game gets.
    input: PlayInput,
    /// Every texture in the game, as the runner loads them: read once, since the
    /// game's files do not change while it runs.
    textures: Vec<(String, RgbaImage)>,
    /// `step` does nothing while paused; `step_once` still advances a frame.
    paused: bool,
    /// The running entity the live view shows (E-26), and its label when it
    /// was selected, for when it has despawned since.
    selected: Option<(Entity, String)>,
    /// The live list's search box, component filter and page.
    filter: LiveFilter,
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
    /// The open scene's file, relative to the project root.
    scene_path: String,
    scene: Scene,
    files: ProjectFiles,
    /// A UI file or an image shown instead of the scene.
    preview: Option<Preview>,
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
    /// The description of each mod module in the project's `mods/`, by mod id
    /// (plain names, as the module declares them), or why it could not be loaded.
    mod_schemas: BTreeMap<String, Result<Description, String>>,
}

impl EditorState {
    /// Opens the project's start scene from its real files.
    pub fn open(project: Project) -> Result<Self> {
        let scene_path = project.start_scene.clone();
        let path = project.root().join(&scene_path);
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
            files: ProjectFiles::scan(&project),
            preview: None,
            project,
            scene_path,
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
            mod_schemas: BTreeMap::new(),
        })
    }

    // ------------------------------------------------------ project files

    /// The project's scenes, UI files, images and mods, as of the last
    /// [`refresh_files`](Self::refresh_files).
    pub fn files(&self) -> &ProjectFiles {
        &self.files
    }

    /// Reads the project's directories again.
    pub fn refresh_files(&mut self) {
        self.files = ProjectFiles::scan(&self.project);
    }

    /// The open scene's file, relative to the project root.
    pub fn scene_path(&self) -> &str {
        &self.scene_path
    }

    /// Opens another scene of the project; the undo history starts afresh. Refused
    /// while a game plays or the open scene has unsaved changes.
    pub fn open_scene(&mut self, path: &str) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail("Stop the game to open another scene");
        }
        if path == self.scene_path {
            self.preview = None;
            return Ok(());
        }
        if self.is_dirty() {
            return self.fail(format!(
                "{} has unsaved changes; save (Ctrl+S) or undo them first",
                self.scene_path
            ));
        }
        let mut scene = match Scene::load(self.project.root().join(path)) {
            Ok(scene) => scene,
            Err(err) => return self.fail(format!("Cannot open {path}: {err:#}")),
        };
        // `refresh` reports a scene that loads but cannot be shown.
        self.status = format!("Opened {path}");
        std::mem::swap(&mut self.scene, &mut scene);
        self.scene_path = path.to_string();
        self.preview = None;
        self.selected = None;
        self.undo.clear();
        self.redo.clear();
        self.saved_at = Some(0);
        self.group_open = false;
        self.refresh();
        Ok(())
    }

    /// The UI file or image shown instead of the scene.
    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    /// Back to the scene.
    pub fn close_preview(&mut self) {
        self.preview = None;
    }

    /// Shows a `.ui` file as the game draws it, with its nodes in the hierarchy
    /// panel. A file that does not parse is an error and changes nothing else.
    pub fn open_ui(&mut self, path: &str) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail("Stop the game to look at a UI file");
        }
        let platform = files::platform_of(path);
        let source = GameFiles::for_platform(&self.project, platform);
        let read = || {
            let bytes = GameFiles::new(&self.project)
                .read(path)
                .map_err(|e| e.to_string())?;
            let manifest = self.manifest();
            let font = ui_font_bytes(&manifest, source.as_ref());
            let window = (manifest.window.width, manifest.window.height);
            UiPreview::read(path, &bytes, platform, window, &font)
        };
        match read() {
            Ok(ui) => {
                self.status = format!("{path}: {} nodes", ui.nodes.len());
                self.selected = None;
                self.preview = Some(Preview::Ui(ui));
                Ok(())
            }
            Err(err) => self.fail(format!("Cannot open {path}: {err}")),
        }
    }

    /// Shows an image of the project.
    pub fn open_image(&mut self, path: &str) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail("Stop the game to look at an image");
        }
        let image = GameFiles::new(&self.project)
            .read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| image::load_from_memory(&bytes).map_err(|e| e.to_string()));
        match image {
            Ok(image) => {
                self.status = path.to_string();
                self.selected = None;
                self.preview = Some(Preview::Image(ImagePreview {
                    path: path.to_string(),
                    image: image.to_rgba8(),
                }));
                Ok(())
            }
            Err(err) => self.fail(format!("Cannot open {path}: {err}")),
        }
    }

    /// Selects a node of the shown UI file (`None`: none).
    pub fn select_ui_node(&mut self, index: Option<usize>) {
        if let Some(Preview::Ui(ui)) = &mut self.preview {
            ui.selected = index.filter(|i| *i < ui.nodes.len());
        }
    }

    /// The topmost node of the shown UI file under a viewport pixel.
    pub fn pick_ui_node(&self, x: f32, y: f32, width: u32, height: u32) -> Option<usize> {
        match &self.preview {
            Some(Preview::Ui(ui)) => ui.node_at(ymer_ui::Vec2::new(x, y), width, height),
            _ => None,
        }
    }

    /// What the viewport shows, for the tag in its corner.
    pub fn view_tag(&self) -> String {
        let screens = |pages: &[Page]| match pages {
            [upper, lower] => format!(
                "3DS: upper screen {} x {}, lower {} x {}",
                upper.pixels.0, upper.pixels.1, lower.pixels.0, lower.pixels.1
            ),
            [page] => format!("window {} x {}", page.pixels.0, page.pixels.1),
            _ => String::new(),
        };
        match &self.preview {
            Some(Preview::Ui(ui)) => format!("UI, {}", screens(&ui.pages)),
            Some(Preview::Image(image)) => {
                format!("Image, {} x {}", image.image.width(), image.image.height())
            }
            None => match self.selected_ui() {
                Some(ui) if ui.source.is_empty() => {
                    "Scene: this screen is drawn by the game module, press Play".to_string()
                }
                _ => "Scene".to_string(),
            },
        }
    }

    /// `game.ron` as Play and export write it; a broken template gives the defaults
    /// (Play reports it).
    fn manifest(&self) -> GameManifest {
        self.project
            .export_manifest()
            .unwrap_or_else(|_| self.project.game_manifest())
    }

    /// The selected entity's `Ui` component.
    fn selected_ui(&self) -> Option<Ui> {
        let entity = *self.edit_entities.get(self.selected?)?;
        self.edit_world.get::<Ui>(entity).cloned()
    }

    /// The scene's screens as the viewport shows them: the selected entity's (also
    /// a hidden one), otherwise every visible one, lowest layer first. A file that
    /// cannot be read is left out; opening it from the Project panel tells why.
    fn scene_pages(&self, source: &dyn AssetSource, window: (u32, u32)) -> Vec<Page> {
        let mut screens: Vec<Ui> = match self.selected_ui() {
            Some(ui) => vec![ui],
            None => self
                .edit_entities
                .iter()
                .filter_map(|e| self.edit_world.get::<Ui>(*e))
                .filter(|ui| ui.visible)
                .cloned()
                .collect(),
        };
        screens.sort_by_key(|ui| ui.layer);
        let nodes: Vec<ymer_ui::Node> = screens
            .iter()
            .filter(|ui| !ui.source.is_empty())
            .filter_map(|ui| {
                let bytes = source.read(&ui.source).ok()?;
                parse_ui_file_anchored(&bytes, anchor_of(ui.anchor)).ok()
            })
            .flat_map(|root| root.children)
            .collect();
        if nodes.is_empty() {
            return Vec::new();
        }
        preview::pages(files::platform_of(&self.scene_path), window, nodes)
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
        self.refresh_files();
        self.mod_schemas = scan_mods(self.project.root());
        let mods = self.mods_note();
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
        self.status.push_str(&mods);
    }

    /// The mod part of the status text after a reload: how many mods loaded
    /// and `; mod <id>: <error>` for each that did not.
    fn mods_note(&self) -> String {
        let loaded = self.mod_schemas.values().filter(|r| r.is_ok()).count();
        let mut note = String::new();
        if loaded > 0 {
            note.push_str(&format!(
                "; {loaded} mod{}",
                if loaded == 1 { "" } else { "s" }
            ));
        }
        for error in self.mod_errors() {
            note.push_str("; ");
            note.push_str(error.lines().next().unwrap_or(""));
        }
        note
    }

    /// Loads the description of every mod with a module in the project's `mods/`
    /// (folders and `.pak` files), without touching the game's. Mods are prebuilt:
    /// the wasm is read from the mod, nothing is built. Errors are kept per mod
    /// (see [`mod_errors`](Self::mod_errors)) and shown in the status bar.
    pub fn reload_mods(&mut self) {
        if self.play == PlayState::Playing {
            self.status = "Stop the game to reload the code".to_string();
            return;
        }
        self.refresh_files();
        self.mod_schemas = scan_mods(self.project.root());
        let loaded = self.mod_schemas.values().filter(|r| r.is_ok()).count();
        self.status = format!("Mods loaded: {loaded} of {}", self.mod_schemas.len());
        let errors = self.mod_errors();
        for error in errors {
            self.status.push_str("; ");
            self.status.push_str(error.lines().next().unwrap_or(""));
        }
    }

    /// The description of each mod module found by the last reload, by mod id in
    /// id order (the order the mods' systems run in). Names are plain, as the
    /// module declares them; on a scene they are `<mod-id>/<Name>` and `game:<Name>`
    /// is the game's component. A mod that failed is `Err` with the reason.
    pub fn mod_schemas(&self) -> &BTreeMap<String, Result<Description, String>> {
        &self.mod_schemas
    }

    /// `mod <id>: <error>` for each mod that failed to load, in id order.
    pub fn mod_errors(&self) -> Vec<String> {
        self.mod_schemas
            .iter()
            .filter_map(|(id, r)| r.as_ref().err().map(|e| format!("mod {id}: {e}")))
            .collect()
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

    /// Like [`with_module_override`](Self::with_module_override), on an open state.
    pub fn set_module_override(&mut self, module: impl AsRef<Path>) {
        self.module_override = Some(module.as_ref().to_path_buf());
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
    /// While playing, the live view selects its running entity too.
    pub fn select(&mut self, index: usize) {
        if index < self.entities.len() {
            self.selected = Some(index);
            if let Some(playing) = self.playing.as_mut() {
                playing.select_scene_entity(index);
            }
        }
    }

    /// Clears the selection (the live view's too while playing).
    pub fn deselect(&mut self) {
        self.selected = None;
        if let Some(playing) = self.playing.as_mut() {
            playing.selected = None;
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
                self.preview = None;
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
        // The edited scene replaces its own file, saved or not. The game still
        // starts in the project's start scene, whichever scene is open.
        let scene_path = self.scene_path.clone();
        let scene_text = self.scene.to_ron()?;
        export_pak_with_scene(
            &self.project,
            &module,
            &pak,
            Some((&scene_path, scene_text.into_bytes())),
        )?;
        let base: Arc<dyn AssetSource> = Arc::new(PakArchive::open(&pak)?);
        // As `ymer-runner` does next to its executable: the project's `mods/`
        // (folders and `.pak`) over the game's files, their modules loaded too.
        // Saves and mod choices stay in memory; Play never writes the project.
        let (source, packs) = apply_mods_packs(base, self.project.root(), false)?;
        let runtime = GameRuntime::load_with_mods(source, &packs)?;
        let is_start = scene_path == self.project.start_scene;
        let entities = is_start
            .then(|| match_runtime_entities(&runtime, self.scene.entities.len()))
            .flatten();
        let input = PlayInput::new(&runtime)?;
        let source = runtime.source();
        let textures = viewport::read_textures(source.as_ref(), source.list("", "png"));
        let mut playing = Playing {
            textures,
            runtime,
            entities,
            steps: 0,
            input,
            paused: false,
            selected: None,
            filter: LiveFilter::default(),
            _dir: dir,
        };
        // The scene's selection carries over to its running entity.
        if let Some(index) = self.selected {
            playing.select_scene_entity(index);
        }
        Ok(playing)
    }

    /// Discards the running game and returns to the edited scene.
    pub fn stop(&mut self) {
        self.playing = None;
        self.group_open = false;
        self.play = PlayState::Stopped;
        self.status = "Stopped".to_string();
    }

    /// Advances the running game by `dt` seconds; does nothing when stopped or
    /// paused. A failing system stops the game and reports in the status text.
    pub fn step(&mut self, dt: f32) {
        if self.playing.as_ref().is_some_and(|p| !p.paused) {
            self.step_once(dt);
        }
    }

    /// Advances the running game by exactly one frame of `dt` seconds, paused or
    /// not (the Step button). Held keys stay held; a press lasts this one frame.
    pub fn step_once(&mut self, dt: f32) {
        let Some(playing) = self.playing.as_mut() else {
            return;
        };
        playing.input.before_step(&mut playing.runtime);
        let result = playing.runtime.step(dt);
        // As in the runner's frame: one-shot presses and releases last one frame.
        playing
            .runtime
            .world_mut()
            .resource_mut::<ymer_core::Input>()
            .end_frame();
        match result {
            Ok(()) => playing.steps += 1,
            Err(err) => {
                self.stop();
                self.status = format!("Play stopped: {err:#}");
            }
        }
    }

    /// A key went down (`pressed`) or up, named like `KeyboardEvent.code`
    /// (`KeyD`, `ArrowLeft`). Reaches the running game's `Input`; ignored when stopped.
    pub fn game_key(&mut self, code: &str, pressed: bool) {
        if let Some(playing) = self.playing.as_mut() {
            playing.input.key(&mut playing.runtime, code, pressed);
        }
    }

    /// The pointer moved to `pixel` in the viewport (physical pixels, origin top
    /// left), or off it (`None`). Reaches the running game's `Input` and UI.
    pub fn game_pointer(&mut self, pixel: Option<Vec2>) {
        if let Some(playing) = self.playing.as_mut() {
            playing.input.pointer(&mut playing.runtime, pixel);
        }
    }

    /// The left mouse button went down or up. A press reaches the running game
    /// only with the pointer over the viewport; the release of such a press always does.
    pub fn game_button(&mut self, pressed: bool) {
        if let Some(playing) = self.playing.as_mut() {
            playing.input.button(&mut playing.runtime, pressed);
        }
    }

    /// Typed characters for the running game (its UI's text fields read them).
    pub fn game_text(&mut self, text: &str) {
        if let Some(playing) = self.playing.as_mut() {
            playing.input.text(&mut playing.runtime, text);
        }
    }

    /// Releases every key and mouse button the running game holds, as when the
    /// window loses the focus and will not report the releases.
    pub fn release_game_input(&mut self) {
        if let Some(playing) = self.playing.as_mut() {
            playing.input.release_all(&mut playing.runtime);
        }
    }

    /// The viewport's size in physical pixels: the running game's screen, and
    /// what its UI is fitted to. Drawing the viewport sets it too.
    pub fn set_play_view(&mut self, width: u32, height: u32) {
        if let Some(playing) = self.playing.as_mut() {
            playing.input.set_view(width, height);
        }
    }

    /// The running game, while playing.
    pub fn runtime(&self) -> Option<&GameRuntime> {
        self.playing.as_ref().map(|p| &p.runtime)
    }

    /// The running game, mutable (tests, launch arguments before the first step).
    /// Changes reach only the run, never the edited scene.
    pub fn runtime_mut(&mut self) -> Option<&mut GameRuntime> {
        self.playing.as_mut().map(|p| &mut p.runtime)
    }

    // ------------------------------------------------- live view (E-26)

    /// Stops stepping the running game; the viewport still draws it.
    pub fn pause(&mut self) {
        if let Some(playing) = self.playing.as_mut() {
            playing.paused = true;
            // A click held into the pause is let go, as the game will not see it.
            playing.input.set_paused(true, &mut playing.runtime);
        }
    }

    /// Lets the running game step again.
    pub fn resume(&mut self) {
        if let Some(playing) = self.playing.as_mut() {
            playing.paused = false;
            playing.input.set_paused(false, &mut playing.runtime);
        }
    }

    pub fn toggle_pause(&mut self) {
        if self.is_paused() {
            self.resume();
        } else {
            self.pause();
        }
    }

    /// True while a game plays and is paused.
    pub fn is_paused(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| p.paused)
    }

    /// The page of the running world's entities that passes the live filters;
    /// empty when stopped.
    pub fn live_list(&self) -> LiveList {
        let Some(playing) = self.playing.as_ref() else {
            return LiveList::default();
        };
        live::live_list(
            playing.runtime.world(),
            playing.runtime.registry(),
            &playing.filter,
        )
    }

    /// The live list's filters and page.
    pub fn live_filter(&self) -> Option<&LiveFilter> {
        self.playing.as_ref().map(|p| &p.filter)
    }

    /// The live list's search box: part of a label or id. Back to the first page.
    pub fn set_live_search(&mut self, text: &str) {
        if let Some(playing) = self.playing.as_mut() {
            playing.filter.search = text.to_string();
            playing.filter.page = 0;
        }
    }

    /// The live list's component filter: part of a component name. Back to the first page.
    pub fn set_live_component(&mut self, text: &str) {
        if let Some(playing) = self.playing.as_mut() {
            playing.filter.component = text.to_string();
            playing.filter.page = 0;
        }
    }

    /// Shows page `page` (from 0) of the live list; past the end shows the last.
    pub fn live_page(&mut self, page: usize) {
        if let Some(playing) = self.playing.as_mut() {
            playing.filter.page = page;
        }
        // Clamp, so Next past the end and then Previous moves at once.
        let list = self.live_list();
        if let Some(playing) = self.playing.as_mut() {
            playing.filter.page = list.first / live::LIVE_PAGE;
        }
    }

    /// Selects a running entity for the live inspector.
    pub fn select_live(&mut self, entity: Entity) {
        if let Some(playing) = self.playing.as_mut() {
            let label = live::label_of(playing.runtime.world(), entity)
                .unwrap_or_else(|| format!("Entity {}", entity.index_u32()));
            playing.selected = Some((entity, label));
        }
    }

    /// The running entity the live inspector shows (it may have despawned).
    pub fn live_selected(&self) -> Option<Entity> {
        self.playing.as_ref()?.selected.as_ref().map(|(e, _)| *e)
    }

    /// True when the live selection no longer exists in the running world.
    pub fn live_selection_despawned(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| {
            p.selected
                .as_ref()
                .is_some_and(|(e, _)| p.runtime.world().get_entity(*e).is_err())
        })
    }

    /// The live inspector's title: the entity's label, or the label it had and
    /// "(despawned)" once it is gone.
    pub fn live_title(&self) -> Option<String> {
        let playing = self.playing.as_ref()?;
        let (entity, label) = playing.selected.as_ref()?;
        Some(match live::label_of(playing.runtime.world(), *entity) {
            Some(label) => label,
            None => format!("{label} (despawned)"),
        })
    }

    /// The scene entity (by position) the live selection came from, if any.
    pub fn live_scene_index(&self) -> Option<usize> {
        let playing = self.playing.as_ref()?;
        let (entity, _) = playing.selected.as_ref()?;
        playing.entities.as_ref()?.iter().position(|e| e == entity)
    }

    /// The running entity whose sprite is under pixel (`x`, `y`) of the
    /// `width` x `height` viewport, seen through the game's camera as the
    /// viewport draws it. The nearest sprite (largest z) wins.
    pub fn pick_live_at(&mut self, x: f32, y: f32, width: u32, height: u32) -> Option<Entity> {
        if width == 0 || height == 0 {
            return None;
        }
        let bounds = self.view_bounds();
        let playing = self.playing.as_mut()?;
        let world = playing.runtime.world_mut();
        ymer_core::propagate_transforms(world);
        let view_proj = live::game_view_proj(world, bounds, width, height);
        let point = live::unproject(view_proj, width, height, Vec2::new(x, y))?;
        let (items, entities) = live::pickables(world);
        viewport::pick(&items, point).map(|i| entities[i])
    }

    /// True when the pointer is over the running game's own UI (its last UI frame).
    pub fn pointer_over_game_ui(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| {
            p.runtime
                .world()
                .get_resource::<ymer_runtime::doc_host::DocumentFocus>()
                .is_some_and(|f| f.pointer_over)
        })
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
        // The edited scene replaces its own file, saved or not, as in Play.
        let scene = match self.scene.to_ron() {
            Ok(text) => (self.scene_path.clone(), text.into_bytes()),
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

    /// Renders what the viewport shows: the running game while playing (through
    /// its camera when it has one), else the edited scene.
    pub fn render_viewport(&mut self, width: u32, height: u32) -> Result<RgbaImage> {
        let bounds = self.view_bounds();
        match self.playing.as_mut() {
            Some(playing) => {
                // As the runner's window: the game's clear colour, the world
                // through its own camera, then its UI fitted to the viewport.
                playing.input.set_view(width, height);
                let manifest = playing.runtime.manifest();
                let filter = match manifest.texture_filter {
                    TextureFilter::Linear => SoftFilter::Linear,
                    TextureFilter::Nearest => SoftFilter::Nearest,
                };
                let clear = manifest.clear_color;
                let document = playing.runtime.ui_document();
                let scale = play::ui_scale(&playing.runtime, width, height);
                let look = viewport::GameLook {
                    clear,
                    filter: Some(filter),
                    ui: playing.input.ui_look(document.as_ref(), scale),
                    pages: None,
                    textures: viewport::Textures::Loaded(&playing.textures),
                };
                viewport::render_frame(
                    playing.runtime.world_mut(),
                    viewport::ViewMode::GameCamera(bounds),
                    width,
                    height,
                    &look,
                )
            }
            None => {
                let platform = files::platform_of(
                    self.preview
                        .as_ref()
                        .map_or(self.scene_path.as_str(), Preview::path),
                );
                let source = GameFiles::for_platform(&self.project, platform);
                let manifest = self.manifest();
                let window = (manifest.window.width, manifest.window.height);
                let scene_pages;
                let mut no_world = World::new();
                let (world, bounds, pages) = match &self.preview {
                    Some(Preview::Image(image)) => {
                        return Ok(preview::draw_image(&image.image, width, height));
                    }
                    Some(Preview::Ui(ui)) => (&mut no_world, None, &ui.pages),
                    None => {
                        scene_pages = self.scene_pages(source.as_ref(), window);
                        (&mut self.edit_world, bounds, &scene_pages)
                    }
                };
                let font = if pages.is_empty() {
                    Vec::new()
                } else {
                    ui_font_bytes(&manifest, source.as_ref())
                };
                let look = viewport::GameLook {
                    clear: viewport::CLEAR,
                    filter: None,
                    ui: None,
                    pages: (!pages.is_empty()).then_some(viewport::PagesLook {
                        pages,
                        font: &font,
                        backdrop: bounds.is_none().then_some(manifest.clear_color),
                    }),
                    textures: viewport::Textures::Used(source.as_ref()),
                };
                viewport::render_frame(world, viewport::ViewMode::Fit(bounds), width, height, &look)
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

    /// The live selection's current values in the running world, in the same
    /// shape; empty once it has despawned. Only this entity is read.
    fn live_rows(&self) -> Vec<InspectorRow> {
        let Some(playing) = &self.playing else {
            return Vec::new();
        };
        match &playing.selected {
            Some((entity, _)) => {
                live::entity_rows(playing.runtime.world(), playing.runtime.registry(), *entity)
            }
            // A scene entity that could not be matched: the edited values are the best there is.
            None if self.selected.is_some() && playing.entities.is_none() => self.scene_rows(),
            None => Vec::new(),
        }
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
        let (dynamic, after) = match edit::edited_component(
            entity,
            component,
            field,
            value,
            self.component_desc(component),
        ) {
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

    /// The module systems that run on the entity: the game's, then each mod's in
    /// mod-id order (empty without any loaded module).
    pub fn entity_systems(&self, entity_index: usize) -> Vec<SystemMatch> {
        let names = self.entity_component_names(entity_index);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut systems = self
            .schema
            .as_ref()
            .map_or_else(Vec::new, |s| code::systems_for_entity(s, &names));
        for (id, loaded) in &self.mod_schemas {
            if let Ok(desc) = loaded {
                systems.extend(code::systems_for_mod(
                    id,
                    desc,
                    self.schema.as_ref(),
                    &names,
                ));
            }
        }
        systems
    }

    /// The module systems that would run on the entity with one more component.
    pub fn entity_systems_nearly(&self, entity_index: usize) -> Vec<SystemMatch> {
        let names = self.entity_component_names(entity_index);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut systems = self
            .schema
            .as_ref()
            .map_or_else(Vec::new, |s| code::systems_needing_one(s, &names));
        for (id, loaded) in &self.mod_schemas {
            if let Ok(desc) = loaded {
                systems.extend(code::mod_systems_needing_one(
                    id,
                    desc,
                    self.schema.as_ref(),
                    &names,
                ));
            }
        }
        systems
    }

    /// True for a module component (the game's, or a mod's as `<mod-id>/<Name>`)
    /// that no system of its module reads or writes. False for engine components
    /// and when the module is not loaded.
    pub fn component_is_unused(&self, component: &str) -> bool {
        if let Some((id, plain)) = component.split_once('/') {
            return match self.mod_schemas.get(id) {
                Some(Ok(desc)) => {
                    desc.component_index(plain).is_some() && !code::component_is_used(desc, plain)
                }
                _ => false,
            };
        }
        self.schema.as_ref().is_some_and(|s| {
            s.component_index(component).is_some() && !code::component_is_used(s, component)
        })
    }

    /// The declaration of a module component by its name on an entity (the game's
    /// `Name`, a mod's `<mod-id>/<Name>`) and what to call its module in messages.
    fn component_desc(&self, name: &str) -> Option<(&ComponentDesc, String)> {
        match name.split_once('/') {
            Some((id, plain)) => {
                let Some(Ok(desc)) = self.mod_schemas.get(id) else {
                    return None;
                };
                if plain.starts_with(GAME_PREFIX) {
                    return None;
                }
                desc.component_index(plain)
                    .map(|i| (&desc.components[i], format!("mod {id}")))
            }
            None => self.schema.as_ref().and_then(|s| {
                s.component_index(name)
                    .map(|i| (&s.components[i], "the game module".to_string()))
            }),
        }
    }

    /// The components the entity lacks and could get: `Transform` and `Sprite`,
    /// then the game module's in schema order, then each mod's as `<mod-id>/<Name>`
    /// in mod-id order.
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
            .map(|c| c.name.clone())
            .filter(|n| lacks(n));
        let mods = self
            .mod_schemas
            .iter()
            .filter_map(|(id, loaded)| Some((id, loaded.as_ref().ok()?)))
            .flat_map(|(id, desc)| {
                desc.components
                    .iter()
                    .filter(|c| !c.name.starts_with(GAME_PREFIX))
                    .map(move |c| format!("{id}/{}", c.name))
            })
            .filter(|n| lacks(n));
        engine.chain(module).chain(mods).collect()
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
        let made = match name {
            "Transform" => RawValue::from_rust(&Transform::IDENTITY)
                .map(|v| (false, v))
                .map_err(|e| e.to_string()),
            "Sprite" => RawValue::from_rust(&Sprite::default())
                .map(|v| (false, v))
                .map_err(|e| e.to_string()),
            _ => self.module_component_default(name).map(|v| (true, v)),
        };
        let (dynamic, value) = match made {
            Ok(made) => made,
            Err(err) => return self.fail(err),
        };
        self.change_presence(entity_index, id, name, dynamic, None, Some(value));
        let label = self.entities[entity_index].label();
        self.status = format!("Added {name} to {label}");
        Ok(())
    }

    /// A new module component's value from the schema of its module: the game's
    /// for a plain name, the mod's for `<mod-id>/<Name>`.
    fn module_component_default(&self, name: &str) -> Result<Box<RawValue>, String> {
        let first_line = |e: &str| e.lines().next().unwrap_or("").to_string();
        if let Some((id, plain)) = name.split_once('/') {
            match self.mod_schemas.get(id) {
                None => {
                    return Err(format!(
                        "cannot add {name}: no mod {id} is loaded; press Reload code"
                    ));
                }
                Some(Err(err)) => {
                    return Err(format!("cannot add {name}: mod {id}: {}", first_line(err)));
                }
                Some(Ok(_)) => {}
            }
            return match self.component_desc(name) {
                Some((component, _)) => default_raw(component),
                None => Err(format!("mod {id} has no component named {plain}")),
            };
        }
        let Some(schema) = &self.schema else {
            return Err(format!(
                "cannot add {name}: the game module is not loaded; press Reload code"
            ));
        };
        match schema.component_index(name) {
            Some(i) => default_raw(&schema.components[i]),
            None => Err(format!("the game module has no component named {name}")),
        }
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

    /// Writes the edited scene to its file.
    pub fn save(&mut self) -> Result<(), String> {
        if self.play == PlayState::Playing {
            return self.fail(PLAYING_MSG);
        }
        let path = self.project.root().join(&self.scene_path);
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
            let size = viewport::flat_size(e.get::<Sprite>(), e.get::<TileLayer>());
            if let (Some(size), Some(global)) = (size, e.get::<GlobalTransform>()) {
                items.push(Pickable {
                    index,
                    size,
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
    /// While playing, the live selection's sprite seen through the game's camera.
    pub fn selection_outline(&mut self, width: u32, height: u32) -> Option<[(f32, f32); 4]> {
        if self.play == PlayState::Playing {
            return self.live_outline(width, height);
        }
        match &self.preview {
            Some(Preview::Ui(ui)) => {
                let r = ui.node_rect(ui.selected?, width, height)?;
                return Some([
                    (r.x, r.y),
                    (r.right(), r.y),
                    (r.right(), r.bottom()),
                    (r.x, r.bottom()),
                ]);
            }
            Some(Preview::Image(_)) => return None,
            None => {}
        }
        let selected = self.selected?;
        let item = self.pickables().into_iter().find(|p| p.index == selected)?;
        let bounds = self.view_bounds();
        Some(viewport::sprite_corners(item.size, item.world).map(|c| {
            let p = viewport::world_to_view(bounds, width, height, c);
            (p.x, p.y)
        }))
    }

    fn live_outline(&mut self, width: u32, height: u32) -> Option<[(f32, f32); 4]> {
        if width == 0 || height == 0 {
            return None;
        }
        let bounds = self.view_bounds();
        let playing = self.playing.as_mut()?;
        let (entity, _) = playing.selected.as_ref()?;
        let entity = *entity;
        let world = playing.runtime.world_mut();
        ymer_core::propagate_transforms(world);
        let e = world.get_entity(entity).ok()?;
        let (size, global) = (
            viewport::flat_size(e.get::<Sprite>(), e.get::<TileLayer>())?,
            e.get::<GlobalTransform>()?.0,
        );
        let view_proj = live::game_view_proj(world, bounds, width, height);
        let z = global.w_axis.z;
        Some(viewport::sprite_corners(size, global).map(|c| {
            let p = live::project(view_proj, width, height, ymer_core::Vec3::new(c.x, c.y, z));
            (p.x, p.y)
        }))
    }

    /// Text for the status bar.
    pub fn summary(&self) -> String {
        let selection = match self.selected.and_then(|i| self.entities.get(i)) {
            _ if self.playing.is_some() => self
                .live_title()
                .unwrap_or_else(|| "nothing selected".to_string()),
            Some(e) => e.label(),
            None => "nothing selected".to_string(),
        };
        format!(
            "{}  |  {}: {} entities{}  |  {}  |  {}",
            self.status,
            self.scene_path,
            self.entities.len(),
            if self.is_dirty() { " *" } else { "" },
            selection,
            match self.play {
                PlayState::Stopped => "Stopped".to_string(),
                PlayState::Playing if self.is_paused() =>
                    format!("Paused ({} steps)", self.steps()),
                PlayState::Playing => format!("Playing ({} steps)", self.steps()),
            }
        )
    }
}

impl Playing {
    /// Selects the running entity of the scene entity at `index`, when the two
    /// were matched at load.
    fn select_scene_entity(&mut self, index: usize) {
        let Some(entity) = self.entities.as_ref().and_then(|e| e.get(index).copied()) else {
            return;
        };
        let label = live::label_of(self.runtime.world(), entity)
            .unwrap_or_else(|| format!("Entity {}", entity.index_u32()));
        self.selected = Some((entity, label));
    }
}

/// Spawns the scene's engine components into a fresh world, and returns the
/// entity of each scene entity by position. Components from the game module
/// are skipped: they need the module's schema, which only play loads.
/// Component and field names end up as keys in scene files and in the
/// inspector's dotted field paths, so they are limited to `[A-Za-z0-9_]`.
fn check_schema_names(schema: &Description) -> Result<()> {
    check_names(schema, false)
}

/// `mod_module`: the module is a mod's, whose `game:<Name>` declarations of the
/// game's components are not names of its own.
fn check_names(schema: &Description, mod_module: bool) -> Result<()> {
    let valid = |name: &str| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    for component in &schema.components {
        let own = if mod_module {
            component
                .name
                .strip_prefix(GAME_PREFIX)
                .unwrap_or(&component.name)
        } else {
            &component.name
        };
        ensure!(
            valid(own),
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

/// Reads `mods/` of the project: every folder with a `mod.json` and every `.pak`,
/// in file-name order. A mod without a `module` is data only and is left out; a
/// repeated mod id keeps the first, as the runner does.
fn scan_mods(root: &Path) -> BTreeMap<String, Result<Description, String>> {
    let mut found = BTreeMap::new();
    for (file, path) in files::mod_paths(root) {
        match files::read_mod(&path) {
            Err(err) => {
                found.entry(file).or_insert(Err(err));
            }
            Ok(pack) => {
                let Some(module) = pack.manifest.module.clone() else {
                    continue;
                };
                found
                    .entry(pack.manifest.id.clone())
                    .or_insert_with(|| load_mod_schema(&pack, &module));
            }
        }
    }
    found
}

/// The description of the mod's module, read from the mod's own files.
fn load_mod_schema(pack: &ModPack, module: &str) -> Result<Description, String> {
    let load = || -> Result<Description> {
        let bytes = pack
            .files
            .iter()
            .find(|(path, _)| path == module)
            .map(|(_, bytes)| bytes)
            .ok_or_else(|| anyhow!("the module {module} is not in the mod"))?;
        let loaded =
            GameModule::load(bytes).with_context(|| format!("cannot load the module {module}"))?;
        let schema = loaded.description().clone();
        check_names(&schema, true)?;
        Ok(schema)
    };
    load().map_err(|err| format!("{err:#}"))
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
                // Ett entitetsfält som saknas blir "ingen entitet".
                .filter(|f| f.ty != FieldType::Entity)
                .map(|f| {
                    let v = match f.ty {
                        FieldType::Scalar(s) => zero(s),
                        FieldType::Array(s, n) => Value::Array(vec![zero(s); n as usize]),
                        FieldType::Entity => Value::Null,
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

pub(super) fn raw_fields(dynamic: bool, text: &str) -> Vec<InspectorRow> {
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
            .map(|(k, v)| {
                let name = ron_text(k).trim_matches('"').to_string();
                // RON's untyped value drops the name of an enum value (`anchor: center`).
                let value = match v {
                    ron::Value::Unit => bare_word(text, &name),
                    _ => None,
                };
                (name, value.unwrap_or_else(|| ron_text(v)))
            })
            .collect(),
        // `("x")` is a newtype struct; RON's untyped value reads it as a one-element sequence.
        Ok(ron::Value::Seq(items)) if items.len() == 1 => {
            vec![("value".to_string(), ron_text(&items[0]))]
        }
        Ok(other) => vec![("value".to_string(), ron_text(&other))],
        Err(_) => vec![("value".to_string(), text.trim().to_string())],
    }
}

/// The word written as the value of `field` in a struct's RON text.
fn bare_word(text: &str, field: &str) -> Option<String> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(field).find_map(|(at, _)| {
        if text[..at].ends_with(is_word) {
            return None;
        }
        let value = text[at + field.len()..].trim_start().strip_prefix(':')?;
        let word: String = value
            .trim_start()
            .chars()
            .take_while(|c| is_word(*c))
            .collect();
        (!word.is_empty()).then_some(word)
    })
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
