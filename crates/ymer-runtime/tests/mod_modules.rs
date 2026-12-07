//! Mods with code (E-27): mod modules run in their own sandbox next to the game module,
//! with namespaced components, `public` visibility, a fixed order and per-mod failure.

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_mod::ModPack;
use ymer_runtime::game_runtime::{GameRuntime, ModState};
use ymer_scene::{DynamicComponent, DynamicValue, Scene};
use ymer_script::Limits;

#[derive(Default)]
struct MemSource(HashMap<String, Vec<u8>>);

impl AssetSource for MemSource {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0
            .keys()
            .filter(|k| k.starts_with(prefix) && k.ends_with(extension))
            .cloned()
            .collect()
    }
}

const GAME_RON: &str = r#"GameManifest(
    format: 1,
    name: "ModGame",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

/// What a fixture system does to the first `f32` of every row.
#[derive(Clone, Copy)]
enum Op {
    Add(f32),
    Mul(f32),
    /// `unreachable`
    Trap,
    /// Never returns (runs out of fuel).
    Spin,
    /// Returns a blob without the command count.
    ShortBlob,
    /// Writes the storage key `k` with the value `v` once per call.
    Store,
}

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A module whose every system applies `op` to the first (and only) `f32` column of each
/// row, so rows are 8 bytes (id, f32) after the `u32` count.
fn wat_module(desc: &str, op: Op, abi: i32) -> Vec<u8> {
    let json = desc.replace('\n', "");
    let (body, tail) = match op {
        Op::Add(k) => (
            format!(
                "(f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (f32.const {k})))"
            ),
            "(i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))",
        ),
        Op::Mul(k) => (
            format!(
                "(f32.store (local.get $a) (f32.mul (f32.load (local.get $a)) (f32.const {k})))"
            ),
            "(i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))",
        ),
        Op::Trap => ("(unreachable)".to_string(), ""),
        Op::Spin => ("(loop $spin (br $spin))".to_string(), ""),
        Op::ShortBlob => (String::new(), ""),
        Op::Store => (
            String::new(),
            "(i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
             (drop (call $sw (i32.const 2000) (i32.const 1) (i32.const 2001) (i32.const 1)))",
        ),
    };
    let import = if matches!(op, Op::Store) {
        r#"(import "ymer" "storage_write" (func $sw (param i32 i32 i32 i32) (result i32)))"#
    } else {
        ""
    };
    let out_len = if matches!(op, Op::ShortBlob) {
        "(local.get $len)"
    } else {
        "(i32.add (local.get $len) (i32.const 4))"
    };
    format!(
        r#"(module
  {import}
  (data (i32.const 2000) "kv")
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
  (func (export "ymer_abi_version") (result i32) (i32.const {abi}))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param $id i32) (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (local $i i32) (local $n i32) (local $a i32)
    (local.set $n (i32.load (local.get $ptr)))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $ptr) (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 8)))))
        {body}
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    {tail}
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u {out_len}))))"#,
        json = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

/// One component with one `f32` field and one system over it.
fn desc(component: &str, public: bool, system_comp: &str) -> String {
    format!(
        r#"{{"components":[{{"name":"{component}","fields":[{{"name":"v","type":"f32"}}],"default":{{"v":0.0}}{public}}}],
 "systems":[{{"id":0,"name":"s","reads":["{system_comp}"],"writes":["{system_comp}"]}}]}}"#,
        public = if public { r#","public":true"# } else { "" },
    )
}

fn scene_text(entities: &str) -> String {
    format!("(entities: [{entities}])")
}

const COUNTER_SCENE: &str = r#"(id: 0, components: {}, dynamic: {"Counter": {"v": 0.0}})"#;

fn game_files(game_wasm: Vec<u8>, scene: &str) -> Arc<dyn AssetSource> {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert(
        "scenes/main.scene".to_string(),
        scene_text(scene).into_bytes(),
    );
    files.insert("game.wasm".to_string(), game_wasm);
    Arc::new(MemSource(files))
}

/// A game with a `Counter` that adds 1 per frame; `public` decides what mods may touch.
fn counter_game(public: bool) -> Arc<dyn AssetSource> {
    game_files(
        wat_module(&desc("Counter", public, "Counter"), Op::Add(1.0), 1),
        COUNTER_SCENE,
    )
}

fn mod_pack(id: &str, module: Option<Vec<u8>>) -> ModPack {
    let extra = if module.is_some() {
        r#","module":"code.wasm""#
    } else {
        ""
    };
    let mut files = vec![(
        "mod.json".to_string(),
        format!(r#"{{"id":"{id}","version":"1.0.0","api":1,"name":"{id}"{extra}}}"#).into_bytes(),
    )];
    if let Some(bytes) = module {
        files.push(("code.wasm".to_string(), bytes));
    }
    ModPack::from_files(files).unwrap()
}

/// A mod module acting on the game's public `Counter`.
fn counter_mod(id: &str, op: Op) -> ModPack {
    mod_pack(
        id,
        Some(wat_module(
            &desc("game:Counter", false, "game:Counter"),
            op,
            1,
        )),
    )
}

fn values(rt: &mut GameRuntime, component: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    for dc in q.iter(rt.world()) {
        if let Some(DynamicValue::F32(v)) = dc.get(component).and_then(|f| f.get("v")) {
            out.push(*v);
        }
    }
    out.sort_by(f32::total_cmp);
    out
}

fn state<'a>(rt: &'a GameRuntime, id: &str) -> &'a ModState {
    &rt.mod_status()
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no status for {id}"))
        .state
}

fn disabled_reason(rt: &GameRuntime, id: &str) -> String {
    match state(rt, id) {
        ModState::Disabled(why) => why.clone(),
        ModState::Loaded => panic!("{id} should be disabled"),
    }
}

// ------------------------------------------------------------------ tests

#[test]
fn game_system_runs_before_the_mod_system() {
    // (0 + 1) * 10 = 10; the other order would give 1.
    let mut rt =
        GameRuntime::load_with_mods(counter_game(true), &[counter_mod("m", Op::Mul(10.0))])
            .unwrap();
    assert_eq!(state(&rt, "m"), &ModState::Loaded);
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![10.0]);
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![110.0]);
}

#[test]
fn mod_components_are_namespaced_and_spawn_from_scenes() {
    let wobble = mod_pack(
        "wob-1",
        Some(wat_module(&desc("Bob", false, "Bob"), Op::Add(1.0), 1)),
    );
    let source = game_files(
        wat_module(&desc("Counter", false, "Counter"), Op::Add(1.0), 1),
        r#"(id: 0, components: {}, dynamic: {"wob-1/Bob": {"v": 1.0}})"#,
    );
    let mut rt = GameRuntime::load_with_mods(source, &[wobble]).unwrap();
    assert!(rt.registry().get("wob-1/Bob").is_some());
    assert!(
        rt.registry().get("Bob").is_none(),
        "the plain name is not registered"
    );
    rt.step(0.1).unwrap();
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "wob-1/Bob"), vec![3.0]);
    // It survives a save and load of the scene under the namespaced key.
    let scene: Scene = rt.save_scene();
    rt.load_scene(scene).unwrap();
    assert_eq!(values(&mut rt, "wob-1/Bob"), vec![3.0]);
}

#[test]
fn mods_can_be_loaded_after_the_game_and_scenes_loaded_later() {
    let mut rt = GameRuntime::load(counter_game(false)).unwrap();
    let wobble = mod_pack(
        "wob",
        Some(wat_module(&desc("Bob", false, "Bob"), Op::Add(2.0), 1)),
    );
    let reports = rt.load_mods(&[wobble]);
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].id, "wob");
    assert_eq!(reports[0].state, ModState::Loaded);
    let scene = Scene::from_ron(&scene_text(
        r#"(id: 0, components: {}, dynamic: {"wob/Bob": {"v": 0.0}})"#,
    ))
    .unwrap();
    rt.load_scene(scene).unwrap();
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "wob/Bob"), vec![2.0]);
}

#[test]
fn a_mod_cannot_touch_a_non_public_game_component() {
    let mut rt =
        GameRuntime::load_with_mods(counter_game(false), &[counter_mod("snoop", Op::Add(100.0))])
            .unwrap();
    let why = disabled_reason(&rt, "snoop");
    assert!(
        why.contains("snoop") && why.contains("Counter") && why.contains("public"),
        "{why}"
    );
    // The game is unaffected.
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![1.0]);
}

#[test]
fn a_mod_cannot_name_an_unknown_game_component_or_a_wrong_schema() {
    let unknown = mod_pack(
        "ghost",
        Some(wat_module(
            &desc("game:Nope", false, "game:Nope"),
            Op::Add(1.0),
            1,
        )),
    );
    let wrong_schema = mod_pack(
        "skew",
        Some(wat_module(
            r#"{"components":[{"name":"game:Counter","fields":[{"name":"w","type":"f32"}]}],
             "systems":[{"id":0,"name":"s","reads":["game:Counter"],"writes":[]}]}"#,
            Op::Add(1.0),
            1,
        )),
    );
    let rt = GameRuntime::load_with_mods(counter_game(true), &[unknown, wrong_schema]).unwrap();
    let why = disabled_reason(&rt, "ghost");
    assert!(why.contains("ghost") && why.contains("Nope"), "{why}");
    let why = disabled_reason(&rt, "skew");
    assert!(
        why.contains("skew") && why.contains("Counter") && why.contains("schema"),
        "{why}"
    );
}

#[test]
fn trapping_and_spinning_mods_are_disabled_and_the_rest_keeps_running() {
    let mut rt = GameRuntime::load(counter_game(true)).unwrap();
    let limits = Limits {
        fuel: 200_000,
        ..Limits::default()
    };
    let reports = rt.load_mods_with_limits(
        &[
            counter_mod("a-trap", Op::Trap),
            counter_mod("b-spin", Op::Spin),
            counter_mod("c-short", Op::ShortBlob),
            counter_mod("d-good", Op::Add(100.0)),
        ],
        limits,
    );
    assert!(
        reports.iter().all(|r| r.state == ModState::Loaded),
        "{reports:?}"
    );
    rt.step(0.1).unwrap(); // Ok: a failing mod does not fail the frame
    assert_eq!(values(&mut rt, "Counter"), vec![101.0]);
    for id in ["a-trap", "b-spin", "c-short"] {
        let why = disabled_reason(&rt, id);
        assert!(why.contains("system"), "{id}: {why}");
    }
    assert_eq!(state(&rt, "d-good"), &ModState::Loaded);
    rt.step(0.1).unwrap();
    assert_eq!(
        values(&mut rt, "Counter"),
        vec![202.0],
        "disabled mods do not run again"
    );
}

#[test]
fn a_mod_with_the_wrong_abi_or_garbage_bytes_is_disabled() {
    let wrong = mod_pack(
        "abi2",
        Some(wat_module(
            &desc("game:Counter", false, "game:Counter"),
            Op::Add(1.0),
            2,
        )),
    );
    let garbage = mod_pack("junk", Some(b"this is not wasm".to_vec()));
    let mut rt = GameRuntime::load_with_mods(counter_game(true), &[wrong, garbage]).unwrap();
    let why = disabled_reason(&rt, "abi2");
    assert!(why.contains("abi2") && why.contains("ABI"), "{why}");
    assert!(disabled_reason(&rt, "junk").contains("junk"));
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![1.0]);
}

#[test]
fn mods_run_in_id_order_whatever_the_input_order() {
    // a: +1, b: *10 -> (0+1 [game]) ... game first: 1, then a: 2, then b: 20.
    for order in [["a", "b"], ["b", "a"]] {
        let packs: Vec<ModPack> = order
            .iter()
            .map(|id| match *id {
                "a" => counter_mod("a", Op::Add(1.0)),
                _ => counter_mod("b", Op::Mul(10.0)),
            })
            .collect();
        let mut rt = GameRuntime::load_with_mods(counter_game(true), &packs).unwrap();
        let ids: Vec<&str> = rt.mod_status().iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        rt.step(0.1).unwrap();
        assert_eq!(
            values(&mut rt, "Counter"),
            vec![20.0],
            "input order {order:?}"
        );
    }
}

#[test]
fn a_mod_without_a_module_is_still_data_only() {
    let mut rt =
        GameRuntime::load_with_mods(counter_game(false), &[mod_pack("data", None)]).unwrap();
    assert!(rt.mod_status().is_empty());
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![1.0]);
}

#[test]
fn component_names_cannot_collide_between_game_and_mods() {
    let bob = |id: &str, k: f32| {
        mod_pack(
            id,
            Some(wat_module(&desc("Bob", false, "Bob"), Op::Add(k), 1)),
        )
    };
    let source = game_files(
        wat_module(&desc("Bob", false, "Bob"), Op::Add(1.0), 1),
        r#"(id: 0, components: {}, dynamic: {"Bob": {"v": 0.0}, "x/Bob": {"v": 0.0}, "y/Bob": {"v": 0.0}})"#,
    );
    let mut rt = GameRuntime::load_with_mods(source, &[bob("x", 10.0), bob("y", 100.0)]).unwrap();
    rt.step(0.1).unwrap();
    // Three separate components on the same entity, each changed by its own module only.
    assert_eq!(values(&mut rt, "Bob"), vec![1.0]);
    assert_eq!(values(&mut rt, "x/Bob"), vec![10.0]);
    assert_eq!(values(&mut rt, "y/Bob"), vec![100.0]);
}

#[test]
fn reserved_characters_in_component_names_are_rejected() {
    // A game cannot declare a name that looks like a mod's.
    let game = game_files(
        wat_module(&desc("x/Bob", false, "x/Bob"), Op::Add(1.0), 1),
        "",
    );
    let err = GameRuntime::load(game).err().expect("must fail");
    assert!(format!("{err:#}").contains("x/Bob"), "{err:#}");
    // A mod cannot declare one either.
    let rt = GameRuntime::load_with_mods(
        counter_game(true),
        &[mod_pack(
            "sly",
            Some(wat_module(
                &desc("Counter/Evil", false, "Counter/Evil"),
                Op::Add(1.0),
                1,
            )),
        )],
    )
    .unwrap();
    assert!(disabled_reason(&rt, "sly").contains("Counter/Evil"));
}

#[test]
fn a_mod_module_is_read_from_its_own_pack_and_cannot_be_shadowed() {
    // Both packs call their module `code.wasm`; the overlay would give `b`'s bytes to a
    // reader of that path, but each module comes from its own pack: +1 and +100.
    let mut rt = GameRuntime::load_with_mods(
        counter_game(true),
        &[
            counter_mod("a", Op::Add(1.0)),
            counter_mod("b", Op::Add(100.0)),
        ],
    )
    .unwrap();
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![102.0]);
}

#[test]
fn a_game_failure_still_fails_the_step_and_mods_do_not_hide_it() {
    let game = game_files(
        wat_module(&desc("Counter", true, "Counter"), Op::Trap, 1),
        COUNTER_SCENE,
    );
    let mut rt = GameRuntime::load_with_mods(game, &[counter_mod("m", Op::Add(1.0))]).unwrap();
    assert!(rt.step(0.1).is_err());
}

#[test]
fn mod_storage_keys_are_prefixed_so_a_mod_cannot_touch_the_games_saves() {
    use std::sync::Mutex;
    use ymer_runtime::storage::{Storage, StorageError};

    struct Recording(Arc<Mutex<Vec<String>>>);
    impl Storage for Recording {
        fn read(&self, _: &str) -> Result<Option<Vec<u8>>, StorageError> {
            Ok(None)
        }
        fn write(&mut self, key: &str, _: &[u8]) -> Result<(), StorageError> {
            self.0.lock().unwrap().push(key.to_string());
            Ok(())
        }
        fn remove(&mut self, _: &str) -> Result<bool, StorageError> {
            Ok(false)
        }
    }

    let keys = Arc::new(Mutex::new(Vec::new()));
    let game = game_files(
        wat_module(&desc("Counter", true, "Counter"), Op::Store, 1),
        COUNTER_SCENE,
    );
    let mut rt = GameRuntime::load_with_mods(game, &[counter_mod("sv", Op::Store)]).unwrap();
    rt.set_storage(Box::new(Recording(Arc::clone(&keys))));
    rt.step(0.1).unwrap();
    assert_eq!(
        *keys.lock().unwrap(),
        vec!["k".to_string(), "mod.sv.k".to_string()]
    );
}

#[test]
fn the_runner_path_hands_the_packs_to_the_runtime() {
    use ymer_pak::LooseFiles;
    use ymer_runtime::runner::apply_mods_packs;

    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("game");
    std::fs::create_dir_all(game_dir.join("scenes")).unwrap();
    std::fs::write(game_dir.join("game.ron"), GAME_RON).unwrap();
    std::fs::write(
        game_dir.join("scenes/main.scene"),
        scene_text(COUNTER_SCENE),
    )
    .unwrap();
    std::fs::write(
        game_dir.join("game.wasm"),
        wat_module(&desc("Counter", true, "Counter"), Op::Add(1.0), 1),
    )
    .unwrap();
    let mod_dir = dir.path().join("mods/times-ten");
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(
        mod_dir.join("mod.json"),
        r#"{"id":"times-ten","version":"1","api":1,"name":"x","module":"code.wasm"}"#,
    )
    .unwrap();
    std::fs::write(
        mod_dir.join("code.wasm"),
        wat_module(
            &desc("game:Counter", false, "game:Counter"),
            Op::Mul(10.0),
            1,
        ),
    )
    .unwrap();

    let (source, packs) =
        apply_mods_packs(Arc::new(LooseFiles::new(&game_dir)), dir.path(), false).unwrap();
    let mut rt = GameRuntime::load_with_mods(source, &packs).unwrap();
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![10.0]);
    // --no-mods: no packs, so no mod module.
    let (source, packs) =
        apply_mods_packs(Arc::new(LooseFiles::new(&game_dir)), dir.path(), true).unwrap();
    assert!(packs.is_empty());
    let mut rt = GameRuntime::load_with_mods(source, &packs).unwrap();
    rt.step(0.1).unwrap();
    assert_eq!(values(&mut rt, "Counter"), vec![1.0]);
}
