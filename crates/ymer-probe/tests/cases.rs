//! Samma fall som testbänken kör på 3DS, här på skrivbordet. Askrs modul och `game.pak` tas ur
//! målkatalogen om de finns (`YMER_PROBE_WASM`, `YMER_PROBE_PAK` vinner); annars hoppas fallen över.

use ymer_probe::{Files, Verdict, ZSTD_FIXTURE, cases, run_case, zstd_fixture_text};

struct Desk;

fn read_env_or(var: &str, default: &str) -> Option<Vec<u8>> {
    let path = std::env::var(var).unwrap_or_else(|_| default.to_string());
    std::fs::read(path).ok()
}

impl Files for Desk {
    fn askr_wasm(&self) -> Option<Vec<u8>> {
        read_env_or(
            "YMER_PROBE_WASM",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/wasm32-unknown-unknown/release/askr_module.wasm"
            ),
        )
    }
    fn game_pak(&self) -> Option<Vec<u8>> {
        read_env_or(
            "YMER_PROBE_PAK",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/tmp/askr-e9/flyttad/game.pak"
            ),
        )
    }
    fn askr_trace(&self) -> Option<Vec<u8>> {
        read_env_or(
            "YMER_PROBE_TRACE",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/tmp/askr-trace/askr-100.trace.zst"
            ),
        )
    }
}

#[test]
fn every_case_passes_or_skips_on_the_desktop() {
    let mut failed = Vec::new();
    for case in cases() {
        let report = run_case(&case, &Desk);
        println!("{:<28} {:?} {}", case.name, report.verdict, report.detail);
        for line in &report.extra {
            println!("{line}");
        }
        if report.verdict == Verdict::Fail {
            failed.push(format!("{}: {}", case.name, report.detail));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn case_names_fit_the_bottom_screen() {
    // Undre skärmen är 40 tecken bred; namnet står efter "nn " och före " PASS".
    for case in cases() {
        assert!(
            case.name.chars().count() <= 28,
            "{} är för långt",
            case.name
        );
    }
}

#[test]
fn a_missing_module_is_a_skip_not_a_failure() {
    struct Empty;
    impl Files for Empty {
        fn askr_wasm(&self) -> Option<Vec<u8>> {
            None
        }
        fn game_pak(&self) -> Option<Vec<u8>> {
            None
        }
    }
    for case in cases() {
        let report = run_case(&case, &Empty);
        assert_ne!(
            report.verdict,
            Verdict::Fail,
            "{}: {}",
            case.name,
            report.detail
        );
    }
}

#[test]
fn garbage_wasm_is_a_failure_not_a_panic() {
    struct Garbage;
    impl Files for Garbage {
        fn askr_wasm(&self) -> Option<Vec<u8>> {
            Some(b"\0asm trasig".to_vec())
        }
        fn game_pak(&self) -> Option<Vec<u8>> {
            Some(b"inte ett pak".to_vec())
        }
        fn askr_trace(&self) -> Option<Vec<u8>> {
            Some(b"inte zstd".to_vec())
        }
    }
    for case in cases()
        .iter()
        .filter(|c| c.name.starts_with("askr") || c.name == "pak: game.pak")
    {
        assert_eq!(
            run_case(case, &Garbage).verdict,
            Verdict::Fail,
            "{}",
            case.name
        );
    }
}

/// Fixturen är skriven av C-zstd. `YMER_REGEN=1` skriver om den.
#[test]
fn zstd_fixture_is_current() {
    let text = zstd_fixture_text();
    if std::env::var("YMER_REGEN").is_ok() {
        let frame = zstd::encode_all(text.as_bytes(), 19).unwrap();
        std::fs::write(
            concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/scene.ron.zst"),
            frame,
        )
        .unwrap();
        return;
    }
    assert_eq!(zstd::decode_all(ZSTD_FIXTURE).unwrap(), text.as_bytes());
}
