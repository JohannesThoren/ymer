//! Renders the GUI editor to PNG files without a window.
//!
//!     cargo run -p ymer-editor --example editor_shot -- /tmp/editor-shots [project] [game.wasm]
//!
//! `editor_scale1.png` (1280x720, scale 1), `editor_scale15.png` (1920x1080, scale 1.5)
//! and `editor_scale2.png` (2560x1440, scale 2) show the same project at the same
//! logical size (1280x720), with the Walker selected; `editor_scale*_code.png` are the
//! Code mode with a selection at the same scales. Picking is checked by clicking the
//! sprite at each scale through the input translator.
//! With a prebuilt game module (third argument, or the sandbox build in
//! `/tmp/sandbox-target-editor`) it also writes `editor_play0.png` (just after
//! pressing Play) and `editor_play60.png` (after 60 steps of 1/60 s), and
//! `editor_code.png` / `editor_code_added.png` (the inspector's Code section,
//! before and after adding a component that makes a system apply), and
//! `editor_source.png` (Code mode with the sandbox source open, a selection,
//! highlighting and a diagnostic from a fake build in the Problems panel).
//! With the prebuilt `examples/bob-mod` (fourth argument, or
//! `/tmp/bob-target/wasm32-unknown-unknown/release/bob_mod.wasm`) as well, it writes
//! `editor_mods.png`: the sandbox with the mod copied into a temporary `mods/`, the
//! Walker selected after adding the mod's component.

use std::path::PathBuf;

use anyhow::Result;
use ymer_editor::gui::{
    BuildOutcome, BuildRunner, Diagnostic, EditorGui, EditorState, Level, Mode, Pos, SoftRenderer,
    render_gui, render_png,
};
use ymer_editor::project::Project;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "editor-shots".to_string()));
    let root = args.next().map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox")
    });
    std::fs::create_dir_all(&out)?;

    let mut state = EditorState::open(Project::open(&root)?)?;
    state.select(0);
    let path = out.join("editor.png");
    render_png(state, 1280, 720, &path)?;
    println!("wrote {}", path.display());

    // A second shot with the entity that has the most components.
    let mut state = EditorState::open(Project::open(&root)?)?;
    state.select(1);
    let path = out.join("editor_entity1.png");
    render_png(state, 1280, 720, &path)?;
    println!("wrote {}", path.display());

    scale_shots(&root, &out)?;
    edit_shot(&root, &out)?;
    source_shot(&root, &out)?;
    welcome_shots(&root, &out)?;

    let wasm = args.next().map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from("/tmp/sandbox-target-editor/wasm32-unknown-unknown/release/sandbox.wasm")
    });
    if wasm.is_file() {
        code_shots(&root, &wasm, &out)?;
        let bob = args.next().map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from("/tmp/bob-target/wasm32-unknown-unknown/release/bob_mod.wasm")
        });
        if bob.is_file() {
            mods_shot(&root, &wasm, &bob, &out)?;
        } else {
            println!("no mod module at {}; skipping the mods shot", bob.display());
        }
        let state = EditorState::open(Project::open(&root)?)?.with_module_override(&wasm);
        let mut gui = EditorGui::new(state);
        gui.select(0);
        gui.state_mut().play();
        let (next, image) = render_gui(gui, 1280, 720)?;
        gui = next;
        let path = out.join("editor_play0.png");
        image.save(&path)?;
        println!("wrote {}", path.display());

        for _ in 0..60 {
            gui.state_mut().step(1.0 / 60.0);
        }
        gui.rebuild();
        let (_, image) = render_gui(gui, 1280, 720)?;
        let path = out.join("editor_play60.png");
        image.save(&path)?;
        println!("wrote {}", path.display());
    } else {
        println!(
            "no game module at {}; skipping the play shots",
            wasm.display()
        );
    }
    Ok(())
}

/// `editor_welcome.png` (the start page with two recent projects and the error
/// from trying to open a folder that is not a project), `editor_new_project.png`
/// (the New project form with a validation message) and `editor_confirm.png`
/// (the "Discard changes?" question). Nothing is written outside a temp dir.
fn welcome_shots(root: &std::path::Path, out: &std::path::Path) -> Result<()> {
    use ymer_editor::app::EditorApp;
    use ymer_editor::gui::SoftRenderer;
    use ymer_editor::recents::Recents;
    use ymer_ui::Vec2;

    let tmp = tempfile::tempdir()?;
    let second = tmp.path().join("platformer");
    Project::create(&second, "platformer")?;
    let not_a_project = tmp.path().join("holiday-photos");
    std::fs::create_dir_all(&not_a_project)?;

    let mut recents = Recents::in_memory();
    recents.add(&second);
    recents.add(&std::fs::canonicalize(root)?);
    let mut app = EditorApp::new(recents);
    let mut renderer = SoftRenderer::new()?;
    let off = Vec2::new(-1.0, -1.0);

    app.set_path_text(&not_a_project.display().to_string());
    app.submit_path();
    let path = out.join("editor_welcome.png");
    app.render(&mut renderer, 1280, 720, off)?.save(&path)?;
    println!("wrote {}", path.display());

    app.show_new_project();
    app.set_new_name("my-game");
    app.set_new_folder("/home/johannes/games");
    app.set_new_name("my/game");
    app.submit_new_project();
    let path = out.join("editor_new_project.png");
    app.render(&mut renderer, 1280, 720, off)?.save(&path)?;
    println!("wrote {}", path.display());

    // The question: a project with an unsaved change is being closed.
    let mut app = EditorApp::new(Recents::in_memory());
    app.open(root)?;
    app.gui_mut()
        .expect("the project is open")
        .state_mut()
        .add_entity()
        .map_err(anyhow::Error::msg)?;
    app.request_close();
    let path = out.join("editor_confirm.png");
    app.render(&mut renderer, 1280, 720, off)?.save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}

/// `editor_edit.png`: an edited translation, an added entity and a selection
/// made by clicking in the viewport. Nothing is saved.
fn edit_shot(root: &std::path::Path, out: &std::path::Path) -> Result<()> {
    use ymer_ui::{MonospaceMetrics, Vec2};

    let mut gui = EditorGui::new(EditorState::open(Project::open(root)?)?);
    let (metrics, size) = (MonospaceMetrics::default(), Vec2::new(1280.0, 720.0));
    gui.select(0);
    let state = gui.state_mut();
    state
        .set_field(0, "Transform", "translation", "1.5, -1, 0")
        .map_err(anyhow::Error::msg)?;
    let added = state.add_entity().map_err(anyhow::Error::msg)?;
    state
        .set_field(added, "Name", "value", "New entity")
        .map_err(anyhow::Error::msg)?;
    gui.rebuild();
    // Select the marker (entity 2) by clicking its sprite.
    let view = gui
        .rect_of("viewport_view", size, &metrics)
        .expect("viewport");
    let (w, h) = (view.width.round() as u32, view.height.round() as u32);
    let (x, y) = gui.state_mut().entity_pixel(2, w, h).expect("sprite");
    gui.click_at(
        Vec2::new(view.x.round() + x, view.y.round() + y),
        size,
        &metrics,
    );
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_edit.png");
    image.save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}

/// `editor_code.png`: the Walker with the Code section. `editor_code_added.png`:
/// the Marker after giving it `Velocity`, which makes `movement` run on it.
/// Nothing is saved.
fn code_shots(root: &std::path::Path, wasm: &std::path::Path, out: &std::path::Path) -> Result<()> {
    let mut state = EditorState::open(Project::open(root)?)?.with_module_override(wasm);
    state.reload_module();
    println!("{}", state.status());
    let mut gui = EditorGui::new(state);
    gui.select(0);
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_code.png");
    image.save(&path)?;
    println!("wrote {}", path.display());

    let mut state = EditorState::open(Project::open(root)?)?.with_module_override(wasm);
    state.reload_module();
    let mut gui = EditorGui::new(state);
    gui.select(2);
    gui.state_mut()
        .add_component(2, "Velocity")
        .map_err(anyhow::Error::msg)?;
    gui.rebuild();
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_code_added.png");
    image.save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}

/// `editor_mods.png`: the sandbox project with `examples/bob-mod` in its `mods/`
/// (a temporary copy, so the example project stays untouched). The Walker is
/// selected after adding `bob/Bob`, so the Code section lists the game's systems
/// and the mod's `bob`. Nothing is saved.
fn mods_shot(
    root: &std::path::Path,
    wasm: &std::path::Path,
    bob_wasm: &std::path::Path,
    out: &std::path::Path,
) -> Result<()> {
    fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_dir(&entry.path(), &target)?;
            } else {
                std::fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
    }

    use ymer_ui::{MonospaceMetrics, Vec2};

    let temp = tempfile::tempdir()?;
    let project = temp.path();
    std::fs::copy(root.join("project.ymer"), project.join("project.ymer"))?;
    copy_dir(&root.join("scenes"), &project.join("scenes"))?;
    copy_dir(&root.join("textures"), &project.join("textures"))?;
    // The mod folder as `mod.json` names the module.
    let mod_src = root.join("../bob-mod");
    let manifest = std::fs::read_to_string(mod_src.join("mod.json"))?;
    let module = serde_json::from_str::<serde_json::Value>(&manifest)?["module"]
        .as_str()
        .unwrap_or("bob.wasm")
        .to_string();
    let mod_dir = project.join("mods/bob");
    std::fs::create_dir_all(&mod_dir)?;
    std::fs::write(mod_dir.join("mod.json"), manifest)?;
    std::fs::copy(bob_wasm, mod_dir.join(&module))?;

    let mut state = EditorState::open(Project::open(project)?)?.with_module_override(wasm);
    state.reload_module();
    println!("{}", state.status());
    state
        .add_component(0, "bob/Bob")
        .map_err(anyhow::Error::msg)?;
    let mut gui = EditorGui::new(state);
    gui.select(0);
    // Click the mod's system line: the status bar shows what the panel clips.
    let (metrics, size) = (MonospaceMetrics::default(), Vec2::new(1280.0, 720.0));
    let line = gui
        .rect_of("modcode:bob:bob", size, &metrics)
        .expect("the mod's system line");
    gui.click_at(line.center(), size, &metrics);
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_mods.png");
    image.save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}

/// A build that "fails" with fixed messages, so the shot needs no cargo.
struct FakeBuild(Vec<Diagnostic>);

impl BuildRunner for FakeBuild {
    fn build(&mut self, _project: &Project) -> BuildOutcome {
        BuildOutcome {
            success: false,
            diagnostics: self.0.clone(),
        }
    }
}

/// `editor_source.png`: Code mode with `src/lib.rs` open, the movement system
/// selected, and two diagnostics from a fake build. Nothing is saved.
fn source_shot(root: &std::path::Path, out: &std::path::Path) -> Result<()> {
    use ymer_script::Description;
    use ymer_ui::{MonospaceMetrics, Vec2};

    let source = std::fs::read_to_string(root.join("src/lib.rs"))?;
    let line_of = |needle: &str| {
        source
            .lines()
            .position(|l| l.contains(needle))
            .expect(needle)
    };
    let diagnostics = vec![
        Diagnostic {
            level: Level::Error,
            message: "mismatched types: expected `f32`, found `[f32; 3]` [E0308]".into(),
            file: Some("src/lib.rs".into()),
            line: line_of("p[i] += v[i] * dt;") + 1,
            column: 17,
        },
        Diagnostic {
            level: Level::Warning,
            message: "unused variable: `t` [unused_variables]".into(),
            file: Some("src/lib.rs".into()),
            line: line_of("let t = guest::time_seconds();") + 1,
            column: 13,
        },
    ];
    let schema = Description::from_json(
        br#"{"components":[
        {"name":"Position","fields":[{"name":"pos","type":"f32x3"}],"default":{"pos":[0.0,0.0,0.0]}},
        {"name":"Velocity","fields":[{"name":"vel","type":"f32x3"}],"default":{"vel":[0.0,0.0,0.0]}},
        {"name":"Lifetime","fields":[{"name":"seconds","type":"f32"}],"default":{"seconds":1.0}}],
        "systems":[{"id":0,"name":"movement","reads":["Velocity"],"writes":["Position"]},
        {"id":2,"name":"sync_transform","reads":["Position"],"writes":["Transform"]},
        {"id":1,"name":"lifetime","reads":["Lifetime"],"writes":["Lifetime"]}]}"#,
    )
    .map_err(anyhow::Error::msg)?;
    let state = EditorState::open(Project::open(root)?)?.with_module_schema(schema);
    let mut gui = EditorGui::new(state).with_runner(FakeBuild(diagnostics));
    gui.select(0);
    // The inspector's system link opens the source at its registration.
    gui.jump_to_system("movement");
    gui.set_mode(Mode::Code);
    gui.build();
    let (metrics, size) = (MonospaceMetrics::default(), Vec2::new(1280.0, 720.0));
    // The movement system's loop, selected.
    let start = line_of("for r in 0..rows.len() {");
    let file = gui.code_mut().active_mut().expect("src/lib.rs is open");
    file.select_range(
        Pos {
            line: start,
            col: 8,
        },
        Pos {
            line: start + 5,
            col: 9,
        },
    );
    gui.rebuild();
    gui.draw(size, &metrics, Vec2::new(-1.0, -1.0));
    let (_, image) = render_gui(gui, 1280, 720)?;
    let path = out.join("editor_source.png");
    image.save(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}

/// The same project at UI scale 1, 1.5 and 2 (the physical size is the logical
/// 1280x720 times the scale), scene and code views. The selection is made by
/// clicking the Walker's sprite in physical pixels, which proves hit testing.
fn scale_shots(root: &std::path::Path, out: &std::path::Path) -> Result<()> {
    use ymer_editor::app::EditorApp;
    use ymer_editor::app::input::{InputEvent, InputTranslator, MouseButton};
    use ymer_editor::recents::Recents;
    use ymer_ui::{MonospaceMetrics, Vec2};

    let logical = Vec2::new(1280.0, 720.0);
    let m = MonospaceMetrics::default();
    for (scale, tag) in [(1.0f32, "1"), (1.5, "15"), (2.0, "2")] {
        let (w, h) = ((1280.0 * scale) as u32, (720.0 * scale) as u32);
        let mut app = EditorApp::new(Recents::in_memory());
        app.open(root)?;
        app.set_system_scale(f64::from(scale));
        let mut renderer = SoftRenderer::new()?;
        let mut input = InputTranslator::default();
        let physical = Vec2::new(w as f32, h as f32);

        // Click the Walker's sprite (entity 0), in physical pixels.
        let view = app
            .gui()
            .expect("open")
            .rect_of("viewport_view", logical, &m)
            .expect("viewport");
        let (vw, vh) = (view.width.round() as u32, view.height.round() as u32);
        let (x, y) = app
            .gui_mut()
            .expect("open")
            .state_mut()
            .entity_pixel(0, vw, vh)
            .expect("sprite");
        let at = Vec2::new(view.x.round() + x, view.y.round() + y) * scale;
        input.translate(&mut app, InputEvent::PointerMoved(at), physical, &m);
        for pressed in [true, false] {
            input.translate(
                &mut app,
                InputEvent::PointerButton {
                    pressed,
                    button: MouseButton::Left,
                },
                physical,
                &m,
            );
        }
        let selected = app.gui().expect("open").state().selected();
        anyhow::ensure!(selected == Some(0), "scale {scale}: picked {selected:?}");
        let path = out.join(format!("editor_scale{tag}.png"));
        app.render(&mut renderer, w, h, input.pointer())?
            .save(&path)?;
        println!("wrote {} (picked entity {selected:?})", path.display());

        // Code mode with a selection that spans a few lines.
        let gui = app.gui_mut().expect("open");
        gui.set_mode(Mode::Code);
        gui.code_mut()
            .open_file("src/lib.rs")
            .map_err(anyhow::Error::msg)?;
        let file = gui.code_mut().active_mut().expect("src/lib.rs is open");
        file.select_range(Pos { line: 12, col: 4 }, Pos { line: 15, col: 20 });
        gui.rebuild();
        let path = out.join(format!("editor_scale{tag}_code.png"));
        app.render(&mut renderer, w, h, input.pointer())?
            .save(&path)?;
        println!("wrote {}", path.display());
    }
    Ok(())
}
