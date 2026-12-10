//! The editor's top level: which screen is showing (the welcome screen or an
//! open project), opening and closing projects, the recent-projects list and
//! the "Discard changes?" question. Pure and headless: a window feeds it input
//! through [`input::InputTranslator`] and shows what [`EditorApp::render`] draws.

pub mod input;
mod screens;

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use image::RgbaImage;
use ymer_ui::prelude::*;
use ymer_ui::{Input, Key};

use crate::cli::validate_project_name;
use crate::gui::{EditorGui, EditorState, GuiRequest, Mode, Move, PlayState, SoftRenderer};
use crate::project::{PROJECT_FILE, Project};
use crate::recents::Recents;
use crate::settings::{ScaleSetting, Settings, clamp_scale, zoom_in, zoom_out};

pub const APP_NAME: &str = "Ymer Editor";

/// What the user answered to "Discard changes?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmChoice {
    Save,
    Discard,
    Cancel,
}

/// What the "Discard changes?" question is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmReason {
    /// Going back to the welcome screen.
    Close,
    /// Leaving the editor (the window's close button).
    Quit,
}

/// The fields of the New project form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewProjectForm {
    pub name: String,
    /// The folder the project directory is created in: `<folder>/<name>`.
    pub folder: String,
}

/// The welcome screen's data.
#[derive(Debug, Clone, Default)]
pub struct Welcome {
    /// The path input's text.
    pub path_text: String,
    /// The status line: the last error or hint, empty when there is none.
    pub status: String,
    /// The New project form, when it is showing.
    pub form: Option<NewProjectForm>,
}

pub enum AppState {
    Welcome(Welcome),
    Project(Box<EditorGui>),
}

/// The document of a screen that is not a project (welcome, question) and its
/// pointer and focus state.
struct Screen {
    document: Document,
    ui: State,
}

impl Screen {
    fn new(document: Document) -> Self {
        Self {
            document,
            ui: State::default(),
        }
    }

    fn feed(&mut self, input: Input, size: Vec2, text: &dyn TextMeasure) -> Events {
        let laid_out = layout(&self.document, Rect::new(0.0, 0.0, size.x, size.y), text);
        self.ui
            .update_measured(&mut self.document, &laid_out, &input, text)
    }

    fn replace(&mut self, mut next: Document) {
        next.carry_view_state_from(&self.document);
        self.document = next;
    }
}

pub struct EditorApp {
    state: AppState,
    recents: Recents,
    confirm: Option<ConfirmReason>,
    screen: Screen,
    default_folder: PathBuf,
    exit: bool,
    settings: Settings,
    /// The window's scale factor (the screen's DPI scaling), 1 until a window reports one.
    system_scale: f32,
}

impl EditorApp {
    /// An editor on the welcome screen.
    pub fn new(recents: Recents) -> Self {
        let mut app = Self {
            state: AppState::Welcome(Welcome::default()),
            recents,
            confirm: None,
            screen: Screen::new(Document::new(Node::panel())),
            default_folder: default_project_folder(),
            exit: false,
            settings: Settings::in_memory(),
            system_scale: 1.0,
        };
        app.refresh_screen();
        app
    }

    /// Starts with `path` opened when it is a project; otherwise on the
    /// welcome screen with the reason on its status line.
    pub fn launch(path: Option<&Path>, recents: Recents) -> Self {
        let mut app = Self::new(recents);
        if let Some(path) = path {
            // The error is on the welcome screen's status line.
            let _ = app.open(path);
        }
        app
    }

    /// Uses `settings` (the UI scale setting, and where zooming saves it).
    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.settings = settings;
        self.apply_scale();
        self
    }

    // --------------------------------------------------------------- scale

    /// The UI scale in use: physical pixels per logical pixel. Everything the
    /// editor lays out, hits and draws is in logical pixels; the window's
    /// physical size divided by this is the logical size.
    pub fn scale(&self) -> f32 {
        self.settings.scale.effective(self.system_scale)
    }

    /// How the scale is chosen right now.
    pub fn scale_setting(&self) -> ScaleSetting {
        self.settings.scale
    }

    /// Chooses the scale (for this run; zooming is what saves it). Used for the
    /// `--scale` flag and `YMER_UI_SCALE`.
    pub fn set_scale_setting(&mut self, setting: ScaleSetting) {
        self.settings.scale = setting;
        self.apply_scale();
    }

    /// The window's scale factor changed (or is known for the first time).
    /// Returns whether the UI scale changed with it: a fixed scale ignores it.
    pub fn set_system_scale(&mut self, factor: f64) -> bool {
        let before = self.scale();
        self.system_scale = clamp_scale(factor as f32);
        self.apply_scale();
        self.scale() != before
    }

    /// Tells the open project's GUI the scale (it decides the code text's grid).
    fn apply_scale(&mut self) {
        let scale = self.scale();
        if let Some(gui) = self.gui_mut() {
            gui.set_scale(scale);
        }
    }

    /// Ctrl+= / Ctrl+-: one zoom step, saved and shown in the status bar.
    fn zoom(&mut self, key: char) {
        let current = self.scale();
        let next = match key {
            '=' | '+' => zoom_in(current),
            '-' => zoom_out(current),
            _ => {
                // Ctrl+0: back to the screen's own scale.
                self.settings.scale = ScaleSetting::Auto;
                self.finish_zoom(" (automatic)");
                return;
            }
        };
        self.settings.scale = ScaleSetting::Fixed(next);
        self.finish_zoom("");
    }

    fn finish_zoom(&mut self, note: &str) {
        self.apply_scale();
        let saved = match self.settings.save() {
            Ok(()) => "",
            Err(_) => " (could not be saved)",
        };
        let percent = (self.scale() * 100.0).round();
        self.report(format!("UI scale {percent}%{note}{saved}"));
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn gui(&self) -> Option<&EditorGui> {
        match &self.state {
            AppState::Project(gui) => Some(gui),
            AppState::Welcome(_) => None,
        }
    }

    pub fn gui_mut(&mut self) -> Option<&mut EditorGui> {
        match &mut self.state {
            AppState::Project(gui) => Some(gui),
            AppState::Welcome(_) => None,
        }
    }

    pub fn welcome(&self) -> Option<&Welcome> {
        match &self.state {
            AppState::Welcome(welcome) => Some(welcome),
            AppState::Project(_) => None,
        }
    }

    fn welcome_mut(&mut self) -> Option<&mut Welcome> {
        match &mut self.state {
            AppState::Welcome(welcome) => Some(welcome),
            AppState::Project(_) => None,
        }
    }

    pub fn recents(&self) -> &Recents {
        &self.recents
    }

    /// The welcome screen's status line; empty with a project open.
    pub fn status(&self) -> &str {
        self.welcome().map_or("", |w| w.status.as_str())
    }

    /// The window title: the project's name and a `*` while it has unsaved changes.
    pub fn window_title(&self) -> String {
        match self.gui() {
            Some(gui) => {
                let dirty = if gui.is_dirty() { " *" } else { "" };
                format!("{}{dirty} - {APP_NAME}", gui.state().project().name)
            }
            None => APP_NAME.to_string(),
        }
    }

    pub fn should_exit(&self) -> bool {
        self.exit
    }

    pub fn pending_confirm(&self) -> Option<ConfirmReason> {
        self.confirm
    }

    // ------------------------------------------------------------ opening

    /// Opens the project in directory `path`, or the one `path` (a
    /// `project.ymer`) belongs to. An error also lands on the welcome screen's
    /// status line; the current screen stays. A project with unsaved changes
    /// is never replaced.
    pub fn open(&mut self, path: &Path) -> Result<()> {
        if self.gui().is_some_and(EditorGui::is_dirty) {
            bail!("The open project has unsaved changes; save or discard them first");
        }
        match open_gui(path) {
            Ok((root, gui)) => {
                self.recents.add(&root);
                self.state = AppState::Project(Box::new(gui));
                self.apply_scale();
                self.confirm = None;
                self.refresh_screen();
                Ok(())
            }
            Err(err) => {
                self.report(err.to_string());
                Err(err)
            }
        }
    }

    /// Opens the `index`th recent project; one that is gone is dropped from the list.
    pub fn open_recent(&mut self, index: usize) {
        let Some(path) = self.recents.entries().get(index).cloned() else {
            return;
        };
        if self.open(&path).is_err() {
            self.recents.prune_missing();
            let _ = self.recents.save();
            self.refresh_screen();
        }
    }

    fn report(&mut self, message: String) {
        match &mut self.state {
            AppState::Welcome(welcome) => welcome.status = message,
            AppState::Project(gui) => gui.state_mut().set_status(message),
        }
        self.refresh_screen();
    }

    pub fn set_path_text(&mut self, text: &str) {
        if let Some(welcome) = self.welcome_mut() {
            welcome.path_text = text.to_string();
            self.refresh_screen();
        }
    }

    /// The path input's Open button (and Enter in the input).
    pub fn submit_path(&mut self) {
        let Some(welcome) = self.welcome() else {
            return;
        };
        let text = clean_path_text(&welcome.path_text);
        if text.is_empty() {
            self.report("Enter the path of a project folder or its project.ymer file.".into());
            return;
        }
        let _ = self.open(&expand_home(&text));
    }

    /// The "Open project..." button. There is no native folder picker, so it
    /// points at the path input and focuses it.
    pub fn open_project_dialog(&mut self) {
        let Some(welcome) = self.welcome_mut() else {
            return;
        };
        welcome.form = None;
        welcome.status =
            "Type or paste the project folder (or its project.ymer file) below, then press Open."
                .into();
        let caret = welcome.path_text.chars().count();
        self.refresh_screen();
        self.screen.ui.focused = Some(screens::PATH_INPUT.into());
        self.screen.ui.caret = caret;
    }

    // -------------------------------------------------------- new project

    pub fn show_new_project(&mut self) {
        let folder = self.default_folder.display().to_string();
        if let Some(welcome) = self.welcome_mut() {
            welcome.status.clear();
            welcome.form = Some(NewProjectForm {
                name: String::new(),
                folder,
            });
            self.refresh_screen();
            self.screen.ui.focused = Some(screens::NEW_NAME.into());
            self.screen.ui.caret = 0;
        }
    }

    pub fn new_project_form(&self) -> Option<&NewProjectForm> {
        self.welcome()?.form.as_ref()
    }

    pub fn set_new_name(&mut self, name: &str) {
        if let Some(form) = self.welcome_mut().and_then(|w| w.form.as_mut()) {
            form.name = name.to_string();
            self.refresh_screen();
        }
    }

    pub fn set_new_folder(&mut self, folder: &str) {
        if let Some(form) = self.welcome_mut().and_then(|w| w.form.as_mut()) {
            form.folder = folder.to_string();
            self.refresh_screen();
        }
    }

    pub fn cancel_new_project(&mut self) {
        if let Some(welcome) = self.welcome_mut() {
            welcome.form = None;
            welcome.status.clear();
            self.refresh_screen();
        }
    }

    /// Creates `<folder>/<name>` as a new project and opens it. Problems go on
    /// the status line and leave the form as it is.
    pub fn submit_new_project(&mut self) {
        let Some(form) = self.new_project_form().cloned() else {
            return;
        };
        let name = form.name.trim().to_string();
        if name.is_empty() {
            self.report("Enter a project name.".into());
            return;
        }
        if let Err(err) = validate_project_name(&name) {
            self.report(err.to_string());
            return;
        }
        let folder = clean_path_text(&form.folder);
        if folder.is_empty() {
            self.report("Enter the folder to create the project in.".into());
            return;
        }
        let root = expand_home(&folder).join(&name);
        if let Err(err) = Project::create(&root, &name) {
            self.report(format!("Cannot create the project: {err:#}"));
            return;
        }
        // Opening reports its own errors on the status line.
        let _ = self.open(&root);
    }

    // ------------------------------------------------- closing and quitting

    /// Back to the welcome screen. Returns true when it happened; a project
    /// with unsaved changes asks first ([`pending_confirm`](Self::pending_confirm))
    /// and returns false.
    pub fn request_close(&mut self) -> bool {
        match self.gui() {
            None => true,
            Some(gui) if gui.is_dirty() => {
                self.ask(ConfirmReason::Close);
                false
            }
            Some(_) => {
                self.go_welcome();
                true
            }
        }
    }

    /// The window's close button. Returns true when the editor may exit now.
    pub fn request_exit(&mut self) -> bool {
        if self.gui().is_some_and(EditorGui::is_dirty) {
            self.ask(ConfirmReason::Quit);
            return false;
        }
        self.exit = true;
        true
    }

    fn ask(&mut self, reason: ConfirmReason) {
        self.confirm = Some(reason);
        self.screen = Screen::new(screens::confirm_document(&self.window_title_name()));
    }

    fn window_title_name(&self) -> String {
        self.gui()
            .map_or_else(String::new, |g| g.state().project().name.clone())
    }

    /// Answers the "Discard changes?" question.
    pub fn resolve_confirm(&mut self, choice: ConfirmChoice) {
        let Some(reason) = self.confirm.take() else {
            return;
        };
        let proceed = match choice {
            ConfirmChoice::Cancel => false,
            ConfirmChoice::Discard => true,
            ConfirmChoice::Save => match self.gui_mut() {
                Some(gui) => {
                    gui.save_all();
                    // A failed save leaves the project open, with the reason in its status bar.
                    !gui.is_dirty()
                }
                None => true,
            },
        };
        if !proceed {
            self.refresh_screen();
            return;
        }
        match reason {
            ConfirmReason::Close => self.go_welcome(),
            ConfirmReason::Quit => self.exit = true,
        }
    }

    fn go_welcome(&mut self) {
        self.recents.prune_missing();
        self.state = AppState::Welcome(Welcome::default());
        self.confirm = None;
        self.refresh_screen();
    }

    /// Rebuilds the welcome screen's document from its data.
    fn refresh_screen(&mut self) {
        if self.confirm.is_some() {
            return;
        }
        if let AppState::Welcome(welcome) = &self.state {
            let next = screens::welcome_document(welcome, &self.recents);
            self.screen.replace(next);
        }
    }

    // --------------------------------------------------------------- input

    fn on_welcome_screen(&self) -> bool {
        self.confirm.is_some() || self.welcome().is_some()
    }

    /// Reacts to what a screen's widgets reported.
    fn apply_screen_events(&mut self, events: &Events) {
        if self.confirm.is_some() {
            for id in &events.clicked {
                match id.as_str() {
                    screens::CONFIRM_SAVE => self.resolve_confirm(ConfirmChoice::Save),
                    screens::CONFIRM_DISCARD => self.resolve_confirm(ConfirmChoice::Discard),
                    screens::CONFIRM_CANCEL => self.resolve_confirm(ConfirmChoice::Cancel),
                    _ => {}
                }
            }
            return;
        }
        for (id, text) in &events.texts {
            match id.as_str() {
                screens::PATH_INPUT => {
                    if let Some(w) = self.welcome_mut() {
                        w.path_text = text.clone();
                    }
                }
                screens::NEW_NAME => {
                    if let Some(f) = self.welcome_mut().and_then(|w| w.form.as_mut()) {
                        f.name = text.clone();
                    }
                }
                screens::NEW_FOLDER => {
                    if let Some(f) = self.welcome_mut().and_then(|w| w.form.as_mut()) {
                        f.folder = text.clone();
                    }
                }
                _ => {}
            }
        }
        for id in &events.submitted {
            match id.as_str() {
                screens::PATH_INPUT => self.submit_path(),
                screens::NEW_NAME | screens::NEW_FOLDER => self.submit_new_project(),
                _ => {}
            }
        }
        for id in &events.clicked {
            match id.as_str() {
                screens::OPEN_DIALOG => self.open_project_dialog(),
                screens::NEW_PROJECT => self.show_new_project(),
                screens::OPEN_PATH => self.submit_path(),
                screens::NEW_CREATE => self.submit_new_project(),
                screens::NEW_CANCEL => self.cancel_new_project(),
                other => {
                    if let Some(index) = other.strip_prefix("recent:").and_then(|n| n.parse().ok())
                    {
                        self.open_recent(index);
                    }
                }
            }
        }
        self.refresh_screen();
    }

    /// A press and release at `position`.
    pub fn click_at(&mut self, position: Vec2, size: Vec2, text: &dyn TextMeasure) {
        if let (false, Some(gui)) = (self.on_welcome_screen(), self.gui_mut()) {
            gui.click_at(position, size, text);
            self.answer_gui_request();
            return;
        }
        let press = Pointer {
            position,
            down: true,
            pressed: true,
            ..Default::default()
        };
        self.screen.feed(Input::from_pointer(press), size, text);
        let release = Pointer {
            position,
            released: true,
            ..Default::default()
        };
        let events = self.screen.feed(Input::from_pointer(release), size, text);
        self.apply_screen_events(&events);
    }

    /// Presses at `from`, moves to `to` and releases there.
    pub fn drag(&mut self, from: Vec2, to: Vec2, size: Vec2, text: &dyn TextMeasure) {
        if let (false, Some(gui)) = (self.on_welcome_screen(), self.gui_mut()) {
            gui.drag(from, to, size, text);
            self.answer_gui_request();
        }
        // The welcome screen has nothing to drag.
    }

    /// The mouse wheel, `dy` pixels (positive scrolls the content down).
    pub fn wheel(&mut self, position: Vec2, dy: f32, size: Vec2, text: &dyn TextMeasure) {
        if let (false, Some(gui)) = (self.on_welcome_screen(), self.gui_mut()) {
            gui.wheel(position, dy, size, text);
        } else {
            let pointer = Pointer {
                position,
                scroll: Vec2::new(0.0, dy),
                ..Default::default()
            };
            self.screen.feed(Input::from_pointer(pointer), size, text);
        }
    }

    /// Typed characters.
    pub fn type_text(&mut self, text: &str, size: Vec2, measure: &dyn TextMeasure) {
        if let (false, Some(gui)) = (self.on_welcome_screen(), self.gui_mut()) {
            gui.type_text(text, size, measure);
            return;
        }
        if self.confirm.is_some() {
            return;
        }
        let mut input = Input::from_pointer(Pointer {
            position: self.screen.ui.pointer_position(),
            ..Default::default()
        });
        input.text = text.to_string();
        let events = self.screen.feed(input, size, measure);
        self.apply_screen_events(&events);
    }

    /// An editing key. In the source editor `shift` extends the selection and
    /// `ctrl` moves by word. Escape answers a question with Cancel and leaves
    /// the New project form.
    pub fn key(
        &mut self,
        key: Key,
        shift: bool,
        ctrl: bool,
        size: Vec2,
        measure: &dyn TextMeasure,
    ) {
        if let (false, Some(gui)) = (self.on_welcome_screen(), self.gui_mut()) {
            gui.key(key, shift, ctrl, size, measure);
            return;
        }
        if self.confirm.is_some() {
            if key == Key::Escape {
                self.resolve_confirm(ConfirmChoice::Cancel);
            }
            return;
        }
        if key == Key::Escape && self.new_project_form().is_some() {
            self.cancel_new_project();
            return;
        }
        let mut input = Input::from_pointer(Pointer {
            position: self.screen.ui.pointer_position(),
            ..Default::default()
        });
        input.keys.push(key);
        let events = self.screen.feed(input, size, measure);
        self.apply_screen_events(&events);
    }

    /// PageUp or PageDown in the source editor.
    pub fn page(&mut self, down: bool, shift: bool) {
        if self.confirm.is_some() {
            return;
        }
        if let Some(gui) = self.gui_mut()
            && gui.mode() == Mode::Code
        {
            gui.code_move(if down { Move::PageDown } else { Move::PageUp }, shift);
        }
    }

    /// Ctrl+`key`. Returns whether it was a shortcut the editor knows.
    pub fn shortcut(&mut self, key: char, ctrl: bool, shift: bool) -> bool {
        if ctrl && matches!(key, '=' | '+' | '-' | '0') {
            self.zoom(key);
            return true;
        }
        if self.confirm.is_some() {
            return false;
        }
        match self.gui_mut() {
            Some(gui) => gui.shortcut(key, ctrl, shift),
            None => false,
        }
    }

    /// Does what the top bar's "Open..." and "Close" buttons asked for.
    fn answer_gui_request(&mut self) {
        let request = self.gui_mut().and_then(EditorGui::take_request);
        match request {
            Some(GuiRequest::Open) => {
                if self.request_close() {
                    self.open_project_dialog();
                }
            }
            Some(GuiRequest::Close) => {
                self.request_close();
            }
            None => {}
        }
    }

    /// The project's GUI while a game plays in it.
    fn playing_gui(&mut self) -> Option<&mut EditorGui> {
        self.gui_mut()
            .filter(|gui| gui.state().play_state() == PlayState::Playing)
    }

    /// True when the editor takes the keyboard (a question is open, a field has
    /// the focus or the source editor gets the keys), so a running game must not.
    fn keyboard_captured(&self) -> bool {
        self.confirm.is_some() || self.gui().is_some_and(EditorGui::keyboard_captured)
    }

    /// Passes a key going down or up to the running game; ignored when no game
    /// plays. A press is not passed while the editor takes the keyboard; a
    /// release always is, so a key the game holds never sticks.
    pub fn game_key(&mut self, code: &str, pressed: bool) {
        if pressed && self.keyboard_captured() {
            return;
        }
        if let Some(gui) = self.playing_gui() {
            gui.state_mut().game_key(code, pressed);
        }
    }

    /// Passes typed characters to the running game, unless the editor takes the keyboard.
    pub fn game_text(&mut self, text: &str) {
        if self.keyboard_captured() {
            return;
        }
        if let Some(gui) = self.playing_gui() {
            gui.state_mut().game_text(text);
        }
    }

    /// The pointer moved to `position` (logical window pixels); see [`EditorGui::game_pointer`].
    pub fn game_pointer(&mut self, position: Vec2, size: Vec2, text: &dyn TextMeasure) {
        if let Some(gui) = self.playing_gui() {
            gui.game_pointer(position, size, text);
        }
    }

    /// The left mouse button for the running game; a press is not passed while a
    /// question is open.
    pub fn game_button(&mut self, pressed: bool) {
        if pressed && self.confirm.is_some() {
            return;
        }
        if let Some(gui) = self.playing_gui() {
            gui.game_button(pressed);
        }
    }

    /// The window lost the focus: the running game lets go of every key and button,
    /// since their releases will not be reported.
    pub fn focus_lost(&mut self) {
        if let Some(gui) = self.playing_gui() {
            gui.state_mut().release_game_input();
        }
    }

    /// Advances a running game by `dt` seconds. Returns whether the picture
    /// needs redrawing (a game is playing).
    pub fn tick(&mut self, dt: f32) -> bool {
        match self.gui_mut() {
            Some(gui) if gui.state().play_state() == PlayState::Playing => {
                gui.state_mut().step(dt);
                gui.rebuild();
                true
            }
            _ => false,
        }
    }

    // ------------------------------------------------------------- drawing

    /// Draws the whole window into a frame of `width` x `height` physical
    /// pixels, laid out in logical pixels at [`scale`](Self::scale). `pointer`
    /// (logical) decides what is hovered.
    pub fn render(
        &mut self,
        renderer: &mut SoftRenderer,
        width: u32,
        height: u32,
        pointer: Vec2,
    ) -> Result<RgbaImage> {
        let scale = self.scale();
        renderer.set_scale(scale);
        if let (false, Some(gui)) = (self.on_welcome_screen(), self.gui_mut()) {
            return renderer.render_gui(gui, width, height, pointer);
        }
        let list = self.draw_screen(
            Vec2::new(width as f32 / scale, height as f32 / scale),
            renderer.measure(),
            pointer,
        );
        renderer.render_list(&list, width, height)
    }

    /// The draw list of the welcome screen or the question.
    pub fn draw_screen(&mut self, size: Vec2, text: &dyn TextMeasure, pointer: Vec2) -> DrawList {
        let laid_out = layout(
            &self.screen.document,
            Rect::new(0.0, 0.0, size.x, size.y),
            text,
        );
        self.screen.ui.update(
            &mut self.screen.document,
            &laid_out,
            Pointer {
                position: pointer,
                ..Default::default()
            },
        );
        draw_with(&self.screen.document, &laid_out, &self.screen.ui, text)
    }

    /// The rectangle of widget `id` on the welcome screen or the question.
    pub fn screen_rect(&self, id: &str, size: Vec2, text: &dyn TextMeasure) -> Option<Rect> {
        layout(
            &self.screen.document,
            Rect::new(0.0, 0.0, size.x, size.y),
            text,
        )
        .rect(id)
    }
}

/// Reads the project at `path` (a directory or its `project.ymer`) into a GUI.
/// Returns the project's root as it is recorded in the recent list.
fn open_gui(path: &Path) -> Result<(PathBuf, EditorGui)> {
    let shown = path.display();
    if !path.exists() {
        bail!("Path does not exist: {shown}");
    }
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else if path.file_name().is_some_and(|n| n == PROJECT_FILE) {
        match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        }
    } else {
        bail!("Not a Ymer project: {shown} (expected a project folder or a {PROJECT_FILE} file)");
    };
    if !dir.join(PROJECT_FILE).is_file() {
        bail!(
            "Not a Ymer project: {} (no {PROJECT_FILE} found)",
            dir.display()
        );
    }
    let root = absolute(&dir);
    let project =
        Project::open(&root).map_err(|err| anyhow!("Cannot open the project: {err:#}"))?;
    let state =
        EditorState::open(project).map_err(|err| anyhow!("Cannot open the project: {err:#}"))?;
    Ok((root, EditorGui::new(state)))
}

fn absolute(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        // `canonicalize` gives `\\?\` paths on Windows, which look wrong in a list.
        std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())
    } else {
        std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
    }
}

/// Trims a typed or pasted path and strips quotes around it.
fn clean_path_text(text: &str) -> String {
    let text = text.trim();
    let unquoted = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .or_else(|| text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')))
        .unwrap_or(text);
    unquoted.trim().to_string()
}

/// `~` and `~/...` mean the home directory.
fn expand_home(text: &str) -> PathBuf {
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    };
    if text == "~" {
        return home().unwrap_or_else(|| PathBuf::from(text));
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\"))
        && let Some(home) = home()
    {
        return home.join(rest);
    }
    PathBuf::from(text)
}

/// Where the New project form starts: the home directory, else the current one.
fn default_project_folder() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}
