use ymer_mod::{ModError, ModPack};

fn pack(extra: &str) -> Result<ModPack, ModError> {
    let m = format!(r#"{{"id":"m","version":"1","api":1,"name":"M"{extra}}}"#);
    ModPack::from_files(vec![("mod.json".into(), m.into_bytes())])
}

#[test]
fn optional_fields_default_to_none() {
    let p = pack("").unwrap();
    assert_eq!(p.manifest.game, None);
    assert_eq!(p.manifest.ymer, None);
    assert!(p.check_compat("Any", "0.0.1").is_ok());
}

#[test]
fn game_must_match() {
    let p = pack(r#","game":"Mine""#).unwrap();
    assert!(p.check_compat("Mine", "1.0.0").is_ok());
    let err = p.check_compat("Yours", "1.0.0").unwrap_err();
    assert!(matches!(err, ModError::Incompatible(_)));
    assert!(err.to_string().contains("Mine"));
}

#[test]
fn ymer_is_a_minimum_version() {
    let p = pack(r#","ymer":"1.2.3""#).unwrap();
    assert!(p.check_compat("G", "1.2.3").is_ok());
    assert!(p.check_compat("G", "1.10.0").is_ok());
    assert!(p.check_compat("G", "2.0.0-beta").is_ok());
    assert!(p.check_compat("G", "1.2.2").is_err());
    assert!(p.check_compat("G", "0.9.9").is_err());
}

#[test]
fn bad_ymer_strings_are_rejected_at_load() {
    for bad in ["", "x", "1.x", "1.2.3.4", "-1"] {
        let r = pack(&format!(r#","ymer":"{bad}""#));
        assert!(matches!(r, Err(ModError::BadManifest(_))), "{bad}: {r:?}");
    }
    assert!(pack(r#","ymer":"1""#).is_ok());
    assert!(pack(r#","ymer":"1.2""#).is_ok());
    assert!(pack(r#","ymer":"1.2.3-rc1+b5""#).is_ok());
}
