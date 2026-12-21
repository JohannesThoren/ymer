//! Motorkomponenter som system kan namnge som kolumner (se `docs/abi.md`).
//!
//! Bara data: namn och fasta binära layouter. Runtimen äger komponenterna och
//! översätter till de riktiga bevy-komponenterna; här finns ingen motorkod.
//! Tabellens ordning är ABI:t: ett index är stabilt och nya komponenter läggs sist.

use std::sync::OnceLock;

use crate::description::{ComponentDesc, FieldDesc, FieldType, Scalar};

/// Komponent-id med den här biten satt betyder "index i motortabellen" (spawn-kommandon
/// och [`crate::Description::system_columns`]). Moduler har högst några tusen egna komponenter.
pub const ENGINE_COMPONENT_FLAG: u32 = 0x8000_0000;

fn field(name: &str, ty: FieldType) -> FieldDesc {
    FieldDesc {
        name: name.into(),
        ty,
    }
}

fn f32s(n: u8) -> FieldType {
    FieldType::Array(Scalar::F32, n)
}

fn build() -> Vec<ComponentDesc> {
    let u32_ = FieldType::Scalar(Scalar::U32);
    let boolean = FieldType::Scalar(Scalar::Bool);
    vec![
        ComponentDesc {
            name: "Transform".into(),
            fields: vec![
                field("translation", f32s(3)),
                field("rotation", f32s(4)), // kvaternion x, y, z, w
                field("scale", f32s(3)),
            ],
            default: serde_json::Value::Null,
            public: false,
        },
        ComponentDesc {
            name: "Sprite".into(),
            fields: vec![
                field("size", f32s(2)),
                field("color", f32s(4)), // r, g, b, a (linjär)
                field("columns", u32_),
                field("rows", u32_),
                field("index", u32_),
                field("flip_x", boolean),
                field("flip_y", boolean),
            ],
            default: serde_json::Value::Null,
            public: false,
        },
        // E-9: entitetens förälder (0 = ingen). Saknas på en entitet utan förälder.
        ComponentDesc {
            name: "Parent".into(),
            fields: vec![field("entity", FieldType::Entity)],
            default: serde_json::Value::Null,
            public: false,
        },
        // E-3: kameran. Den med högst `priority` ritas (lika: den första).
        ComponentDesc {
            name: "Camera".into(),
            fields: vec![
                field("orthographic", boolean),
                field("ortho_height", FieldType::Scalar(Scalar::F32)),
                field("fov_y_radians", FieldType::Scalar(Scalar::F32)),
                field("z_near", FieldType::Scalar(Scalar::F32)),
                field("z_far", FieldType::Scalar(Scalar::F32)),
                field("priority", FieldType::Scalar(Scalar::I32)),
                // E-34: pixelperfekt läge (0 = av) och skalningsläge (0 heltal, 1 anpassa).
                // Bara för moduler med `engine_revision >= 1`; äldre ser 24 byte.
                field("pixels_per_unit", u32_),
                field("scale_mode", u32_),
            ],
            default: serde_json::Value::Null,
            public: false,
        },
        // E-1: spritens bild som handtag från `texture_id` (0 = vit ruta). Finns på varje
        // entitet med `Sprite`; scener lagrar fortfarande namnet.
        ComponentDesc {
            name: "SpriteTexture".into(),
            fields: vec![field("texture_id", u32_)],
            default: serde_json::Value::Null,
            public: false,
        },
        // E-15: axelinriktad låda kring entitetens origo (`ymer_core::Collider`).
        ComponentDesc {
            name: "Collider".into(),
            fields: vec![field("half_extents", f32s(3)), field("offset", f32s(3))],
            default: serde_json::Value::Null,
            public: false,
        },
        // E-15: en kropp som motorns fysik flyttar (`ymer_core::RigidBody`); `grounded` sätts
        // av fysiken.
        ComponentDesc {
            name: "RigidBody".into(),
            fields: vec![
                field("velocity", f32s(3)),
                field("gravity_scale", FieldType::Scalar(Scalar::F32)),
                field("grounded", boolean),
            ],
            default: serde_json::Value::Null,
            public: false,
        },
        // E-30: en skärm (`ymer_core::Ui`). `source` är ett handtag från `texture_id` för en
        // `.ui`-fil (0 = modulens träd från `ymer_ui`); `anchor` är 0 (top_left) till 8
        // (bottom_right) i läsordning.
        ComponentDesc {
            name: "Ui".into(),
            fields: vec![
                field("source", u32_),
                field("visible", boolean),
                field("layer", FieldType::Scalar(Scalar::I32)),
                field("anchor", u32_),
            ],
            default: serde_json::Value::Null,
            public: false,
        },
        // E-16: ett rutnät av bilder som en entitet (`ymer_core::TileLayer`): handtag från
        // `texture_id` och en byte per ruta (0 tom, n = bild n), fyra per ord.
        ComponentDesc {
            name: "TileLayer".into(),
            fields: vec![
                field("columns", u32_),
                field("rows", u32_),
                field("textures", FieldType::Array(Scalar::U32, 16)),
                field("cells", FieldType::Array(Scalar::U32, 128)),
            ],
            default: serde_json::Value::Null,
            public: false,
        },
    ]
}

/// Alla motorkomponenter i ABI-ordning (index = position).
pub fn engine_components() -> &'static [ComponentDesc] {
    static TABLE: OnceLock<Vec<ComponentDesc>> = OnceLock::new();
    TABLE.get_or_init(build)
}

/// E-34: tabellen för en modul med `Description::engine_revision` `revision`. Före E-34
/// (`0`) saknar `Camera` sina två sista fält (24 byte); annars som [`engine_components`].
pub fn engine_components_for(revision: u32) -> &'static [ComponentDesc] {
    static LEGACY: OnceLock<Vec<ComponentDesc>> = OnceLock::new();
    if revision >= 1 {
        return engine_components();
    }
    LEGACY.get_or_init(|| {
        let mut table = build();
        for c in &mut table {
            if c.name == "Camera" {
                c.fields
                    .retain(|f| f.name != "pixels_per_unit" && f.name != "scale_mode");
            }
        }
        table
    })
}

/// Index i [`engine_components`] för ett reserverat namn.
pub fn engine_component_index(name: &str) -> Option<usize> {
    engine_components().iter().position(|c| c.name == name)
}
