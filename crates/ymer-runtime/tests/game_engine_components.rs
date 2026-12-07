//! Motorkomponenter (Transform, Sprite) som kolumner i modulens system: de riktiga
//! bevy-komponenterna samlas in, skrivs tillbaka och kan spawnas av kommandon.

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::{AssetSource, Color, GlobalTransform, Quat, Sprite, Transform, Vec2, Vec3};
use ymer_runtime::game_runtime::{GameRuntime, codec};
use ymer_scene::{DynamicComponent, DynamicValue};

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
    name: "Toy",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

const T: &str =
    "(translation: (%X%, %Y%, 3.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (2.0, 2.0, 2.0))";

fn transform(x: f32, y: f32) -> String {
    T.replace("%X%", &format!("{x:?}"))
        .replace("%Y%", &format!("{y:?}"))
}

fn scene() -> String {
    format!(
        r#"(entities: [
  (id: 0, components: {{"Transform": {a}}}, dynamic: {{"Tag": {{"n": 1}}}}),
  (id: 1, components: {{"Transform": {b}}}, dynamic: {{"Tag": {{"n": 2}}}}),
  (id: 2, components: {{"Transform": {c}}}, dynamic: {{}}),
  (id: 3, components: {{}}, dynamic: {{"Tag": {{"n": 3}}}}),
  (id: 4, components: {{"Sprite": (texture: "hero.png", size: (4.0, 5.0), color: (r: 0.5, g: 0.25, b: 1.0, a: 1.0), columns: 4, rows: 2, index: 3, flip_x: true, flip_y: false)}}, dynamic: {{}}),
])"#,
        a = transform(1.0, 2.0),
        b = transform(10.0, 0.0),
        c = transform(50.0, 50.0),
    )
}

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[
 {"name":"Tag","fields":[{"name":"n","type":"u32"}],"default":{"n":0}}],
 "systems":[%SYS%]}"#;

/// Gäst med en systembeskrivning och en körkropp. Rows kopieras till `$out`; `$n` är antal rader,
/// `$base` pekar på första radens första kolumn (efter id) och `$stride` är radens bytes.
/// `extra` är en blob vid 2048 (kommandon).
fn guest(sys: &str, body: &str, cmds: &[u8]) -> Vec<u8> {
    let json = DESC.replace("%SYS%", sys).replace('\n', "");
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2048) "{cmds}")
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
    (local $out i32) (local $i i32) (local $n i32) (local $a i32) (local $stride i32)
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 1024))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (if (i32.gt_u (local.get $n) (i32.const 0))
      (then (local.set $stride (i32.div_u (i32.sub (local.get $len) (i32.const 4)) (local.get $n)))))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (local.get $stride)))))
        {body}
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    {tail}))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
        cmds = esc(cmds),
        tail = tail(cmds.len()),
    )
    .into_bytes()
}

/// Skriver command_count (0 eller 1 om `cmds` finns) och kommandoblobben efter raderna.
fn tail(cmd_len: usize) -> String {
    if cmd_len == 0 {
        "(i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))"
            .to_string()
    } else {
        format!(
            "(memory.copy (i32.add (local.get $out) (local.get $len)) (i32.const 2048) (i32.const {cmd_len}))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const {cmd_len}))))"
        )
    }
}

/// Lägger 1.0 till f32 på byteoffset `off` från radens första kolumn.
fn add_one_f32(off: u32) -> String {
    format!(
        "(f32.store (i32.add (local.get $a) (i32.const {off}))
           (f32.add (f32.load (i32.add (local.get $a) (i32.const {off}))) (f32.const 1.0)))"
    )
}

fn runtime(wasm: Vec<u8>) -> GameRuntime {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), scene().into_bytes());
    files.insert("game.wasm".to_string(), wasm);
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

/// Transform.translation per entitet med Transform, sorterad.
fn translations(rt: &mut GameRuntime) -> Vec<[f32; 3]> {
    let mut q = rt.world_mut().query::<&Transform>();
    let mut v: Vec<[f32; 3]> = q
        .iter(rt.world())
        .map(|t| t.translation.to_array())
        .collect();
    v.sort_by(|a, b| a[0].total_cmp(&b[0]));
    v
}

fn tag_of(rt: &mut GameRuntime, n: u32) -> bool {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    q.iter(rt.world()).any(|dc| {
        matches!(dc.get("Tag").and_then(|f| f.get("n")), Some(DynamicValue::U32(v)) if *v == n)
    })
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

// ------------------------------------------------------------ gather + write-back

/// System 0: läser Tag, skriver Transform. Kolumner: Tag (4 byte), Transform (40 byte);
/// translation.x ligger alltså 4 byte in.
fn nudge() -> Vec<u8> {
    guest(
        r#"{"id":0,"name":"nudge","reads":["Tag"],"writes":["Transform"]}"#,
        &add_one_f32(4),
        &[],
    )
}

#[test]
fn a_system_moves_the_real_transform_and_leaves_other_entities_alone() {
    let mut rt = runtime(nudge());
    rt.step(0.016).unwrap();
    // Entiteterna 0 och 1 har Tag + Transform; 2 har bara Transform och är orörd.
    assert_eq!(
        translations(&mut rt),
        vec![[2.0, 2.0, 3.0], [11.0, 0.0, 3.0], [50.0, 50.0, 3.0]]
    );
    rt.step(0.016).unwrap();
    assert_eq!(
        translations(&mut rt),
        vec![[3.0, 2.0, 3.0], [12.0, 0.0, 3.0], [50.0, 50.0, 3.0]]
    );
    // Rotation, skala och Tag orörda.
    let mut q = rt.world_mut().query::<&Transform>();
    for t in q.iter(rt.world()) {
        assert_eq!(t.rotation, Quat::IDENTITY);
        assert_eq!(t.scale, Vec3::splat(2.0));
    }
    assert!(tag_of(&mut rt, 1) && tag_of(&mut rt, 2) && tag_of(&mut rt, 3));
}

#[test]
fn a_system_over_only_an_engine_component_sees_every_entity_that_has_it() {
    let wasm = guest(
        r#"{"id":0,"name":"all","reads":["Transform"],"writes":["Transform"]}"#,
        &add_one_f32(0),
        &[],
    );
    let mut rt = runtime(wasm);
    rt.step(0.016).unwrap();
    assert_eq!(
        translations(&mut rt),
        vec![[2.0, 2.0, 3.0], [11.0, 0.0, 3.0], [51.0, 50.0, 3.0]]
    );
}

#[test]
fn a_read_only_engine_column_is_not_written_back() {
    let wasm = guest(
        r#"{"id":0,"name":"peek","reads":["Transform"],"writes":[]}"#,
        &add_one_f32(0),
        &[],
    );
    let mut rt = runtime(wasm);
    rt.step(0.016).unwrap();
    assert_eq!(
        translations(&mut rt),
        vec![[1.0, 2.0, 3.0], [10.0, 0.0, 3.0], [50.0, 50.0, 3.0]]
    );
}

#[test]
fn sprite_columns_roundtrip_and_keep_the_texture() {
    // Sprite: size 0..8, color 8..24, columns 24, rows 28, index 32, flip_x 36, flip_y 40.
    // Sätter index = 7 och flip_y = 1.
    let wasm = guest(
        r#"{"id":0,"name":"spr","reads":["Sprite"],"writes":["Sprite"]}"#,
        "(i32.store (i32.add (local.get $a) (i32.const 32)) (i32.const 7))
         (i32.store (i32.add (local.get $a) (i32.const 40)) (i32.const 1))",
        &[],
    );
    let mut rt = runtime(wasm);
    rt.step(0.016).unwrap();
    let mut q = rt.world_mut().query::<&Sprite>();
    let s = q.single(rt.world()).unwrap().clone();
    assert_eq!(s.texture, "hero.png");
    assert_eq!(s.size, Vec2::new(4.0, 5.0));
    assert_eq!((s.columns, s.rows, s.index), (4, 2, 7));
    assert!(s.flip_x && s.flip_y);
    assert_eq!(
        s.color,
        Color {
            r: 0.5,
            g: 0.25,
            b: 1.0,
            a: 1.0
        }
    );
}

// ------------------------------------------------------------ spawn

/// Kommandoblob (efter rows): count 1, spawn med Transform (engine 0) och Tag (modul 0).
fn spawn_blob(with_tag: bool) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(1u32.to_le_bytes()); // command_count
    b.extend(2u32.to_le_bytes()); // spawn
    b.extend((1 + with_tag as u32).to_le_bytes());
    b.extend(0x8000_0000u32.to_le_bytes());
    b.extend(f32s(&[4.0, 5.0, 6.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]));
    if with_tag {
        b.extend(0u32.to_le_bytes());
        b.extend(99u32.to_le_bytes());
    }
    b
}

/// Rows-delen är tom (systemet läser Tag och inga rader skickas efter att scenen tömts), så
/// gästen skriver blobben, inklusive command_count, efter raderna.
fn spawner(with_tag: bool) -> Vec<u8> {
    let blob = spawn_blob(with_tag);
    // `tail` skriver `cmds` rakt efter raderna; command_count ligger redan först i blobben.
    guest(
        r#"{"id":0,"name":"sp","reads":["Sprite"],"writes":[]}"#,
        "",
        &blob,
    )
}

#[test]
fn a_spawn_command_can_create_an_entity_with_a_transform() {
    let mut rt = runtime(spawner(false));
    let before = translations(&mut rt).len();
    rt.step(0.016).unwrap();
    let all = translations(&mut rt);
    assert_eq!(all.len(), before + 1);
    assert!(all.contains(&[4.0, 5.0, 6.0]));
    let mut q = rt.world_mut().query::<(
        &Transform,
        Option<&GlobalTransform>,
        Option<&DynamicComponent>,
    )>();
    let (t, g, dc) = q
        .iter(rt.world())
        .find(|(t, _, _)| t.translation == Vec3::new(4.0, 5.0, 6.0))
        .unwrap();
    assert_eq!(t.rotation, Quat::IDENTITY);
    assert!(
        g.is_some(),
        "GlobalTransform följer med, som vid scenladdning"
    );
    assert!(
        dc.is_none(),
        "ingen tom DynamicComponent för en ren motorentitet"
    );
}

#[test]
fn a_spawn_command_can_mix_engine_and_module_components() {
    let mut rt = runtime(spawner(true));
    rt.step(0.016).unwrap();
    assert!(tag_of(&mut rt, 99));
    let mut q = rt.world_mut().query::<(&Transform, &DynamicComponent)>();
    assert!(
        q.iter(rt.world())
            .any(|(t, _)| t.translation == Vec3::new(4.0, 5.0, 6.0))
    );
}

// ------------------------------------------------------------ codec

#[test]
fn transform_codec_roundtrips() {
    let t = Transform {
        translation: Vec3::new(1.0, -2.0, 3.5),
        rotation: Quat::from_rotation_y(0.5),
        scale: Vec3::new(1.0, 2.0, 3.0),
    };
    let mut bytes = Vec::new();
    codec::encode_transform(&t, &mut bytes);
    assert_eq!(bytes.len(), 40);
    assert_eq!(&bytes[..12], f32s(&[1.0, -2.0, 3.5]).as_slice());
    assert_eq!(codec::decode_transform(&bytes).unwrap(), t);
}

#[test]
fn transform_decode_rejects_bad_length_and_degenerate_rotation() {
    assert!(codec::decode_transform(&[0; 39]).is_err());
    let zero_rot = f32s(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    let err = codec::decode_transform(&zero_rot).unwrap_err();
    assert!(format!("{err:#}").contains("rotation"), "{err:#}");
}

#[test]
fn transform_decode_normalizes_a_scaled_rotation() {
    let b = f32s(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 1.0, 1.0, 1.0]);
    let t = codec::decode_transform(&b).unwrap();
    assert!((t.rotation.length() - 1.0).abs() < 1e-6);
}

#[test]
fn sprite_codec_roundtrips_everything_but_the_texture() {
    let s = Sprite {
        texture: "a.png".into(),
        size: Vec2::new(2.0, 3.0),
        color: Color {
            r: 0.1,
            g: 0.2,
            b: 0.3,
            a: 0.4,
        },
        columns: 8,
        rows: 4,
        index: 5,
        flip_x: false,
        flip_y: true,
    };
    let mut bytes = Vec::new();
    codec::encode_sprite(&s, &mut bytes);
    assert_eq!(bytes.len(), 44);
    assert_eq!(codec::decode_sprite(&bytes, "a.png").unwrap(), s);
    // Texturen kommer från anroparen, inte från bytes.
    assert_eq!(codec::decode_sprite(&bytes, "").unwrap().texture, "");
    assert!(codec::decode_sprite(&bytes[..43], "").is_err());
}

#[test]
fn sprite_decode_clamps_a_zero_grid_to_one() {
    let mut s = Sprite::new("", 1.0, 1.0);
    s.columns = 1;
    let mut bytes = Vec::new();
    codec::encode_sprite(&s, &mut bytes);
    bytes[24..32].copy_from_slice(&[0; 8]); // columns = rows = 0
    let d = codec::decode_sprite(&bytes, "").unwrap();
    assert_eq!((d.columns, d.rows), (1, 1));
}

// ------------------------------------------------------------ layouttabellerna

#[test]
fn guest_and_host_engine_tables_are_identical() {
    let host = ymer_script::engine_components();
    let guest = ymer_core::guest::ENGINE_COMPONENTS;
    assert_eq!(host.len(), guest.len());
    for (h, (gname, gfields)) in host.iter().zip(guest) {
        assert_eq!(h.name, *gname);
        assert_eq!(h.fields.len(), gfields.len(), "{gname}");
        for (hf, (gn, gt)) in h.fields.iter().zip(*gfields) {
            assert_eq!(hf.name, *gn, "{gname}");
            assert_eq!(hf.ty.to_string(), gt.name(), "{gname}.{gn}");
        }
    }
}
