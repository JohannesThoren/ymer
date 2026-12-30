//! Bäddar in testbänkens indata (`ymer-testbed`), så att `.3dsx`-filen räcker utan att något
//! läggs på SD-kortet. Filer på SD-kortet vinner ändå vid körning (se `ymer-testbed.rs`).
//!
//! `YMER_TESTBED_WASM`, `YMER_TESTBED_PAK` och `YMER_TESTBED_TRACE` pekar ut filerna; standard är Askrs modul ur
//! Ymers målkatalog och paketet som Askrs e2e `e9_scenario` exporterar. Saknas en fil bäddas en
//! tom in, och fallet hoppas över (SKIP) på konsolen.

use std::path::{Path, PathBuf};

fn embed(var: &str, default: &str, out: &str) {
    println!("cargo:rerun-if-env-changed={var}");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let source = std::env::var(var)
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest.join(default));
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join(out);
    println!("cargo:rerun-if-changed={}", source.display());
    let bytes = std::fs::read(&source).unwrap_or_else(|_| {
        println!(
            "cargo:warning={} saknas; {out} bäddas in tom",
            source.display()
        );
        Vec::new()
    });
    std::fs::write(target, bytes).unwrap();
}

fn main() {
    // Utgåvans stämpel för loggens första rad (`askr-3ds.rs`): ändras när något bäddas om.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    println!("cargo:rustc-env=ASKR_BUILD_STAMP={now}");
    // Källändringar kör skriptet igen, annars stod stämpeln kvar från förra bygget.
    println!("cargo:rerun-if-changed=src");
    embed(
        "YMER_TESTBED_WASM",
        "../target/wasm32-unknown-unknown/release/askr_module.wasm",
        "askr_module.wasm",
    );
    embed(
        "YMER_TESTBED_PAK",
        "../target/tmp/askr-e9/flyttad/game.pak",
        "game.pak",
    );
    // Askrs 100 första bildrutor, inspelade med wasmtime ur samma game.pak av ymer-runtimes
    // test `engine_parity` (`cargo test -p ymer-runtime --release --test engine_parity`).
    embed(
        "YMER_TESTBED_TRACE",
        "../target/tmp/askr-trace/askr-100.trace.zst",
        "askr-100.trace.zst",
    );
}
