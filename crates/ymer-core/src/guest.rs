//! Gästsidan av modul-ABI v1 (se `docs/abi.md`): hjälpkod som låter en spelmodul
//! skrivas som vanlig Rust. Ingen serde, inga tunga beroenden; all kodning och
//! avkodning är ren Rust utan `extern "C"` och därför testbar på native.
//!
//! ```ignore
//! ymer_core::declare_module!(init);
//!
//! fn init(m: &mut ymer_core::guest::ModuleBuilder) {
//!     m.component("Health", &[("hp", FieldType::F32)], r#"{"hp":10.0}"#);
//!     m.system(0, "regen", &["Health"], &["Health"], |dt, rows| {
//!         let hp = rows.field("Health", "hp");
//!         for r in 0..rows.len() {
//!             let v = rows.get_f32(r, hp);
//!             rows.set_f32(r, hp, v + dt);
//!         }
//!     });
//! }
//! ```

use std::cell::{Cell, RefCell};

mod fast_alloc;
pub use fast_alloc::FastAlloc;
pub mod ui;
pub use ui::{Anchor, Ui, UiCtx, UiMemo, UiNode};
pub mod assets;
pub mod audio;
pub mod http;
pub mod mods;
pub mod net;
pub mod physics;
pub mod scene;
pub mod storage;

// ------------------------------------------------------------------ typer

/// Fälttyp i en komponent. Alla fält är 4 byte per element, utan padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    F32,
    I32,
    U32,
    /// Lagras som `u32` 0/1.
    Bool,
    /// `[f32; N]`, N i 1..=16.
    F32s(u8),
    I32s(u8),
    U32s(u8),
    /// Ett entitets-id (E-9), 4 byte; 0 är ingen entitet. Läses med [`Rows::get_entity`].
    Entity,
}

impl FieldType {
    /// Antal element (1 för skalärer).
    pub fn len(self) -> usize {
        match self {
            Self::F32s(n) | Self::I32s(n) | Self::U32s(n) => n as usize,
            _ => 1,
        }
    }

    pub fn is_empty(self) -> bool {
        false
    }

    /// Storlek i byte.
    pub fn size(self) -> usize {
        self.len() * 4
    }

    /// Namn som i `Description`, t.ex. `"f32"` eller `"i32x2"`.
    pub fn name(self) -> String {
        match self {
            Self::F32 => "f32".into(),
            Self::I32 => "i32".into(),
            Self::U32 => "u32".into(),
            Self::Bool => "bool".into(),
            Self::F32s(n) => format!("f32x{n}"),
            Self::I32s(n) => format!("i32x{n}"),
            Self::U32s(n) => format!("u32x{n}"),
            Self::Entity => "entity".into(),
        }
    }

    fn check(self) {
        if let Self::F32s(n) | Self::I32s(n) | Self::U32s(n) = self {
            assert!(
                (1..=16).contains(&n),
                "arraylängd måste vara 1..=16, fick {n}"
            );
        }
    }

    fn is_f32(self) -> bool {
        matches!(self, Self::F32 | Self::F32s(_))
    }
    fn is_i32(self) -> bool {
        matches!(self, Self::I32 | Self::I32s(_))
    }
    fn is_u32(self) -> bool {
        matches!(self, Self::U32 | Self::U32s(_))
    }
}

/// Värde för ett fält när en entitet spawnas.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    F32(f32),
    I32(i32),
    U32(u32),
    Bool(bool),
    F32s(Vec<f32>),
    I32s(Vec<i32>),
    U32s(Vec<u32>),
    /// Ett entitets-id (0 = ingen entitet).
    Entity(u32),
}

/// Motorkomponenter som system får namnge som kolumner (reserverade namn; layouten
/// står i `docs/abi.md`). Ordningen är ABI:t: index `i` heter `ENGINE_FLAG | i` i
/// spawn-kommandon. Måste vara identisk med `ymer_script::engine_components()`;
/// `ymer-runtime` har ett test som jämför dem.
pub const ENGINE_COMPONENTS: &[(&str, &[(&str, FieldType)])] = &[
    (
        "Transform",
        &[
            ("translation", FieldType::F32s(3)),
            ("rotation", FieldType::F32s(4)),
            ("scale", FieldType::F32s(3)),
        ],
    ),
    (
        "Sprite",
        &[
            ("size", FieldType::F32s(2)),
            ("color", FieldType::F32s(4)),
            ("columns", FieldType::U32),
            ("rows", FieldType::U32),
            ("index", FieldType::U32),
            ("flip_x", FieldType::Bool),
            ("flip_y", FieldType::Bool),
        ],
    ),
    // E-9: entitetens förälder (0 = ingen).
    ("Parent", &[("entity", FieldType::Entity)]),
    // E-3: kameran (den med högst `priority` ritas).
    (
        "Camera",
        &[
            ("orthographic", FieldType::Bool),
            ("ortho_height", FieldType::F32),
            ("fov_y_radians", FieldType::F32),
            ("z_near", FieldType::F32),
            ("z_far", FieldType::F32),
            ("priority", FieldType::I32),
            // E-34: pixelperfekt läge (0 = av) och skalningsläge (0 heltal, 1 anpassa).
            ("pixels_per_unit", FieldType::U32),
            ("scale_mode", FieldType::U32),
        ],
    ),
    // E-1: spritens bild (handtag från `texture_id`, 0 = vit ruta).
    ("SpriteTexture", &[("texture_id", FieldType::U32)]),
    // E-15: axelinriktad låda kring entitetens origo.
    (
        "Collider",
        &[
            ("half_extents", FieldType::F32s(3)),
            ("offset", FieldType::F32s(3)),
        ],
    ),
    // E-15: en kropp som motorns fysik flyttar; `grounded` sätts av fysiken.
    (
        "RigidBody",
        &[
            ("velocity", FieldType::F32s(3)),
            ("gravity_scale", FieldType::F32),
            ("grounded", FieldType::Bool),
        ],
    ),
    // E-30: en skärm; `source` är ett handtag från `texture_id` (0 = modulens `ymer_ui`-träd),
    // `anchor` 0 (top_left) till 8 (bottom_right).
    (
        "Ui",
        &[
            ("source", FieldType::U32),
            ("visible", FieldType::Bool),
            ("layer", FieldType::I32),
            ("anchor", FieldType::U32),
        ],
    ),
    // E-16: ett rutnät av bilder som en entitet. `textures` är handtag från `texture_id`
    // (oanvända platser 0), `cells` en byte per ruta (0 tom, n = bild n), fyra per ord med den
    // första i de lägsta bitarna; se [`tile_layer`].
    (
        "TileLayer",
        &[
            ("columns", FieldType::U32),
            ("rows", FieldType::U32),
            ("textures", FieldType::U32s(TILE_TEXTURES as u8)),
            ("cells", FieldType::U32s((TILE_CELLS / 4) as u8)),
        ],
    ),
];

/// Högsta antal bilder i ett `TileLayer`.
pub const TILE_TEXTURES: usize = 16;
/// Högsta antal rutor (kolumner x rader) i ett `TileLayer`.
pub const TILE_CELLS: usize = 512;

/// Fälten i ett `TileLayer` för en spawn: `columns` rutor per rad, högst [`TILE_TEXTURES`]
/// texturhandtag och högst [`TILE_CELLS`] rutor radvis uppifrån (0 tom, `n` = `textures[n - 1]`).
/// `None` om det inte ryms.
pub fn tile_layer(
    columns: usize,
    textures: &[u32],
    cells: &[u8],
) -> Option<[(&'static str, Value); 4]> {
    if columns == 0
        || !cells.len().is_multiple_of(columns)
        || cells.len() > TILE_CELLS
        || textures.len() > TILE_TEXTURES
    {
        return None;
    }
    let mut handles = textures.to_vec();
    handles.resize(TILE_TEXTURES, 0);
    let mut words = vec![0u32; TILE_CELLS / 4];
    for (i, &c) in cells.iter().enumerate() {
        words[i / 4] |= u32::from(c) << (8 * (i % 4));
    }
    Some([
        ("columns", Value::U32(columns as u32)),
        ("rows", Value::U32((cells.len() / columns) as u32)),
        ("textures", Value::U32s(handles)),
        ("cells", Value::U32s(words)),
    ])
}

/// Komponent-id med den här biten satt är ett index i [`ENGINE_COMPONENTS`].
pub const ENGINE_FLAG: u32 = 0x8000_0000;

fn engine_defs() -> Vec<ComponentDef> {
    ENGINE_COMPONENTS
        .iter()
        .map(|(name, fields)| {
            let mut offset = 0;
            let mut out = Vec::new();
            for (fname, ty) in *fields {
                out.push((fname.to_string(), *ty, offset));
                offset += ty.size();
            }
            ComponentDef {
                name: name.to_string(),
                fields: out,
                size: offset,
                default_json: String::new(),
                public: false,
            }
        })
        .collect()
}

/// Id (modulindex eller `ENGINE_FLAG | index`) för ett komponentnamn.
fn component_id(components: &[ComponentDef], name: &str) -> Option<usize> {
    components.iter().position(|c| c.name == name).or_else(|| {
        ENGINE_COMPONENTS
            .iter()
            .position(|(n, _)| *n == name)
            .map(|i| ENGINE_FLAG as usize | i)
    })
}

fn def_of<'a>(
    components: &'a [ComponentDef],
    engine: &'a [ComponentDef],
    id: usize,
) -> &'a ComponentDef {
    if id & ENGINE_FLAG as usize != 0 {
        &engine[id & !(ENGINE_FLAG as usize)]
    } else {
        &components[id]
    }
}

struct ComponentDef {
    name: String,
    fields: Vec<(String, FieldType, usize)>, // namn, typ, offset i komponenten
    size: usize,
    default_json: String,
    /// `"public": true` i beskrivningen: ett mod får läsa och skriva komponenten.
    public: bool,
}

type SystemFn = Box<dyn FnMut(f32, &mut Rows)>;
type QueriesFn = Box<dyn FnMut(f32, &mut [Rows])>;

/// Kroppen i ett system: den gamla formen (en radmängd) eller flera frågor (E-6).
enum SystemRun {
    One(SystemFn),
    Many(QueriesFn),
}

/// En fråga i ett system, så som den deklareras med [`ModuleBuilder::system_queries`].
/// Kolumnordningen i raderna är `reads`, sedan de `writes` som inte redan finns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    name: String,
    reads: Vec<String>,
    writes: Vec<String>,
    with: Vec<String>,
    without: Vec<String>,
    optional: Vec<String>,
    required: bool,
}

impl Query {
    /// En fråga med ett namn som är unikt i systemet.
    pub fn new(name: &str) -> Self {
        Query {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Komponenter som läses (kolumner).
    pub fn reads(mut self, names: &[&str]) -> Self {
        self.reads = names.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Komponenter som skrivs tillbaka (kolumner).
    pub fn writes(mut self, names: &[&str]) -> Self {
        self.writes = names.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Komponenter som måste finnas men inte skickas (E-7), till exempel markörer.
    pub fn with(mut self, names: &[&str]) -> Self {
        self.with = names.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Komponenter som inte får finnas (E-7).
    pub fn without(mut self, names: &[&str]) -> Self {
        self.without = names.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Kolumner som får saknas (E-7, högst 32): se [`Rows::has`]. En saknad kolumn läses
    /// som nollor och skrivs inte tillbaka.
    pub fn optional(mut self, names: &[&str]) -> Self {
        self.optional = names.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Systemet körs bara när den här frågan har minst en rad. Motorn hoppar annars över hela
    /// anropet utan att koda något av systemets frågor (billigt för system som väntar på en
    /// markör, t.ex. nätspelets).
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }
}

impl Query {
    /// Bytes före kolumnerna i en rad: entitets-id, och närvaromasken om frågan har `optional`.
    fn head(&self) -> usize {
        if self.optional.is_empty() { 4 } else { 8 }
    }
}

struct QueryDef {
    query: Query,
    /// Komponent-id (modulindex eller `ENGINE_FLAG | index`), i kolumnordning (reads, sedan writes som inte redan finns).
    columns: Vec<usize>,
    /// Bytes per rad, med id och närvaromask.
    stride: usize,
    /// Fälten som systemet slagit upp (P5b), se [`FieldCache`].
    fields: FieldCache,
}

/// Svaren på [`Rows::field`], i den ordning systemet frågar. Ett system slår upp samma fält i
/// samma ordning nästan varje bildruta, så nästa svar är nästan alltid nästa post, och en träff
/// kostar några jämförelser av tal i stället för en textsökning bland kolumner och fält. Namnen
/// är `'static`: samma adress och längd är samma text.
#[derive(Default)]
struct FieldCache {
    entries: RefCell<Vec<([usize; 4], Field)>>,
    next: Cell<usize>,
}

impl FieldCache {
    fn get_or(
        &self,
        component: &'static str,
        field: &'static str,
        find: impl FnOnce() -> Field,
    ) -> Field {
        let key = [
            component.as_ptr() as usize,
            field.as_ptr() as usize,
            component.len(),
            field.len(),
        ];
        let mut entries = self.entries.borrow_mut();
        let n = entries.len();
        let mut i = self.next.get();
        for _ in 0..n {
            if i >= n {
                i = 0;
            }
            let (k, found) = &entries[i];
            if k[0] == key[0] && k[1] == key[1] && k[2] == key[2] && k[3] == key[3] {
                self.next.set(i + 1);
                return *found;
            }
            i += 1;
        }
        let found = find();
        entries.push((key, found));
        self.next.set(n + 1);
        found
    }
}

struct SystemDef {
    id: u32,
    name: String,
    /// Deklarerat med `queries` (annars är fråga 0 den gamla formens `reads`/`writes`).
    multi: bool,
    /// Körs bara var `every`:e bildruta (1 = varje). Se [`ModuleBuilder::run_every`].
    every: u32,
    queries: Vec<QueryDef>,
    run: SystemRun,
}

// ------------------------------------------------------------------ builder

/// Samlar komponenter och system; ger `Description` och kör system.
pub struct ModuleBuilder {
    components: Vec<ComponentDef>,
    /// Motorkomponenternas layouter (`ENGINE_COMPONENTS`), ingår inte i `Description`.
    engine: Vec<ComponentDef>,
    systems: Vec<SystemDef>,
    /// Funktionen bakom exporten `ymer_ui` (se [`ModuleBuilder::ui`]).
    ui: Option<UiFn>,
    /// P5: trädet som senast skickades i sin helhet, för svaret `=` (oförändrat).
    last_ui: String,
    /// Fragmenten i förra trädet när alla toppnoder var förbyggda (se `Ui::fragments`).
    last_fragments: Option<Vec<std::rc::Rc<str>>>,
}

type UiFn = Box<dyn FnMut(&mut UiCtx) -> Ui>;

impl Default for ModuleBuilder {
    fn default() -> Self {
        ModuleBuilder {
            components: Vec::new(),
            engine: engine_defs(),
            systems: Vec::new(),
            last_ui: String::new(),
            last_fragments: None,
            ui: None,
        }
    }
}

impl ModuleBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Deklarerar en komponent. `default_json` är ett JSON-objekt som skickas
    /// oförändrat vidare i beskrivningen (t.ex. `{"hp":10.0}`).
    /// Panikar vid dubblettnamn, ogiltig arraylängd eller om namnet är reserverat
    /// för en motorkomponent (`Transform`, `Sprite`).
    pub fn component(
        &mut self,
        name: &str,
        fields: &[(&str, FieldType)],
        default_json: &str,
    ) -> &mut Self {
        assert!(
            !ENGINE_COMPONENTS.iter().any(|(n, _)| *n == name),
            "komponentnamnet {name} är reserverat för en motorkomponent"
        );
        assert!(
            !self.components.iter().any(|c| c.name == name),
            "komponenten {name} är redan deklarerad"
        );
        let mut offset = 0;
        let mut out = Vec::new();
        for (fname, ty) in fields {
            ty.check();
            out.push((fname.to_string(), *ty, offset));
            offset += ty.size();
        }
        self.components.push(ComponentDef {
            name: name.into(),
            fields: out,
            size: offset,
            default_json: default_json.into(),
            public: false,
        });
        self
    }

    /// Deklarerar en markörkomponent: inga fält, inga bytes (E-7). Används i `with`,
    /// `without` och `optional`, och kan spawnas som andra komponenter.
    pub fn marker(&mut self, name: &str) -> &mut Self {
        self.component(name, &[], "{}")
    }

    /// Markerar en redan deklarerad komponent som `public`: modmoduler får läsa och
    /// skriva den (som `game:<Namn>`, se `docs/mods.md`). Panikar om den inte finns.
    pub fn public(&mut self, name: &str) -> &mut Self {
        let def = self
            .components
            .iter_mut()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("komponenten {name} är inte deklarerad"));
        def.public = true;
        self
    }

    /// För en modmodul: deklarerar spelets `public`-komponent `name` under namnet
    /// `game:<name>`, med exakt samma fält som spelet (värden kontrollerar det vid
    /// laddning). Systemen nämner den som `"game:<name>"` i `reads`/`writes`.
    pub fn game_component(&mut self, name: &str, fields: &[(&str, FieldType)]) -> &mut Self {
        self.component(&format!("game:{name}"), fields, "{}")
    }

    /// Deklarerar ett system. Komponenterna i `reads`/`writes` måste redan vara
    /// deklarerade, eller vara motorkomponenter (`Transform`, `Sprite`) som inte
    /// deklareras. Kolumnordning: `reads`, sedan de `writes` som inte redan finns.
    pub fn system(
        &mut self,
        id: u32,
        name: &str,
        reads: &[&str],
        writes: &[&str],
        run: impl FnMut(f32, &mut Rows) + 'static,
    ) -> &mut Self {
        let query = Query {
            name: String::new(),
            reads: reads.iter().map(|s| s.to_string()).collect(),
            writes: writes.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        self.push_system(id, name, false, &[query], SystemRun::One(Box::new(run)));
        self
    }

    /// Deklarerar ett system med flera frågor (E-6): det får en radmängd per fråga, i
    /// deklarationsordning, som en slice av [`Rows`]. Frågenamn måste vara unika och
    /// icke-tomma. En fråga får skriva sina egna `writes`; kommandon (spawn, despawn)
    /// går att köa från vilken fråga som helst. Panikar som [`ModuleBuilder::system`].
    pub fn system_queries(
        &mut self,
        id: u32,
        name: &str,
        queries: &[Query],
        run: impl FnMut(f32, &mut [Rows]) + 'static,
    ) -> &mut Self {
        assert!(!queries.is_empty(), "system {name}: inga frågor");
        for (i, q) in queries.iter().enumerate() {
            assert!(!q.name.is_empty(), "system {name}: fråga {i} saknar namn");
            assert!(
                !queries[..i].iter().any(|o| o.name == q.name),
                "system {name}: frågan {} finns två gånger",
                q.name
            );
        }
        self.push_system(id, name, true, queries, SystemRun::Many(Box::new(run)));
        self
    }

    fn push_system(&mut self, id: u32, name: &str, multi: bool, queries: &[Query], run: SystemRun) {
        assert!(
            !self.systems.iter().any(|s| s.id == id),
            "system-id {id} används redan"
        );
        let queries = queries
            .iter()
            .map(|q| {
                let mut names: Vec<&String> = q.reads.iter().collect();
                for w in q.writes.iter().chain(&q.optional) {
                    if !names.contains(&w) {
                        names.push(w);
                    }
                }
                for n in q.with.iter().chain(&q.without) {
                    assert!(
                        component_id(&self.components, n).is_some(),
                        "system {name}: okänd komponent {n}"
                    );
                }
                for n in &q.without {
                    assert!(
                        !names.contains(&n) && !q.with.contains(n),
                        "system {name}: {n} står i without och samtidigt bland kolumnerna eller with"
                    );
                }
                assert!(
                    q.optional.len() <= 32,
                    "system {name}: högst 32 optional per fråga"
                );
                let columns: Vec<usize> = names
                    .iter()
                    .map(|n| {
                        component_id(&self.components, n)
                            .unwrap_or_else(|| panic!("system {name}: okänd komponent {n}"))
                    })
                    .collect();
                let sizes = columns
                    .iter()
                    .map(|&c| def_of(&self.components, &self.engine, c).size);
                QueryDef {
                    query: q.clone(),
                    stride: q.head() + sizes.sum::<usize>(),
                    columns,
                    fields: FieldCache::default(),
                }
            })
            .collect();
        self.systems.push(SystemDef {
            id,
            name: name.into(),
            multi,
            every: 1,
            queries,
            run,
        });
    }

    /// Ber motorn köra system `id` bara var `n`:e bildruta (`n` >= 1); de bildrutor som
    /// hoppas över läggs deras `dt` ihop i nästa anrop. Sparar radkodningen och anropet för
    /// system som inte behöver varje steg (viktigt på 3DS). Panikar om `id` saknas.
    pub fn run_every(&mut self, id: u32, n: u32) -> &mut Self {
        let sys = self
            .systems
            .iter_mut()
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("run_every: system {id} finns inte"));
        sys.every = n.max(1);
        self
    }

    /// Registrerar modulens UI-funktion: anropas en gång per bildruta efter systemen med
    /// klicken sedan förra bildrutan och ger hela UI-trädet. Modulen måste också exportera
    /// `ymer_ui`, med `declare_module!(init, ui)`. Ett nytt anrop ersätter det förra.
    pub fn ui(&mut self, f: impl FnMut(&mut UiCtx) -> Ui + 'static) -> &mut Self {
        self.ui = Some(Box::new(f));
        self
    }

    /// Kör UI-funktionen på en indata-blob och ger trädets JSON. Utan registrerad funktion
    /// blir det en tom vektor (inget UI). Ren funktion över bytes, som [`ModuleBuilder::run_system`].
    ///
    /// P5: om runtimen har kvar förra trädet (`docs/abi.md`, "UI export", flaggorna) och det nya
    /// är detsamma blir svaret bara `=`, så att runtimen slipper tolka det igen.
    pub fn run_ui(&mut self, dt: f32, input: &[u8]) -> Result<Vec<u8>, String> {
        let Some(f) = self.ui.as_mut() else {
            return Ok(Vec::new());
        };
        let mut ctx = UiCtx::from_blob(dt, input)?;
        let ui = f(&mut ctx);
        // Samma förbyggda fragment som sist: trädet är detsamma, utan att skriva dess JSON.
        let fragments = ui.fragments();
        if ctx.may_keep()
            && let (Some(new), Some(old)) = (&fragments, &self.last_fragments)
            && new.len() == old.len()
            && new.iter().zip(old).all(|(a, b)| std::rc::Rc::ptr_eq(a, b))
        {
            return Ok(b"=".to_vec());
        }
        let json = ui.finish_json();
        if ctx.may_keep() && same_bytes(json.as_bytes(), self.last_ui.as_bytes()) {
            self.last_fragments = fragments;
            return Ok(b"=".to_vec());
        }
        self.last_fragments = fragments;
        self.last_ui.clone_from(&json);
        Ok(json.into_bytes())
    }

    /// `Description` som kompakt JSON (se docs/abi.md).
    pub fn description_json(&self) -> String {
        let mut o = String::from("{\"components\":[");
        for (i, c) in self.components.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            o.push_str("{\"name\":");
            json_str(&mut o, &c.name);
            o.push_str(",\"fields\":[");
            for (j, (n, ty, _)) in c.fields.iter().enumerate() {
                if j > 0 {
                    o.push(',');
                }
                o.push_str("{\"name\":");
                json_str(&mut o, n);
                o.push_str(",\"type\":");
                json_str(&mut o, &ty.name());
                o.push('}');
            }
            o.push_str("],\"default\":");
            o.push_str(&c.default_json);
            if c.public {
                o.push_str(",\"public\":true");
            }
            o.push('}');
        }
        o.push_str("],\"systems\":[");
        for (i, s) in self.systems.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            o.push_str(&format!("{{\"id\":{},\"name\":", s.id));
            json_str(&mut o, &s.name);
            if s.every > 1 {
                o.push_str(&format!(",\"every\":{}", s.every));
            }
            if s.multi {
                o.push_str(",\"queries\":[");
                for (j, q) in s.queries.iter().enumerate() {
                    if j > 0 {
                        o.push(',');
                    }
                    o.push_str("{\"name\":");
                    json_str(&mut o, &q.query.name);
                    query_json(&mut o, &q.query);
                    o.push('}');
                }
                o.push(']');
            } else {
                query_json(&mut o, &s.queries[0].query);
            }
            o.push('}');
        }
        // E-34: modulen känner layouterna i `ENGINE_COMPONENTS` (Camera 32 byte). Utan nyckeln
        // läser värden modulen som byggd före E-34.
        o.push_str("],\"engine_revision\":1}");
        o
    }

    /// Kör ett system på en rows-blob och ger output-bloben. Ren funktion över
    /// bytes; `ymer_run_system` är bara ett tunt skal runt den här.
    pub fn run_system(&mut self, id: u32, dt: f32, input: &[u8]) -> Result<Vec<u8>, String> {
        let Self {
            components,
            engine,
            systems,
            ..
        } = self;
        let sys = systems
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("okänt system-id {id}"))?;
        // En radmängd per fråga, efter varandra (den gamla formen har en).
        let mut sections = Vec::with_capacity(sys.queries.len());
        let mut at = 0usize;
        for q in &sys.queries {
            let stride = q.stride;
            let head = input
                .get(at..at + 4)
                .ok_or_else(|| format!("rows-blob kortare än väntat (fråga {:?})", q.query.name))?;
            let count = u32::from_le_bytes(head.try_into().unwrap()) as usize;
            let end = count
                .checked_mul(stride)
                .and_then(|n| n.checked_add(at + 4))
                .ok_or("rows-blob: antal överflödar")?;
            if end > input.len() {
                return Err(format!(
                    "rows-blob har {} byte, väntade minst {end} ({count} rader à {stride})",
                    input.len()
                ));
            }
            sections.push((q, stride, count, at, end));
            at = end;
        }
        if at != input.len() {
            return Err(format!("rows-blob har {} byte, väntade {at}", input.len()));
        }
        let mut rows: Vec<Rows> = sections
            .into_iter()
            .map(|(q, stride, count, start, end)| Rows {
                query: &q.query,
                head: q.query.head(),
                components,
                engine,
                columns: &q.columns,
                fields: &q.fields,
                stride,
                data: input[start..end].to_vec(),
                count,
                commands: Vec::new(),
            })
            .collect();
        match &mut sys.run {
            SystemRun::One(f) => f(dt, &mut rows[0]),
            SystemRun::Many(f) => f(dt, &mut rows),
        }
        // Exakt storlek: `leak_blob` ska inte behöva krympa (och kopiera) den.
        let size: usize = rows
            .iter()
            .map(|r| r.data.len() + r.commands.iter().map(Vec::len).sum::<usize>())
            .sum();
        let mut out = Vec::with_capacity(size + 4);
        for r in &rows {
            out.extend_from_slice(&r.data);
        }
        let commands: usize = rows.iter().map(|r| r.commands.len()).sum();
        out.extend_from_slice(&(commands as u32).to_le_bytes());
        for r in &rows {
            for c in &r.commands {
                out.extend_from_slice(c);
            }
        }
        Ok(out)
    }
}

/// `,"reads":[...],"writes":[...]` för en fråga.
fn query_json(o: &mut String, q: &Query) {
    o.push_str(",\"reads\":");
    json_str_list(o, &q.reads);
    o.push_str(",\"writes\":");
    json_str_list(o, &q.writes);
    for (key, list) in [
        ("with", &q.with),
        ("without", &q.without),
        ("optional", &q.optional),
    ] {
        if !list.is_empty() {
            o.push_str(&format!(",\"{key}\":"));
            json_str_list(o, list);
        }
    }
    if q.required {
        o.push_str(",\"required\":true");
    }
}

/// Index för frågan `name` bland ett systems radmängder. Panikar om den saknas.
pub fn query_index(queries: &[Rows], name: &str) -> usize {
    queries
        .iter()
        .position(|r| r.query.name == name)
        .unwrap_or_else(|| panic!("systemet har ingen fråga {name}"))
}

/// `a == b`, åtta byte i taget. `memcmp` i wasm32 går byte för byte, vilket i en tolk är det
/// dyraste i en bildruta där UI-trädet är oförändrat (5 kB: 120 000 instruktioner) och märks i
/// varje [`Rows::field`].
fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    let n = a.len();
    if n != b.len() {
        return false;
    }
    let word = |s: &[u8], i: usize| u64::from_le_bytes(s[i..i + 8].try_into().unwrap());
    let half = |s: &[u8], i: usize| u32::from_le_bytes(s[i..i + 4].try_into().unwrap());
    // Resten läses som ett helt ord som slutar i sista byten och överlappar det förra.
    match n {
        // Fyra ord per varv: hela UI-trädet jämförs varje bildruta (P5b).
        32.. => {
            let differs = |i: usize| {
                let (x, y): (&[u8; 32], &[u8; 32]) = (
                    a[i..i + 32].try_into().unwrap(),
                    b[i..i + 32].try_into().unwrap(),
                );
                let w = |s: &[u8; 32], k: usize| {
                    u64::from_le_bytes([
                        s[k],
                        s[k + 1],
                        s[k + 2],
                        s[k + 3],
                        s[k + 4],
                        s[k + 5],
                        s[k + 6],
                        s[k + 7],
                    ])
                };
                (w(x, 0) ^ w(y, 0))
                    | (w(x, 8) ^ w(y, 8))
                    | (w(x, 16) ^ w(y, 16))
                    | (w(x, 24) ^ w(y, 24))
                    != 0
            };
            !(0..n / 32).any(|i| differs(32 * i)) && !differs(n - 32)
        }
        8.. => {
            (0..n / 8).all(|i| word(a, 8 * i) == word(b, 8 * i)) && word(a, n - 8) == word(b, n - 8)
        }
        4.. => half(a, 0) == half(b, 0) && half(a, n - 4) == half(b, n - 4),
        _ => a.iter().zip(b).all(|(x, y)| x == y),
    }
}

fn json_str(o: &mut String, s: &str) {
    o.push('"');
    // Snabbvägen (P5, 3DS): det vanliga är att inget behöver skyddas; då kopieras hela texten på
    // en gång i stället för tecken för tecken. Samma bytes som den långsamma vägen.
    if !s.bytes().any(|b| b < 0x20 || b == b'"' || b == b'\\') {
        o.push_str(s);
        o.push('"');
        return;
    }
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
}

fn json_str_list(o: &mut String, items: &[String]) {
    o.push('[');
    for (i, s) in items.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        json_str(o, s);
    }
    o.push(']');
}

// ------------------------------------------------------------------ rows

/// Handtag till ett fält i en kolumn. Hämtas en gång med [`Rows::field`] och
/// används sedan för alla rader.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// Byteoffset från radens början (efter entity-id:t ingår).
    offset: usize,
    ty: FieldType,
}

/// Vy över input-bloben för ett system, med skrivbar kopia och kommandobuffert.
pub struct Rows<'a> {
    /// Frågan (namnet är tomt i den gamla formen).
    query: &'a Query,
    /// Bytes före kolumnerna: id, och närvaromasken om frågan har `optional`.
    head: usize,
    components: &'a [ComponentDef],
    engine: &'a [ComponentDef],
    columns: &'a [usize],
    fields: &'a FieldCache,
    stride: usize,
    data: Vec<u8>,
    count: usize,
    commands: Vec<Vec<u8>>,
}

impl Rows<'_> {
    /// Frågans namn (tomt för ett system som deklarerats med [`ModuleBuilder::system`]).
    pub fn name(&self) -> &str {
        &self.query.name
    }

    /// Har entiteten på rad `row` komponenten? En kolumn eller ett `with`-namn finns alltid;
    /// för ett `optional`-namn läses närvaromasken. Panikar om namnet inte hör till frågan.
    pub fn has(&self, row: usize, component: &str) -> bool {
        if let Some(bit) = self.query.optional.iter().position(|n| n == component) {
            let mask = self.read_u32(self.row_start(row) + 4);
            return mask & (1 << bit) != 0;
        }
        let in_columns = self
            .columns
            .iter()
            .any(|&ci| def_of(self.components, self.engine, ci).name == component);
        assert!(
            in_columns || self.query.with.iter().any(|n| n == component),
            "komponenten {component} hör inte till frågan"
        );
        true
    }

    /// Antal rader (entiteter).
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Entitetens handtag på rad `row`.
    pub fn entity(&self, row: usize) -> u32 {
        self.read_u32(self.row_start(row))
    }

    /// Slår upp fältet `field` i komponenten `component` (som måste vara en av
    /// systemets kolumner). Panikar med tydligt meddelande om det saknas. Namnen är
    /// `'static` (textkonstanter), så att svaret kan återanvändas nästa bildruta.
    pub fn field(&self, component: &'static str, field: &'static str) -> Field {
        self.fields
            .get_or(component, field, || self.find_field(component, field))
    }

    fn find_field(&self, component: &str, field: &str) -> Field {
        let mut col_off = self.head;
        for &ci in self.columns {
            let c = def_of(self.components, self.engine, ci);
            if same_bytes(c.name.as_bytes(), component.as_bytes()) {
                let (_, ty, off) = c
                    .fields
                    .iter()
                    .find(|(n, _, _)| same_bytes(n.as_bytes(), field.as_bytes()))
                    .unwrap_or_else(|| panic!("komponenten {component} saknar fältet {field}"));
                return Field {
                    offset: col_off + off,
                    ty: *ty,
                };
            }
            col_off += c.size;
        }
        panic!("komponenten {component} är ingen kolumn i det här systemet");
    }

    #[inline(always)]
    fn row_start(&self, row: usize) -> usize {
        assert!(row < self.count, "rad {row} utanför 0..{}", self.count);
        4 + row * self.stride
    }

    #[inline(always)]
    fn pos(&self, row: usize, f: Field, idx: usize, ok: bool, what: &str) -> usize {
        assert!(ok, "fältet har typ {}, inte {what}", f.ty.name());
        assert!(
            idx < f.ty.len(),
            "index {idx} utanför fältet ({} element)",
            f.ty.len()
        );
        self.row_start(row) + f.offset + idx * 4
    }

    #[inline(always)]
    fn read_u32(&self, p: usize) -> u32 {
        u32::from_le_bytes(self.data[p..p + 4].try_into().unwrap())
    }

    #[inline(always)]
    fn write_u32(&mut self, p: usize, v: u32) {
        self.data[p..p + 4].copy_from_slice(&v.to_le_bytes());
    }

    pub fn get_f32(&self, row: usize, f: Field) -> f32 {
        self.get_f32_at(row, f, 0)
    }
    pub fn set_f32(&mut self, row: usize, f: Field, v: f32) {
        self.set_f32_at(row, f, 0, v)
    }
    /// Element `i` i ett `f32`-/`f32xN`-fält.
    pub fn get_f32_at(&self, row: usize, f: Field, i: usize) -> f32 {
        f32::from_bits(self.read_u32(self.pos(row, f, i, f.ty.is_f32(), "f32")))
    }
    pub fn set_f32_at(&mut self, row: usize, f: Field, i: usize, v: f32) {
        let p = self.pos(row, f, i, f.ty.is_f32(), "f32");
        self.write_u32(p, v.to_bits());
    }

    pub fn get_i32(&self, row: usize, f: Field) -> i32 {
        self.get_i32_at(row, f, 0)
    }
    pub fn set_i32(&mut self, row: usize, f: Field, v: i32) {
        self.set_i32_at(row, f, 0, v)
    }
    pub fn get_i32_at(&self, row: usize, f: Field, i: usize) -> i32 {
        self.read_u32(self.pos(row, f, i, f.ty.is_i32(), "i32")) as i32
    }
    pub fn set_i32_at(&mut self, row: usize, f: Field, i: usize, v: i32) {
        let p = self.pos(row, f, i, f.ty.is_i32(), "i32");
        self.write_u32(p, v as u32);
    }

    pub fn get_u32(&self, row: usize, f: Field) -> u32 {
        self.get_u32_at(row, f, 0)
    }
    pub fn set_u32(&mut self, row: usize, f: Field, v: u32) {
        self.set_u32_at(row, f, 0, v)
    }
    pub fn get_u32_at(&self, row: usize, f: Field, i: usize) -> u32 {
        self.read_u32(self.pos(row, f, i, f.ty.is_u32(), "u32"))
    }
    pub fn set_u32_at(&mut self, row: usize, f: Field, i: usize, v: u32) {
        let p = self.pos(row, f, i, f.ty.is_u32(), "u32");
        self.write_u32(p, v);
    }

    pub fn get_bool(&self, row: usize, f: Field) -> bool {
        self.read_u32(self.pos(row, f, 0, f.ty == FieldType::Bool, "bool")) != 0
    }
    pub fn set_bool(&mut self, row: usize, f: Field, v: bool) {
        let p = self.pos(row, f, 0, f.ty == FieldType::Bool, "bool");
        self.write_u32(p, v as u32);
    }

    /// Ett `entity`-fält: entitets-id:t, 0 om ingen entitet.
    pub fn get_entity(&self, row: usize, f: Field) -> u32 {
        self.read_u32(self.pos(row, f, 0, f.ty == FieldType::Entity, "entity"))
    }
    pub fn set_entity(&mut self, row: usize, f: Field, entity: u32) {
        let p = self.pos(row, f, 0, f.ty == FieldType::Entity, "entity");
        self.write_u32(p, entity);
    }

    /// Hela `f32xN`-fältet som array; panikar om `N` inte stämmer med fältet.
    pub fn get_f32s<const N: usize>(&self, row: usize, f: Field) -> [f32; N] {
        assert_eq!(f.ty.len(), N, "fältet har {} element, inte {N}", f.ty.len());
        // En kontroll för hela fältet, inte en per element (P5b).
        let p = self.pos(row, f, 0, f.ty.is_f32(), "f32");
        let bytes = &self.data[p..p + 4 * N];
        std::array::from_fn(|i| f32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap()))
    }
    pub fn set_f32s<const N: usize>(&mut self, row: usize, f: Field, v: [f32; N]) {
        assert_eq!(f.ty.len(), N, "fältet har {} element, inte {N}", f.ty.len());
        let p = self.pos(row, f, 0, f.ty.is_f32(), "f32");
        let bytes = &mut self.data[p..p + 4 * N];
        for (to, x) in bytes.chunks_exact_mut(4).zip(v) {
            to.copy_from_slice(&x.to_le_bytes());
        }
    }

    // ---- kommandon

    /// Köar att entiteten tas bort (kind 1).
    pub fn despawn(&mut self, entity: u32) {
        let mut b = Vec::with_capacity(8);
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&entity.to_le_bytes());
        self.commands.push(b);
    }

    /// Köar att en ny entitet skapas (kind 2) med de angivna komponenterna.
    /// Fält som inte anges blir noll. Alla komponenter i modulen och motorkomponenterna
    /// får användas (en `Transform` utan rotation/skala får alltså nollor; ange dem).
    /// Fel (okänd komponent/fält, fel värdetyp) ger `Err` och köar inget.
    pub fn spawn(&mut self, comps: &[(&str, &[(&str, Value)])]) -> Result<(), String> {
        self.spawn_inner(None, comps)
    }

    /// Som [`Rows::spawn`], men med en token (kommando kind 3, E-8): när entiteten finns
    /// talar runtimen om dess id, och [`spawned`]`(token)` ger det. Det sker direkt efter
    /// systemet, före nästa system i samma bildruta.
    pub fn spawn_with_token(
        &mut self,
        token: u32,
        comps: &[(&str, &[(&str, Value)])],
    ) -> Result<(), String> {
        self.spawn_inner(Some(token), comps)
    }

    fn spawn_inner(
        &mut self,
        token: Option<u32>,
        comps: &[(&str, &[(&str, Value)])],
    ) -> Result<(), String> {
        let mut b = Vec::new();
        match token {
            Some(t) => {
                b.extend_from_slice(&3u32.to_le_bytes());
                b.extend_from_slice(&t.to_le_bytes());
            }
            None => b.extend_from_slice(&2u32.to_le_bytes()),
        }
        b.extend_from_slice(&(comps.len() as u32).to_le_bytes());
        for (cname, values) in comps {
            let ci = component_id(self.components, cname)
                .ok_or_else(|| format!("spawn: okänd komponent {cname}"))?;
            let c = def_of(self.components, self.engine, ci);
            let mut bytes = vec![0u8; c.size];
            for (fname, v) in *values {
                let (_, ty, off) = c
                    .fields
                    .iter()
                    .find(|(n, _, _)| n == fname)
                    .ok_or_else(|| format!("spawn: {cname} saknar fältet {fname}"))?;
                encode_value(&mut bytes[*off..*off + ty.size()], *ty, v)
                    .map_err(|e| format!("spawn: {cname}.{fname}: {e}"))?;
            }
            b.extend_from_slice(&(ci as u32).to_le_bytes());
            b.extend_from_slice(&bytes);
        }
        self.commands.push(b);
        Ok(())
    }

    /// Råvariant av [`Rows::spawn`]: komponentindex och färdiga komponentbytes.
    pub fn spawn_raw(&mut self, comps: &[(u32, &[u8])]) {
        let mut b = Vec::new();
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&(comps.len() as u32).to_le_bytes());
        for (idx, bytes) in comps {
            b.extend_from_slice(&idx.to_le_bytes());
            b.extend_from_slice(bytes);
        }
        self.commands.push(b);
    }
}

fn encode_value(dst: &mut [u8], ty: FieldType, v: &Value) -> Result<(), String> {
    let words: Vec<u32> = match (ty, v) {
        (FieldType::F32, Value::F32(x)) => vec![x.to_bits()],
        (FieldType::I32, Value::I32(x)) => vec![*x as u32],
        (FieldType::U32, Value::U32(x)) => vec![*x],
        (FieldType::Bool, Value::Bool(x)) => vec![*x as u32],
        (FieldType::F32s(n), Value::F32s(xs)) if xs.len() == n as usize => {
            xs.iter().map(|x| x.to_bits()).collect()
        }
        (FieldType::I32s(n), Value::I32s(xs)) if xs.len() == n as usize => {
            xs.iter().map(|x| *x as u32).collect()
        }
        (FieldType::U32s(n), Value::U32s(xs)) if xs.len() == n as usize => xs.clone(),
        (FieldType::Entity, Value::Entity(x)) => vec![*x],
        _ => return Err(format!("värdet passar inte fälttypen {}", ty.name())),
    };
    for (i, w) in words.iter().enumerate() {
        dst[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    Ok(())
}

// ------------------------------------------------------------------ ABI-skal

/// Packar `(ptr << 32) | len`.
pub fn pack_blob(ptr: u32, len: u32) -> u64 {
    ((ptr as u64) << 32) | len as u64
}

/// Lämnar över en bloc till runtime: läcker en boxad slice och ger dess packade
/// adress. Runtime frigör den med `dealloc`.
pub fn leak_blob(bytes: Vec<u8>) -> u64 {
    let len = bytes.len() as u32;
    let ptr = Box::into_raw(bytes.into_boxed_slice()) as *mut u8 as usize as u32;
    pack_blob(ptr, len)
}

/// `alloc` från ABI:t.
pub fn abi_alloc(len: u32) -> u32 {
    Box::into_raw(vec![0u8; len as usize].into_boxed_slice()) as *mut u8 as usize as u32
}

/// `dealloc` från ABI:t.
///
/// # Safety
/// `ptr`/`len` måste komma från `abi_alloc` eller [`leak_blob`] och bara frigöras en gång.
/// En nollpekare eller längd 0 (till exempel resultatet 0 från ett misslyckat system) är
/// ingen bloc och ignoreras.
pub unsafe fn abi_dealloc(ptr: u32, len: u32) {
    if ptr == 0 || len == 0 {
        return;
    }
    let s = std::ptr::slice_from_raw_parts_mut(ptr as usize as *mut u8, len as usize);
    drop(unsafe { Box::from_raw(s) });
}

/// Ger runtime-bytes som en slice.
///
/// # Safety
/// `ptr`/`len` måste vara ett giltigt, levande minnesområde.
pub unsafe fn blob_slice<'a>(ptr: u32, len: u32) -> &'a [u8] {
    unsafe { std::slice::from_raw_parts(ptr as usize as *const u8, len as usize) }
}

thread_local! {
    static MODULE: RefCell<Option<ModuleBuilder>> = const { RefCell::new(None) };
    /// Token -> entitets-id från `ymer_spawned` (E-8).
    static SPAWNED: RefCell<std::collections::BTreeMap<u32, u32>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
}

/// `ymer_spawned`-kroppen: kommer ihåg vilket id spawnen med `token` fick.
pub fn abi_spawned(token: u32, entity: u32) {
    SPAWNED.with(|m| {
        m.borrow_mut().insert(token, entity);
    });
}

/// Entitets-id:t som spawnen med `token` ([`Rows::spawn_with_token`]) fick, om runtimen
/// har rapporterat det. Posten ligger kvar tills den tas med [`take_spawned`] eller
/// skrivs över av en ny spawn med samma token.
pub fn spawned(token: u32) -> Option<u32> {
    SPAWNED.with(|m| m.borrow().get(&token).copied())
}

/// Som [`spawned`], men tar bort posten.
pub fn take_spawned(token: u32) -> Option<u32> {
    SPAWNED.with(|m| m.borrow_mut().remove(&token))
}

/// Bygger modulen en gång (via `init`) och ger sedan `f` tillgång till den.
pub fn with_module<R>(init: fn(&mut ModuleBuilder), f: impl FnOnce(&mut ModuleBuilder) -> R) -> R {
    MODULE.with(|m| {
        let mut m = m.borrow_mut();
        let module = m.get_or_insert_with(|| {
            install_panic_hook();
            let mut b = ModuleBuilder::new();
            init(&mut b);
            b
        });
        f(module)
    })
}

/// `ymer_describe`-kroppen.
pub fn abi_describe(init: fn(&mut ModuleBuilder)) -> u64 {
    leak_blob(with_module(init, |m| m.description_json()).into_bytes())
}

/// `ymer_run_system`-kroppen. Fel loggas och ger 0 (tom bloc).
///
/// # Safety
/// `ptr`/`len` måste vara ett giltigt minnesområde (som runtime skrev via `alloc`).
pub unsafe fn abi_run_system(
    init: fn(&mut ModuleBuilder),
    id: u32,
    dt: f32,
    ptr: u32,
    len: u32,
) -> u64 {
    let input = unsafe { blob_slice(ptr, len) };
    match with_module(init, |m| m.run_system(id, dt, input)) {
        Ok(out) => leak_blob(out),
        Err(e) => {
            log(LogLevel::Error, &format!("ymer_run_system({id}): {e}"));
            0
        }
    }
}

/// `ymer_ui`-kroppen. Fel loggas och ger 0 (tom bloc, alltså inget UI den här bildrutan).
///
/// # Safety
/// `ptr`/`len` måste vara ett giltigt minnesområde (som runtime skrev via `alloc`).
pub unsafe fn abi_ui(init: fn(&mut ModuleBuilder), dt: f32, ptr: u32, len: u32) -> u64 {
    let input = unsafe { blob_slice(ptr, len) };
    match with_module(init, |m| m.run_ui(dt, input)) {
        Ok(out) if out.is_empty() => 0,
        Ok(out) => leak_blob(out),
        Err(e) => {
            log(LogLevel::Error, &format!("ymer_ui: {e}"));
            0
        }
    }
}

fn install_panic_hook() {
    #[cfg(target_arch = "wasm32")]
    std::panic::set_hook(Box::new(|info| log(LogLevel::Error, &info.to_string())));
}

// ------------------------------------------------------------------ loggning

/// Nivåer för värd-importen `ymer::log`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum LogLevel {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
}

#[cfg(target_arch = "wasm32")]
mod host {
    #[link(wasm_import_module = "ymer")]
    unsafe extern "C" {
        #[link_name = "log"]
        pub fn ymer_log(level: u32, ptr: u32, len: u32);
        #[link_name = "time_seconds"]
        pub fn ymer_time_seconds() -> f64;
        #[link_name = "delta_seconds"]
        pub fn ymer_delta_seconds() -> f32;
        #[link_name = "random_u32"]
        pub fn ymer_random_u32() -> u32;
        #[link_name = "key_down"]
        pub fn ymer_key_down(code: u32) -> u32;
        #[link_name = "key_pressed"]
        pub fn ymer_key_pressed(code: u32) -> u32;
        #[link_name = "mouse_position"]
        pub fn ymer_mouse_position(out_ptr: u32);
        #[link_name = "mouse_down"]
        pub fn ymer_mouse_down(button: u32) -> u32;
        #[link_name = "storage_read"]
        pub fn ymer_storage_read(key_ptr: u32, key_len: u32, out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "storage_write"]
        pub fn ymer_storage_write(key_ptr: u32, key_len: u32, val_ptr: u32, val_len: u32) -> i32;
        #[link_name = "storage_remove"]
        pub fn ymer_storage_remove(key_ptr: u32, key_len: u32) -> i32;
        #[link_name = "texture_id"]
        pub fn ymer_texture_id(name_ptr: u32, name_len: u32) -> u32;
        #[link_name = "asset_read"]
        pub fn ymer_asset_read(path_ptr: u32, path_len: u32, out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "asset_exists"]
        pub fn ymer_asset_exists(path_ptr: u32, path_len: u32) -> i32;
        #[link_name = "asset_list"]
        pub fn ymer_asset_list(prefix_ptr: u32, prefix_len: u32, out_ptr: u32, out_cap: u32)
        -> i32;
        #[link_name = "launch_arg"]
        pub fn ymer_launch_arg(key_ptr: u32, key_len: u32, out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "audio_play"]
        pub fn ymer_audio_play(
            channel: u32,
            path_ptr: u32,
            path_len: u32,
            volume: u32,
            looping: u32,
        );
        #[link_name = "audio_stop"]
        pub fn ymer_audio_stop(channel: u32);
        #[link_name = "unix_seconds"]
        pub fn ymer_unix_seconds() -> u64;
        #[link_name = "platform"]
        pub fn ymer_platform() -> u32;
        #[link_name = "scene_load"]
        pub fn ymer_scene_load(path_ptr: u32, path_len: u32) -> i32;
        #[link_name = "scene_save"]
        pub fn ymer_scene_save(path_ptr: u32, path_len: u32) -> i32;
        #[link_name = "scene_spawn"]
        pub fn ymer_scene_spawn(path_ptr: u32, path_len: u32, parent: u32) -> u32;
        #[link_name = "scene_current"]
        pub fn ymer_scene_current(out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "text_input"]
        pub fn ymer_text_input(out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "mouse_pressed"]
        pub fn ymer_mouse_pressed(button: u32) -> u32;
        #[link_name = "mouse_wheel"]
        pub fn ymer_mouse_wheel(out_ptr: u32);
        #[link_name = "ui_has_pointer"]
        pub fn ymer_ui_has_pointer() -> u32;
        #[link_name = "screen_to_world"]
        pub fn ymer_screen_to_world(x: f32, y: f32, out_ptr: u32) -> u32;
        #[link_name = "net_connect"]
        pub fn ymer_net_connect(url_ptr: u32, url_len: u32) -> u32;
        #[link_name = "net_state"]
        pub fn ymer_net_state(handle: u32) -> u32;
        #[link_name = "net_send"]
        pub fn ymer_net_send(handle: u32, ptr: u32, len: u32) -> i32;
        #[link_name = "net_recv"]
        pub fn ymer_net_recv(handle: u32, out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "net_close"]
        pub fn ymer_net_close(handle: u32);
        #[link_name = "http_start"]
        pub fn ymer_http_start(
            method_ptr: u32,
            method_len: u32,
            url_ptr: u32,
            url_len: u32,
            headers_ptr: u32,
            headers_len: u32,
            body_ptr: u32,
            body_len: u32,
        ) -> u32;
        #[link_name = "http_poll"]
        pub fn ymer_http_poll(id: u32, out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "http_cancel"]
        pub fn ymer_http_cancel(id: u32);
        #[link_name = "overlap_aabb"]
        pub fn ymer_overlap_aabb(
            x: f32,
            y: f32,
            hx: f32,
            hy: f32,
            out_ptr: u32,
            out_cap: u32,
        ) -> i32;
        #[link_name = "raycast"]
        pub fn ymer_raycast(ox: f32, oy: f32, dx: f32, dy: f32, max: f32, out_ptr: u32) -> u32;
        #[link_name = "move_aabb"]
        pub fn ymer_move_aabb(
            x: f32,
            y: f32,
            hx: f32,
            hy: f32,
            dx: f32,
            dy: f32,
            out_ptr: u32,
        ) -> i32;
        #[link_name = "mods_list"]
        pub fn ymer_mods_list(out_ptr: u32, out_cap: u32) -> i32;
        #[link_name = "mods_digest"]
        pub fn ymer_mods_digest(out_ptr: u32) -> u32;
        #[link_name = "mods_set_enabled"]
        pub fn ymer_mods_set_enabled(id_ptr: u32, id_len: u32, on: u32) -> i32;
    }
}

/// Loggar via värden. På native (tester) skrivs raden till stderr.
pub fn log(level: LogLevel, msg: &str) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        host::ymer_log(level as u32, msg.as_ptr() as usize as u32, msg.len() as u32)
    }
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("[ymer {level:?}] {msg}");
}

// ------------------------------------------------- tid, slump och indata (ABI v2)
//
// En modul importerar bara det den anropar: länkaren tar bort oanvända
// extern-funktioner, så en modul som aldrig frågar efter tangenter får inte
// den importen. På native (enhetstester) svarar värden i `test_host`.

pub use crate::keys::Key;

/// Musknapp. Talet är ABI-koden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MouseButton {
    Left = 0,
    Right = 1,
    Middle = 2,
    Back = 3,
    Forward = 4,
}

/// E-1: handtaget för texturen `name` (en fil i spelet, till exempel `"textures/hero.png"`),
/// att skriva i motorkomponenten `SpriteTexture`. Samma namn ger alltid samma handtag; 0 är den
/// vita rutan och svaret när filen saknas eller namnet är ogiltigt.
pub fn texture_id(name: &str) -> u32 {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_texture_id(name.as_ptr() as usize as u32, name.len() as u32) };
    #[cfg(not(target_arch = "wasm32"))]
    test_host::texture_id(name)
}

/// Sekunder sedan spelet startade.
pub fn time_seconds() -> f64 {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_time_seconds() };
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.time);
}

/// Sekunder sedan förra bildrutan.
pub fn delta_seconds() -> f32 {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_delta_seconds() };
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.delta);
}

/// Nästa tal ur värdens deterministiska slumpgenerator (samma frö, samma följd).
pub fn random_u32() -> u32 {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_random_u32() };
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::next_random();
}

/// Hålls tangenten nere just nu?
pub fn key_down(key: Key) -> bool {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_key_down(key as u32) } != 0;
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.keys_down.contains(&key));
}

/// Trycktes tangenten ned den här bildrutan?
pub fn key_pressed(key: Key) -> bool {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_key_pressed(key as u32) } != 0;
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.keys_pressed.contains(&key));
}

/// Muspekarens läge i fönsterpixlar.
pub fn mouse_position() -> (f32, f32) {
    #[cfg(target_arch = "wasm32")]
    {
        let mut out = [0.0f32; 2];
        unsafe { host::ymer_mouse_position(out.as_mut_ptr() as usize as u32) };
        return (out[0], out[1]);
    }
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.mouse);
}

/// Hålls musknappen nere?
pub fn mouse_down(button: MouseButton) -> bool {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_mouse_down(button as u32) } != 0;
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.mouse_buttons.contains(&button));
}

/// E-13: tecknen som skrevs sedan förra bildrutan (UTF-8, tolkade av fönstersystemet, så en
/// svensk å är en å). Tom medan ett textfält i UI:t har fokus. Redigeringstangenter
/// (Backspace, pilar) läses med [`key_pressed`].
pub fn text_input() -> String {
    let bytes = assets::fetch(|out| {
        #[cfg(target_arch = "wasm32")]
        return unsafe {
            host::ymer_text_input(out.as_mut_ptr() as usize as u32, out.len() as u32)
        };
        #[cfg(not(target_arch = "wasm32"))]
        test_host::with(|h| {
            let v = h.typed.as_bytes();
            if out.is_empty() {
                v.len() as i32
            } else if v.len() > out.len() {
                -2
            } else {
                out[..v.len()].copy_from_slice(v);
                v.len() as i32
            }
        })
    });
    bytes
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default()
}

/// E-14: trycktes musknappen ned den här bildrutan?
pub fn mouse_pressed(button: MouseButton) -> bool {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_mouse_pressed(button as u32) } != 0;
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.mouse_pressed.contains(&button));
}

/// E-14: mushjulet sedan förra bildrutan, `(x, y)` i rader (ett hack = 1); positivt y är hjulet
/// uppåt (bort från användaren).
pub fn mouse_wheel() -> (f32, f32) {
    #[cfg(target_arch = "wasm32")]
    {
        let mut out = [0.0f32; 2];
        unsafe { host::ymer_mouse_wheel(out.as_mut_ptr() as usize as u32) };
        return (out[0], out[1]);
    }
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.wheel);
}

/// E-14: är pekaren över en UI-nod som tar klick? Ett spel som reagerar på klick i världen
/// frågar först, så att ett klick på en knapp inte också går till spelet bakom.
pub fn ui_has_pointer() -> bool {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_ui_has_pointer() } != 0;
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.ui_pointer);
}

/// E-14: punkten i världen under fönsterpixeln `(x, y)` (samma enhet som [`mouse_position`])
/// genom den aktiva kameran, där linjen genom pixeln möter planet z = 0. `None` utan kamera
/// eller innan fönstret har en storlek.
pub fn screen_to_world(x: f32, y: f32) -> Option<(f32, f32, f32)> {
    #[cfg(target_arch = "wasm32")]
    {
        let mut out = [0.0f32; 3];
        let ok = unsafe { host::ymer_screen_to_world(x, y, out.as_mut_ptr() as usize as u32) };
        return (ok != 0).then_some((out[0], out[1], out[2]));
    }
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.screen_to_world.map(|f| f(x, y)));
}

/// E-18: startargumentet `key` (runnerns `--key värde`, webbens `?key=värde`); `Some("")` för
/// en flagga utan värde, `None` om det saknas eller nyckeln är ogiltig.
pub fn launch_arg(key: &str) -> Option<String> {
    let bytes = assets::fetch(|out| {
        #[cfg(target_arch = "wasm32")]
        return unsafe {
            host::ymer_launch_arg(
                key.as_ptr() as usize as u32,
                key.len() as u32,
                out.as_mut_ptr() as usize as u32,
                out.len() as u32,
            )
        };
        #[cfg(not(target_arch = "wasm32"))]
        test_host::launch_arg(key, out)
    })?;
    String::from_utf8(bytes).ok()
}

/// E-18: väggklockan i hela sekunder sedan 1970-01-01 UTC (till skillnad från
/// [`time_seconds`], som är speltid). 0 om värden inte vet.
pub fn unix_seconds() -> u64 {
    #[cfg(target_arch = "wasm32")]
    return unsafe { host::ymer_unix_seconds() };
    #[cfg(not(target_arch = "wasm32"))]
    return test_host::with(|h| h.unix_seconds);
}

/// E-18: var spelet körs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// Värden sa inget (kod 0, eller en okänd kod).
    Unknown,
    /// Fönster på Windows, macOS eller Linux, eller headless (kod 1).
    Native,
    /// Webbläsaren (kod 2).
    Web,
    /// Nintendo 3DS (kod 3, E-35).
    Nintendo3ds,
}

/// E-18: plattformen spelet körs på.
pub fn platform() -> Platform {
    #[cfg(target_arch = "wasm32")]
    let code = unsafe { host::ymer_platform() };
    #[cfg(not(target_arch = "wasm32"))]
    let code = test_host::with(|h| h.platform);
    match code {
        1 => Platform::Native,
        2 => Platform::Web,
        3 => Platform::Nintendo3ds,
        _ => Platform::Unknown,
    }
}

/// Värdens svar på native, per tråd, så att modulers enhetstester kan köras utan wasm.
/// `reset()` först i varje test; testtrådar delar inte tillstånd men återanvänds ibland.
#[cfg(not(target_arch = "wasm32"))]
pub mod test_host {
    use super::{Key, MouseButton};
    use std::cell::RefCell;

    /// Testvärdens svar på `screen_to_world`.
    pub type ScreenToWorld = fn(f32, f32) -> (f32, f32, f32);

    #[derive(Clone, Debug, Default)]
    pub struct TestHost {
        pub time: f64,
        pub delta: f32,
        /// Slumptal i tur och ordning; när listan är slut börjar den om. Tom ger 0.
        pub random: Vec<u32>,
        pub keys_down: Vec<Key>,
        pub keys_pressed: Vec<Key>,
        pub mouse: (f32, f32),
        pub mouse_buttons: Vec<MouseButton>,
        /// Värdens lagring (`guest::storage`), nyckel till värde.
        pub storage: std::collections::BTreeMap<String, Vec<u8>>,
        /// Lagringen fallerar: `storage_read` ger -6 (ett diskfel).
        pub storage_fails: bool,
        /// Spelets filer (`guest::assets`), sökväg till innehåll.
        pub assets: std::collections::BTreeMap<String, Vec<u8>>,
        /// Texturnamn i den ordning `texture_id` gav ut dem (handtag = position + 1).
        pub textures: Vec<String>,
        /// E-20: `audio::play` och `audio::stop` i anropsordning, som `"play 0 audio/a.wav 70 true"`
        /// och `"stop 0"`.
        pub audio_calls: Vec<String>,
        /// E-10: `scene::load`/`save`/`spawn` i anropsordning, som `"load levels/2.scene"`
        /// (`spawn` med föräldern sist).
        pub scene_calls: Vec<String>,
        /// E-10: `scene::current`.
        pub scene_current: String,
        /// E-13: `text_input`.
        pub typed: String,
        /// E-14: musknappar som trycktes ned den här bildrutan.
        pub mouse_pressed: Vec<MouseButton>,
        /// E-14: `mouse_wheel`.
        pub wheel: (f32, f32),
        /// E-14: `ui_has_pointer`.
        pub ui_pointer: bool,
        /// E-14: svaret på `screen_to_world`; `None` som utan kamera.
        pub screen_to_world: Option<ScreenToWorld>,
        /// E-18: startargumenten (`launch_arg`).
        pub launch_args: std::collections::BTreeMap<String, String>,
        /// E-18: `unix_seconds`.
        pub unix_seconds: u64,
        /// E-18: plattformskoden (`platform`): 0 okänd, 1 native, 2 webb, 3 Nintendo 3DS.
        pub platform: u32,
        /// E-11, E-12: scheman som `game.ron`s `net` tillåter (tom: inget nät).
        pub net_schemes: Vec<String>,
        /// E-11: öppna handtag. `net::connect` skapar dem öppna (state 1).
        pub net_sockets: std::collections::BTreeMap<u32, TestSocket>,
        /// E-12: förfrågningar i den ordning `http::start` gjorde dem.
        pub http_requests: Vec<TestHttpRequest>,
        /// E-12: svar som testet lagt dit: `Some((status, kropp))`, eller `None` för ett
        /// misslyckande. Ett startat id utan post här väntar fortfarande.
        pub http_results: std::collections::BTreeMap<u32, Option<(u16, Vec<u8>)>>,
        /// E-12: id:n som `http::cancel` glömde.
        pub http_cancelled: Vec<u32>,
        /// E-15: id:n som `physics::overlap_aabb` får.
        pub overlap_ids: Vec<u32>,
        /// E-15: träffen som `physics::raycast` får (`None`: ingen).
        pub ray_hit: Option<super::physics::RayHit>,
        /// E-15: svaret på `physics::move_aabb`; `None` flyttar fritt.
        pub moved: Option<((f32, f32), u32)>,
        /// E-17: modlistan (`mods::list`); `set_enabled` ändrar `enabled`.
        pub mods: Vec<super::mods::ModEntry>,
        /// E-17: digesten som `mods::digest` lämnar ut (antalet är de aktiva i `mods`).
        pub mods_digest: [u8; 32],
        /// Id:n vars svar tagits eller som misslyckats.
        http_finished: Vec<u32>,
        next_net: u32,
        next_http: u32,
        next_random: usize,
    }

    /// E-11: en anslutning i testvärden.
    #[derive(Clone, Debug, Default)]
    pub struct TestSocket {
        pub url: String,
        /// 0 ansluter, 1 öppen, 2 stängd, 3 fel.
        pub state: u32,
        /// Ramar som `net::recv` lämnar ut, i ordning.
        pub inbox: std::collections::VecDeque<Vec<u8>>,
        /// Ramar som `net::send` skickade.
        pub sent: Vec<Vec<u8>>,
    }

    /// E-12: en förfrågan som testvärden tog emot.
    #[derive(Clone, Debug, Default)]
    pub struct TestHttpRequest {
        pub id: u32,
        pub method: String,
        pub url: String,
        pub headers_json: String,
        pub body: Vec<u8>,
    }

    /// Schemat om adressen är `schema://något` och schemat finns i `net_schemes` och i `kinds`.
    fn net_allowed(h: &TestHost, url: &str, kinds: [&str; 2]) -> bool {
        let Some((scheme, rest)) = url.split_once("://") else {
            return false;
        };
        let scheme = scheme.to_ascii_lowercase();
        !rest.is_empty()
            && !url.chars().any(|c| c.is_whitespace() || c.is_control())
            && kinds.contains(&scheme.as_str())
            && h.net_schemes
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&scheme))
    }

    pub(super) fn net_connect(url: &str) -> u32 {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            if !net_allowed(&h, url, ["ws", "wss"]) || h.net_sockets.len() >= 4 {
                return 0;
            }
            h.next_net += 1;
            let handle = h.next_net;
            h.net_sockets.insert(
                handle,
                TestSocket {
                    url: url.to_string(),
                    state: 1,
                    ..TestSocket::default()
                },
            );
            handle
        })
    }

    pub(super) fn net_state(handle: u32) -> u32 {
        with(|h| h.net_sockets.get(&handle).map_or(2, |s| s.state))
    }

    pub(super) fn net_send(handle: u32, frame: &[u8]) -> i32 {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            let Some(s) = h.net_sockets.get_mut(&handle) else {
                return -3;
            };
            if frame.len() > 64 * 1024 {
                -4
            } else if s.state >= 2 {
                -6
            } else {
                s.sent.push(frame.to_vec());
                0
            }
        })
    }

    pub(super) fn net_recv(handle: u32, out: &mut [u8]) -> i32 {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            let Some(s) = h.net_sockets.get_mut(&handle) else {
                return -3;
            };
            let Some(frame) = s.inbox.front() else {
                return -1;
            };
            let n = copy_out(frame, out);
            // Ramen tas bara när den skrevs (inte vid storleksfråga eller -2).
            if n >= 0 && !out.is_empty() {
                s.inbox.pop_front();
            }
            n
        })
    }

    pub(super) fn net_close(handle: u32) {
        HOST.with(|h| h.borrow_mut().net_sockets.remove(&handle));
    }

    /// Är förfrågan `id` startad och varken tagen, misslyckad eller glömd?
    fn http_live(h: &TestHost, id: u32) -> bool {
        h.http_requests.iter().any(|r| r.id == id)
            && !h.http_cancelled.contains(&id)
            && !h.http_finished.contains(&id)
    }

    pub(super) fn http_start(method: &str, url: &str, headers_json: &str, body: &[u8]) -> u32 {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            let valid_method = !method.is_empty()
                && method.len() <= 16
                && method.bytes().all(|b| b.is_ascii_uppercase());
            let live = h
                .http_requests
                .iter()
                .filter(|r| http_live(&h, r.id))
                .count();
            if !valid_method || !net_allowed(&h, url, ["http", "https"]) || live >= 4 {
                return 0;
            }
            h.next_http += 1;
            let id = h.next_http;
            h.http_requests.push(TestHttpRequest {
                id,
                method: method.to_string(),
                url: url.to_string(),
                headers_json: headers_json.to_string(),
                body: body.to_vec(),
            });
            id
        })
    }

    /// Som värdens `http_poll`: blobens längd, -1 väntar, -2 för litet, -3 okänt, -7 misslyckad.
    pub(super) fn http_poll(id: u32, out: &mut [u8]) -> i32 {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            if !http_live(&h, id) {
                return -3;
            }
            let blob = match h.http_results.get(&id) {
                None => return -1,
                Some(None) => {
                    h.http_finished.push(id);
                    return -7;
                }
                Some(Some((status, body))) => {
                    let mut blob = u32::from(*status).to_le_bytes().to_vec();
                    blob.extend_from_slice(body);
                    blob
                }
            };
            let n = copy_out(&blob, out);
            if n >= 0 && !out.is_empty() {
                h.http_finished.push(id);
            }
            n
        })
    }

    pub(super) fn http_cancel(id: u32) {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            if http_live(&h, id) {
                h.http_cancelled.push(id);
            }
        })
    }

    thread_local! {
        static HOST: RefCell<TestHost> = RefCell::new(TestHost::default());
    }

    /// Ändrar testvärden.
    pub fn set(f: impl FnOnce(&mut TestHost)) {
        HOST.with(|h| f(&mut h.borrow_mut()));
    }

    /// Tillbaka till neutrala värden.
    pub fn reset() {
        HOST.with(|h| *h.borrow_mut() = TestHost::default());
    }

    pub(super) fn with<T>(f: impl FnOnce(&TestHost) -> T) -> T {
        HOST.with(|h| f(&h.borrow()))
    }

    /// Samma svar som värdens `storage_read`: längd, -1 saknas, -2 för litet (`out` tom: storleksfråga).
    pub(super) fn storage_read(key: &str, out: &mut [u8]) -> i32 {
        if !valid_key(key) {
            return -3;
        }
        with(|h| match h.storage.get(key) {
            _ if h.storage_fails => -6,
            None => -1,
            Some(v) if out.is_empty() => v.len() as i32,
            Some(v) if v.len() > out.len() => -2,
            Some(v) => {
                out[..v.len()].copy_from_slice(v);
                v.len() as i32
            }
        })
    }

    pub(super) fn storage_write(key: &str, value: &[u8]) -> i32 {
        if !valid_key(key) {
            return -3;
        }
        if value.len() > 1024 * 1024 {
            return -4;
        }
        HOST.with(|h| {
            h.borrow_mut()
                .storage
                .insert(key.to_string(), value.to_vec())
        });
        0
    }

    pub(super) fn storage_remove(key: &str) -> i32 {
        if !valid_key(key) {
            return -3;
        }
        HOST.with(|h| i32::from(h.borrow_mut().storage.remove(key).is_some()))
    }

    /// Som värdens `texture_id`: 0 för ett ogiltigt namn eller en fil som inte finns i
    /// `assets`, annars ett stabilt handtag från 1.
    pub(super) fn texture_id(name: &str) -> u32 {
        if !valid_path(name, false) {
            return 0;
        }
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            if !h.assets.contains_key(name) {
                return 0;
            }
            if let Some(i) = h.textures.iter().position(|t| t == name) {
                return i as u32 + 1;
            }
            h.textures.push(name.to_string());
            h.textures.len() as u32
        })
    }

    /// E-10: som värden: -3 för en ogiltig sökväg (`save` tar bara `storage:`), -1 om filen
    /// (`assets`) eller nyckeln (`storage`) saknas, annars loggas anropet och 0 (`spawn`: ett id
    /// från 1 000 000 och uppåt) returneras.
    pub(super) fn scene_call(what: &str, path: &str, parent: u32) -> u32 {
        let fail = |code: i32| if what == "spawn" { 0 } else { code as u32 };
        let storage = path.strip_prefix("storage:");
        let valid = match storage {
            Some(key) => valid_key(key),
            None => what != "save" && valid_path(path, false),
        };
        if !valid {
            return fail(-3);
        }
        let exists = with(|h| match storage {
            Some(key) => h.storage.contains_key(key),
            None => h.assets.contains_key(path),
        });
        if what != "save" && !exists {
            return fail(-1);
        }
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            let call = if what == "spawn" {
                format!("spawn {path} {parent}")
            } else {
                format!("{what} {path}")
            };
            h.scene_calls.push(call);
            if what == "spawn" {
                1_000_000 + h.scene_calls.len() as u32
            } else {
                0
            }
        })
    }

    /// Som värdens `launch_arg`: längd, -1 saknas, -2 för litet, -3 ogiltig nyckel.
    pub(super) fn launch_arg(key: &str, out: &mut [u8]) -> i32 {
        let valid = !key.is_empty()
            && key.len() <= 64
            && !key.starts_with(['-', '.'])
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
        if !valid {
            return -3;
        }
        with(|h| match h.launch_args.get(key) {
            None => -1,
            Some(v) => copy_out(v.as_bytes(), out),
        })
    }

    /// Som värdens `asset_read`: längd, -1 saknas, -2 för litet, -3 ogiltig sökväg.
    pub(super) fn asset_read(path: &str, out: &mut [u8]) -> i32 {
        if !valid_path(path, false) {
            return -3;
        }
        with(|h| match h.assets.get(path) {
            None => -1,
            Some(v) => copy_out(v, out),
        })
    }

    pub(super) fn asset_exists(path: &str) -> i32 {
        if !valid_path(path, false) {
            return -3;
        }
        with(|h| i32::from(h.assets.contains_key(path)))
    }

    /// Nollavslutade namn, sorterade (som värdens `asset_list`).
    pub(super) fn asset_list(prefix: &str, out: &mut [u8]) -> i32 {
        if !valid_path(prefix, true) {
            return -3;
        }
        let blob: Vec<u8> = with(|h| {
            h.assets
                .keys()
                .filter(|k| k.starts_with(prefix))
                .flat_map(|k| k.bytes().chain([0]))
                .collect()
        });
        copy_out(&blob, out)
    }

    /// E-15: som värdens `overlap_aabb`: alla träffar räknas, så många som ryms skrivs.
    pub(super) fn overlap_aabb(out: &mut [u32]) -> i32 {
        with(|h| {
            for (dst, id) in out.iter_mut().zip(&h.overlap_ids) {
                *dst = *id;
            }
            h.overlap_ids.len() as i32
        })
    }

    /// E-17: som värdens `mods_list`.
    pub(super) fn mods_list(out: &mut [u8]) -> i32 {
        let json = with(|h| super::mods::to_json(&h.mods));
        copy_out(json.as_bytes(), out)
    }

    /// E-17: som värdens `mods_digest`.
    pub(super) fn mods_digest(out: &mut [u8; 32]) -> u32 {
        with(|h| {
            *out = h.mods_digest;
            h.mods.iter().filter(|m| m.active).count() as u32
        })
    }

    /// E-17: som värdens `mods_set_enabled`: 0, -1 okänt id, -3 ogiltigt id.
    pub(super) fn mods_set_enabled(id: &str, on: bool) -> i32 {
        let valid = !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
        if !valid {
            return -3;
        }
        HOST.with(
            |h| match h.borrow_mut().mods.iter_mut().find(|m| m.id == id) {
                Some(m) => {
                    m.enabled = on;
                    0
                }
                None => -1,
            },
        )
    }

    fn copy_out(v: &[u8], out: &mut [u8]) -> i32 {
        if out.is_empty() {
            v.len() as i32
        } else if v.len() > out.len() {
            -2
        } else {
            out[..v.len()].copy_from_slice(v);
            v.len() as i32
        }
    }

    /// Samma regler som `ymer_script::valid_asset_path`.
    fn valid_path(path: &str, prefix: bool) -> bool {
        if path.len() > 256 {
            return false;
        }
        let body = if prefix {
            if path.is_empty() {
                return true;
            }
            path.strip_suffix('/').unwrap_or(path)
        } else {
            path
        };
        !body.is_empty()
            && !body
                .chars()
                .any(|c| c == '\\' || c == ':' || c.is_control())
            && body
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != "..")
    }

    fn valid_key(key: &str) -> bool {
        !key.is_empty()
            && key.len() <= 128
            && !key.starts_with('.')
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    }

    pub(super) fn next_random() -> u32 {
        HOST.with(|h| {
            let mut h = h.borrow_mut();
            if h.random.is_empty() {
                return 0;
            }
            let v = h.random[h.next_random % h.random.len()];
            h.next_random += 1;
            v
        })
    }
}

/// Genererar ABI-exporterna (`ymer_abi_version`, `alloc`, `dealloc`,
/// `ymer_describe`, `ymer_run_system`, `ymer_spawned`) för en modul. `$init` är en
/// `fn(&mut ModuleBuilder)` som deklarerar komponenter och system. `declare_module!(init, ui)`
/// exporterar dessutom `ymer_ui` (modulens UI-funktion registreras med [`ModuleBuilder::ui`]).
#[macro_export]
macro_rules! declare_module {
    ($init:path, ui) => {
        $crate::declare_module!($init);
        #[unsafe(no_mangle)]
        pub extern "C" fn ymer_ui(dt: f32, ptr: u32, len: u32) -> u64 {
            unsafe { $crate::guest::abi_ui($init, dt, ptr, len) }
        }
    };
    ($init:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn ymer_abi_version() -> u32 {
            1
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn alloc(len: u32) -> u32 {
            $crate::guest::abi_alloc(len)
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn dealloc(ptr: u32, len: u32) {
            unsafe { $crate::guest::abi_dealloc(ptr, len) }
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn ymer_describe() -> u64 {
            $crate::guest::abi_describe($init)
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn ymer_run_system(system_id: u32, dt: f32, ptr: u32, len: u32) -> u64 {
            unsafe { $crate::guest::abi_run_system($init, system_id, dt, ptr, len) }
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn ymer_spawned(token: u32, entity: u32) {
            $crate::guest::abi_spawned(token, entity)
        }
    };
}

// ------------------------------------------------------------------ tester

#[cfg(test)]
mod tests {
    /// Alla längder kring orden och varven, och en skillnad på varje plats.
    #[test]
    fn same_bytes_sees_every_byte() {
        for n in 0..100usize {
            let a: Vec<u8> = (0..n).map(|i| i as u8).collect();
            assert!(super::same_bytes(&a, &a.clone()));
            for i in 0..n {
                let mut b = a.clone();
                b[i] ^= 0x40;
                assert!(!super::same_bytes(&a, &b), "{n} {i}");
            }
            assert!(!super::same_bytes(&a, &[&a[..], &[0]].concat()));
        }
    }

    use super::*;

    /// P5: svaret `=` ges bara när runtimen säger att den har kvar förra trädet (sista ordet i
    /// indatat, bit 0) och trädet är detsamma. Utan ordet (äldre runtime) skickas alltid allt.
    #[test]
    fn ui_answers_unchanged_only_when_the_runtime_offers_it() {
        let text = std::rc::Rc::new(std::cell::RefCell::new("a".to_string()));
        let shown = text.clone();
        let mut m = ModuleBuilder::default();
        m.ui(move |_| Ui::new().node(UiNode::label(&shown.borrow())));
        let blob = |keep: Option<u32>| {
            let mut b = Vec::new();
            for v in [800.0f32, 600.0, 1.0] {
                b.extend(v.to_le_bytes());
            }
            b.extend(0u32.to_le_bytes()); // klick
            b.extend(0u32.to_le_bytes()); // ändringar
            if let Some(k) = keep {
                b.extend(k.to_le_bytes());
            }
            b
        };
        let full = m.run_ui(0.0, &blob(Some(0))).unwrap();
        assert!(full.len() > 1);
        assert_eq!(m.run_ui(0.0, &blob(Some(1))).unwrap(), b"=");
        assert_eq!(m.run_ui(0.0, &blob(Some(1))).unwrap(), b"=");
        assert_eq!(m.run_ui(0.0, &blob(Some(0))).unwrap(), full);
        assert_eq!(m.run_ui(0.0, &blob(None)).unwrap(), full);
        *text.borrow_mut() = "b".into();
        let new = m.run_ui(0.0, &blob(Some(1))).unwrap();
        assert!(new.len() > 1 && new != full);
        assert_eq!(m.run_ui(0.0, &blob(Some(1))).unwrap(), b"=");
    }

    /// Samma förbyggda fragment som sist ger `=` utan att trädets JSON skrivs; ett nytt fragment
    /// (ändrad nyckel) ger det nya trädet, och en bildruta med en vanlig nod faller tillbaka på
    /// bytejämförelsen.
    #[test]
    fn prebuilt_fragments_answer_unchanged_and_new_fragments_answer_the_new_tree() {
        let key = std::rc::Rc::new(std::cell::Cell::new(1u32));
        let plain = std::rc::Rc::new(std::cell::Cell::new(false));
        let (k, p) = (key.clone(), plain.clone());
        let mut memo = UiMemo::default();
        let mut m = ModuleBuilder::default();
        m.ui(move |_| {
            let ui = Ui::new().node(memo.node(&k.get(), |n| UiNode::label(&n.to_string())));
            if p.get() {
                ui.node(UiNode::label("vanlig"))
            } else {
                ui
            }
        });
        let blob = |keep: u32| {
            let mut b = Vec::new();
            for v in [800.0f32, 600.0, 1.0] {
                b.extend(v.to_le_bytes());
            }
            b.extend(0u32.to_le_bytes());
            b.extend(0u32.to_le_bytes());
            b.extend(keep.to_le_bytes());
            b
        };
        let first = m.run_ui(0.0, &blob(0)).unwrap();
        assert!(first.len() > 1);
        assert_eq!(m.run_ui(0.0, &blob(1)).unwrap(), b"=");
        key.set(2);
        let changed = m.run_ui(0.0, &blob(1)).unwrap();
        assert!(changed.len() > 1 && changed != first);
        assert_eq!(m.run_ui(0.0, &blob(1)).unwrap(), b"=");
        key.set(1);
        assert_eq!(m.run_ui(0.0, &blob(1)).unwrap(), first, "tillbaka till det första");
        plain.set(true);
        let with_plain = m.run_ui(0.0, &blob(1)).unwrap();
        assert!(with_plain.len() > first.len());
        assert_eq!(m.run_ui(0.0, &blob(1)).unwrap(), b"=");
        plain.set(false);
        assert_eq!(m.run_ui(0.0, &blob(1)).unwrap(), first);
    }

    #[test]
    fn same_bytes_agrees_with_slice_equality() {
        let text: Vec<u8> = (0..41u8).collect();
        for n in 0..=text.len() {
            assert!(same_bytes(&text[..n], &text.clone()[..n]), "{n}");
            assert!(!same_bytes(&text[..n], &text) || n == text.len());
            for i in 0..n {
                let mut other = text[..n].to_vec();
                other[i] ^= 0x80;
                assert!(!same_bytes(&text[..n], &other), "{n} {i}");
            }
        }
    }

    /// `json_str` med och utan snabbvägen ger samma bytes (referensen skyddar tecken för tecken).
    #[test]
    fn json_strings_match_the_char_by_char_reference() {
        fn reference(s: &str) -> String {
            let mut o = String::from('"');
            for ch in s.chars() {
                match ch {
                    '"' => o.push_str("\\\""),
                    '\\' => o.push_str("\\\\"),
                    '\n' => o.push_str("\\n"),
                    '\r' => o.push_str("\\r"),
                    '\t' => o.push_str("\\t"),
                    c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c => o.push(c),
                }
            }
            o.push('"');
            o
        }
        for s in [
            "",
            "hud:gold",
            "Nivå 1",
            "åäö ÅÄÖ ᚠᚢᚦ",
            "a\"b",
            "back\\slash",
            "rad\nny",
            "tab\t",
            "\u{1}\u{1f}",
            "assets/art/ui/row.png",
            "#d4dced",
        ] {
            let mut o = String::new();
            json_str(&mut o, s);
            assert_eq!(o, reference(s), "{s:?}");
        }
    }

    #[test]
    fn dealloc_ignores_a_null_or_empty_block() {
        // Used to be `Box::from_raw(null)`: undefined behaviour.
        unsafe {
            abi_dealloc(0, 0);
            abi_dealloc(0, 16);
        }
    }

    fn le(v: u32) -> [u8; 4] {
        v.to_le_bytes()
    }
    fn lef(v: f32) -> [u8; 4] {
        v.to_le_bytes()
    }

    fn module() -> ModuleBuilder {
        let mut m = ModuleBuilder::new();
        m.component(
            "Health",
            &[("hp", FieldType::F32), ("max", FieldType::F32)],
            r#"{"hp":10.0,"max":10.0}"#,
        );
        m.component(
            "Body",
            &[
                ("pos", FieldType::F32s(2)),
                ("layer", FieldType::U32),
                ("alive", FieldType::Bool),
                ("n", FieldType::I32),
            ],
            r#"{}"#,
        );
        m
    }

    #[test]
    fn required_is_written_to_the_query_only_when_set() {
        let mut m = module();
        m.system_queries(
            0,
            "s",
            &[Query::new("a").reads(&["Health"]), Query::new("b").with(&["Health"]).required()],
            |_, _| {},
        );
        let json = m.description_json();
        assert!(json.contains(r#""required":true"#), "{json}");
        assert_eq!(json.matches("required").count(), 1, "{json}");
    }

    #[test]
    fn run_every_is_written_to_the_description_only_when_above_one() {
        let mut m = module();
        m.system(0, "a", &["Health"], &[], |_, _| {});
        m.system(1, "b", &["Health"], &[], |_, _| {});
        m.run_every(1, 3);
        let json = m.description_json();
        assert!(json.contains(r#"{"id":1,"name":"b","every":3,"#), "{json}");
        assert!(!json.contains(r#""id":0,"name":"a","every""#), "{json}");
    }

    #[test]
    fn description_json_exact() {
        let mut m = module();
        m.system(0, "regen", &["Health"], &["Health"], |_, _| {});
        m.system(7, "move \"x\"", &["Body"], &["Health"], |_, _| {});
        assert_eq!(
            m.description_json(),
            concat!(
                r#"{"components":["#,
                r#"{"name":"Health","fields":[{"name":"hp","type":"f32"},{"name":"max","type":"f32"}],"default":{"hp":10.0,"max":10.0}},"#,
                r#"{"name":"Body","fields":[{"name":"pos","type":"f32x2"},{"name":"layer","type":"u32"},{"name":"alive","type":"bool"},{"name":"n","type":"i32"}],"default":{}}"#,
                r#"],"systems":["#,
                r#"{"id":0,"name":"regen","reads":["Health"],"writes":["Health"]},"#,
                r#"{"id":7,"name":"move \"x\"","reads":["Body"],"writes":["Health"]}"#,
                r#"],"engine_revision":1}"#
            )
        );
    }

    #[test]
    fn public_and_game_components_in_the_description() {
        let mut m = module();
        m.public("Health");
        m.game_component("Pos", &[("pos", FieldType::F32s(3))]);
        m.system(0, "s", &["game:Pos"], &["game:Pos"], |_, _| {});
        let json = m.description_json();
        assert!(json.contains(r#""default":{"hp":10.0,"max":10.0},"public":true}"#));
        assert!(json.contains(
            r#"{"name":"game:Pos","fields":[{"name":"pos","type":"f32x3"}],"default":{}}"#
        ));
        assert!(json.contains(r#""reads":["game:Pos"]"#));
    }

    #[test]
    #[should_panic(expected = "inte deklarerad")]
    fn public_on_an_unknown_component_panics() {
        ModuleBuilder::new().public("Nope");
    }

    #[test]
    fn rows_parse_and_typed_getters() {
        let mut m = module();
        m.system(1, "s", &["Health", "Body"], &[], |_, rows| {
            assert_eq!(rows.len(), 2);
            let hp = rows.field("Health", "hp");
            let pos = rows.field("Body", "pos");
            let layer = rows.field("Body", "layer");
            let alive = rows.field("Body", "alive");
            let n = rows.field("Body", "n");
            assert_eq!(rows.entity(0), 42);
            assert_eq!(rows.entity(1), 43);
            assert_eq!(rows.get_f32(1, hp), 7.5);
            assert_eq!(rows.get_f32_at(0, pos, 1), 2.0);
            assert_eq!(rows.get_f32s::<2>(1, pos), [3.0, 4.0]);
            assert_eq!(rows.get_u32(0, layer), 9);
            assert!(rows.get_bool(0, alive));
            assert!(!rows.get_bool(1, alive));
            assert_eq!(rows.get_i32(1, n), -5);
        });
        let mut input = Vec::new();
        input.extend(le(2));
        for (e, hp, p, layer, alive, n) in [
            (42u32, 1.0f32, [1.0f32, 2.0], 9u32, 1u32, 0i32),
            (43, 7.5, [3.0, 4.0], 0, 0, -5),
        ] {
            input.extend(le(e));
            input.extend(lef(hp));
            input.extend(lef(10.0));
            input.extend(lef(p[0]));
            input.extend(lef(p[1]));
            input.extend(le(layer));
            input.extend(le(alive));
            input.extend((n as u32).to_le_bytes());
        }
        let out = m.run_system(1, 0.0, &input).unwrap();
        // inget ändrat, inga kommandon
        let mut want = input.clone();
        want.extend(le(0));
        assert_eq!(out, want);
    }

    fn transform_row(id: u32, t: [f32; 3]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend(le(id));
        for x in t.iter().chain(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]) {
            v.extend(lef(*x));
        }
        v
    }

    #[test]
    fn engine_transform_column_reads_and_writes() {
        let mut m = module();
        m.system(0, "move", &["Transform"], &["Transform"], |_, rows| {
            let t = rows.field("Transform", "translation");
            let r = rows.field("Transform", "rotation");
            let s = rows.field("Transform", "scale");
            for i in 0..rows.len() {
                let mut v = rows.get_f32s::<3>(i, t);
                v[0] += 1.0;
                rows.set_f32s(i, t, v);
                assert_eq!(rows.get_f32s::<4>(i, r), [0.0, 0.0, 0.0, 1.0]);
                assert_eq!(rows.get_f32s::<3>(i, s), [1.0; 3]);
            }
        });
        let mut input = le(1).to_vec();
        input.extend(transform_row(7, [1.0, 2.0, 3.0]));
        let out = m.run_system(0, 0.0, &input).unwrap();
        let mut want = le(1).to_vec();
        want.extend(transform_row(7, [2.0, 2.0, 3.0]));
        want.extend(le(0));
        assert_eq!(out, want);
        assert!(m.description_json().contains(r#""reads":["Transform"]"#));
        assert!(
            m.description_json()
                .starts_with(r#"{"components":[{"name":"Health""#)
        );
    }

    #[test]
    fn engine_column_comes_after_module_columns_in_reads_order() {
        let mut m = module();
        m.system(0, "s", &["Health"], &["Transform"], |_, rows| {
            let hp = rows.field("Health", "hp");
            let t = rows.field("Transform", "translation");
            assert_eq!(rows.get_f32(0, hp), 4.0);
            assert_eq!(rows.get_f32s::<3>(0, t), [9.0, 8.0, 7.0]);
        });
        let mut input = le(1).to_vec();
        input.extend(le(1));
        input.extend(lef(4.0));
        input.extend(lef(10.0));
        input.extend(&transform_row(0, [9.0, 8.0, 7.0])[4..]);
        m.run_system(0, 0.0, &input).unwrap();
    }

    #[test]
    fn spawn_may_name_engine_components() {
        let mut m = module();
        m.system(0, "s", &[], &[], |_, rows| {
            rows.spawn(&[
                (
                    "Transform",
                    &[("translation", Value::F32s(vec![1.0, 2.0, 3.0]))],
                ),
                (
                    "Sprite",
                    &[("columns", Value::U32(4)), ("flip_x", Value::Bool(true))],
                ),
            ])
            .unwrap();
            assert!(
                rows.spawn(&[("Transform", &[("position", Value::F32(1.0))])])
                    .is_err()
            );
        });
        let out = m.run_system(0, 0.0, &le(0)).unwrap();
        let mut want = [le(0), le(1), le(2), le(2)].concat();
        want.extend(le(0x8000_0000));
        for x in [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] {
            want.extend(lef(x));
        }
        want.extend(le(0x8000_0001));
        for x in [0.0f32; 6] {
            want.extend(lef(x));
        }
        want.extend(le(4)); // columns
        want.extend(le(0));
        want.extend(le(0));
        want.extend(le(1)); // flip_x
        want.extend(le(0));
        assert_eq!(out, want);
    }

    #[test]
    #[should_panic(expected = "reserverat")]
    fn declaring_an_engine_name_panics() {
        ModuleBuilder::new().component("Transform", &[("x", FieldType::F32)], "{}");
    }

    #[test]
    #[should_panic(expected = "saknar fältet")]
    fn unknown_engine_field_panics() {
        let mut m = module();
        m.system(0, "s", &["Transform"], &[], |_, rows| {
            rows.field("Transform", "position");
        });
        let mut input = le(0).to_vec();
        input.truncate(4);
        let _ = m.run_system(0, 0.0, &input);
    }

    #[test]
    fn engine_layouts_match_the_abi_table() {
        let sizes: Vec<(&str, usize)> = ENGINE_COMPONENTS
            .iter()
            .map(|(n, f)| (*n, f.iter().map(|(_, t)| t.size()).sum()))
            .collect();
        assert_eq!(
            sizes,
            [
                ("Transform", 40),
                ("Sprite", 44),
                ("Parent", 4),
                ("Camera", 32),
                ("SpriteTexture", 4),
                ("Collider", 24),
                ("RigidBody", 20),
                ("Ui", 16),
                ("TileLayer", 584)
            ]
        );
    }

    #[test]
    fn a_tile_layer_packs_four_cells_per_word() {
        let fields = tile_layer(3, &[7, 9], &[1, 2, 0, 2, 1, 1]).unwrap();
        assert_eq!(fields[0], ("columns", Value::U32(3)));
        assert_eq!(fields[1], ("rows", Value::U32(2)));
        let Value::U32s(textures) = &fields[2].1 else {
            panic!()
        };
        assert_eq!((textures.len(), &textures[..3]), (16, &[7, 9, 0][..]));
        let Value::U32s(cells) = &fields[3].1 else {
            panic!()
        };
        assert_eq!(
            (cells.len(), &cells[..3]),
            (128, &[0x0200_0201, 0x0101, 0][..])
        );
        // Ryms inte: för många rutor, för många bilder, en halv rad.
        assert!(tile_layer(1, &[1], &[1; 513]).is_none());
        assert!(tile_layer(1, &[1; 17], &[1]).is_none());
        assert!(tile_layer(2, &[1], &[1; 3]).is_none());
    }

    #[test]
    fn set_writes_back_byte_for_byte() {
        let mut m = module();
        m.system(0, "regen", &["Health"], &["Health"], |dt, rows| {
            let hp = rows.field("Health", "hp");
            for r in 0..rows.len() {
                let v = rows.get_f32(r, hp);
                rows.set_f32(r, hp, v + dt);
            }
        });
        let mut input = Vec::new();
        input.extend(le(2));
        input.extend(le(5));
        input.extend(lef(1.0));
        input.extend(lef(10.0));
        input.extend(le(6));
        input.extend(lef(2.0));
        input.extend(lef(10.0));
        let out = m.run_system(0, 0.5, &input).unwrap();
        let mut want = Vec::new();
        want.extend(le(2));
        want.extend(le(5));
        want.extend(lef(1.5));
        want.extend(lef(10.0));
        want.extend(le(6));
        want.extend(lef(2.5));
        want.extend(lef(10.0));
        want.extend(le(0));
        assert_eq!(out, want);
    }

    #[test]
    fn setters_for_every_type() {
        let mut m = module();
        m.system(0, "s", &[], &["Body"], |_, rows| {
            let pos = rows.field("Body", "pos");
            let layer = rows.field("Body", "layer");
            let alive = rows.field("Body", "alive");
            let n = rows.field("Body", "n");
            rows.set_f32s(0, pos, [1.0, -2.0]);
            rows.set_u32(0, layer, 0xdead_beef);
            rows.set_bool(0, alive, true);
            rows.set_i32(0, n, -1);
        });
        let mut input = Vec::new();
        input.extend(le(1));
        input.extend(le(1));
        input.extend([0u8; 20]);
        let out = m.run_system(0, 0.0, &input).unwrap();
        let mut want = Vec::new();
        want.extend(le(1));
        want.extend(le(1));
        want.extend(lef(1.0));
        want.extend(lef(-2.0));
        want.extend(le(0xdead_beef));
        want.extend(le(1));
        want.extend((-1i32 as u32).to_le_bytes());
        want.extend(le(0));
        assert_eq!(out, want);
    }

    #[test]
    fn column_order_is_reads_then_extra_writes() {
        let mut m = module();
        // reads Body, writes Health -> kolumner: Body, Health
        m.system(0, "s", &["Body"], &["Health", "Body"], |_, rows| {
            let hp = rows.field("Health", "hp");
            rows.set_f32(0, hp, 99.0);
        });
        let mut input = Vec::new();
        input.extend(le(1));
        input.extend(le(1));
        input.extend([0u8; 20]); // Body
        input.extend([0u8; 8]); // Health
        let out = m.run_system(0, 0.0, &input).unwrap();
        assert_eq!(&out[4 + 4 + 20..4 + 4 + 24], &lef(99.0));
        assert_eq!(out.len(), input.len() + 4);
    }

    #[test]
    fn commands_serialize_exactly() {
        let mut m = module();
        m.system(0, "s", &["Health"], &[], |_, rows| {
            rows.despawn(5);
            rows.spawn(&[
                ("Health", &[("hp", Value::F32(3.0))]),
                (
                    "Body",
                    &[
                        ("pos", Value::F32s(vec![1.0, 2.0])),
                        ("alive", Value::Bool(true)),
                        ("n", Value::I32(-1)),
                    ],
                ),
            ])
            .unwrap();
            rows.spawn_raw(&[(0, &[1, 2, 3, 4, 5, 6, 7, 8])]);
        });
        let out = m.run_system(0, 0.0, &le(0)).unwrap();
        let mut want = Vec::new();
        want.extend(le(0)); // rows: count 0
        want.extend(le(3)); // command_count
        want.extend(le(1)); // despawn
        want.extend(le(5));
        want.extend(le(2)); // spawn
        want.extend(le(2));
        want.extend(le(0)); // Health
        want.extend(lef(3.0));
        want.extend(lef(0.0));
        want.extend(le(1)); // Body
        want.extend(lef(1.0));
        want.extend(lef(2.0));
        want.extend(le(0)); // layer
        want.extend(le(1)); // alive
        want.extend((-1i32 as u32).to_le_bytes());
        want.extend(le(2)); // raw spawn
        want.extend(le(1));
        want.extend(le(0));
        want.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(out, want);
    }

    #[test]
    fn spawn_errors_queue_nothing() {
        let mut m = module();
        m.system(0, "s", &[], &[], |_, rows| {
            assert!(rows.spawn(&[("Nope", &[])]).is_err());
            assert!(
                rows.spawn(&[("Health", &[("zzz", Value::F32(1.0))])])
                    .is_err()
            );
            assert!(rows.spawn(&[("Health", &[("hp", Value::U32(1))])]).is_err());
            assert!(
                rows.spawn(&[("Body", &[("pos", Value::F32s(vec![1.0]))])])
                    .is_err()
            );
        });
        let out = m.run_system(0, 0.0, &le(0)).unwrap();
        assert_eq!(out, [le(0), le(0)].concat());
    }

    #[test]
    fn run_system_rejects_bad_input() {
        let mut m = module();
        m.system(0, "s", &["Health"], &[], |_, _| {});
        assert!(
            m.run_system(9, 0.0, &le(0))
                .unwrap_err()
                .contains("okänt system")
        );
        assert!(m.run_system(0, 0.0, &[1, 2]).is_err());
        // count 1 men ingen rad
        assert!(m.run_system(0, 0.0, &le(1)).is_err());
        // count som överflödar
        assert!(m.run_system(0, 0.0, &le(u32::MAX)).is_err());
    }

    #[test]
    #[should_panic(expected = "inte u32")]
    fn wrong_type_accessor_panics() {
        let mut m = module();
        m.system(0, "s", &["Health"], &[], |_, rows| {
            let hp = rows.field("Health", "hp");
            rows.get_u32(0, hp);
        });
        let mut input = Vec::new();
        input.extend(le(1));
        input.extend([0u8; 12]);
        let _ = m.run_system(0, 0.0, &input);
    }

    #[test]
    #[should_panic(expected = "okänd komponent")]
    fn system_with_unknown_component_panics() {
        module().system(0, "s", &["Nope"], &[], |_, _| {});
    }

    #[test]
    fn json_escapes_control_chars() {
        let mut s = String::new();
        json_str(&mut s, "a\"b\\c\n\u{1}");
        assert_eq!(s, r#""a\"b\\c\n\u0001""#);
    }

    #[test]
    fn pack_blob_layout() {
        assert_eq!(pack_blob(0x10, 0x20), 0x10_0000_0020);
    }

    #[test]
    fn field_type_names_and_sizes() {
        assert_eq!(FieldType::U32s(16).name(), "u32x16");
        assert_eq!(FieldType::I32s(3).size(), 12);
        assert_eq!(FieldType::Bool.size(), 4);
    }

    // ------------------------------------------------ värdfunktioner (ABI v2)

    #[test]
    fn host_wrappers_are_neutral_on_native_by_default() {
        test_host::reset();
        assert_eq!(time_seconds(), 0.0);
        assert_eq!(delta_seconds(), 0.0);
        assert_eq!(random_u32(), 0);
        assert!(!key_down(Key::Space));
        assert!(!key_pressed(Key::Space));
        assert_eq!(mouse_position(), (0.0, 0.0));
        assert!(!mouse_down(MouseButton::Left));
    }

    #[test]
    fn host_wrappers_read_the_thread_local_test_host() {
        test_host::reset();
        test_host::set(|h| {
            h.time = 3.5;
            h.delta = 0.5;
            h.random = vec![7, 9];
            h.keys_down.push(Key::ArrowLeft);
            h.keys_pressed.push(Key::A);
            h.mouse = (10.0, 20.0);
            h.mouse_buttons.push(MouseButton::Right);
        });
        assert_eq!(time_seconds(), 3.5);
        assert_eq!(delta_seconds(), 0.5);
        assert_eq!((random_u32(), random_u32(), random_u32()), (7, 9, 7));
        assert!(key_down(Key::ArrowLeft) && !key_down(Key::ArrowRight));
        assert!(key_pressed(Key::A) && !key_pressed(Key::ArrowLeft));
        assert_eq!(mouse_position(), (10.0, 20.0));
        assert!(mouse_down(MouseButton::Right) && !mouse_down(MouseButton::Left));
        test_host::reset();
        assert_eq!(time_seconds(), 0.0);
    }

    #[test]
    fn key_codes_match_the_abi_table() {
        assert_eq!(Key::A as u32, 1);
        assert_eq!(Key::Escape as u32, 52);
        assert_eq!(MouseButton::Middle as u32, 2);
    }
}
