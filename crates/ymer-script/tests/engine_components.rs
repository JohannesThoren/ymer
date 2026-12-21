//! Motorkomponenter (Transform, Sprite) som kolumner i systemlistor: namn, layout,
//! validering och en riktig wasm-gäst som läser och skriver en Transform-kolumn.

use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{
    Command, Description, ENGINE_COMPONENT_FLAG, FieldType, GameModule, Scalar, engine_components,
};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn read_f32s(b: &[u8]) -> Vec<f32> {
    b.chunks(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

const DESC: &str = r#"{"components":[
 {"name":"Tag","fields":[{"name":"n","type":"u32"}],"default":{"n":0}}],
 "systems":[{"id":0,"name":"nudge","reads":["Transform"],"writes":["Transform"]},
            {"id":1,"name":"mixed","reads":["Tag"],"writes":["Transform","Tag"]}]}"#;

/// Gäst vars system 0 lägger 1.0 till translation.x (första f32 efter entitets-id:t)
/// i varje rad. Rader: 4 + 40 byte (id + Transform).
fn nudge_guest() -> Vec<u8> {
    format!(
        r#"(module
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
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 4))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 44)))))
        (f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (f32.const 1.0)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4)))))
)"#,
        json = esc(DESC.replace('\n', "").as_bytes()),
        jlen = DESC.replace('\n', "").len(),
    )
    .into_bytes()
}

fn transform_bytes(t: [f32; 3], r: [f32; 4], s: [f32; 3]) -> Vec<u8> {
    let mut v = f32s(&t);
    v.extend(f32s(&r));
    v.extend(f32s(&s));
    v
}

#[test]
fn table_has_transform_and_sprite_with_fixed_layouts() {
    let t = engine_components();
    assert_eq!(t[0].name, "Transform");
    assert_eq!(t[0].size_bytes(), 40);
    let names: Vec<&str> = t[0].fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["translation", "rotation", "scale"]);
    assert_eq!(t[0].fields[1].ty, FieldType::Array(Scalar::F32, 4));
    assert_eq!(t[1].name, "Sprite");
    assert_eq!(t[1].size_bytes(), 2 * 4 + 4 * 4 + 3 * 4 + 2 * 4);
    assert_eq!(
        t[1].fields.last().unwrap().ty,
        FieldType::Scalar(Scalar::Bool)
    );
}

#[test]
fn field_offset_finds_fields_and_rejects_unknown() {
    let t = &engine_components()[0];
    assert_eq!(t.field_offset("translation").unwrap().0, 0);
    assert_eq!(t.field_offset("rotation").unwrap().0, 12);
    assert_eq!(t.field_offset("scale").unwrap().0, 28);
    assert!(t.field_offset("position").is_none());
}

#[test]
fn engine_names_are_valid_in_system_lists_without_declaring() {
    let d = Description::from_json(
        br#"{"components":[],"systems":[
          {"id":0,"name":"a","reads":["Transform"],"writes":[]},
          {"id":1,"name":"b","reads":[],"writes":["Transform"]}]}"#,
    )
    .unwrap();
    let cols = d.system_columns(&d.systems[0]).unwrap();
    assert_eq!(cols, vec![ENGINE_COMPONENT_FLAG as usize]);
    assert_eq!(d.component(cols[0]).unwrap().name, "Transform");
    assert_eq!(d.row_size(&d.systems[1]).unwrap(), 4 + 40);
}

#[test]
fn column_order_mixes_module_and_engine_components() {
    let d = Description::from_json(DESC.as_bytes()).unwrap();
    // mixed: reads Tag, writes Transform + Tag -> Tag, Transform
    let f = ENGINE_COMPONENT_FLAG as usize;
    assert_eq!(d.system_columns(&d.systems[1]).unwrap(), vec![0, f]);
    assert_eq!(d.row_size(&d.systems[1]).unwrap(), 4 + 4 + 40);
}

#[test]
fn declaring_a_component_with_an_engine_name_is_an_error() {
    for name in ["Transform", "Sprite"] {
        let json = format!(
            r#"{{"components":[{{"name":"{name}","fields":[{{"name":"x","type":"f32"}}]}}],"systems":[]}}"#
        );
        let err = Description::from_json(json.as_bytes()).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains(name) && msg.contains("reserverat"), "{msg}");
    }
}

#[test]
fn unknown_component_is_still_an_error() {
    let err = Description::from_json(
        br#"{"components":[],"systems":[{"id":0,"name":"a","reads":["Transfrom"],"writes":[]}]}"#,
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("Transfrom"));
}

#[test]
fn wasm_guest_reads_and_writes_a_transform_column() {
    let mut m = GameModule::load(&nudge_guest()).unwrap();
    let mut rows = RowsBuilder::new();
    rows.push(
        3,
        &transform_bytes([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0]),
    )
    .unwrap();
    rows.push(
        8,
        &transform_bytes([-5.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [2.0, 2.0, 2.0]),
    )
    .unwrap();
    let out = m.run_system(0, 0.016, &rows.finish()).unwrap();
    assert!(out.commands.is_empty());
    let parsed = parse_rows(&out.rows, 40).unwrap();
    assert_eq!(parsed[0].0, 3);
    assert_eq!(read_f32s(parsed[0].1)[..3], [2.0, 2.0, 3.0]);
    assert_eq!(read_f32s(parsed[1].1)[..3], [-4.0, 0.0, 0.0]);
    // rotation och scale orörda
    assert_eq!(read_f32s(parsed[1].1)[7..], [2.0, 2.0, 2.0]);
}

/// Utdata-blob med ett spawn-kommando som nämner motorkomponent 0 (Transform).
fn spawn_guest(index: u32) -> Vec<u8> {
    let mut blob = Vec::new();
    blob.extend(0u32.to_le_bytes()); // rows: 0 rader
    blob.extend(1u32.to_le_bytes()); // 1 kommando
    blob.extend(2u32.to_le_bytes()); // spawn
    blob.extend(1u32.to_le_bytes()); // 1 komponent
    blob.extend(index.to_le_bytes());
    blob.extend(transform_bytes(
        [4.0, 5.0, 6.0],
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
    ));
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
  (data (i32.const 2048) "{blob}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32) (global.get $heap))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64)
    (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {blen}))))"#,
        json = esc(DESC.replace('\n', "").as_bytes()),
        jlen = DESC.replace('\n', "").len(),
        blob = esc(&blob),
        blen = blob.len(),
    )
    .into_bytes()
}

#[test]
fn spawn_command_may_name_an_engine_component() {
    let mut m = GameModule::load(&spawn_guest(ENGINE_COMPONENT_FLAG)).unwrap();
    let out = m.run_system(0, 0.0, &RowsBuilder::new().finish()).unwrap();
    let Command::Spawn { components, .. } = &out.commands[0] else {
        panic!("spawn väntades");
    };
    assert_eq!(components[0].0, ENGINE_COMPONENT_FLAG);
    assert_eq!(components[0].1.len(), 40);
}

#[test]
fn spawn_with_unknown_engine_index_is_an_error() {
    let mut m = GameModule::load(&spawn_guest(ENGINE_COMPONENT_FLAG | 99)).unwrap();
    let err = m
        .run_system(0, 0.0, &RowsBuilder::new().finish())
        .unwrap_err();
    assert!(format!("{err:#}").contains("okänt"), "{err:#}");
}

#[test]
fn camera_is_engine_component_3_with_a_fixed_layout() {
    let t = engine_components();
    assert_eq!(ymer_script::engine_component_index("Camera"), Some(3));
    assert_eq!(t[3].name, "Camera");
    assert_eq!(t[3].size_bytes(), 32);
    let fields: Vec<(&str, FieldType)> = t[3]
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.ty))
        .collect();
    assert_eq!(
        fields,
        [
            ("orthographic", FieldType::Scalar(Scalar::Bool)),
            ("ortho_height", FieldType::Scalar(Scalar::F32)),
            ("fov_y_radians", FieldType::Scalar(Scalar::F32)),
            ("z_near", FieldType::Scalar(Scalar::F32)),
            ("z_far", FieldType::Scalar(Scalar::F32)),
            ("priority", FieldType::Scalar(Scalar::I32)),
            ("pixels_per_unit", FieldType::Scalar(Scalar::U32)),
            ("scale_mode", FieldType::Scalar(Scalar::U32)),
        ]
    );
}

#[test]
fn a_module_from_before_e34_sees_the_24_byte_camera() {
    // E-34: `engine_revision` 0 (missing) keeps the old layout; 1 has the pixel fields.
    let old = ymer_script::engine_components_for(0);
    assert_eq!(old[3].size_bytes(), 24);
    assert_eq!(old[3].fields.last().unwrap().name, "priority");
    assert_eq!(ymer_script::engine_components_for(1)[3].size_bytes(), 32);
    for (a, b) in old
        .iter()
        .zip(engine_components())
        .filter(|(a, _)| a.name != "Camera")
    {
        assert_eq!(a, b, "only Camera differs");
    }
    let d = ymer_script::Description::from_json(br#"{"systems":[]}"#).unwrap();
    assert_eq!(d.engine_revision, 0);
    assert_eq!(
        d.component(ENGINE_COMPONENT_FLAG as usize | 3)
            .unwrap()
            .size_bytes(),
        24
    );
    let d = ymer_script::Description::from_json(br#"{"systems":[],"engine_revision":1}"#).unwrap();
    assert_eq!(
        d.component(ENGINE_COMPONENT_FLAG as usize | 3)
            .unwrap()
            .size_bytes(),
        32
    );
}

#[test]
fn sprite_texture_is_engine_component_4() {
    let t = engine_components();
    assert_eq!(
        ymer_script::engine_component_index("SpriteTexture"),
        Some(4)
    );
    assert_eq!(t[4].size_bytes(), 4);
    assert_eq!(t[4].fields[0].name, "texture_id");
    assert_eq!(t[4].fields[0].ty, FieldType::Scalar(Scalar::U32));
}

#[test]
fn collider_and_rigid_body_are_engine_components_5_and_6() {
    let t = engine_components();
    let layout = |i: usize| -> Vec<(&str, FieldType)> {
        t[i].fields
            .iter()
            .map(|f| (f.name.as_str(), f.ty))
            .collect()
    };
    assert_eq!(ymer_script::engine_component_index("Collider"), Some(5));
    assert_eq!(t[5].size_bytes(), 24);
    assert_eq!(
        layout(5),
        [
            ("half_extents", FieldType::Array(Scalar::F32, 3)),
            ("offset", FieldType::Array(Scalar::F32, 3)),
        ]
    );
    assert_eq!(ymer_script::engine_component_index("RigidBody"), Some(6));
    assert_eq!(t[6].size_bytes(), 20);
    assert_eq!(
        layout(6),
        [
            ("velocity", FieldType::Array(Scalar::F32, 3)),
            ("gravity_scale", FieldType::Scalar(Scalar::F32)),
            ("grounded", FieldType::Scalar(Scalar::Bool)),
        ]
    );
    assert!(t.len() >= 7, "new engine components are added last");
}

#[test]
fn ui_is_engine_component_7() {
    // E-30: a screen's source (handle from `texture_id`, 0 = the module's tree), whether it is
    // drawn, its layer and the anchor of its top nodes.
    let t = engine_components();
    assert_eq!(ymer_script::engine_component_index("Ui"), Some(7));
    assert_eq!(t[7].size_bytes(), 16);
    let fields: Vec<(&str, FieldType)> = t[7]
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.ty))
        .collect();
    assert_eq!(
        fields,
        [
            ("source", FieldType::Scalar(Scalar::U32)),
            ("visible", FieldType::Scalar(Scalar::Bool)),
            ("layer", FieldType::Scalar(Scalar::I32)),
            ("anchor", FieldType::Scalar(Scalar::U32)),
        ]
    );
}

#[test]
fn tile_layer_is_engine_component_8() {
    // E-16: columns, rows, 16 texture handles and one byte per cell for at most 512 cells.
    let t = engine_components();
    assert_eq!(ymer_script::engine_component_index("TileLayer"), Some(8));
    assert_eq!(t[8].size_bytes(), 584);
    let fields: Vec<(&str, FieldType)> = t[8]
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.ty))
        .collect();
    assert_eq!(
        fields,
        [
            ("columns", FieldType::Scalar(Scalar::U32)),
            ("rows", FieldType::Scalar(Scalar::U32)),
            ("textures", FieldType::Array(Scalar::U32, 16)),
            ("cells", FieldType::Array(Scalar::U32, 128)),
        ]
    );
    assert_eq!(t.len(), 9, "new engine components are added last");
}
