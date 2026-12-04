//! Webbens modlager: minnesimplementationen, paket -> listpost, och lista med lägg till/ta bort.

use ymer_mod::ModPack;
use ymer_runtime::launcher::{ModEntry, ModSupport};
use ymer_runtime::mod_store::{MemoryStore, ModStore};

fn pak(id: &str, name: &str) -> Vec<u8> {
    let manifest = format!(r#"{{"id":"{id}","version":"1.2.0","api":1,"name":"{name}"}}"#);
    ModPack::from_files(vec![("mod.json".into(), manifest.into_bytes())])
        .unwrap()
        .to_pak_bytes()
        .unwrap()
}

fn entry(id: &str) -> ModEntry {
    ModEntry {
        id: id.into(),
        name: id.into(),
        enabled: false,
        error: None,
    }
}

#[test]
fn memory_store_put_replaces_same_name_and_keeps_order() {
    let mut store = MemoryStore::default();
    store.put("b.pak", vec![1]).unwrap();
    store.put("a.pak", vec![2]).unwrap();
    store.put("b.pak", vec![3]).unwrap();
    assert_eq!(
        store.all(),
        vec![
            ("b.pak".to_string(), vec![3]),
            ("a.pak".to_string(), vec![2])
        ]
    );
    store.remove("b.pak").unwrap();
    assert_eq!(store.all(), vec![("a.pak".to_string(), vec![2])]);
}

#[test]
fn entry_from_pak_reads_name_version_and_flags_garbage_and_empty_input() {
    let good = ModEntry::from_pak("fler.pak", &pak("fler", "Fler monster"));
    assert_eq!(good.id, "fler.pak");
    assert!(good.name.contains("Fler monster") && good.name.contains("1.2.0"));
    assert!(good.error.is_none() && !good.enabled);

    let bad = ModEntry::from_pak("skräp.pak", b"x");
    assert_eq!(bad.name, "skräp.pak");
    assert!(bad.error.is_some());

    let empty = ModEntry::from_pak("tom.pak", &[]);
    assert!(empty.error.is_some());
}

#[test]
fn upsert_replaces_by_id_and_stays_sorted() {
    let mut support = ModSupport::default();
    support.upsert(entry("b.pak"));
    support.upsert(entry("a.pak"));
    let mut newer = entry("b.pak");
    newer.name = "Nyare".into();
    support.upsert(newer);
    let ids: Vec<_> = support.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a.pak", "b.pak"]);
    assert_eq!(support.entries[1].name, "Nyare");
}

#[test]
fn remove_returns_whether_it_existed() {
    let mut support = ModSupport::default();
    support.upsert(entry("a.pak"));
    assert!(support.remove("a.pak"));
    assert!(!support.remove("a.pak"));
    assert!(support.entries.is_empty());
}

// ---- appens koppling mellan webbhändelser, listan och lagret

use bevy_ecs::prelude::World;
use ymer_runtime::launcher::{LauncherConfig, LauncherState};
use ymer_runtime::mod_store::{WebModEvent, apply_remove_request, apply_web_events};
use ymer_runtime::settings::Settings;

fn world() -> World {
    let mut world = World::new();
    world.insert_resource(LauncherState::new(
        LauncherConfig {
            title: "x".into(),
            mods: Some(ModSupport {
                can_add: true,
                ..Default::default()
            }),
            ..Default::default()
        },
        Settings::default(),
    ));
    world
}

struct BrokenStore;
impl ModStore for BrokenStore {
    fn restore(&mut self, _: Vec<(String, Vec<u8>)>) {}
    fn put(&mut self, _: &str, _: Vec<u8>) -> Result<(), String> {
        Err("full".into())
    }
    fn remove(&mut self, _: &str) -> Result<(), String> {
        Err("låst".into())
    }
    fn all(&self) -> Vec<(String, Vec<u8>)> {
        Vec::new()
    }
}

#[test]
fn picked_files_are_listed_and_written_to_the_store_in_order() {
    let mut world = world();
    let mut store = MemoryStore::default();
    apply_web_events(
        &mut world,
        &mut store,
        vec![WebModEvent::Picked(vec![
            ("b.pak".into(), pak("b", "Bee")),
            ("a.pak".into(), pak("a", "Ay")),
            ("skräp.pak".into(), b"x".to_vec()),
        ])],
    );
    let names: Vec<_> = store.all().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["b.pak", "a.pak"], "skräp sparas inte");
    let state = world.resource::<LauncherState>();
    assert_eq!(state.config.mods.as_ref().unwrap().entries.len(), 3);
}

#[test]
fn a_failing_store_keeps_the_mod_listed_and_tells_the_player() {
    let mut world = world();
    apply_web_events(
        &mut world,
        &mut BrokenStore,
        vec![WebModEvent::Picked(vec![("a.pak".into(), pak("a", "Ay"))])],
    );
    let state = world.resource::<LauncherState>();
    assert_eq!(state.config.mods.as_ref().unwrap().entries.len(), 1);
    assert!(state.notice.as_deref().unwrap().contains("full"));
}

#[test]
fn a_remove_request_clears_the_store_and_a_failure_is_reported() {
    let mut world = world();
    let mut store = MemoryStore::default();
    store.put("a.pak", pak("a", "Ay")).unwrap();
    apply_remove_request(&mut world, &mut store, "a.pak");
    assert!(store.all().is_empty());

    apply_remove_request(&mut world, &mut BrokenStore, "a.pak");
    assert!(
        world
            .resource::<LauncherState>()
            .notice
            .as_deref()
            .unwrap()
            .contains("låst")
    );
}

#[test]
fn play_stages_the_stored_files_as_a_world_resource() {
    use ymer_runtime::mod_store::{StoredMods, stage_stored_mods};
    let mut world = World::new();
    let mut store = MemoryStore::default();
    store.put("a.pak", vec![1]).unwrap();
    stage_stored_mods(&mut world, &store);
    assert_eq!(
        world.resource::<StoredMods>().0,
        vec![("a.pak".to_string(), vec![1])]
    );
}

#[test]
fn restored_files_seed_the_store_and_reach_play() {
    use ymer_runtime::mod_store::{StoredMods, stage_stored_mods};
    let mut world = world();
    let mut store = MemoryStore::default();
    let bytes = pak("a", "Ay");
    apply_web_events(
        &mut world,
        &mut store,
        vec![WebModEvent::Restored(vec![("a.pak".into(), bytes.clone())])],
    );
    stage_stored_mods(&mut world, &store);
    assert_eq!(
        world.resource::<StoredMods>().0,
        vec![("a.pak".to_string(), bytes)]
    );
}

#[test]
fn entry_from_pak_rejects_files_over_the_size_limit() {
    let big = vec![0u8; ymer_runtime::mod_store::MAX_PAK_BYTES + 1];
    let entry = ModEntry::from_pak("stor.pak", &big);
    assert!(entry.error.as_deref().unwrap().contains("för stor"));
}
