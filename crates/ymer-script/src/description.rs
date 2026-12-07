//! `Description` (JSON från `ymer_describe`) och dess validering.

use anyhow::{Context, Result, bail};
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

use crate::engine_components::{ENGINE_COMPONENT_FLAG, engine_component_index, engine_components};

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
}

impl FieldType {
    pub fn size_bytes(self) -> usize {
        match self {
            FieldType::Scalar(_) => 4,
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

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SystemDesc {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub writes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Description {
    #[serde(default)]
    pub components: Vec<ComponentDesc>,
    #[serde(default)]
    pub systems: Vec<SystemDesc>,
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
            engine_components().get(id & !(ENGINE_COMPONENT_FLAG as usize))
        } else {
            self.components.get(id)
        }
    }

    pub fn system(&self, id: u32) -> Option<&SystemDesc> {
        self.systems.iter().find(|s| s.id == id)
    }

    /// Komponent-id i kolumnordning: `reads`, sedan `writes` som inte redan finns i `reads`.
    /// Ett id är modulens komponentindex eller `ENGINE_COMPONENT_FLAG | motorindex`.
    pub fn system_columns(&self, sys: &SystemDesc) -> Result<Vec<usize>> {
        let mut cols = Vec::new();
        for name in sys.reads.iter().chain(sys.writes.iter()) {
            let idx = self.component_id(name).with_context(|| {
                format!("system {:?} nämner okänd komponent {name:?}", sys.name)
            })?;
            if !cols.contains(&idx) {
                cols.push(idx);
            }
        }
        Ok(cols)
    }

    /// Bytes per rad (entitets-id + alla kolumner) för ett system.
    pub fn row_size(&self, sys: &SystemDesc) -> Result<usize> {
        Ok(4 + self
            .system_columns(sys)?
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
            self.system_columns(s)?;
        }
        Ok(())
    }
}
