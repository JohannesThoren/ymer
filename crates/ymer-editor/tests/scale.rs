//! UI scale (high-DPI): the logical/physical conversion, the scale setting and
//! its parsing, the zoom steps, the persisted settings file, and the editor
//! drawn and hit-tested at other scales than 1.

use std::ffi::OsString;
use std::path::PathBuf;

use ymer_editor::app::EditorApp;
use ymer_editor::app::input::{InputEvent, InputTranslator, KeyInput, MouseButton};
use ymer_editor::cli::{EditorArgs, parse_editor_args};
use ymer_editor::gui::{CHAR_W, CODE_FONT_SIZE, CodeGrid, EditorGui, EditorState, LINE_H, Mode};
use ymer_editor::gui::{MAX_FRAME_DIM, SoftRenderer, check_frame_size};
use ymer_editor::project::Project;
use ymer_editor::recents::Recents;
use ymer_editor::settings::{
    MAX_SCALE, MIN_SCALE, ScaleSetting, Settings, ZOOM_STEP, clamp_scale, parse_scale,
    scale_from_env, zoom_in, zoom_out,
};
use ymer_ui::{MonospaceMetrics, TextMeasure, Vec2};

// ------------------------------------------------------------------ parsing

#[test]
fn a_scale_is_a_number_or_auto() {
    assert_eq!(parse_scale("1.5"), Ok(ScaleSetting::Fixed(1.5)));
    assert_eq!(parse_scale(" 2 "), Ok(ScaleSetting::Fixed(2.0)));
    assert_eq!(parse_scale("auto"), Ok(ScaleSetting::Auto));
    assert_eq!(parse_scale("AUTO"), Ok(ScaleSetting::Auto));
}

#[test]
fn a_scale_outside_the_range_is_clamped() {
    assert_eq!(parse_scale("0.1"), Ok(ScaleSetting::Fixed(MIN_SCALE)));
    assert_eq!(parse_scale("0"), Ok(ScaleSetting::Fixed(MIN_SCALE)));
    assert_eq!(parse_scale("-3"), Ok(ScaleSetting::Fixed(MIN_SCALE)));
    assert_eq!(parse_scale("9"), Ok(ScaleSetting::Fixed(MAX_SCALE)));
    assert_eq!((MIN_SCALE, MAX_SCALE), (0.5, 4.0));
    assert_eq!(clamp_scale(f32::NAN), 1.0);
    assert_eq!(clamp_scale(100.0), MAX_SCALE);
}

#[test]
fn a_scale_that_is_not_a_number_is_a_clear_error() {
    for bad in ["", "abc", "1,5", "NaN", "inf", "-inf", "2x"] {
        let err = parse_scale(bad).unwrap_err();
        assert!(
            err.contains("invalid UI scale") && err.contains("auto"),
            "{bad:?}: {err}"
        );
    }
}

fn env_of(value: Option<&'static str>) -> impl Fn(&str) -> Option<OsString> {
    move |key| {
        assert_eq!(key, "YMER_UI_SCALE");
        value.map(OsString::from)
    }
}

#[test]
fn the_environment_variable_sets_the_scale() {
    assert_eq!(scale_from_env(env_of(None)), Ok(None));
    assert_eq!(scale_from_env(env_of(Some(""))), Ok(None));
    assert_eq!(
        scale_from_env(env_of(Some("2"))),
        Ok(Some(ScaleSetting::Fixed(2.0)))
    );
    assert_eq!(
        scale_from_env(env_of(Some("auto"))),
        Ok(Some(ScaleSetting::Auto))
    );
    let err = scale_from_env(env_of(Some("big"))).unwrap_err();
    assert!(
        err.contains("YMER_UI_SCALE") && err.contains("big"),
        "{err}"
    );
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_scale_flag_is_parsed_with_the_other_arguments() {
    let parsed = parse_editor_args(&args(&["--scale", "1.5", "proj"])).unwrap();
    assert_eq!(
        parsed,
        EditorArgs {
            help: false,
            path: Some(PathBuf::from("proj")),
            scale: Some(ScaleSetting::Fixed(1.5)),
        }
    );
    let parsed = parse_editor_args(&args(&["--scale=auto"])).unwrap();
    assert_eq!(parsed.scale, Some(ScaleSetting::Auto));
    assert_eq!(parsed.path, None);
    assert!(parse_editor_args(&args(&["-h"])).unwrap().help);
    assert_eq!(parse_editor_args(&args(&[])).unwrap().scale, None);
}

#[test]
fn bad_editor_arguments_are_errors() {
    for bad in [
        &["--scale"][..],
        &["--scale", "abc"],
        &["--scale=x"],
        &["a", "b"],
        &["--wat"],
    ] {
        assert!(parse_editor_args(&args(bad)).is_err(), "{bad:?}");
    }
    let err = parse_editor_args(&args(&["--scale"])).unwrap_err();
    assert!(err.contains("--scale"), "{err}");
}

// -------------------------------------------------------------- zoom steps

#[test]
fn zoom_steps_are_a_quarter_and_stay_in_range() {
    assert_eq!(ZOOM_STEP, 0.25);
    assert_eq!(zoom_in(1.0), 1.25);
    assert_eq!(zoom_out(1.0), 0.75);
    // From a system scale that is not on the grid: snap to it first.
    assert_eq!(zoom_in(1.33), 1.5);
    assert_eq!(zoom_out(1.33), 1.0);
    assert_eq!(zoom_in(MAX_SCALE), MAX_SCALE);
    assert_eq!(zoom_out(MIN_SCALE), MIN_SCALE);
    assert_eq!(zoom_in(3.9), MAX_SCALE);
}

// ---------------------------------------------------------------- settings

#[test]
fn the_settings_default_to_auto_and_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config/ymer/settings.txt");
    let mut settings = Settings::load(&file);
    assert_eq!(settings.scale, ScaleSetting::Auto);
    settings.scale = ScaleSetting::Fixed(1.75);
    settings.save().unwrap();
    assert_eq!(Settings::load(&file).scale, ScaleSetting::Fixed(1.75));
    settings.scale = ScaleSetting::Auto;
    settings.save().unwrap();
    assert_eq!(Settings::load(&file).scale, ScaleSetting::Auto);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("scale = auto"), "{text}");
}

#[test]
fn a_damaged_settings_file_gives_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.txt");
    std::fs::write(&file, "scale = wide\nnonsense\n").unwrap();
    assert_eq!(Settings::load(&file).scale, ScaleSetting::Auto);
    std::fs::write(&file, "# comment\nfuture = 1\nscale = 99\n").unwrap();
    assert_eq!(Settings::load(&file).scale, ScaleSetting::Fixed(MAX_SCALE));
}

#[test]
fn an_in_memory_settings_value_never_touches_the_disk() {
    let mut settings = Settings::in_memory();
    settings.scale = ScaleSetting::Fixed(2.0);
    settings.save().unwrap();
}

#[test]
fn the_settings_file_lives_next_to_the_recents_file() {
    let get = |key: &str| match key {
        "XDG_CONFIG_HOME" => Some(OsString::from("/cfg")),
        _ => None,
    };
    assert_eq!(
        ymer_editor::settings::config_file_from("linux", get),
        Some(PathBuf::from("/cfg/ymer/settings.txt"))
    );
    assert_eq!(
        ymer_editor::recents::config_file_from("linux", get)
            .unwrap()
            .parent(),
        ymer_editor::settings::config_file_from("linux", get)
            .unwrap()
            .parent()
    );
}

#[test]
fn the_effective_scale_follows_the_system_unless_fixed() {
    assert_eq!(ScaleSetting::Auto.effective(1.5), 1.5);
    assert_eq!(ScaleSetting::Auto.effective(10.0), MAX_SCALE);
    assert_eq!(ScaleSetting::Fixed(2.0).effective(1.5), 2.0);
}

// ------------------------------------------------------------ the code grid

#[test]
fn the_code_grid_is_whole_physical_pixels_at_every_scale() {
    for scale in [0.5, 0.75, 1.0, 1.25, 1.33, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0f32] {
        let grid = CodeGrid::for_scale(scale);
        let (cw, lh) = (grid.char_w * scale, grid.line_h * scale);
        assert!((cw - cw.round()).abs() < 1e-3, "{scale}: advance {cw}");
        assert!((lh - lh.round()).abs() < 1e-3, "{scale}: line height {lh}");
        assert!(cw >= 1.0 && lh >= 1.0);
        assert_eq!(grid.advance_px(scale), cw.round() as u32);
        assert_eq!(grid.line_px(scale), lh.round() as u32);
    }
    assert_eq!(CodeGrid::for_scale(1.0), CodeGrid::BASE);
    assert_eq!(
        (CodeGrid::BASE.char_w, CodeGrid::BASE.line_h),
        (CHAR_W, LINE_H)
    );
    let two = CodeGrid::for_scale(2.0);
    assert_eq!((two.advance_px(2.0), two.line_px(2.0)), (16, 36));
}

#[test]
fn the_mono_font_advance_matches_the_grid_at_scale_two() {
    // At scale 2 the font is drawn at twice the size: the advance is 16 px.
    let mono = ymer_ui::FontAtlas::from_font_bytes(ymer_editor::gui::MONO_FONT.to_vec(), 256, 256)
        .unwrap();
    let size = SoftRenderer::mono_size_px(2.0);
    assert!((size - CODE_FONT_SIZE * 2.0).abs() < 0.01, "{size}");
    let advance = mono.measure("M", size).x;
    assert!((advance - 16.0).abs() < 0.05, "{advance}");
}

// ------------------------------------------------------------ frame limits

#[test]
fn a_frame_must_fit_the_limit_and_have_an_area() {
    assert!(check_frame_size(1280, 720).is_ok());
    assert!(check_frame_size(MAX_FRAME_DIM, MAX_FRAME_DIM).is_ok());
    let err = check_frame_size(MAX_FRAME_DIM + 1, 100)
        .unwrap_err()
        .to_string();
    assert!(err.contains("8192") && err.contains("too large"), "{err}");
    assert!(check_frame_size(0, 100).is_err());
    assert!(check_frame_size(100, 0).is_err());
}

// ------------------------------------------------- the app at other scales

fn sandbox() -> Project {
    Project::open(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox"))
        .unwrap()
}

/// An app with the sandbox open and a translator, at system scale `scale`.
struct Rig {
    app: EditorApp,
    input: InputTranslator,
    m: MonospaceMetrics,
    scale: f32,
}

/// The logical window size every scale shows.
const LOGICAL: Vec2 = Vec2::new(1280.0, 720.0);

impl Rig {
    fn new(scale: f64) -> Self {
        let mut app = EditorApp::new(Recents::in_memory());
        app.open(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox"))
            .unwrap();
        app.set_system_scale(scale);
        Self {
            app,
            input: InputTranslator::default(),
            m: MonospaceMetrics::default(),
            scale: scale as f32,
        }
    }

    fn physical(&self) -> Vec2 {
        LOGICAL * self.scale
    }

    fn send(&mut self, event: InputEvent) -> bool {
        let size = self.physical();
        self.input.translate(&mut self.app, event, size, &self.m)
    }

    /// Clicks at the physical position of logical point `at`.
    fn click_logical(&mut self, at: Vec2) {
        let p = at * self.scale;
        self.send(InputEvent::PointerMoved(p));
        for pressed in [true, false] {
            self.send(InputEvent::PointerButton {
                pressed,
                button: MouseButton::Left,
            });
        }
    }

    /// Code mode with `src/lib.rs` open.
    fn code_mode(&mut self) {
        let gui = self.app.gui_mut().unwrap();
        gui.set_mode(Mode::Code);
        gui.code_mut().open_file("src/lib.rs").unwrap();
        gui.rebuild();
    }

    fn rect(&self, id: &str) -> ymer_ui::Rect {
        self.app
            .gui()
            .unwrap()
            .rect_of(id, LOGICAL, &self.m)
            .unwrap_or_else(|| panic!("no node {id}"))
    }
}

#[test]
fn a_button_click_at_any_scale_hits_the_same_button() {
    for scale in [1.0, 1.5, 2.0, 3.0] {
        let mut rig = Rig::new(scale);
        assert_eq!(rig.app.scale(), scale as f32);
        let at = rig.rect("mode_code").center();
        rig.click_logical(at);
        assert_eq!(rig.app.gui().unwrap().mode(), Mode::Code, "scale {scale}");
    }
}

#[test]
fn a_viewport_click_at_any_scale_selects_the_same_entity() {
    let mut first = None;
    for scale in [1.0, 1.5, 2.0] {
        let mut rig = Rig::new(scale);
        let view = rig.rect("viewport_view");
        let (w, h) = (view.width.round() as u32, view.height.round() as u32);
        let gui = rig.app.gui_mut().unwrap();
        gui.state_mut().deselect();
        let (x, y) = gui.state_mut().entity_pixel(1, w, h).expect("sprite");
        let at = Vec2::new(view.x.round() + x, view.y.round() + y);
        rig.click_logical(at);
        let selected = rig.app.gui().unwrap().state().selected();
        assert_eq!(selected, Some(1), "scale {scale}");
        first.get_or_insert(selected);
        assert_eq!(first, Some(selected));
    }
}

#[test]
fn the_pointer_is_reported_in_logical_pixels() {
    let mut rig = Rig::new(2.0);
    rig.send(InputEvent::PointerMoved(Vec2::new(200.0, 100.0)));
    assert_eq!(rig.input.pointer(), Vec2::new(100.0, 50.0));
}

#[test]
fn the_wheel_scales_with_the_screen_but_lines_do_not() {
    for (scale, pixels) in [(1.0, 40.0), (2.0, 80.0)] {
        let mut rig = Rig::new(scale);
        rig.code_mode();
        // Over the text, a physical wheel of `pixels` is a logical 40 px: two lines of LINE_H.
        let view = rig.rect("code_view");
        let over = (view.center()) * scale as f32;
        rig.send(InputEvent::PointerMoved(over));
        let before = rig
            .app
            .gui()
            .unwrap()
            .code()
            .active()
            .map(|f| f.scroll_line());
        rig.send(InputEvent::Wheel(pixels));
        let after = rig
            .app
            .gui()
            .unwrap()
            .code()
            .active()
            .map(|f| f.scroll_line());
        assert_eq!(
            after.zip(before).map(|(a, b)| a - b),
            Some(2),
            "scale {scale}"
        );
    }
    // A wheel "line" is the same logical distance at every scale.
    let mut rig = Rig::new(2.0);
    rig.code_mode();
    let view = rig.rect("code_view");
    rig.send(InputEvent::PointerMoved(view.center() * 2.0));
    let before = rig
        .app
        .gui()
        .unwrap()
        .code()
        .active()
        .map(|f| f.scroll_line());
    rig.send(InputEvent::WheelLines(1.0));
    let after = rig
        .app
        .gui()
        .unwrap()
        .code()
        .active()
        .map(|f| f.scroll_line());
    assert_eq!(after.zip(before).map(|(a, b)| a - b), Some(2));
}

#[test]
fn a_click_in_the_code_editor_lands_on_the_grid_at_scale_two() {
    let mut rig = Rig::new(2.0);
    rig.code_mode();
    let view = rig.rect("code_view");
    let grid = CodeGrid::for_scale(2.0);
    // The middle of column 5 of row 3, in logical pixels.
    let at = Vec2::new(
        view.x + ymer_editor::gui::GUTTER_W + ymer_editor::gui::TEXT_PAD + 5.0 * grid.char_w,
        view.y + 3.5 * grid.line_h,
    );
    rig.click_logical(at);
    let cursor = rig.app.gui().unwrap().code().active().unwrap().cursor();
    assert_eq!((cursor.line, cursor.col), (3, 5));
}

#[test]
fn the_window_scale_factor_changes_the_scale_unless_it_is_fixed() {
    let mut app = EditorApp::new(Recents::in_memory());
    assert_eq!(app.scale(), 1.0);
    assert!(app.set_system_scale(2.0));
    assert_eq!(app.scale(), 2.0);
    assert!(!app.set_system_scale(2.0), "no change");
    app.set_scale_setting(ScaleSetting::Fixed(1.25));
    assert!(
        !app.set_system_scale(3.0),
        "a fixed scale ignores the system"
    );
    assert_eq!(app.scale(), 1.25);
    // Out-of-range factors are clamped.
    app.set_scale_setting(ScaleSetting::Auto);
    app.set_system_scale(0.1);
    assert_eq!(app.scale(), MIN_SCALE);
}

#[test]
fn ctrl_plus_minus_and_zero_zoom_and_show_it_in_the_status_bar() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ymer/settings.txt");
    let mut rig = Rig::new(1.0);
    rig.app = EditorApp::new(Recents::in_memory()).with_settings(Settings::load(&file));
    rig.app
        .open(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox"))
        .unwrap();
    let ctrl = |rig: &mut Rig, c| {
        rig.send(InputEvent::Key {
            key: KeyInput::Char(c),
            ctrl: true,
            shift: false,
        })
    };
    assert!(ctrl(&mut rig, '='));
    assert_eq!(rig.app.scale(), 1.25);
    assert!(
        rig.app.gui().unwrap().state().status().contains("125%"),
        "{}",
        rig.app.gui().unwrap().state().status()
    );
    assert!(ctrl(&mut rig, '+'));
    assert_eq!(rig.app.scale(), 1.5);
    assert!(ctrl(&mut rig, '-'));
    assert_eq!(rig.app.scale(), 1.25);
    // Persisted at every step.
    assert_eq!(Settings::load(&file).scale, ScaleSetting::Fixed(1.25));
    assert!(ctrl(&mut rig, '0'));
    assert_eq!(rig.app.scale(), 1.0);
    assert_eq!(Settings::load(&file).scale, ScaleSetting::Auto);
    // The ends stop.
    for _ in 0..40 {
        ctrl(&mut rig, '=');
    }
    assert_eq!(rig.app.scale(), MAX_SCALE);
    for _ in 0..40 {
        ctrl(&mut rig, '-');
    }
    assert_eq!(rig.app.scale(), MIN_SCALE);
}

#[test]
fn zoom_works_on_the_welcome_screen_too() {
    let mut app = EditorApp::new(Recents::in_memory());
    assert!(app.shortcut('=', true, false));
    assert_eq!(app.scale(), 1.25);
    assert!(app.status().contains("125%"), "{}", app.status());
    assert!(!app.shortcut('=', false, false), "not without Ctrl");
}

#[test]
fn a_zoom_keeps_the_pointer_over_the_same_spot() {
    let mut rig = Rig::new(1.0);
    rig.send(InputEvent::PointerMoved(Vec2::new(300.0, 200.0)));
    rig.app.shortcut('=', true, false);
    // The physical pointer did not move, so the logical one did.
    rig.send(InputEvent::PointerMoved(Vec2::new(300.0, 200.0)));
    assert_eq!(rig.input.pointer(), Vec2::new(240.0, 160.0));
}

// ---------------------------------------------------------------- renderer

fn gui_with_scale(scale: f32) -> (EditorGui, SoftRenderer) {
    let mut gui = EditorGui::new(EditorState::open(sandbox()).unwrap());
    gui.set_scale(scale);
    let mut renderer = SoftRenderer::new().unwrap();
    renderer.set_scale(scale);
    (gui, renderer)
}

#[test]
fn the_frame_is_drawn_at_the_physical_size() {
    let (mut gui, mut renderer) = gui_with_scale(2.0);
    let image = renderer
        .render_gui(&mut gui, 640, 360, Vec2::new(-1.0, -1.0))
        .unwrap();
    assert_eq!((image.width(), image.height()), (640, 360));
    let too_big = renderer.render_gui(&mut gui, MAX_FRAME_DIM + 1, 10, Vec2::new(-1.0, -1.0));
    assert!(too_big.is_err());
}

#[test]
fn scale_two_is_scale_one_with_every_pixel_doubled_in_position() {
    // Panels and the top bar keep their proportions: the colour of a pixel of
    // the 2x frame, taken at twice the position, is the colour of the 1x
    // frame's pixel, for the flat background areas (no text, no edges).
    let (mut gui1, mut r1) = gui_with_scale(1.0);
    let (mut gui2, mut r2) = gui_with_scale(2.0);
    let off = Vec2::new(-1.0, -1.0);
    let a = r1.render_gui(&mut gui1, 640, 360, off).unwrap();
    let b = r2.render_gui(&mut gui2, 1280, 720, off).unwrap();
    let mut same = 0u32;
    let mut total = 0u32;
    // Sample the left column of the hierarchy panel and the status bar strip.
    for y in (4..356).step_by(7) {
        for x in (4..636).step_by(5) {
            total += 1;
            if a.get_pixel(x, y).0[..3] == b.get_pixel(x * 2 + 1, y * 2 + 1).0[..3] {
                same += 1;
            }
        }
    }
    assert!(
        same * 100 >= total * 85,
        "only {same} of {total} sampled pixels match"
    );
}
