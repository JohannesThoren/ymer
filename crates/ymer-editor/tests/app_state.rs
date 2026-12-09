//! The editor's top-level state machine: Welcome <-> Project, opening by
//! directory and by `project.ymer` path, errors, closing with a dirty
//! confirmation, the recent-projects list and creating a new project.

use std::path::{Path, PathBuf};

use ymer_editor::app::{AppState, ConfirmChoice, EditorApp};
use ymer_editor::project::Project;
use ymer_editor::recents::{MAX_RECENTS, Recents, config_file_from};

fn make_project(parent: &Path, name: &str) -> PathBuf {
    let root = parent.join(name);
    Project::create(&root, name).unwrap();
    root
}

fn app() -> EditorApp {
    EditorApp::new(Recents::in_memory())
}

fn make_dirty(app: &mut EditorApp) {
    let state = app.gui_mut().unwrap().state_mut();
    state.add_entity().unwrap();
    assert!(state.is_dirty());
}

#[test]
fn starts_on_the_welcome_screen_with_no_project() {
    let app = app();
    assert!(matches!(app.state(), AppState::Welcome(_)));
    assert!(app.gui().is_none());
    assert_eq!(app.window_title(), "Ymer Editor");
    assert_eq!(app.status(), "");
    assert!(!app.should_exit());
}

#[test]
fn opens_a_project_by_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&root).unwrap();
    let gui = app.gui().expect("a project is open");
    assert_eq!(gui.state().project().name, "alpha");
    assert_eq!(app.window_title(), "alpha - Ymer Editor");
}

#[test]
fn opens_a_project_by_its_project_ymer_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "beta");
    let mut app = app();
    app.open(&root.join("project.ymer")).unwrap();
    assert_eq!(app.gui().unwrap().state().project().name, "beta");
}

#[test]
fn the_window_title_shows_a_dirty_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&root).unwrap();
    make_dirty(&mut app);
    assert_eq!(app.window_title(), "alpha * - Ymer Editor");
}

#[test]
fn a_directory_without_project_ymer_is_not_a_project() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app();
    let err = app.open(tmp.path()).unwrap_err().to_string();
    assert!(err.starts_with("Not a Ymer project: "), "{err}");
    assert!(err.contains("project.ymer"), "{err}");
    assert!(app.gui().is_none());
    // The same text is on the welcome screen's status line.
    assert_eq!(app.status(), err);
}

#[test]
fn a_missing_path_and_a_stray_file_give_readable_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app();
    let err = app.open(&tmp.path().join("nope")).unwrap_err().to_string();
    assert!(err.contains("does not exist"), "{err}");
    let file = tmp.path().join("notes.txt");
    std::fs::write(&file, "hi").unwrap();
    let err = app.open(&file).unwrap_err().to_string();
    assert!(err.starts_with("Not a Ymer project: "), "{err}");
    assert!(app.gui().is_none());
}

#[test]
fn an_unsupported_format_is_reported_not_a_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "old");
    let file = root.join("project.ymer");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace("format: 1", "format: 99");
    std::fs::write(&file, text).unwrap();
    let mut app = app();
    let err = app.open(&root).unwrap_err().to_string();
    assert!(err.contains("format 99"), "{err}");
    assert!(app.gui().is_none());
}

#[test]
fn a_broken_project_file_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("broken");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("project.ymer"), "this is not ron").unwrap();
    let mut app = app();
    let err = app.open(&root).unwrap_err().to_string();
    assert!(err.contains("project.ymer"), "{err}");
    assert!(app.gui().is_none());
}

#[test]
fn a_missing_start_scene_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "noscene");
    std::fs::remove_file(root.join("scenes/main.scene")).unwrap();
    let mut app = app();
    let err = app.open(&root).unwrap_err().to_string();
    assert!(err.contains("start scene"), "{err}");
    assert!(app.gui().is_none());
}

#[test]
fn a_successful_open_clears_an_earlier_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    assert!(app.open(&tmp.path().join("nope")).is_err());
    app.open(&root).unwrap();
    app.request_close();
    assert_eq!(
        app.status(),
        "",
        "the welcome screen starts clean after close"
    );
}

#[test]
fn closing_a_clean_project_returns_to_welcome_without_asking() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&root).unwrap();
    assert!(app.request_close());
    assert!(matches!(app.state(), AppState::Welcome(_)));
    assert!(app.pending_confirm().is_none());
}

#[test]
fn closing_a_dirty_project_asks_first() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&root).unwrap();
    make_dirty(&mut app);
    assert!(!app.request_close());
    assert!(app.pending_confirm().is_some());
    assert!(app.gui().is_some(), "still open while the question stands");
}

#[test]
fn cancel_keeps_the_project_and_its_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&root).unwrap();
    make_dirty(&mut app);
    app.request_close();
    app.resolve_confirm(ConfirmChoice::Cancel);
    assert!(app.pending_confirm().is_none());
    assert!(app.gui().unwrap().state().is_dirty());
}

#[test]
fn discard_closes_without_writing_the_scene() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let before = std::fs::read(root.join("scenes/main.scene")).unwrap();
    let mut app = app();
    app.open(&root).unwrap();
    make_dirty(&mut app);
    app.request_close();
    app.resolve_confirm(ConfirmChoice::Discard);
    assert!(matches!(app.state(), AppState::Welcome(_)));
    assert_eq!(
        std::fs::read(root.join("scenes/main.scene")).unwrap(),
        before
    );
}

#[test]
fn save_writes_the_scene_then_closes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let before = std::fs::read(root.join("scenes/main.scene")).unwrap();
    let mut app = app();
    app.open(&root).unwrap();
    make_dirty(&mut app);
    app.request_close();
    app.resolve_confirm(ConfirmChoice::Save);
    assert!(matches!(app.state(), AppState::Welcome(_)));
    assert_ne!(
        std::fs::read(root.join("scenes/main.scene")).unwrap(),
        before
    );
}

#[test]
fn a_failed_save_keeps_the_project_open() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&root).unwrap();
    make_dirty(&mut app);
    // A directory where the scene file should go makes the write fail.
    let scene = root.join("scenes/main.scene");
    std::fs::remove_file(&scene).unwrap();
    std::fs::create_dir(&scene).unwrap();
    app.request_close();
    app.resolve_confirm(ConfirmChoice::Save);
    assert!(app.gui().is_some(), "nothing is discarded by a failed save");
    assert!(app.pending_confirm().is_none());
}

#[test]
fn quitting_with_unsaved_changes_asks_and_then_exits_on_discard() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&root).unwrap();
    make_dirty(&mut app);
    assert!(!app.request_exit());
    assert!(!app.should_exit());
    app.resolve_confirm(ConfirmChoice::Cancel);
    assert!(!app.should_exit());
    assert!(!app.request_exit());
    app.resolve_confirm(ConfirmChoice::Discard);
    assert!(app.should_exit());
}

#[test]
fn quitting_from_welcome_or_a_clean_project_exits_at_once() {
    let mut a = app();
    assert!(a.request_exit());
    assert!(a.should_exit());
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut b = app();
    b.open(&root).unwrap();
    assert!(b.request_exit());
}

#[test]
fn opening_over_a_dirty_project_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let a = make_project(tmp.path(), "alpha");
    let b = make_project(tmp.path(), "beta");
    let mut app = app();
    app.open(&a).unwrap();
    make_dirty(&mut app);
    let err = app.open(&b).unwrap_err().to_string();
    assert!(err.contains("unsaved"), "{err}");
    assert_eq!(app.gui().unwrap().state().project().name, "alpha");
}

#[test]
fn the_path_input_opens_a_directory_or_a_project_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.set_path_text("  \"/does/not/exist\"  ");
    app.submit_path();
    assert!(app.status().contains("does not exist"), "{}", app.status());
    assert!(app.gui().is_none());

    app.set_path_text(&format!("{}", root.join("project.ymer").display()));
    app.submit_path();
    assert_eq!(app.gui().unwrap().state().project().name, "alpha");
}

#[test]
fn an_empty_path_asks_for_one() {
    let mut app = app();
    app.set_path_text("   ");
    app.submit_path();
    assert!(app.status().contains("Enter the path"), "{}", app.status());
}

// ---------------------------------------------------------------- recents

fn recents_file(tmp: &Path) -> PathBuf {
    tmp.join("config/ymer/recent-projects.txt")
}

#[test]
fn opening_records_the_project_most_recent_first_and_persists() {
    let tmp = tempfile::tempdir().unwrap();
    let a = make_project(tmp.path(), "alpha");
    let b = make_project(tmp.path(), "beta");
    let file = recents_file(tmp.path());
    let mut app = EditorApp::new(Recents::load(&file));
    app.open(&a).unwrap();
    app.request_close();
    app.open(&b).unwrap();
    app.request_close();
    let names: Vec<_> = app
        .recents()
        .entries()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["beta", "alpha"]);
    // A later run reads the same list back.
    let again = Recents::load(&file);
    assert_eq!(again.entries(), app.recents().entries());
}

#[test]
fn reopening_moves_a_project_to_the_front_without_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let a = make_project(tmp.path(), "alpha");
    let b = make_project(tmp.path(), "beta");
    let mut app = app();
    for root in [&a, &b, &a] {
        app.open(root).unwrap();
        app.request_close();
    }
    let entries = app.recents().entries();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].ends_with("alpha"));
    // Opening through project.ymer is the same project.
    app.open(&b.join("project.ymer")).unwrap();
    app.request_close();
    assert_eq!(app.recents().entries().len(), 2);
    assert!(app.recents().entries()[0].ends_with("beta"));
}

#[test]
fn the_list_is_limited_to_ten() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app();
    for i in 0..12 {
        let root = make_project(tmp.path(), &format!("p{i:02}"));
        app.open(&root).unwrap();
        app.request_close();
    }
    let entries = app.recents().entries();
    assert_eq!(MAX_RECENTS, 10);
    assert_eq!(entries.len(), 10);
    assert!(entries[0].ends_with("p11"));
    assert!(entries[9].ends_with("p02"));
}

#[test]
fn projects_that_no_longer_exist_are_dropped_on_load() {
    let tmp = tempfile::tempdir().unwrap();
    let a = make_project(tmp.path(), "alpha");
    let b = make_project(tmp.path(), "beta");
    let file = recents_file(tmp.path());
    let mut recents = Recents::load(&file);
    recents.add(&a);
    recents.add(&b);
    std::fs::remove_dir_all(&a).unwrap();
    let loaded = Recents::load(&file);
    assert_eq!(loaded.entries().len(), 1);
    assert!(loaded.entries()[0].ends_with("beta"));
}

#[test]
fn a_missing_or_garbled_recents_file_means_an_empty_list() {
    let tmp = tempfile::tempdir().unwrap();
    let file = recents_file(tmp.path());
    assert!(Recents::load(&file).entries().is_empty());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, [0xff, 0xfe, 0x00, 0x01]).unwrap();
    assert!(Recents::load(&file).entries().is_empty());
}

#[test]
fn an_unwritable_recents_file_does_not_stop_opening() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_project(tmp.path(), "alpha");
    // The parent "directory" of the list is a file, so saving must fail.
    let blocker = tmp.path().join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let mut app = EditorApp::new(Recents::load(&blocker.join("recent.txt")));
    app.open(&root).unwrap();
    assert!(app.gui().is_some());
    assert_eq!(app.recents().entries().len(), 1, "kept in memory");
}

#[test]
fn clicking_nothing_but_the_recent_entry_opens_it() {
    let tmp = tempfile::tempdir().unwrap();
    let a = make_project(tmp.path(), "alpha");
    let mut app = app();
    app.open(&a).unwrap();
    app.request_close();
    app.open_recent(0);
    assert_eq!(app.gui().unwrap().state().project().name, "alpha");
    app.request_close();
    std::fs::remove_dir_all(&a).unwrap();
    app.open_recent(0);
    assert!(app.gui().is_none());
    assert!(app.status().contains("does not exist"), "{}", app.status());
}

#[test]
fn config_file_lookup_uses_the_platform_environment() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |key: &str| {
            vars.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| std::ffi::OsString::from(*v))
        }
    };
    let tail = Path::new("ymer").join("recent-projects.txt");
    assert_eq!(
        config_file_from("linux", env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")])),
        Some(Path::new("/x").join(&tail))
    );
    assert_eq!(
        config_file_from("linux", env(&[("HOME", "/h")])),
        Some(Path::new("/h/.config").join(&tail))
    );
    assert_eq!(
        config_file_from("macos", env(&[("HOME", "/h")])),
        Some(Path::new("/h/Library/Application Support").join(&tail))
    );
    assert_eq!(
        config_file_from("windows", env(&[("APPDATA", "C:\\a")])),
        Some(Path::new("C:\\a").join(&tail))
    );
    assert_eq!(config_file_from("linux", env(&[])), None);
    // An empty XDG_CONFIG_HOME counts as unset, as the spec says.
    assert_eq!(
        config_file_from("linux", env(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")])),
        Some(Path::new("/h/.config").join(&tail))
    );
}

// ------------------------------------------------------------ new project

#[test]
fn the_new_project_form_creates_and_opens_a_project() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app();
    app.show_new_project();
    assert!(app.new_project_form().is_some());
    app.set_new_name("fresh");
    app.set_new_folder(&tmp.path().display().to_string());
    app.submit_new_project();
    let gui = app.gui().expect("the new project is open");
    assert_eq!(gui.state().project().name, "fresh");
    assert!(tmp.path().join("fresh/project.ymer").is_file());
    assert!(app.recents().entries()[0].ends_with("fresh"));
}

#[test]
fn the_new_project_form_validates_its_input() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app();
    app.show_new_project();
    app.set_new_folder(&tmp.path().display().to_string());

    app.set_new_name("  ");
    app.submit_new_project();
    assert!(app.status().contains("name"), "{}", app.status());
    app.set_new_name("a/b");
    app.submit_new_project();
    assert!(
        app.status().contains("invalid project name"),
        "{}",
        app.status()
    );
    app.set_new_name("ok");
    app.set_new_folder("");
    app.submit_new_project();
    assert!(app.status().contains("folder"), "{}", app.status());

    // An existing non-empty directory is not overwritten.
    std::fs::create_dir_all(tmp.path().join("taken")).unwrap();
    std::fs::write(tmp.path().join("taken/file.txt"), "x").unwrap();
    app.set_new_name("taken");
    app.set_new_folder(&tmp.path().display().to_string());
    app.submit_new_project();
    assert!(app.status().contains("not empty"), "{}", app.status());
    assert!(app.gui().is_none());
    assert!(
        app.new_project_form().is_some(),
        "the form stays for a retry"
    );
}

#[test]
fn cancelling_the_new_project_form_returns_to_the_start_page() {
    let mut app = app();
    app.show_new_project();
    app.cancel_new_project();
    assert!(app.new_project_form().is_none());
}
