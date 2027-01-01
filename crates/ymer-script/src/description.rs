//! `Description` (JSON från `ymer_describe`) och dess validering.

use anyhow::{Context, Result, bail, ensure};
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

use crate::engine_components::{
    ENGINE_COMPONENT_FLAG, engine_component_index, engine_components_for,
};

/// Skalär elementtyp (alla är 4 byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    F32,
    I32,
    U32,
    /// Lagras som `u32` 0/1.
    Bool,
}

impl Scalar {
    fn name(self) -> &'static str {
        match self {
            Scalar::F32 => "f32",
            Scalar::I32 => "i32",
            Scalar::U32 => "u32",
            Scalar::Bool => "bool",
        }
    }
}

/// Fälttyp: skalär eller array av 1..=16 element (`"f32x3"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Scalar(Scalar),
    Array(Scalar, u8),
    /// Ett entitets-id (E-9), 4 byte; 0 är ingen entitet. Värden ommappar det i scener.
    Entity,
}

impl FieldType {
    pub fn size_bytes(self) -> usize {
        match self {
            FieldType::Scalar(_) | FieldType::Entity => 4,
            FieldType::Array(_, n) => 4 * n as usize,
        }
    }

    pub fn parse(s: &str) -> Result<FieldType> {
        let scalar = |t: &str| match t {
            "f32" => Some(Scalar::F32),
            "i32" => Some(Scalar::I32),
            "u32" => Some(Scalar::U32),
            _ => None,
        };
        if s == "bool" {
            return Ok(FieldType::Scalar(Scalar::Bool));
        }
        if s == "entity" {
            return Ok(FieldType::Entity);
        }
        if let Some(sc) = scalar(s) {
            return Ok(FieldType::Scalar(sc));
        }
        if let Some((base, n)) = s.split_once('x')
            && let Some(sc) = scalar(base)
        {
            let n: u8 = n
                .parse()
                .ok()
                .filter(|n| (1..=16).contains(n))
                .with_context(|| format!("ogiltig arraylängd i fälttyp {s:?} (1..=16)"))?;
            return Ok(FieldType::Array(sc, n));
        }
        bail!("okänd fälttyp {s:?}")
    }
}

impl std::fmt::Display for FieldType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FieldType::Scalar(s) => f.write_str(s.name()),
            FieldType::Array(s, n) => write!(f, "{}x{}", s.name(), n),
            FieldType::Entity => f.write_str("entity"),
        }
    }
}

impl<'de> Deserialize<'de> for FieldType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        FieldType::parse(&s).map_err(de::Error::custom)
    }
}

impl Serialize for FieldType {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct FieldDesc {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct ComponentDesc {
    pub name: String,
    pub fields: Vec<FieldDesc>,
    #[serde(default)]
    pub default: serde_json::Value,
    /// Om en modmodul får läsa och skriva komponenten (som `game:<Namn>`). Standard false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub public: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl ComponentDesc {
    /// Bytestorlek: fälten i deklarationsordning utan utfyllnad.
    pub fn size_bytes(&self) -> usize {
        self.fields.iter().map(|f| f.ty.size_bytes()).sum()
    }

    /// Byteoffset och typ för fältet `name`, eller `None` om det inte finns.
    pub fn field_offset(&self, name: &str) -> Option<(usize, FieldType)> {
        let mut at = 0;
        for f in &self.fields {
            if f.name == name {
                return Some((at, f.ty));
            }
            at += f.ty.size_bytes();
        }
        None
    }
}

/// En fråga i ett system (E-6): en radmängd i rows-blobben.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct QueryDesc {
    /// Unikt och icke-tomt i ett system med `queries`; tomt för den gamla formens fråga 0.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub writes: Vec<String>,
    /// Måste finnas på entiteten men skickas inte (E-7), t.ex. markörkomponenter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<String>,
    /// Får inte finnas på entiteten (E-7).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub without: Vec<String>,
    /// Kolumner som får saknas (E-7). Raden får en närvaromask; se `docs/abi.md`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional: Vec<String>,
    /// Systemet hoppas över när den här frågan är tom.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

/// Högsta antal `optional` per fråga (en bit var i närvaromasken).
pub const MAX_OPTIONAL: usize = 32;

impl QueryDesc {
    /// Har raderna en närvaromask (`u32` efter entitets-id:t)?
    pub fn has_mask(&self) -> bool {
        !self.optional.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SystemDesc {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub writes: Vec<String>,
    /// Flera frågor (E-6). Utan den är `reads`/`writes` systemets enda fråga.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queries: Option<Vec<QueryDesc>>,
    /// Körs bara var `every`:e bildruta (1 = varje; 0 räknas som 1).
    #[serde(
        default = "one",
        deserialize_with = "at_least_one",
        skip_serializing_if = "is_one"
    )]
    pub every: u32,
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

fn at_least_one<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(<u32 as serde::Deserialize>::deserialize(d)?.max(1))
}

impl SystemDesc {
    /// Systemets frågor i deklarationsordning. Ett system utan `queries` har en fråga,
    /// med tomt namn, av sina `reads` och `writes`.
    pub fn queries(&self) -> Vec<QueryDesc> {
        match &self.queries {
            Some(qs) => qs.clone(),
            None => vec![QueryDesc {
                name: String::new(),
                reads: self.reads.clone(),
                writes: self.writes.clone(),
                ..Default::default()
            }],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Description {
    #[serde(default)]
    pub components: Vec<ComponentDesc>,
    #[serde(default)]
    pub systems: Vec<SystemDesc>,
    /// E-34: vilka motorlayouter modulen byggdes mot. `0` (saknas): före E-34, då `Camera`
    /// är 24 byte; `1`: `Camera` är 32 byte (`pixels_per_unit`, `scale_mode`). Gästkoden
    /// (`ymer_core::guest`) skriver `1`. Se `docs/abi.md`, "Engine components".
    #[serde(default, skip_serializing_if = "is_zero")]
    pub engine_revision: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Description {
    pub fn from_json(bytes: &[u8]) -> Result<Description> {
        let d: Description =
            serde_json::from_slice(bytes).context("ogiltig Description-JSON från modulen")?;
        d.validate()?;
        Ok(d)
    }

    pub fn component_index(&self, name: &str) -> Option<usize> {
        self.components.iter().position(|c| c.name == name)
    }

    /// Komponent-id för ett namn: modulens index, eller `ENGINE_COMPONENT_FLAG | index`
    /// för en motorkomponent (`Transform`, `Sprite`).
    pub fn component_id(&self, name: &str) -> Option<usize> {
        self.component_index(name)
            .or_else(|| engine_component_index(name).map(|i| (ENGINE_COMPONENT_FLAG as usize) | i))
    }

    /// Schemat för ett komponent-id från [`Description::component_id`].
    pub fn component(&self, id: usize) -> Option<&ComponentDesc> {
        if id & (ENGINE_COMPONENT_FLAG as usize) != 0 {
            engine_components_for(self.engine_revision).get(id & !(ENGINE_COMPONENT_FLAG as usize))
        } else {
            self.components.get(id)
        }
    }

    pub fn system(&self, id: u32) -> Option<&SystemDesc> {
        self.systems.iter().find(|s| s.id == id)
    }

    /// Komponent-id i kolumnordning: `reads`, sedan `writes` som inte redan finns i `reads`.
    /// Ett id är modulens komponentindex eller `ENGINE_COMPONENT_FLAG | motorindex`.
    /// För ett system med `queries` gäller fråga 0.
    pub fn system_columns(&self, sys: &SystemDesc) -> Result<Vec<usize>> {
        let q = sys.queries().into_iter().next().unwrap_or_default();
        self.query_columns(sys, &q)
    }

    /// Bytes per rad (entitets-id + alla kolumner) för ett system (fråga 0).
    pub fn row_size(&self, sys: &SystemDesc) -> Result<usize> {
        let q = sys.queries().into_iter().next().unwrap_or_default();
        self.query_row_size(sys, &q)
    }

    /// Komponent-id i en frågas kolumnordning: `reads`, sedan `writes` och `optional` som
    /// inte redan finns. Ett okänt namn är ett fel som nämner systemet och frågan.
    pub fn query_columns(&self, sys: &SystemDesc, q: &QueryDesc) -> Result<Vec<usize>> {
        let mut cols = Vec::new();
        for name in q.reads.iter().chain(&q.writes).chain(&q.optional) {
            let idx = self.query_component(sys, q, name)?;
            if !cols.contains(&idx) {
                cols.push(idx);
            }
        }
        Ok(cols)
    }

    /// Komponent-id för ett namn i en fråga; ett okänt namn ger ett fel som nämner
    /// systemet och frågan.
    pub fn query_component(&self, sys: &SystemDesc, q: &QueryDesc, name: &str) -> Result<usize> {
        self.component_id(name).with_context(|| {
            if q.name.is_empty() {
                format!("system {:?} nämner okänd komponent {name:?}", sys.name)
            } else {
                format!(
                    "system {:?}, fråga {:?} nämner okänd komponent {name:?}",
                    sys.name, q.name
                )
            }
        })
    }

    /// Bytes per rad i en fråga (entitets-id, närvaromask om den har `optional`, kolumner).
    pub fn query_row_size(&self, sys: &SystemDesc, q: &QueryDesc) -> Result<usize> {
        let mask = if q.has_mask() { 4 } else { 0 };
        Ok(4 + mask
            + self
                .query_columns(sys, q)?
                .iter()
                .map(|&i| self.component(i).map_or(0, ComponentDesc::size_bytes))
                .sum::<usize>())
    }

    pub fn validate(&self) -> Result<()> {
        for (i, c) in self.components.iter().enumerate() {
            if engine_component_index(&c.name).is_some() {
                bail!(
                    "komponentnamnet {:?} är reserverat för en motorkomponent",
                    c.name
                );
            }
            if self.components[..i].iter().any(|o| o.name == c.name) {
                bail!("komponenten {:?} deklareras två gånger", c.name);
            }
            for (j, f) in c.fields.iter().enumerate() {
                if c.fields[..j].iter().any(|o| o.name == f.name) {
                    bail!(
                        "komponenten {:?} har fältet {:?} två gånger",
                        c.name,
                        f.name
                    );
                }
            }
        }
        for (i, s) in self.systems.iter().enumerate() {
            if self.systems[..i].iter().any(|o| o.id == s.id) {
                bail!("system-id {} används två gånger", s.id);
            }
            if let Some(qs) = &s.queries {
                ensure!(
                    s.reads.is_empty() && s.writes.is_empty(),
                    "system {:?} har både reads/writes och queries (välj en av formerna)",
                    s.name
                );
                ensure!(
                    !qs.is_empty(),
                    "system {:?} har en tom queries-lista",
                    s.name
                );
                for (j, q) in qs.iter().enumerate() {
                    ensure!(
                        !q.name.is_empty(),
                        "system {:?}: fråga {j} saknar namn",
                        s.name
                    );
                    ensure!(
                        !qs[..j].iter().any(|o| o.name == q.name),
                        "system {:?} har frågan {:?} två gånger",
                        s.name,
                        q.name
                    );
                }
            }
            for q in s.queries() {
                self.query_columns(s, &q)?;
                let label = format!("system {:?}, fråga {:?}", s.name, q.name);
                for name in q.with.iter().chain(&q.without) {
                    self.query_component(s, &q, name)?;
                }
                for name in &q.without {
                    ensure!(
                        !q.reads.contains(name)
                            && !q.writes.contains(name)
                            && !q.optional.contains(name)
                            && !q.with.contains(name),
                        "{label}: {name:?} står i without och samtidigt bland reads, writes, optional eller with"
                    );
                }
                ensure!(
                    q.optional.len() <= MAX_OPTIONAL,
                    "{label}: högst {MAX_OPTIONAL} optional, fick {}",
                    q.optional.len()
                );
                for (j, name) in q.optional.iter().enumerate() {
                    ensure!(
                        !q.optional[..j].contains(name),
                        "{label}: {name:?} står två gånger i optional"
                    );
                }
            }
        }
        Ok(())
    }
}
