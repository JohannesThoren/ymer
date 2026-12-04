//! Inställningar: modell, sanering och lagring. Fönsterdelen (`apply`) kräver ett riktigt
//! fönster och provas för hand; allt som går att köra utan det provas här.

use ymer_render::present_mode_for;
use ymer_runtime::settings::{FileStore, Settings, SettingsStore, WindowMode};

fn temp_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ymer-settings-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("settings.ron")
}

#[test]
fn settings_survive_a_ron_roundtrip() {
    let s = Settings {
        window_mode: WindowMode::Fullscreen,
        resolution: (1920, 1080),
        vsync: false,
        ui_scale: 1.5,
        enabled_mods: vec!["a.pak".into()],
    };
    assert_eq!(Settings::from_ron(&s.to_ron()), s);
}

#[test]
fn garbage_text_gives_defaults_instead_of_an_error() {
    assert_eq!(
        Settings::from_ron("det här är inte ron {{"),
        Settings::default()
    );
    assert_eq!(Settings::from_ron(""), Settings::default());
}

#[test]
fn fields_missing_from_an_older_file_fall_back_to_defaults() {
    let s = Settings::from_ron("(vsync: false)");
    assert!(!s.vsync);
    assert_eq!(s.resolution, Settings::default().resolution);
}

#[test]
fn absurd_values_are_clamped_to_something_usable() {
    let s = Settings {
        window_mode: WindowMode::Windowed,
        resolution: (0, 5),
        vsync: true,
        ui_scale: 99.0,
        enabled_mods: vec![],
    }
    .sanitized();
    assert!(s.resolution.0 >= 640 && s.resolution.1 >= 360);
    assert!((0.5..=3.0).contains(&s.ui_scale));
    let nan = Settings {
        ui_scale: f32::NAN,
        ..Settings::default()
    }
    .sanitized();
    assert_eq!(nan.ui_scale, Settings::default().ui_scale);
}

#[test]
fn from_ron_sanitizes_what_it_reads() {
    let s = Settings::from_ron("(ui_scale: 50.0, resolution: (1, 1))");
    assert!(s.ui_scale <= 3.0 && s.resolution.0 >= 640);
}

#[test]
fn a_file_store_saves_creating_folders_and_loads_back() {
    let path = temp_path("roundtrip");
    let store = FileStore::new(&path);
    assert_eq!(store.load(), Settings::default(), "saknad fil = standard");
    let s = Settings {
        vsync: false,
        ui_scale: 2.0,
        ..Settings::default()
    };
    store.save(&s).expect("sparar");
    assert_eq!(store.load(), s);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_corrupt_file_loads_as_defaults() {
    let path = temp_path("corrupt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"\xff\xfe nonsense").unwrap();
    assert_eq!(FileStore::new(&path).load(), Settings::default());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn vsync_picks_the_present_mode() {
    assert_eq!(
        present_mode_for(true),
        ymer_render::wgpu::PresentMode::AutoVsync
    );
    assert_eq!(
        present_mode_for(false),
        ymer_render::wgpu::PresentMode::AutoNoVsync
    );
}
