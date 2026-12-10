//! The window-independent input layer: own events in, `EditorApp` calls out.
//! Everything the real window does goes through `InputTranslator::translate`,
//! so this is the window's behaviour without a window.

mod common;

use std::path::{Path, PathBuf};

use winit::keyboard::{Key as WKey, NamedKey};
use ymer_editor::app::input::{InputEvent, InputTranslator, KeyInput, MouseButton};
use ymer_editor::app::{AppState, ConfirmReason, EditorApp};
use ymer_editor::gui::Mode;
use ymer_editor::project::Project;
use ymer_editor::recents::Recents;
use ymer_editor::window::{check_display_with, key_events};
use ymer_ui::{MonospaceMetrics, Vec2};

const SIZE: Vec2 = Vec2::new(1280.0, 720.0);

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A tempdir copy of the sandbox project, with its source.
fn sandbox(dir: &Path) -> PathBuf {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox");
    let root = dir.join("sandbox");
    std::fs::create_dir_all(&root).unwrap();
    for file in ["project.ymer", "Cargo.toml"] {
        std::fs::copy(src.join(file), root.join(file)).unwrap();
    }
    for sub in ["scenes", "textures", "src"] {
        copy_dir(&src.join(sub), &root.join(sub));
    }
    root
}

struct Rig {
    app: EditorApp,
    input: InputTranslator,
    m: MonospaceMetrics,
}

impl Rig {
    fn welcome() -> Self {
        Self {
            app: EditorApp::new(Recents::in_memory()),
            input: InputTranslator::default(),
            m: MonospaceMetrics::default(),
        }
    }

    fn project(root: &Path) -> Self {
        let mut rig = Self::welcome();
        rig.app.open(root).unwrap();
        rig
    }

    fn send(&mut self, event: InputEvent) -> bool {
        self.input.translate(&mut self.app, event, SIZE, &self.m)
    }

    fn move_to(&mut self, at: Vec2) {
        self.send(InputEvent::PointerMoved(at));
    }

    fn press(&mut self) {
        self.send(InputEvent::PointerButton {
            pressed: true,
            button: MouseButton::Left,
        });
    }

    fn release(&mut self) {
        self.send(InputEvent::PointerButton {
            pressed: false,
            button: MouseButton::Left,
        });
    }

    fn click(&mut self, at: Vec2) {
        self.move_to(at);
        self.press();
        self.release();
    }

    fn text(&mut self, text: &str) {
        self.send(InputEvent::Text(text.into()));
    }

    fn key(&mut self, key: KeyInput) {
        self.send(InputEvent::Key {
            key,
            ctrl: false,
            shift: false,
        });
    }

    fn ctrl(&mut self, c: char) -> bool {
        self.send(InputEvent::Key {
            key: KeyInput::Char(c),
            ctrl: true,
            shift: false,
        })
    }

    /// Clicks the centre of a welcome-screen widget.
    fn click_screen(&mut self, id: &str) {
        let rect = self
            .app
            .screen_rect(id, SIZE, &self.m)
            .unwrap_or_else(|| panic!("no widget {id}"));
        self.click(rect.center());
    }

    fn rect(&self, id: &str) -> ymer_ui::Rect {
        self.app
            .gui()
            .unwrap()
            .rect_of(id, SIZE, &self.m)
            .unwrap_or_else(|| panic!("no node {id}"))
    }

    fn click_gui(&mut self, id: &str) {
        let at = self.rect(id).center();
        self.click(at);
    }
}

// ----------------------------------------------------------------- welcome

#[test]
fn the_buttons_of_the_welcome_screen_work_by_click() {
    let mut rig = Rig::welcome();
    rig.click_screen("welcome_new");
    assert!(rig.app.new_project_form().is_some());
    rig.click_screen("new_cancel");
    assert!(rig.app.new_project_form().is_none());

    // Open project... has no native picker: it focuses the path input.
    rig.click_screen("welcome_open");
    assert!(
        rig.app.status().contains("Type or paste"),
        "{}",
        rig.app.status()
    );
    rig.text("/x");
    assert_eq!(rig.app.welcome().unwrap().path_text, "/x");
}

#[test]
fn typing_a_path_and_pressing_enter_opens_the_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = sandbox(tmp.path());
    let mut rig = Rig::welcome();
    rig.click_screen("path_input");
    rig.text(&root.display().to_string());
    rig.key(KeyInput::Enter);
    assert_eq!(rig.app.gui().unwrap().state().project().name, "sandbox");
}

#[test]
fn the_open_button_next_to_the_path_input_opens_too() {
    let tmp = tempfile::tempdir().unwrap();
    let root = sandbox(tmp.path());
    let mut rig = Rig::welcome();
    rig.click_screen("path_input");
    rig.text(&root.join("project.ymer").display().to_string());
    rig.click_screen("path_open");
    assert!(rig.app.gui().is_some());
}

#[test]
fn a_bad_path_shows_the_error_and_keeps_the_text() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::welcome();
    rig.click_screen("path_input");
    rig.text(&tmp.path().display().to_string());
    rig.key(KeyInput::Enter);
    assert!(
        rig.app.status().starts_with("Not a Ymer project"),
        "{}",
        rig.app.status()
    );
    assert!(rig.app.gui().is_none());
    assert_eq!(
        rig.app.welcome().unwrap().path_text,
        tmp.path().display().to_string()
    );
}

#[test]
fn the_new_project_form_takes_typed_text_and_enter_creates() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::welcome();
    rig.click_screen("welcome_new");
    rig.app.set_new_folder(&tmp.path().display().to_string());
    // The name field has the focus when the form opens.
    rig.text("my-game");
    assert_eq!(rig.app.new_project_form().unwrap().name, "my-game");
    rig.key(KeyInput::Enter);
    assert_eq!(rig.app.gui().unwrap().state().project().name, "my-game");
    assert!(tmp.path().join("my-game/project.ymer").is_file());
}

#[test]
fn clicking_create_and_pressing_escape_in_the_form() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::welcome();
    rig.click_screen("welcome_new");
    rig.key(KeyInput::Escape);
    assert!(rig.app.new_project_form().is_none());
    rig.click_screen("welcome_new");
    rig.app.set_new_folder(&tmp.path().display().to_string());
    rig.app.set_new_name("made");
    rig.click_screen("new_create");
    assert!(rig.app.gui().is_some());
}

#[test]
fn clicking_a_recent_project_opens_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = sandbox(tmp.path());
    let mut recents = Recents::in_memory();
    recents.add(&root);
    let mut rig = Rig {
        app: EditorApp::new(recents),
        input: InputTranslator::default(),
        m: MonospaceMetrics::default(),
    };
    rig.click_screen("recent:0");
    assert_eq!(rig.app.gui().unwrap().state().project().name, "sandbox");
}

#[test]
fn project_keys_do_nothing_on_the_welcome_screen() {
    let mut rig = Rig::welcome();
    assert!(!rig.ctrl('s'));
    rig.key(KeyInput::Delete);
    rig.key(KeyInput::PageDown);
    rig.send(InputEvent::Wheel(120.0));
    assert!(matches!(rig.app.state(), AppState::Welcome(_)));
}

// ----------------------------------------------------------------- project

#[test]
fn a_short_press_is_a_click_and_a_long_one_a_drag() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    // A click on a hierarchy row selects it, even if the hand moved a little.
    let row = rig.rect("entity:1").center();
    rig.move_to(row);
    rig.press();
    rig.move_to(row + Vec2::new(2.0, 1.0));
    rig.release();
    assert_eq!(rig.app.gui().unwrap().state().selected(), Some(1));

    // Dragging a number field changes its value as one undo step.
    rig.app.gui_mut().unwrap().select(0);
    let field = rig.rect("edit:Transform.scale.0").center();
    rig.move_to(field);
    rig.press();
    rig.move_to(field + Vec2::new(20.0, 0.0));
    rig.move_to(field + Vec2::new(40.0, 0.0));
    rig.release();
    let state = rig.app.gui().unwrap().state();
    assert_eq!(state.history_len(), 1);
    assert!(state.is_dirty());
}

#[test]
fn other_mouse_buttons_and_stray_releases_do_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    let row = rig.rect("entity:1").center();
    rig.move_to(row);
    rig.send(InputEvent::PointerButton {
        pressed: true,
        button: MouseButton::Other,
    });
    rig.send(InputEvent::PointerButton {
        pressed: false,
        button: MouseButton::Other,
    });
    rig.release();
    assert_eq!(rig.app.gui().unwrap().state().selected(), None);
}

#[test]
fn ctrl_shortcuts_reach_the_editor() {
    let tmp = tempfile::tempdir().unwrap();
    let root = sandbox(tmp.path());
    let mut rig = Rig::project(&root);
    rig.click_gui("entity:0");
    let before = rig.app.gui().unwrap().state().entities().len();

    assert!(rig.ctrl('d'), "duplicate is a known shortcut");
    assert_eq!(rig.app.gui().unwrap().state().entities().len(), before + 1);
    assert!(rig.app.gui().unwrap().is_dirty());

    assert!(rig.ctrl('z'));
    assert_eq!(rig.app.gui().unwrap().state().entities().len(), before);
    assert!(rig.ctrl('y'));
    assert_eq!(rig.app.gui().unwrap().state().entities().len(), before + 1);

    let scene = root.join("scenes/main.scene");
    let on_disk = std::fs::read(&scene).unwrap();
    assert!(rig.ctrl('s'));
    assert_ne!(std::fs::read(&scene).unwrap(), on_disk);
    assert!(!rig.app.gui().unwrap().is_dirty());
    assert_eq!(rig.app.window_title(), "sandbox - Ymer Editor");

    assert!(!rig.ctrl('q'), "an unknown combination is not a shortcut");
    // A plain letter without Ctrl is text, never a shortcut.
    assert!(!rig.send(InputEvent::Key {
        key: KeyInput::Char('s'),
        ctrl: false,
        shift: false
    }));
}

#[test]
fn delete_removes_the_selected_entity_and_tab_is_handled() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    rig.click_gui("entity:0");
    let before = rig.app.gui().unwrap().state().entities().len();
    rig.key(KeyInput::Tab);
    rig.key(KeyInput::Escape);
    rig.click_gui("entity:0");
    rig.key(KeyInput::Delete);
    assert_eq!(rig.app.gui().unwrap().state().entities().len(), before - 1);
}

#[test]
fn the_code_view_gets_typing_arrows_pages_and_the_wheel() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    {
        let gui = rig.app.gui_mut().unwrap();
        gui.set_mode(Mode::Code);
        gui.code_mut().open_file("src/lib.rs").unwrap();
        gui.rebuild();
    }
    let view = rig.rect("code_view");
    rig.click(view.center());
    rig.text("#");
    assert!(
        rig.app.gui().unwrap().is_dirty(),
        "source changes count as unsaved"
    );
    assert!(rig.app.window_title().contains(" *"));

    // Shift+Right selects, plain Right collapses.
    rig.key(KeyInput::Home);
    rig.send(InputEvent::Key {
        key: KeyInput::Right,
        ctrl: false,
        shift: true,
    });
    assert!(
        rig.app
            .gui()
            .unwrap()
            .code()
            .active()
            .unwrap()
            .selection()
            .is_some()
    );

    rig.send(InputEvent::PointerMoved(view.center()));
    rig.send(InputEvent::Wheel(90.0));
    let scrolled = rig
        .app
        .gui()
        .unwrap()
        .code()
        .active()
        .unwrap()
        .scroll_line();
    assert!(scrolled > 0, "the wheel scrolls the text down");
    rig.send(InputEvent::Wheel(-90.0));
    assert!(
        rig.app
            .gui()
            .unwrap()
            .code()
            .active()
            .unwrap()
            .scroll_line()
            < scrolled
    );

    let line = rig
        .app
        .gui()
        .unwrap()
        .code()
        .active()
        .unwrap()
        .cursor()
        .line;
    rig.key(KeyInput::PageDown);
    assert!(
        rig.app
            .gui()
            .unwrap()
            .code()
            .active()
            .unwrap()
            .cursor()
            .line
            > line
    );
    rig.key(KeyInput::PageUp);

    // Ctrl+S saves the source and clears the dirty marker.
    assert!(rig.ctrl('s'));
    assert!(!rig.app.gui().unwrap().is_dirty());
}

#[test]
fn the_wheel_scrolls_a_long_panel_under_the_pointer() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    rig.click_gui("entity:0");
    let inspector = rig.rect("field:Transform.scale").center();
    rig.move_to(inspector);
    // Must not panic or change the scene; the inspector has a scroll area.
    rig.send(InputEvent::Wheel(200.0));
    rig.send(InputEvent::Wheel(-200.0));
    assert!(!rig.app.gui().unwrap().is_dirty());
}

// --------------------------------------------------------- open and close

#[test]
fn the_top_bar_close_button_returns_to_welcome() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    rig.click_gui("close_project");
    assert!(matches!(rig.app.state(), AppState::Welcome(_)));
    assert!(rig.app.recents().entries().len() == 1);
}

#[test]
fn the_top_bar_open_button_goes_to_the_path_input() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    rig.click_gui("open_project");
    assert!(matches!(rig.app.state(), AppState::Welcome(_)));
    // The path input is focused and ready for typing.
    rig.text("abc");
    assert_eq!(rig.app.welcome().unwrap().path_text, "abc");
}

#[test]
fn closing_a_dirty_project_shows_the_question_and_its_buttons_answer_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = sandbox(tmp.path());
    let mut rig = Rig::project(&root);
    rig.click_gui("entity:0");
    rig.ctrl('d');
    rig.click_gui("close_project");
    assert_eq!(rig.app.pending_confirm(), Some(ConfirmReason::Close));
    assert!(rig.app.gui().is_some());

    // While the question stands, project keys do nothing.
    assert!(!rig.ctrl('s'));
    rig.click_screen("confirm_cancel");
    assert!(rig.app.pending_confirm().is_none());
    assert!(rig.app.gui().unwrap().is_dirty());

    rig.click_gui("close_project");
    rig.key(KeyInput::Escape);
    assert!(rig.app.pending_confirm().is_none(), "Escape cancels");

    rig.click_gui("close_project");
    rig.click_screen("confirm_discard");
    assert!(matches!(rig.app.state(), AppState::Welcome(_)));
    let reopened = Project::open(&root).unwrap();
    assert_eq!(reopened.name, "sandbox");
}

#[test]
fn the_save_button_of_the_question_saves_and_closes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = sandbox(tmp.path());
    let before = std::fs::read(root.join("scenes/main.scene")).unwrap();
    let mut rig = Rig::project(&root);
    rig.click_gui("entity:0");
    rig.ctrl('d');
    rig.click_gui("close_project");
    rig.click_screen("confirm_save");
    assert!(matches!(rig.app.state(), AppState::Welcome(_)));
    assert_ne!(
        std::fs::read(root.join("scenes/main.scene")).unwrap(),
        before
    );
}

// ---------------------------------------------------- winit key mapping

fn ev(key: KeyInput, ctrl: bool, shift: bool) -> InputEvent {
    InputEvent::Key { key, ctrl, shift }
}

#[test]
fn named_keys_map_to_editing_keys() {
    for (named, want) in [
        (NamedKey::Backspace, KeyInput::Backspace),
        (NamedKey::Delete, KeyInput::Delete),
        (NamedKey::ArrowLeft, KeyInput::Left),
        (NamedKey::ArrowRight, KeyInput::Right),
        (NamedKey::ArrowUp, KeyInput::Up),
        (NamedKey::ArrowDown, KeyInput::Down),
        (NamedKey::Home, KeyInput::Home),
        (NamedKey::End, KeyInput::End),
        (NamedKey::PageUp, KeyInput::PageUp),
        (NamedKey::PageDown, KeyInput::PageDown),
        (NamedKey::Enter, KeyInput::Enter),
        (NamedKey::Tab, KeyInput::Tab),
        (NamedKey::Escape, KeyInput::Escape),
    ] {
        // Their text ("\r", "\t", ...) is never typed in addition.
        assert_eq!(
            key_events(&WKey::Named(named), Some("\r"), false, false),
            [ev(want, false, false)]
        );
    }
    assert_eq!(
        key_events(&WKey::Named(NamedKey::ArrowRight), None, true, true),
        [ev(KeyInput::Right, true, true)]
    );
}

#[test]
fn typed_characters_become_text_in_the_users_layout() {
    for text in ["a", "Å", "å", "ö", "7", "-", "€"] {
        assert_eq!(
            key_events(&WKey::Character(text.into()), Some(text), false, false),
            [InputEvent::Text(text.into())]
        );
    }
    assert_eq!(
        key_events(&WKey::Named(NamedKey::Space), Some(" "), false, false),
        [InputEvent::Text(" ".into())]
    );
    // Keys that type nothing give nothing.
    assert!(key_events(&WKey::Named(NamedKey::F5), None, false, false).is_empty());
    assert!(key_events(&WKey::Named(NamedKey::Shift), None, false, true).is_empty());
}

#[test]
fn ctrl_letters_are_shortcuts_not_text() {
    for c in ['s', 'z', 'y', 'b', 'd'] {
        // The system may report a control character as the text.
        let ctrl_text = ((c as u8) & 0x1f) as char;
        assert_eq!(
            key_events(
                &WKey::Character(c.to_string().into()),
                Some(&ctrl_text.to_string()),
                true,
                false
            ),
            [ev(KeyInput::Char(c), true, false)]
        );
    }
    // Ctrl+Shift+Z arrives as an upper-case Z.
    assert_eq!(
        key_events(&WKey::Character("Z".into()), None, true, true),
        [ev(KeyInput::Char('z'), true, true)]
    );
    assert!(key_events(&WKey::Named(NamedKey::Space), Some(" "), true, false).is_empty());
}

// ------------------------------------------------------------------- scale

#[test]
fn a_scale_factor_change_is_translated_and_later_events_use_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = Rig::project(&sandbox(tmp.path()));
    assert_eq!(rig.app.scale(), 1.0);
    assert!(rig.send(InputEvent::ScaleFactorChanged(2.0)));
    assert_eq!(rig.app.scale(), 2.0);
    // The window is now 2x as big in physical pixels: the same logical click.
    let at = rig.rect("mode_code").center();
    let size = SIZE * 2.0;
    let send = |rig: &mut Rig, event| rig.input.translate(&mut rig.app, event, size, &rig.m);
    send(&mut rig, InputEvent::PointerMoved(at * 2.0));
    send(
        &mut rig,
        InputEvent::PointerButton {
            pressed: true,
            button: MouseButton::Left,
        },
    );
    send(
        &mut rig,
        InputEvent::PointerButton {
            pressed: false,
            button: MouseButton::Left,
        },
    );
    assert_eq!(rig.app.gui().unwrap().mode(), Mode::Code);
    // Moving back to a normal screen.
    assert!(rig.send(InputEvent::ScaleFactorChanged(1.0)));
    assert_eq!(rig.app.scale(), 1.0);
}

#[test]
fn a_scale_factor_change_does_not_override_a_fixed_scale() {
    let mut rig = Rig::welcome();
    rig.app
        .set_scale_setting(ymer_editor::settings::ScaleSetting::Fixed(1.5));
    assert!(
        rig.send(InputEvent::ScaleFactorChanged(3.0)),
        "still redraws"
    );
    assert_eq!(rig.app.scale(), 1.5);
}

#[test]
fn ctrl_zoom_keys_become_shortcuts() {
    let ev = |c: char| InputEvent::Key {
        key: KeyInput::Char(c),
        ctrl: true,
        shift: false,
    };
    for c in ["=", "+", "-", "0"] {
        assert_eq!(
            key_events(&WKey::Character(c.into()), Some(c), true, false),
            [ev(c.chars().next().unwrap())],
            "{c}"
        );
    }
    // Without Ctrl they are typed text.
    assert_eq!(
        key_events(&WKey::Character("+".into()), Some("+"), false, false),
        [InputEvent::Text("+".into())]
    );
}

// ---------------------------------------------------------------- display

#[test]
fn a_missing_display_is_an_error_on_linux_only() {
    let none = |_: &str| None;
    let err = check_display_with("linux", none).unwrap_err().to_string();
    assert!(err.starts_with("no display"), "{err}");
    let x11 = |k: &str| (k == "DISPLAY").then(|| ":0".into());
    assert!(check_display_with("linux", x11).is_ok());
    let wayland = |k: &str| (k == "WAYLAND_DISPLAY").then(|| "wayland-0".into());
    assert!(check_display_with("linux", wayland).is_ok());
    let empty = |k: &str| (k == "DISPLAY").then(|| "".into());
    assert!(check_display_with("linux", empty).is_err());
    assert!(check_display_with("windows", none).is_ok());
    assert!(check_display_with("macos", none).is_ok());
}

// ---- Keys reach a playing game (`KeyboardEvent.code` names, down and up).

#[test]
fn physical_keys_are_named_like_the_runner_names_them() {
    use winit::keyboard::{KeyCode, PhysicalKey};
    use ymer_editor::window::game_key_code;
    assert_eq!(
        game_key_code(&PhysicalKey::Code(KeyCode::KeyD)).as_deref(),
        Some("KeyD")
    );
    assert_eq!(
        game_key_code(&PhysicalKey::Code(KeyCode::ArrowLeft)).as_deref(),
        Some("ArrowLeft")
    );
    assert_eq!(
        game_key_code(&PhysicalKey::Unidentified(
            winit::keyboard::NativeKeyCode::Unidentified
        )),
        None
    );
}

#[test]
fn game_key_events_reach_the_playing_game_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = sandbox(dir.path());
    let start = Project::open(&root).unwrap().start_scene;
    std::fs::write(root.join(start), "Scene(entities: [])").unwrap();
    let module = dir.path().join("game.wat");
    std::fs::write(&module, common::counter_module()).unwrap();
    let mut rig = Rig::project(&root);
    let key = |code: &str, pressed: bool| InputEvent::GameKey {
        code: code.to_string(),
        pressed,
    };
    // Stopped: ignored, and nothing to redraw.
    assert!(!rig.send(key("KeyD", true)));
    let gui = rig.app.gui_mut().unwrap();
    gui.state_mut().set_module_override(&module);
    gui.state_mut().play();
    assert!(gui.state().runtime().is_some(), "{}", gui.state().status());
    rig.send(key("KeyD", true));
    let down = |rig: &Rig| {
        rig.app
            .gui()
            .unwrap()
            .state()
            .runtime()
            .unwrap()
            .world()
            .resource::<ymer_core::Input>()
            .is_down("KeyD")
    };
    assert!(down(&rig));
    rig.send(key("KeyD", false));
    assert!(!down(&rig));
}

/// The sandbox with an empty scene, playing `module` (WAT text).
fn playing_rig(dir: &Path, module: &str) -> Rig {
    let root = sandbox(dir);
    let start = Project::open(&root).unwrap().start_scene;
    std::fs::write(root.join(start), "Scene(entities: [])").unwrap();
    let path = dir.join("game.wat");
    std::fs::write(&path, module).unwrap();
    let mut rig = Rig::project(&root);
    let gui = rig.app.gui_mut().unwrap();
    gui.state_mut().set_module_override(&path);
    gui.state_mut().play();
    assert!(gui.state().runtime().is_some(), "{}", gui.state().status());
    rig
}

fn game_input(rig: &Rig) -> ymer_core::Input {
    rig.app
        .gui()
        .unwrap()
        .state()
        .runtime()
        .unwrap()
        .world()
        .resource::<ymer_core::Input>()
        .clone()
}

fn game_key(code: &str, pressed: bool) -> InputEvent {
    InputEvent::GameKey {
        code: code.to_string(),
        pressed,
    }
}

#[test]
fn losing_the_window_focus_releases_the_games_keys_and_mouse() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = playing_rig(tmp.path(), &common::counter_module());
    rig.send(game_key("KeyD", true));
    rig.send(game_key("ShiftLeft", true));
    rig.move_to(rig.rect("viewport_view").center());
    rig.press();
    let input = game_input(&rig);
    assert!(input.is_down("KeyD") && input.is_down("ShiftLeft"));
    assert!(
        input.mouse_is_down("Left"),
        "a press in the viewport reaches the game"
    );
    rig.send(InputEvent::FocusLost);
    let input = game_input(&rig);
    assert!(!input.is_down("KeyD") && !input.is_down("ShiftLeft"));
    assert!(!input.mouse_is_down("Left"));
    // The release that comes later (if any) is harmless.
    rig.send(game_key("KeyD", false));
    rig.release();
    assert!(!game_input(&rig).is_down("KeyD"));
}

#[test]
fn keys_and_text_typed_into_the_editor_do_not_reach_the_game() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rig = playing_rig(tmp.path(), &common::counter_module());
    // Nothing of the editor's has the keyboard: the game gets keys and text.
    rig.send(game_key("KeyA", true));
    rig.text("a");
    let input = game_input(&rig);
    assert!(input.is_down("KeyA"));
    assert_eq!(input.typed_text(), "a");
    rig.send(game_key("KeyA", false));
    rig.app.gui_mut().unwrap().state_mut().step(1.0 / 60.0);
    // Held while the editor takes the keyboard.
    rig.send(game_key("KeyW", true));

    // Typing in the source editor while the game runs.
    {
        let gui = rig.app.gui_mut().unwrap();
        gui.set_mode(Mode::Code);
        gui.code_mut().open_file("src/lib.rs").unwrap();
        gui.rebuild();
    }
    let view = rig.rect("code_view");
    rig.click(view.center());
    rig.send(game_key("KeyD", true));
    rig.text("d");
    let input = game_input(&rig);
    assert!(!input.is_down("KeyD"), "the letter went to the editor only");
    assert_eq!(input.typed_text(), "");
    assert!(
        rig.app.gui().unwrap().is_dirty(),
        "the editor got the letter"
    );
    // A key already held when the editor took the keyboard is still released.
    rig.send(game_key("KeyW", false));
    assert!(!game_input(&rig).is_down("KeyW"));
}
