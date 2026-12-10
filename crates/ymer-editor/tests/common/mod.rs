//! Shared fixtures for the editor's integration tests.

#![allow(dead_code)]

pub fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// One component `Counter { v: f32 }` and one system that adds `dt` to every `v`.
pub fn counter_module() -> String {
    module_wat(
        r#"{"components":[{"name":"Counter","fields":[{"name":"v","type":"f32"}],"default":{"v":0.0}}],"systems":[{"id":0,"name":"inc","reads":["Counter"],"writes":["Counter"]}]}"#,
    )
}

/// A module (WAT text) whose Description is `json`. Its one system body is the
/// counter's (adds `dt` to the first f32 of every row); only the description matters
/// to the editor, which never runs it.
pub fn module_wat(json: &str) -> String {
    format!(
        r#"(module
  (import "ymer" "log" (func $log (param i32 i32 i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param $id i32) (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (local $out i32) (local $i i32) (local $n i32) (local $a i32)
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 64))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 8)))))
        (f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (local.get $dt)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json = esc(json.as_bytes()),
        jlen = json.len(),
    )
}

/// A module (WAT text) without components or systems whose `ymer_ui` returns `tpl`
/// and counts the clicks it is told about: the click count of each input (u32 at
/// offset 12) is added to the ASCII digit of the first `"0"` in `tpl`, so a label
/// with the text `"0"` shows the running total (0 to 9).
pub fn ui_module(tpl: &str) -> String {
    let desc = r#"{"components":[],"systems":[]}"#;
    let at = 2048 + tpl.find(r#""0""#).expect("the template has a \"0\" text") + 1;
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json}")
  (data (i32.const 2048) "{blob}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64) (i64.const 0))
  (func (export "ymer_ui") (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (i32.store8 (i32.const {at})
      (i32.add (i32.load8_u (i32.const {at}))
               (i32.load (i32.add (local.get $ptr) (i32.const 12)))))
    (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {tlen}))))"#,
        json = esc(desc.as_bytes()),
        jlen = desc.len(),
        blob = esc(tpl.as_bytes()),
        tlen = tpl.len(),
    )
}
