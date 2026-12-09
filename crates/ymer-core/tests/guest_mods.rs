//! E-17 guest helpers (`guest::mods`), answered on native by `guest::test_host`, plus the
//! parser for the host's `mods_list` JSON.

use ymer_core::guest::mods::{self, ModEntry, ModsError, parse_list};
use ymer_core::guest::test_host;

fn entry(id: &str, active: bool) -> ModEntry {
    ModEntry {
        id: id.into(),
        version: "1.0".into(),
        digest: [0xab; 32],
        active,
        enabled: active,
    }
}

#[test]
fn list_digest_and_set_enabled() {
    test_host::reset();
    assert!(mods::list().is_empty());
    assert_eq!(mods::digest().0, 0);
    assert_eq!(mods::set_enabled("a", false), Err(ModsError::NotFound));

    test_host::set(|h| {
        h.mods = vec![entry("a", true), entry("b", false)];
        h.mods_digest = [9; 32];
    });
    let list = mods::list();
    assert_eq!(list, vec![entry("a", true), entry("b", false)]);
    assert_eq!(mods::digest(), (1, [9; 32]));

    assert_eq!(mods::set_enabled("b", true), Ok(()));
    let b = mods::list().into_iter().find(|m| m.id == "b").unwrap();
    assert_eq!(
        (b.active, b.enabled),
        (false, true),
        "applies at the next load"
    );
    assert_eq!(mods::set_enabled("Bad id", true), Err(ModsError::InvalidId));
    assert_eq!(mods::set_enabled("zz", true), Err(ModsError::NotFound));
}

#[test]
fn the_parser_reads_the_hosts_json_in_any_key_order() {
    let hex = "ab".repeat(32);
    let json = format!(
        r#" [ {{"active":true,"digest":"{hex}","enabled":false,"id":"a","version":"1.0 \"beta\"å"}},
            {{"id":"b","version":"2","digest":"{hex}","active":false,"enabled":false,"extra":"ignored"}} ] "#
    );
    let list = parse_list(&json).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, "a");
    assert_eq!(list[0].version, "1.0 \"beta\"å");
    assert_eq!(list[0].digest, [0xab; 32]);
    assert_eq!((list[0].active, list[0].enabled), (true, false));
    assert_eq!(list[1].id, "b");
    assert_eq!(parse_list("[]"), Some(Vec::new()));
    assert_eq!(parse_list("[{\"id\":1}]"), None);
    assert_eq!(parse_list("[{\"digest\":\"zz\"}]"), None);
    assert_eq!(parse_list("nope"), None);
}
