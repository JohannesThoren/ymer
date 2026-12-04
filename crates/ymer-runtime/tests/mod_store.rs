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
