//! The code editor in the GUI: mode switch, typing through the GUI API,
//! building with a fake runner, the Problems panel, jumping from systems and
//! scaffolding. No window and no cargo (one real-cargo test is ignored).

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::counter_module;
use ymer_editor::gui::{
    BuildOutcome, BuildRunner, CODE_FONT_SIZE, CargoRunner, CodeEditor, Diagnostic, EditorGui,
    EditorState, Level, Mode, Move, Pos, TokenKind, parse_cargo_json, token_color,
};
use ymer_editor::project::Project;
use ymer_script::Description;
use ymer_ui::{Command, Key, MonospaceMetrics, Vec2};

const SANDBOX_SCHEMA: &str = r#"{
  "components": [
    {"name":"Position","fields":[{"name":"pos","type":"f32x3"}],"default":{"pos":[0.0,0.0,0.0]}},
    {"name":"Velocity","fields":[{"name":"vel","type":"f32x3"}],"default":{"vel":[0.0,0.0,0.0]}},
    {"name":"Lifetime","fields":[{"name":"seconds","type":"f32"}],"default":{"seconds":1.0}}
  ],
  "systems": [
    {"id":0,"name":"movement","reads":["Velocity"],"writes":["Position"]},
    {"id":2,"name":"sync_transform","reads":["Position"],"writes":["Transform"]},
    {"id":1,"name":"lifetime","reads":["Lifetime"],"writes":["Lifetime"]}
  ]
}"#;

const SCREEN: Vec2 = Vec2::new(1280.0, 720.0);

fn metrics() -> MonospaceMetrics {
    MonospaceMetrics::default()
}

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

/// A tempdir copy of the sandbox project with its Rust source, and a second
/// source file. Nothing here can be built.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox");
        std::fs::copy(src.join("project.ymer"), dir.path().join("project.ymer")).unwrap();
        std::fs::copy(src.join("Cargo.toml"), dir.path().join("Cargo.toml")).unwrap();
        copy_dir(&src.join("scenes"), &dir.path().join("scenes"));
        copy_dir(&src.join("textures"), &dir.path().join("textures"));
        copy_dir(&src.join("src"), &dir.path().join("src"));
        std::fs::write(
            dir.path().join("src/extra.rs"),
            "pub fn helper_sys() {\n    // todo\n}\n",
        )
        .unwrap();
        Self { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn state(&self) -> EditorState {
        let schema = Description::from_json(SANDBOX_SCHEMA.as_bytes()).unwrap();
        EditorState::open(Project::open(self.root()).unwrap())
            .unwrap()
            .with_module_schema(schema)
    }

    fn gui(&self) -> EditorGui {
        EditorGui::new(self.state())
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root().join(rel)).unwrap()
    }
}

/// A runner that returns a fixed outcome and records what it saw on disk.
#[derive(Clone, Default)]
struct Fake {
    outcome: Arc<Mutex<BuildOutcome>>,
    calls: Arc<Mutex<Vec<String>>>,
    watch: Option<PathBuf>,
}

impl Fake {
    fn returning(outcome: BuildOutcome) -> Self {
        Self {
            outcome: Arc::new(Mutex::new(outcome)),
            ..Default::default()
        }
    }

    fn watching(mut self, file: PathBuf) -> Self {
        self.watch = Some(file);
        self
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl BuildRunner for Fake {
    fn build(&mut self, _project: &Project) -> BuildOutcome {
        let seen = self
            .watch
            .as_ref()
            .map(|f| std::fs::read_to_string(f).unwrap_or_default())
            .unwrap_or_default();
        self.calls.lock().unwrap().push(seen);
        self.outcome.lock().unwrap().clone()
    }
}

fn diag(level: Level, message: &str, file: &str, line: usize, column: usize) -> Diagnostic {
    Diagnostic {
        level,
        message: message.to_string(),
        file: Some(file.to_string()),
        line,
        column,
    }
}

fn failed() -> BuildOutcome {
    BuildOutcome {
        success: false,
        diagnostics: vec![
            diag(
                Level::Error,
                "cannot find value `rows` in this scope",
                "src/lib.rs",
                21,
                17,
            ),
            diag(Level::Warning, "unused variable: `x`", "src/extra.rs", 2, 5),
        ],
    }
}

fn clicked(gui: &mut EditorGui, id: &str) {
    let rect = gui
        .rect_of(id, SCREEN, &metrics())
        .unwrap_or_else(|| panic!("no node {id}"));
    gui.click_at(rect.center(), SCREEN, &metrics());
}

fn has(gui: &EditorGui, id: &str) -> bool {
    gui.document().find(id).is_some()
}

fn label(gui: &EditorGui, id: &str) -> String {
    gui.document()
        .find(id)
        .and_then(|n| n.kind.text().map(str::to_string))
        .unwrap_or_else(|| panic!("no text on {id}"))
}

/// Opens the file and switches to Code mode.
fn open_lib(gui: &mut EditorGui) {
    gui.set_mode(Mode::Code);
    gui.code_mut().open_file("src/lib.rs").unwrap();
    gui.rebuild();
}

fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}"))
}

// ------------------------------------------------------------ mode switch

#[test]
fn code_mode_replaces_the_viewport_and_scene_mode_brings_it_back() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    assert_eq!(gui.mode(), Mode::Scene);
    assert!(has(&gui, "viewport_view") && has(&gui, "hierarchy"));
    assert!(!has(&gui, "code_center"));

    clicked(&mut gui, "mode_code");
    assert_eq!(gui.mode(), Mode::Code);
    assert!(!has(&gui, "viewport_view") && !has(&gui, "hierarchy"));
    assert!(has(&gui, "code_center") && has(&gui, "file_list") && has(&gui, "problems"));
    assert!(
        has(&gui, "inspector"),
        "the inspector stays for its Code section"
    );

    clicked(&mut gui, "mode_scene");
    assert_eq!(gui.mode(), Mode::Scene);
    assert!(has(&gui, "viewport_view") && !has(&gui, "code_center"));
}

#[test]
fn the_file_list_opens_files_in_tabs() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    gui.set_mode(Mode::Code);
    assert!(has(&gui, "file:src/lib.rs") && has(&gui, "file:src/extra.rs"));
    assert!(has(&gui, "code_empty") && !has(&gui, "code_view"));

    clicked(&mut gui, "file:src/lib.rs");
    assert!(has(&gui, "code_view") && has(&gui, "tab:0"));
    clicked(&mut gui, "file:src/extra.rs");
    assert_eq!(gui.code().tabs().len(), 2);
    assert_eq!(gui.code().active().unwrap().path(), "src/extra.rs");
    clicked(&mut gui, "tab:0");
    assert_eq!(gui.code().active().unwrap().path(), "src/lib.rs");
    clicked(&mut gui, "tab_close:0");
    assert_eq!(gui.code().tabs().len(), 1);
    assert_eq!(gui.code().active().unwrap().path(), "src/extra.rs");
}

#[test]
fn closing_a_dirty_tab_through_the_gui_is_refused_with_a_hint() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    gui.type_text("x", SCREEN, &metrics());
    assert!(label(&gui, "tab:0").ends_with('*'));
    clicked(&mut gui, "tab_close:0");
    assert_eq!(gui.code().tabs().len(), 1);
    assert!(
        gui.state().status().contains("unsaved"),
        "{}",
        gui.state().status()
    );
}

// ------------------------------------------------------------ typing

#[test]
fn typing_and_keys_edit_the_active_file() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    gui.type_text("// top", SCREEN, &metrics());
    gui.press_key(Key::Enter, SCREEN, &metrics());
    let file = gui.code().active().unwrap();
    assert!(
        file.text().starts_with("// top\n//! Reference module"),
        "{}",
        &file.text()[..60]
    );
    assert_eq!(file.cursor(), Pos { line: 1, col: 0 });
    assert!(file.is_dirty());
    gui.press_key(Key::Backspace, SCREEN, &metrics());
    gui.press_key(Key::Tab, SCREEN, &metrics());
    assert!(
        gui.code()
            .active()
            .unwrap()
            .text()
            .starts_with("// top    //! Reference")
    );
    // The scene is untouched.
    assert!(!gui.state().can_undo());
}

#[test]
fn clicking_in_the_text_places_the_cursor_and_dragging_selects() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    let view = gui.rect_of("code_view", SCREEN, &metrics()).unwrap();
    let origin = view.position();
    let at = |line: usize, col: usize| {
        Vec2::new(
            origin.x + 54.0 + 8.0 + col as f32 * 8.0 + 1.0,
            origin.y + line as f32 * 18.0 + 9.0,
        )
    };
    gui.click_at(at(4, 3), SCREEN, &metrics());
    assert_eq!(
        gui.code().active().unwrap().cursor(),
        Pos { line: 4, col: 3 }
    );
    gui.drag(at(4, 3), at(6, 6), SCREEN, &metrics());
    let file = gui.code().active().unwrap();
    assert_eq!(
        file.selection(),
        Some((Pos { line: 4, col: 3 }, Pos { line: 6, col: 6 }))
    );
    // Typing replaces the selection.
    let before = file.text();
    gui.type_text("#", SCREEN, &metrics());
    assert!(gui.code().active().unwrap().text().len() < before.len());
}

#[test]
fn shift_arrows_select_and_copy_paste_and_undo_work_on_the_text() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    for _ in 0..4 {
        gui.press_code_key(Key::Right, true, false);
    }
    assert_eq!(
        gui.code().active().unwrap().selected_text().as_deref(),
        Some("//! ")
    );
    assert!(gui.shortcut('c', true, false));
    assert_eq!(gui.code().clipboard(), "//! ");
    gui.code_mut()
        .active_mut()
        .unwrap()
        .set_cursor(Pos { line: 2, col: 0 }, false);
    assert!(gui.shortcut('v', true, false));
    assert!(gui.code().active().unwrap().line(2).starts_with("//! "));
    assert!(gui.shortcut('z', true, false), "undo");
    assert!(!gui.code().active().unwrap().is_dirty());
    assert!(
        !gui.state().can_undo(),
        "text undo is separate from scene undo"
    );
    assert!(gui.shortcut('y', true, false), "redo");
    assert!(gui.code().active().unwrap().is_dirty());
    assert!(gui.shortcut('a', true, false));
    assert_eq!(
        gui.code().active().unwrap().selected_text().unwrap(),
        gui.code().active().unwrap().text()
    );
    gui.code_move(Move::PageDown, false);
    assert!(gui.code().active().unwrap().cursor().line > 5);
}

#[test]
fn ctrl_d_stays_with_the_scene_and_ctrl_z_reaches_the_scene_in_scene_mode() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    gui.select(0);
    let before = gui.state().entities().len();
    assert!(gui.shortcut('d', true, false));
    assert_eq!(gui.state().entities().len(), before + 1);
    assert!(gui.shortcut('z', true, false));
    assert_eq!(gui.state().entities().len(), before);
    gui.set_mode(Mode::Code);
    assert!(
        !gui.shortcut('d', true, false),
        "duplicate is a scene command"
    );
}

#[test]
fn ctrl_s_saves_dirty_source_files_and_the_scene() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    gui.type_text("// saved\n", SCREEN, &metrics());
    assert!(!fx.read("src/lib.rs").starts_with("// saved"));
    assert!(gui.shortcut('s', true, false));
    assert!(fx.read("src/lib.rs").starts_with("// saved"));
    assert!(!gui.code().active().unwrap().is_dirty());
    assert!(
        gui.state().status().contains("source file"),
        "{}",
        gui.state().status()
    );
    // The Save button does the same.
    gui.type_text("// again\n", SCREEN, &metrics());
    clicked(&mut gui, "save");
    assert!(fx.read("src/lib.rs").starts_with("// saved\n// again\n"));
}

#[test]
fn the_wheel_and_scroll_code_move_the_view() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    assert_eq!(gui.code().active().unwrap().scroll_line(), 0);
    gui.scroll_code(10);
    assert_eq!(gui.code().active().unwrap().scroll_line(), 10);
    gui.scroll_code(-100);
    assert_eq!(gui.code().active().unwrap().scroll_line(), 0);
    // The cursor going down far enough scrolls the view with it.
    gui.code_mut()
        .active_mut()
        .unwrap()
        .set_cursor(Pos { line: 60, col: 0 }, false);
    gui.press_code_key(Key::Down, false, false);
    assert!(gui.code().active().unwrap().scroll_line() > 0);
}

// ------------------------------------------------------------ drawing

#[test]
fn the_text_view_draws_highlighted_tokens_in_the_code_font() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    let list = gui.draw(SCREEN, &metrics(), Vec2::new(-1.0, -1.0));
    let drawn = |text: &str, kind: TokenKind| {
        list.commands.iter().any(|c| match &c.command {
            Command::Text {
                text: t,
                size,
                color,
                ..
            } => t == text && (*size - CODE_FONT_SIZE).abs() < 0.01 && *color == token_color(kind),
            _ => false,
        })
    };
    assert!(drawn("fn", TokenKind::Keyword));
    assert!(drawn("init", TokenKind::Function));
    assert!(drawn("ModuleBuilder", TokenKind::Type));
    assert!(drawn("\"movement\"", TokenKind::String));
    assert!(
        list.commands
            .iter()
            .any(|c| matches!(&c.command, Command::Text { text, .. } if text.trim() == "1"))
    );
}

#[test]
fn a_selection_is_drawn_as_a_translucent_band() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    let band = |gui: &mut EditorGui| {
        gui.draw(SCREEN, &metrics(), Vec2::new(-1.0, -1.0))
            .commands
            .iter()
            .filter(|c| matches!(&c.command, Command::Rect { color, .. } if (color.a - 0.55).abs() < 0.01))
            .count()
    };
    assert_eq!(band(&mut gui), 0);
    gui.code_mut()
        .active_mut()
        .unwrap()
        .set_cursor(Pos { line: 0, col: 0 }, false);
    gui.code_mut()
        .active_mut()
        .unwrap()
        .set_cursor(Pos { line: 3, col: 5 }, true);
    gui.rebuild();
    assert_eq!(band(&mut gui), 4, "one band per selected line");
}

// ------------------------------------------------------------ build

#[test]
fn a_failed_build_fills_the_problems_panel_and_keeps_the_schema() {
    let fx = Fixture::new();
    let fake = Fake::returning(failed());
    let mut gui = fx.gui().with_runner(fake.clone());
    gui.set_mode(Mode::Code);
    assert_eq!(label(&gui, "problems_none"), "No problems");
    clicked(&mut gui, "build");
    assert_eq!(fake.calls().len(), 1);
    assert!(has(&gui, "problem:0") && has(&gui, "problem:1") && !has(&gui, "problems_none"));
    assert_eq!(label(&gui, "problems_summary"), "1 error, 1 warning");
    let first = label(&gui, "problem:0");
    assert!(
        first.contains("error") && first.contains("src/lib.rs:21:17") && first.contains("`rows`"),
        "{first}"
    );
    assert!(
        gui.state().status().starts_with("Build failed"),
        "{}",
        gui.state().status()
    );
    assert!(
        gui.state().module_schema().is_some(),
        "a failed build keeps the old schema"
    );
}

#[test]
fn clicking_a_problem_opens_its_file_at_the_line() {
    let fx = Fixture::new();
    let mut gui = fx.gui().with_runner(Fake::returning(failed()));
    gui.set_mode(Mode::Code);
    gui.build();
    clicked(&mut gui, "problem:0");
    let file = gui.code().active().unwrap();
    assert_eq!(file.path(), "src/lib.rs");
    assert_eq!(file.cursor(), Pos { line: 20, col: 16 });
    assert!(file.scroll_line() <= 20);
    clicked(&mut gui, "problem:1");
    assert_eq!(gui.code().active().unwrap().path(), "src/extra.rs");
    assert_eq!(gui.code().tabs().len(), 2);
}

#[test]
fn the_gutter_marks_lines_with_a_problem() {
    let fx = Fixture::new();
    let mut gui = fx.gui().with_runner(Fake::returning(failed()));
    open_lib(&mut gui);
    let count = |gui: &mut EditorGui| {
        gui.draw(SCREEN, &metrics(), Vec2::new(-1.0, -1.0))
            .commands
            .iter()
            .filter(|c| matches!(&c.command, Command::Rect { rect, color, .. } if rect.width == 3.0 && color.r > 0.9))
            .count()
    };
    assert_eq!(count(&mut gui), 0);
    gui.build();
    clicked(&mut gui, "problem:0");
    assert_eq!(count(&mut gui), 1);
}

#[test]
fn building_saves_dirty_files_first_and_ctrl_b_builds() {
    let fx = Fixture::new();
    let fake = Fake::returning(failed()).watching(fx.root().join("src/lib.rs"));
    let mut gui = fx.gui().with_runner(fake.clone());
    open_lib(&mut gui);
    gui.type_text("// before build\n", SCREEN, &metrics());
    assert!(gui.shortcut('b', true, false));
    let seen = fake.calls();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].starts_with("// before build"),
        "the runner saw the saved text"
    );
    assert!(!gui.code().active().unwrap().is_dirty());
}

#[test]
fn a_successful_build_reloads_the_module_schema() {
    let fx = Fixture::new();
    let module = fx.root().join("counter.wat");
    std::fs::write(&module, counter_module()).unwrap();
    let state = EditorState::open(Project::open(fx.root()).unwrap())
        .unwrap()
        .with_module_override(&module);
    let fake = Fake::returning(BuildOutcome {
        success: true,
        diagnostics: vec![diag(Level::Warning, "unused import", "src/lib.rs", 4, 5)],
    });
    let mut gui = EditorGui::new(state).with_runner(fake);
    gui.set_mode(Mode::Code);
    assert!(gui.state().module_schema().is_none());
    clicked(&mut gui, "build");
    let schema = gui
        .state()
        .module_schema()
        .unwrap_or_else(|| panic!("{}", gui.state().status()));
    assert_eq!(schema.components[0].name, "Counter");
    assert!(
        gui.state()
            .status()
            .starts_with("Build succeeded (1 warnings)"),
        "{}",
        gui.state().status()
    );
    assert_eq!(label(&gui, "problems_summary"), "0 errors, 1 warning");
    // The inspector's Code section now lists the module's systems for an entity.
    assert!(gui.state().module_error().is_none());
}

#[test]
fn a_clean_build_says_so() {
    let fx = Fixture::new();
    let mut gui = fx.gui().with_runner(Fake::returning(BuildOutcome {
        success: true,
        diagnostics: vec![],
    }));
    gui.set_mode(Mode::Code);
    gui.build();
    assert_eq!(label(&gui, "problems_summary"), "Build succeeded");
}

#[test]
fn a_build_is_refused_while_the_game_plays() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(&dir.path().join("game"), "toy").unwrap();
    std::fs::write(
        dir.path().join("game/scenes/main.scene"),
        r#"Scene(entities: [SceneEntity(id: 1, components: {
  "Name": ("A"),
  "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
}, dynamic: {"Counter": {"v": 0.0}})])"#,
    )
    .unwrap();
    let module = dir.path().join("counter.wat");
    std::fs::write(&module, counter_module()).unwrap();
    let state = EditorState::open(Project::open(&dir.path().join("game")).unwrap())
        .unwrap()
        .with_module_override(&module);
    let fake = Fake::returning(failed());
    let mut gui = EditorGui::new(state).with_runner(fake.clone());
    gui.state_mut().play();
    assert_eq!(
        gui.state().play_state(),
        ymer_editor::gui::PlayState::Playing,
        "{}",
        gui.state().status()
    );
    gui.build();
    assert!(fake.calls().is_empty());
    assert!(
        gui.state().status().contains("Stop the game"),
        "{}",
        gui.state().status()
    );
}

// ------------------------------------------------------------ cargo output

#[test]
fn cargo_json_becomes_diagnostics() {
    let output = [
        r#"{"reason":"compiler-artifact","target":{"name":"x"}}"#,
        "warning: not json, ignored",
        r#"{"reason":"compiler-message","message":{"level":"error","message":"cannot find value `rows`","code":{"code":"E0425"},"spans":[{"file_name":"src/lib.rs","line_start":21,"column_start":17,"is_primary":false},{"file_name":"src/lib.rs","line_start":22,"column_start":9,"is_primary":true}],"children":[]}}"#,
        r#"{"reason":"compiler-message","message":{"level":"warning","message":"unused variable: `x`","code":{"code":"unused_variables"},"spans":[{"file_name":"src\\extra.rs","line_start":2,"column_start":5,"is_primary":true}]}}"#,
        r#"{"reason":"compiler-message","message":{"level":"error","message":"aborting due to 1 previous error","code":null,"spans":[]}}"#,
        r#"{"reason":"compiler-message","message":{"level":"warning","message":"1 warning emitted","code":null,"spans":[]}}"#,
        r#"{"reason":"compiler-message","message":{"level":"error","message":"could not find `Cargo.toml`","code":null,"spans":[]}}"#,
        r#"{"reason":"build-finished","success":false}"#,
    ]
    .join("\n");
    let found = parse_cargo_json(&output);
    assert_eq!(
        found,
        vec![
            diag(
                Level::Error,
                "cannot find value `rows` [E0425]",
                "src/lib.rs",
                22,
                9
            ),
            diag(
                Level::Warning,
                "unused variable: `x` [unused_variables]",
                "src/extra.rs",
                2,
                5
            ),
            Diagnostic {
                level: Level::Error,
                message: "could not find `Cargo.toml`".into(),
                file: None,
                line: 0,
                column: 0
            },
        ]
    );
    assert_eq!(found[0].location(), "src/lib.rs:22:9");
    assert_eq!(found[2].location(), "");
}

#[test]
#[ignore = "runs real cargo for the wasm32 target (slow, needs a toolchain); run with --ignored"]
fn the_cargo_runner_reports_a_syntax_error_with_its_line() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"broken\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n[lib]\ncrate-type = [\"cdylib\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/lib.rs"),
        "pub fn ok() {}\npub fn broken( {\n}\n",
    )
    .unwrap();
    Project::create(&dir.path().join("proj"), "x").unwrap();
    // Reuse the cargo package in `dir` as the project root.
    std::fs::copy(
        dir.path().join("proj/project.ymer"),
        dir.path().join("project.ymer"),
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("scenes")).unwrap();
    let project = Project::open(dir.path()).unwrap();
    let outcome = CargoRunner::default().build(&project);
    assert!(!outcome.success);
    let first = outcome
        .diagnostics
        .iter()
        .find(|d| d.level == Level::Error)
        .expect("an error");
    assert_eq!(first.file.as_deref(), Some("src/lib.rs"));
    assert!((2..=3).contains(&first.line), "{first:?}");
}

// ------------------------------------------------------------ jump from systems

#[test]
fn clicking_a_system_in_the_inspector_opens_its_registration() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    gui.select(0);
    assert_eq!(gui.mode(), Mode::Scene);
    assert!(
        has(&gui, "code:movement"),
        "the Code section lists movement for the Walker"
    );
    clicked(&mut gui, "code:movement");
    assert_eq!(gui.mode(), Mode::Code);
    let file = gui.code().active().unwrap();
    assert_eq!(file.path(), "src/lib.rs");
    let text = file.text();
    let expected = line_of(&text, "m.system(0, \"movement\"");
    assert_eq!(file.cursor().line, expected);
    // The cursor sits on the name literal.
    assert!(
        file.line(expected)[file.cursor().col..].starts_with("\"movement\""),
        "{:?}",
        file.cursor()
    );
    assert!(
        gui.state().status().contains("src/lib.rs"),
        "{}",
        gui.state().status()
    );
}

#[test]
fn a_system_that_needs_one_more_component_also_jumps() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    gui.select(2);
    assert!(has(&gui, "code_near:movement"));
    clicked(&mut gui, "code_near:movement");
    assert_eq!(gui.mode(), Mode::Code);
    assert_eq!(gui.code().active().unwrap().path(), "src/lib.rs");
}

#[test]
fn find_system_falls_back_to_the_function_and_reports_a_miss() {
    let fx = Fixture::new();
    let ed = CodeEditor::open(fx.root());
    let (path, line, col) = ed.find_system("helper_sys").unwrap();
    assert_eq!((path.as_str(), line, col), ("src/extra.rs", 1, 8));
    // Prefix matches do not count: `fn helper_sys` is not `fn helper`.
    assert!(ed.find_system("helper").is_none());
    assert!(ed.find_system("nope").is_none());
    let mut gui = fx.gui();
    gui.jump_to_system("nope");
    assert!(
        gui.state()
            .status()
            .contains("No source found for system nope"),
        "{}",
        gui.state().status()
    );
    assert_eq!(gui.mode(), Mode::Scene);
}

#[test]
fn the_registration_is_found_when_the_name_is_on_a_later_line() {
    let fx = Fixture::new();
    std::fs::write(
        fx.root().join("src/extra.rs"),
        "fn init(m: &mut M) {\n    m.system(\n        7,\n        \"spread\",\n        &[],\n        &[],\n        |_, _| {},\n    );\n}\n",
    )
    .unwrap();
    let ed = CodeEditor::open(fx.root());
    let (path, line, _) = ed.find_system("spread").unwrap();
    assert_eq!((path.as_str(), line), ("src/extra.rs", 4));
}

// ------------------------------------------------------------ scaffolding

/// Checks the text-level shape the guest API expects of `m.component(...)`.
fn assert_component_decl(text: &str, name: &str) {
    let line = text
        .lines()
        .find(|l| l.contains("m.component("))
        .unwrap_or_else(|| panic!("no component in {text}"));
    let line = line.trim();
    assert!(
        line.starts_with(&format!("m.component(\"{name}\", &[(")),
        "{line}"
    );
    assert!(line.contains("FieldType::"), "{line}");
    assert!(line.contains("r#\"{") && line.ends_with("}\"#);"), "{line}");
    assert_eq!(line.matches('(').count(), line.matches(')').count());
    assert_eq!(line.matches('[').count(), line.matches(']').count());
}

/// `m.system(<id>, "<name>", &[..], &[..], |dt, rows| {` ... `});`, balanced.
fn assert_system_decl(text: &str, id: u32, name: &str) {
    let head = text
        .lines()
        .find(|l| l.contains("m.system("))
        .unwrap_or_else(|| panic!("no system in {text}"));
    let head = head.trim();
    assert!(
        head.starts_with(&format!("m.system({id}, \"{name}\", &[")),
        "{head}"
    );
    assert!(head.contains("], &["), "{head}");
    assert!(head.ends_with("|_dt, rows| {"), "{head}");
    assert!(text.trim_end().ends_with("});"), "{text}");
    assert_eq!(text.matches('{').count(), text.matches('}').count());
    assert_eq!(text.matches('(').count(), text.matches(')').count());
}

fn insert_point(gui: &mut EditorGui, needle: &str) {
    let file = gui.code_mut().active_mut().unwrap();
    let line = line_of(&file.text(), needle);
    let end = file.line(line).chars().count();
    file.set_cursor(Pos { line, col: end }, false);
}

#[test]
fn new_component_inserts_a_declaration_after_the_cursor_line_and_selects_its_name() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    insert_point(&mut gui, "fn init(m: &mut ModuleBuilder) {");
    clicked(&mut gui, "new_component");
    let file = gui.code().active().unwrap();
    let text = file.text();
    let at = line_of(&text, "m.component(\"NewComponent\"");
    assert_eq!(at, line_of(&text, "fn init(") + 1);
    assert!(
        file.line(at)
            .starts_with("    m.component(\"NewComponent\""),
        "indented one level: {}",
        file.line(at)
    );
    assert_component_decl(
        &text[text.find("m.component(\"NewComponent\"").unwrap()..],
        "NewComponent",
    );
    assert_eq!(file.selected_text().as_deref(), Some("NewComponent"));
    assert!(file.is_dirty());
    // A second one gets a fresh name.
    insert_point(&mut gui, "m.component(\"NewComponent\"");
    clicked(&mut gui, "new_component");
    assert!(
        gui.code()
            .active()
            .unwrap()
            .text()
            .contains("m.component(\"NewComponent2\"")
    );
    // The whole insertion is one undo step.
    assert!(gui.shortcut('z', true, false));
    assert!(
        !gui.code()
            .active()
            .unwrap()
            .text()
            .contains("NewComponent2")
    );
}

#[test]
fn new_system_uses_the_next_free_id_and_a_fresh_name() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    open_lib(&mut gui);
    insert_point(&mut gui, "m.component(\"Lifetime\"");
    clicked(&mut gui, "new_system");
    let file = gui.code().active().unwrap();
    let text = file.text();
    // The sandbox uses ids 0, 1 and 2.
    let from = text.find("// Runs every frame").expect("template");
    let to = from + text[from..].find("    });").expect("end of the template") + "    });".len();
    assert_system_decl(&text[from..to].replace("\n    ", "\n"), 3, "new_system");
    assert_eq!(file.selected_text().as_deref(), Some("new_system"));
    assert!(
        file.line(file.cursor().line)
            .trim_start()
            .starts_with("m.system(3, \"new_system\"")
    );
    insert_point(&mut gui, "m.component(\"Lifetime\"");
    gui.code_mut().new_system(None).unwrap();
    assert!(
        gui.code()
            .active()
            .unwrap()
            .text()
            .contains("m.system(4, \"new_system2\"")
    );
}

#[test]
fn scaffolding_on_a_blank_line_replaces_it_and_needs_an_open_file() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    gui.set_mode(Mode::Code);
    clicked(&mut gui, "new_component");
    assert!(
        gui.state().status().contains("Open a source file"),
        "{}",
        gui.state().status()
    );

    gui.code_mut().open_file("src/lib.rs").unwrap();
    // The blank line after `ymer_core::declare_module!(init, ui);`.
    let text = gui.code().active().unwrap().text();
    let blank = line_of(&text, "declare_module!") + 1;
    assert!(gui.code().active().unwrap().line(blank).is_empty());
    gui.code_mut().active_mut().unwrap().set_cursor(
        Pos {
            line: blank,
            col: 0,
        },
        false,
    );
    let lines_before = gui.code().active().unwrap().line_count();
    gui.code_mut().new_component(None).unwrap();
    let file = gui.code().active().unwrap();
    assert!(
        file.line(blank).starts_with("m.component(\"NewComponent\""),
        "{}",
        file.line(blank)
    );
    assert_eq!(
        file.line_count(),
        lines_before,
        "the blank line was used, not pushed down"
    );
}

#[test]
fn the_new_declaration_is_what_the_schema_loader_would_accept_by_shape() {
    // Text level only: the template names exist once and are quoted.
    let component = ymer_editor::gui::component_template("Health");
    assert_eq!(
        component,
        "m.component(\"Health\", &[(\"value\", FieldType::F32)], r#\"{\"value\":0.0}\"#);"
    );
    let system = ymer_editor::gui::system_template(5, "regen");
    assert_system_decl(&system, 5, "regen");
    assert_eq!(system.lines().count(), 6);
}

#[test]
fn the_mono_font_advances_exactly_one_grid_column() {
    use ymer_editor::gui::{CHAR_W, MONO_FONT};
    use ymer_ui::FontAtlas;

    let mut atlas = FontAtlas::from_font_bytes(MONO_FONT.to_vec(), 256, 256).unwrap();
    for ch in ['M', 'i', '.', ' '] {
        let advance = atlas.glyph(ch, CODE_FONT_SIZE).unwrap().advance;
        assert!(
            (advance - CHAR_W).abs() < 0.02,
            "{ch:?} advances {advance}, the grid is {CHAR_W}"
        );
    }
}

#[test]
fn a_project_without_a_game_module_offers_to_create_one() {
    let fx = Fixture::new();
    std::fs::remove_file(fx.root().join("Cargo.toml")).unwrap();
    std::fs::remove_dir_all(fx.root().join("src")).unwrap();
    let mut gui = fx.gui();
    gui.set_mode(Mode::Code);
    assert!(
        has(&gui, "create_module"),
        "button when Cargo.toml is missing"
    );
    clicked(&mut gui, "create_module");
    assert!(fx.root().join("Cargo.toml").is_file());
    assert!(fx.root().join("src/lib.rs").is_file());
    assert!(
        !has(&gui, "create_module"),
        "button is gone once the module exists"
    );
    assert_eq!(
        gui.code().active().map(|f| f.path().to_string()),
        Some("src/lib.rs".to_string())
    );
}

#[test]
fn a_project_with_a_game_module_has_no_create_button() {
    let fx = Fixture::new();
    let mut gui = fx.gui();
    gui.set_mode(Mode::Code);
    assert!(!has(&gui, "create_module"));
}

// ------------------------------------- a module crate beside `build/` (Askr)

/// The sandbox with its crate moved to `module/` and `game.module` set to
/// `module/build/sandbox.wasm`, as Askr lays it out.
fn module_dir_fixture() -> Fixture {
    let fx = Fixture::new();
    let root = fx.root();
    std::fs::create_dir_all(root.join("module")).unwrap();
    std::fs::rename(root.join("Cargo.toml"), root.join("module/Cargo.toml")).unwrap();
    std::fs::rename(root.join("src"), root.join("module/src")).unwrap();
    let mut project = Project::open(root).unwrap();
    project.game = Some(ymer_editor::project::Game {
        module: "module/build/sandbox.wasm".into(),
    });
    project.save().unwrap();
    fx
}

#[test]
fn the_code_section_shows_the_module_crate_beside_build() {
    let fx = module_dir_fixture();
    let mut gui = fx.gui();
    gui.set_mode(Mode::Code);
    assert_eq!(gui.code().root(), fx.root().join("module"));
    assert!(
        gui.code().files().contains(&"src/lib.rs".to_string()),
        "{:?}",
        gui.code().files()
    );
    assert!(!has(&gui, "create_module"));
}

#[test]
fn create_module_writes_into_the_module_crate_directory() {
    let fx = module_dir_fixture();
    std::fs::remove_dir_all(fx.root().join("module")).unwrap();
    let mut gui = fx.gui();
    gui.set_mode(Mode::Code);
    assert!(has(&gui, "create_module"));
    clicked(&mut gui, "create_module");
    assert!(fx.root().join("module/Cargo.toml").is_file());
    assert!(fx.root().join("module/src/lib.rs").is_file());
    assert!(!fx.root().join("Cargo.toml").exists());
}

#[test]
fn cargo_runner_builds_in_the_module_crate_and_installs_the_wasm() {
    use std::os::unix::process::ExitStatusExt;
    let fx = module_dir_fixture();
    let built = fx
        .root()
        .join("target/wasm32-unknown-unknown/release/sandbox.wasm");
    std::fs::create_dir_all(built.parent().unwrap()).unwrap();
    std::fs::write(&built, b"\0asm\x01\0\0\0").unwrap();
    let seen = Arc::new(Mutex::new(None));
    let (seen2, built2) = (Arc::clone(&seen), built.clone());
    let mut runner = CargoRunner::with_command(move |dir: &Path| {
        *seen2.lock().unwrap() = Some(dir.to_path_buf());
        let line = serde_json::json!({
            "reason": "compiler-artifact",
            "manifest_path": dir.join("Cargo.toml"),
            "target": {"kind": ["cdylib"]},
            "filenames": [built2],
        });
        Ok(std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: format!("{line}\n").into_bytes(),
            stderr: Vec::new(),
        })
    });
    let project = Project::open(fx.root()).unwrap();
    let outcome = runner.build(&project);
    assert!(outcome.success, "{outcome:?}");
    assert_eq!(seen.lock().unwrap().clone(), Some(fx.root().join("module")));
    let installed = fx.root().join("module/build/sandbox.wasm");
    assert_eq!(runner.artifact(), Some(installed.clone()));
    assert_eq!(std::fs::read(installed).unwrap(), b"\0asm\x01\0\0\0");
}

#[test]
fn cargo_runner_names_the_module_crate_when_it_has_no_cargo_toml() {
    let fx = module_dir_fixture();
    std::fs::remove_file(fx.root().join("module/Cargo.toml")).unwrap();
    let mut runner = CargoRunner::with_command(|_: &Path| panic!("cargo must not run"));
    let outcome = runner.build(&Project::open(fx.root()).unwrap());
    assert!(!outcome.success);
    let message = &outcome.diagnostics[0].message;
    assert!(
        message.contains("module") && message.contains("Cargo.toml"),
        "{message}"
    );
}
