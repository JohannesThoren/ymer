//! Launcherns mods-lista ur en mapp: paket och mappar, trasiga paket, och sparat val.

use ymer_mod::ModPack;
use ymer_runtime::launcher::{LauncherConfig, LauncherState, ModSupport};
use ymer_runtime::settings::Settings;

fn manifest(id: &str, name: &str) -> Vec<u8> {
    format!(r#"{{"id":"{id}","version":"1.2.0","api":1,"name":"{name}"}}"#).into_bytes()
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ymer-modscan-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_pak(dir: &std::path::Path, file: &str, id: &str, name: &str) {
    ModPack::from_files(vec![("mod.json".into(), manifest(id, name))])
        .unwrap()
        .to_pak_file(&dir.join(file))
        .unwrap();
}

#[test]
fn a_missing_folder_means_no_mods() {
    let support = ModSupport::scan_dir(std::path::Path::new("/finns/inte/alls"), &[]);
    assert!(support.entries.is_empty());
}

#[test]
fn paks_and_mod_folders_are_listed_sorted_by_file_name_and_strays_are_ignored() {
    let dir = temp_dir("list");
    write_pak(&dir, "zoo.pak", "zoo", "Djurpark");
    std::fs::create_dir(dir.join("alfa")).unwrap();
    std::fs::write(dir.join("alfa/mod.json"), manifest("alfa", "Alfa")).unwrap();
    std::fs::write(dir.join("readme.txt"), b"hej").unwrap();
    std::fs::create_dir(dir.join("tom-mapp")).unwrap();

    let support = ModSupport::scan_dir(&dir, &[]);
    let ids: Vec<_> = support.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        ["alfa", "zoo.pak"],
        "id är filnamnet, så det går att hitta paketet igen"
    );
    assert!(support.entries[0].name.contains("Alfa"));
    assert!(
        support.entries[1].name.contains("Djurpark") && support.entries[1].name.contains("1.2.0")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_broken_pak_is_listed_with_its_error_and_can_never_be_enabled() {
    let dir = temp_dir("broken");
    std::fs::write(dir.join("trasig.pak"), b"inte ett paket").unwrap();
    let support = ModSupport::scan_dir(&dir, &["trasig.pak".to_string()]);
    let entry = &support.entries[0];
    assert!(entry.error.is_some());
    assert!(
        !entry.enabled,
        "ett trasigt mod laddas aldrig, även om det stod i sparade val"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_saved_choice_decides_what_starts_enabled_and_new_mods_start_off() {
    let dir = temp_dir("saved");
    write_pak(&dir, "a.pak", "a", "A");
    write_pak(&dir, "b.pak", "b", "B");
    let support = ModSupport::scan_dir(&dir, &["b.pak".to_string()]);
    assert_eq!(
        support
            .entries
            .iter()
            .map(|e| e.enabled)
            .collect::<Vec<_>>(),
        [false, true]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn toggling_a_mod_is_remembered_in_the_settings_that_get_saved() {
    use ymer_runtime::doc_host::DocumentView;
    use ymer_runtime::launcher::{Launcher, ModEntry, Screen};
    use ymer_ui::prelude::*;

    let config = LauncherConfig {
        title: "x".into(),
        mods: Some(ModSupport {
            entries: vec![
                ModEntry {
                    id: "a.pak".into(),
                    name: "A".into(),
                    enabled: false,
                    error: None,
                },
                ModEntry {
                    id: "b.pak".into(),
                    name: "B".into(),
                    enabled: true,
                    error: None,
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut world = bevy_ecs::world::World::new();
    let mut state = LauncherState::new(
        config,
        Settings {
            enabled_mods: vec!["b.pak".into()],
            ..Settings::default()
        },
    );
    state.screen = Screen::Mods;
    world.insert_resource(state);
    let mut view = Launcher::new(Box::new(ymer_runtime::doc_host::NoView));
    let ev = Events {
        changed: vec!["mod:a.pak".into()],
        values: vec![("mod:a.pak".into(), NodeValue::Bool(true))],
        ..Default::default()
    };
    view.handle(&mut world, &ev);
    let s = world.resource::<LauncherState>();
    assert_eq!(s.settings.enabled_mods, ["a.pak", "b.pak"]);
    assert_eq!(s.enabled_mods(), ["a.pak", "b.pak"]);
}

#[test]
fn enabled_mods_survive_the_settings_roundtrip_and_old_files_default_to_none() {
    let s = Settings {
        enabled_mods: vec!["x.pak".into()],
        ..Settings::default()
    };
    assert_eq!(Settings::from_ron(&s.to_ron()).enabled_mods, ["x.pak"]);
    assert!(Settings::from_ron("(vsync: false)").enabled_mods.is_empty());
}
