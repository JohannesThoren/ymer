//! E-20: `audio_play` och `audio_stop`. Handskriven WAT mot en test-`HostApi` som noterar anropen;
//! sökvägsregler, kanalgräns och volymgräns kontrolleras innan värden får anropet.

use std::sync::{Arc, Mutex};

use ymer_script::rows::RowsBuilder;
use ymer_script::{GameModule, HostApi};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[{"name":"Slots","fields":[
 {"name":"s","type":"i32x12"}],"default":{"s":[0,0,0,0,0,0,0,0,0,0,0,0]}}],
 "systems":[{"id":0,"name":"probe","reads":["Slots"],"writes":["Slots"]}]}"#;

fn module(body: &str) -> Vec<u8> {
    let json: String = DESC.replace('\n', "");
    format!(
        r#"(module
  (import "ymer" "audio_play" (func $ap (param i32 i32 i32 i32 i32)))
  (import "ymer" "audio_stop" (func $as (param i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 0x10000))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2000) "sfx/hit.wav")
  (data (i32.const 2100) "../x")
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
    {body}
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl HostApi for Log {
    fn audio_play(&mut self, channel: u32, name: &str, volume_pct: u32, looping: bool) {
        self.0
            .lock()
            .unwrap()
            .push(format!("play {channel} {name} {volume_pct} {looping}"));
    }
    fn audio_stop(&mut self, channel: u32) {
        self.0.lock().unwrap().push(format!("stop {channel}"));
    }
}

fn run(body: &str) -> Vec<String> {
    let log = Log::default();
    let mut m = GameModule::load(&module(body)).unwrap();
    m.set_host(Box::new(log.clone()));
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    m.run_system(0, 0.0, &b.finish()).unwrap();
    let calls = log.0.lock().unwrap();
    calls.clone()
}

#[test]
fn play_and_stop_reach_the_host() {
    let calls = run(
        "(call $ap (i32.const 3) (i32.const 2000) (i32.const 11) (i32.const 70) (i32.const 1))
         (call $as (i32.const 3))",
    );
    assert_eq!(calls, ["play 3 sfx/hit.wav 70 true", "stop 3"]);
}

#[test]
fn invalid_path_channel_and_volume_are_handled_before_the_host() {
    let calls = run(
        // Ogiltig sökväg: ignoreras. Kanal 99: ignoreras. Volym 500: klipps till 100.
        "(call $ap (i32.const 4) (i32.const 2100) (i32.const 4) (i32.const 50) (i32.const 0))
         (call $ap (i32.const 99) (i32.const 2000) (i32.const 11) (i32.const 50) (i32.const 0))
         (call $ap (i32.const 5) (i32.const 2000) (i32.const 11) (i32.const 500) (i32.const 0))
         (call $as (i32.const 99))",
    );
    assert_eq!(calls, ["play 5 sfx/hit.wav 100 false"]);
}
