//! Komponenttyper som inte finns vid kompilering: en spelmodul beskriver dem
//! vid start (namn, fält, standardvärde) och registret lagrar dem som typad
//! data enligt schemat. Se `docs/abi.md`, `Description`.
//!
//! Bevy tillåter bara en komponent av varje Rust-typ per entitet, så alla
//! dynamiska komponenter på en entitet bor i en enda ECS-komponent,
//! [`DynamicComponent`], som är en karta från komponentnamn till fältvärden.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

use anyhow::{anyhow, bail, Context as _};
use bevy_ecs::prelude::*;
use serde::ser::{SerializeMap, Serializer};
use serde::Serialize;
use serde_json::Value;

/// Största arraylängd i ABI:t (`f32x16`).
pub const MAX_ARRAY_LEN: u8 = 16;

// ------------------------------------------------------------- schema

/// Fälttyperna från ABI:t.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    F32,
    I32,
    U32,
    Bool,
    F32s(u8),
    I32s(u8),
    U32s(u8),
}

impl FieldType {
    /// Tolkar ABI:ts typsträng: `"f32"`, `"bool"`, `"i32x2"` ...
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let simple = match text {
            "f32" => Some(Self::F32),
            "i32" => Some(Self::I32),
            "u32" => Some(Self::U32),
            "bool" => Some(Self::Bool),
            _ => None,
        };
        if let Some(simple) = simple {
            return Ok(simple);
        }
        let (base, count) = text
            .split_once('x')
            .ok_or_else(|| anyhow!("unknown field type '{text}'"))?;
        let count: u8 = count
            .parse()
            .map_err(|_| anyhow!("unknown field type '{text}'"))?;
        if count == 0 || count > MAX_ARRAY_LEN {
            bail!("array length in '{text}' must be 1..={MAX_ARRAY_LEN}");
        }
        match base {
            "f32" => Ok(Self::F32s(count)),
            "i32" => Ok(Self::I32s(count)),
            "u32" => Ok(Self::U32s(count)),
            _ => bail!("unknown field type '{text}'"),
        }
    }

    /// Typsträngen som i ABI:t.
    pub fn name(&self) -> String {
        match self {
            Self::F32 => "f32".into(),
            Self::I32 => "i32".into(),
            Self::U32 => "u32".into(),
            Self::Bool => "bool".into(),
            Self::F32s(n) => format!("f32x{n}"),
            Self::I32s(n) => format!("i32x{n}"),
            Self::U32s(n) => format!("u32x{n}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicField {
    pub name: String,
    pub ty: FieldType,
}

/// Fälten i deklarationsordning (samma ordning som binärlayouten i ABI:t).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DynamicSchema {
    pub fields: Vec<DynamicField>,
}

impl DynamicSchema {
    pub fn new(fields: Vec<DynamicField>) -> Self {
        Self { fields }
    }

    /// Från JSON-arrayen `fields` i en `Description`:
    /// `[{ "name": "hp", "type": "f32" }, ...]`.
    pub fn from_json(fields: &Value) -> anyhow::Result<Self> {
        let list = fields
            .as_array()
            .ok_or_else(|| anyhow!("'fields' must be an array"))?;
        let mut out: Vec<DynamicField> = Vec::new();
        for item in list {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("field is missing a string 'name'"))?;
            let ty = item
                .get("type")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("field '{name}' is missing a string 'type'"))?;
            let ty = FieldType::parse(ty).with_context(|| format!("field '{name}'"))?;
            if out.iter().any(|f| f.name == name) {
                bail!("duplicate field '{name}'");
            }
            out.push(DynamicField {
                name: name.to_string(),
                ty,
            });
        }
        Ok(Self { fields: out })
    }

    fn field(&self, name: &str) -> Option<&DynamicField> {
        self.fields.iter().find(|f| f.name == name)
    }
}

// ------------------------------------------------------------- värden

#[derive(Debug, Clone, PartialEq)]
pub enum DynamicValue {
    F32(f32),
    I32(i32),
    U32(u32),
    Bool(bool),
    F32s(Vec<f32>),
    I32s(Vec<i32>),
    U32s(Vec<u32>),
}

impl Serialize for DynamicValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::F32(v) => s.serialize_f32(*v),
            Self::I32(v) => s.serialize_i32(*v),
            Self::U32(v) => s.serialize_u32(*v),
            Self::Bool(v) => s.serialize_bool(*v),
            Self::F32s(v) => v.serialize(s),
            Self::I32s(v) => v.serialize(s),
            Self::U32s(v) => v.serialize(s),
        }
    }
}

/// Fältvärdena för en dynamisk komponent, nycklade på fältnamn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DynamicFields(BTreeMap<String, DynamicValue>);

impl DynamicFields {
    pub fn get(&self, field: &str) -> Option<&DynamicValue> {
        self.0.get(field)
    }

    pub fn set(&mut self, field: &str, value: DynamicValue) {
        self.0.insert(field.to_string(), value);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &DynamicValue)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }
}

/// ECS-komponenten: alla dynamiska komponenter på en entitet, per namn.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub struct DynamicComponent {
    components: BTreeMap<String, DynamicFields>,
}

impl DynamicComponent {
    pub fn get(&self, name: &str) -> Option<&DynamicFields> {
        self.components.get(name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut DynamicFields> {
        self.components.get_mut(name)
    }

    pub fn insert(&mut self, name: &str, fields: DynamicFields) {
        self.components.insert(name.to_string(), fields);
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.components.keys().map(String::as_str)
    }
}

// ------------------------------------------------------------- typen

/// Den registrerade typen. Läcks medvetet (`&'static`) så att `ComponentType`
/// förblir `Copy`; moduler registrerar en gång vid laddning.
#[derive(Debug)]
pub(crate) struct DynamicType {
    pub(crate) name: &'static str,
    schema: DynamicSchema,
    default: DynamicFields,
}

fn intern(name: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = names.get(name) {
        return existing;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(name.to_string(), leaked);
    leaked
}

fn describe(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 40 {
        format!("{}...", &text[..text.floor_char_boundary(40)])
    } else {
        text
    }
}

fn convert_scalar(ty: FieldType, value: &Value) -> Option<DynamicValue> {
    match ty {
        FieldType::F32 | FieldType::F32s(_) => {
            let v = value.as_f64()? as f32;
            v.is_finite().then_some(DynamicValue::F32(v))
        }
        FieldType::I32 | FieldType::I32s(_) => {
            Some(DynamicValue::I32(i32::try_from(value.as_i64()?).ok()?))
        }
        FieldType::U32 | FieldType::U32s(_) => {
            Some(DynamicValue::U32(u32::try_from(value.as_u64()?).ok()?))
        }
        FieldType::Bool => Some(DynamicValue::Bool(value.as_bool()?)),
    }
}

fn convert(ty: FieldType, value: &Value) -> Option<DynamicValue> {
    let count = match ty {
        FieldType::F32s(n) | FieldType::I32s(n) | FieldType::U32s(n) => n as usize,
        _ => return convert_scalar(ty, value),
    };
    let items = value.as_array().filter(|a| a.len() == count)?;
    let scalars: Vec<DynamicValue> = items
        .iter()
        .map(|item| convert_scalar(ty, item))
        .collect::<Option<_>>()?;
    Some(match ty {
        FieldType::F32s(_) => DynamicValue::F32s(
            scalars
                .into_iter()
                .map(|v| if let DynamicValue::F32(x) = v { x } else { 0.0 })
                .collect(),
        ),
        FieldType::I32s(_) => DynamicValue::I32s(
            scalars
                .into_iter()
                .map(|v| if let DynamicValue::I32(x) = v { x } else { 0 })
                .collect(),
        ),
        _ => DynamicValue::U32s(
            scalars
                .into_iter()
                .map(|v| if let DynamicValue::U32(x) = v { x } else { 0 })
                .collect(),
        ),
    })
}

impl DynamicType {
    pub(crate) fn new(
        name: &str,
        schema: DynamicSchema,
        default: &Value,
    ) -> anyhow::Result<Self> {
        let mut this = Self {
            name: intern(name),
            schema,
            default: DynamicFields::default(),
        };
        // Ett saknat, null eller delvis `default` fylls ut med nollor per fälttyp.
        let zeros = this.zeros();
        let empty = Value::Object(Default::default());
        let given = if default.is_null() { &empty } else { default };
        this.default = this
            .parse(given, Some(&zeros))
            .context("invalid default value")?;
        Ok(this)
    }

    /// Nollvärde för varje fält i schemat.
    fn zeros(&self) -> DynamicFields {
        let mut out = DynamicFields::default();
        for field in &self.schema.fields {
            let zero = match field.ty {
                FieldType::F32 => DynamicValue::F32(0.0),
                FieldType::I32 => DynamicValue::I32(0),
                FieldType::U32 => DynamicValue::U32(0),
                FieldType::Bool => DynamicValue::Bool(false),
                FieldType::F32s(n) => DynamicValue::F32s(vec![0.0; n as usize]),
                FieldType::I32s(n) => DynamicValue::I32s(vec![0; n as usize]),
                FieldType::U32s(n) => DynamicValue::U32s(vec![0; n as usize]),
            };
            out.0.insert(field.name.clone(), zero);
        }
        out
    }

    /// Validerar JSON mot schemat. Saknade fält tas från `base`; utan `base`
    /// måste alla fält finnas.
    fn parse(&self, value: &Value, base: Option<&DynamicFields>) -> anyhow::Result<DynamicFields> {
        let name = self.name;
        let object = value
            .as_object()
            .ok_or_else(|| anyhow!("component '{name}': expected a map of fields"))?;
        for key in object.keys() {
            if self.schema.field(key).is_none() {
                bail!("component '{name}': unknown field '{key}'");
            }
        }
        let mut out = DynamicFields::default();
        for field in &self.schema.fields {
            match object.get(&field.name) {
                Some(raw) => {
                    let converted = convert(field.ty, raw).ok_or_else(|| {
                        anyhow!(
                            "component '{name}': field '{}' expected {}, got {}",
                            field.name,
                            field.ty.name(),
                            describe(raw)
                        )
                    })?;
                    out.0.insert(field.name.clone(), converted);
                }
                None => {
                    let fallback = base
                        .and_then(|b| b.get(&field.name))
                        .ok_or_else(|| {
                            anyhow!("component '{name}': missing field '{}'", field.name)
                        })?;
                    out.0.insert(field.name.clone(), fallback.clone());
                }
            }
        }
        Ok(out)
    }

    /// Fält i schemaordning som serialiserbar karta.
    fn view<'a>(&'a self, fields: &'a DynamicFields) -> View<'a> {
        View { ty: self, fields }
    }

    pub(crate) fn read(
        &self,
        world: &World,
        entity: Entity,
    ) -> Option<Box<ron::value::RawValue>> {
        let fields = world.get::<DynamicComponent>(entity)?.get(self.name)?;
        ron::value::RawValue::from_rust(&self.view(fields)).ok()
    }

    pub(crate) fn read_json(&self, world: &World, entity: Entity) -> Option<Value> {
        let fields = world.get::<DynamicComponent>(entity)?.get(self.name)?;
        serde_json::to_value(self.view(fields)).ok()
    }

    pub(crate) fn write(
        &self,
        world: &mut World,
        entity: Entity,
        raw: &ron::value::RawValue,
    ) -> anyhow::Result<()> {
        let value: Value = raw
            .into_rust()
            .map_err(|err| anyhow!("component '{}': {err}", self.name))?;
        self.write_json(world, entity, value)
    }

    pub(crate) fn write_json(
        &self,
        world: &mut World,
        entity: Entity,
        value: Value,
    ) -> anyhow::Result<()> {
        let fields = self.parse(&value, Some(&self.default))?;
        self.store(world, entity, fields);
        Ok(())
    }

    pub(crate) fn insert_default(&self, world: &mut World, entity: Entity) {
        self.store(world, entity, self.default.clone());
    }

    fn store(&self, world: &mut World, entity: Entity, fields: DynamicFields) {
        let mut entity = world.entity_mut(entity);
        if let Some(mut existing) = entity.get_mut::<DynamicComponent>() {
            existing.insert(self.name, fields);
        } else {
            let mut component = DynamicComponent::default();
            component.insert(self.name, fields);
            entity.insert(component);
        }
    }

    pub(crate) fn remove(&self, world: &mut World, entity: Entity) {
        let mut entity = world.entity_mut(entity);
        let Some(mut existing) = entity.get_mut::<DynamicComponent>() else {
            return;
        };
        existing.components.remove(self.name);
        if existing.components.is_empty() {
            entity.remove::<DynamicComponent>();
        }
    }
}

struct View<'a> {
    ty: &'a DynamicType,
    fields: &'a DynamicFields,
}

impl Serialize for View<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.ty.schema.fields.len()))?;
        for field in &self.ty.schema.fields {
            if let Some(value) = self.fields.get(&field.name) {
                map.serialize_entry(&field.name, value)?;
            }
        }
        map.end()
    }
}
