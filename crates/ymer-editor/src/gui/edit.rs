//! Typed edits of one component field, and the widget description the
//! inspector builds its input fields from. Pure: no state, no UI.
//!
//! Engine components (stored as RON) are edited through their real Rust
//! types, so every edit is validated and written back in the format the
//! scene loader reads. Module components (stored as JSON) are edited by the
//! declared type of the field when the module's schema is loaded (`u32`,
//! `i32`, `f32`, `bool`, and arrays of them, with range checks), and by the
//! shape of their current value when it is not.

use ron::value::RawValue;
use serde_json::Value;
use ymer_core::{EntityName, Quat, Sprite, Transform, Vec2, Vec3};
use ymer_scene::SceneEntity;
use ymer_script::{ComponentDesc, FieldType, Scalar};

/// Which of the entity's two component maps a component lives in.
pub(crate) type Edited = (bool, Box<RawValue>);

/// The declaration of a module component (the game's or a mod's) and what to call
/// its module in error messages (`the game module`, `mod bob-mod`).
pub(crate) type Declared<'a> = Option<(&'a ComponentDesc, String)>;

/// Applies `text` to `field` of `component` on `entity` and returns whether
/// the component is a module one and its new raw value. The entity is not changed.
/// `declared` is the component's declaration when its module is loaded.
pub(crate) fn edited_component(
    entity: &SceneEntity,
    component: &str,
    field: &str,
    text: &str,
    declared: Declared,
) -> Result<Edited, String> {
    if let Some(raw) = entity.components.get(component) {
        return edit_engine(component, raw, field, text).map(|raw| (false, raw));
    }
    if let Some(raw) = entity.dynamic.get(component) {
        return edit_dynamic(component, raw, field, text, declared).map(|raw| (true, raw));
    }
    Err(format!("the entity has no component {component}"))
}

/// `translation.1` becomes (`translation`, Some(1)).
fn split_field(field: &str) -> Result<(&str, Option<usize>), String> {
    match field.split_once('.') {
        None => Ok((field, None)),
        Some((name, index)) => index
            .parse()
            .map(|i| (name, Some(i)))
            .map_err(|_| format!("'{index}' is not an element index in {field}")),
    }
}

fn parse_number(text: &str) -> Result<f64, String> {
    let value: f64 = text
        .trim()
        .parse()
        .map_err(|_| format!("'{}' is not a number", text.trim()))?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("'{}' is not a finite number", text.trim()))
    }
}

/// `1, 2, 3`, `[1 2 3]` or `(1, 2, 3)` as exactly `count` numbers.
fn parse_list(text: &str, count: usize, what: &str) -> Result<Vec<f64>, String> {
    let inner = text
        .trim()
        .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')'));
    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != count {
        return Err(format!(
            "{what} expects {count} numbers, got {}",
            parts.len()
        ));
    }
    parts.into_iter().map(parse_number).collect()
}

/// Replaces element `index`, or all of `current`, by the parsed text.
fn merge<const N: usize>(
    current: [f64; N],
    index: Option<usize>,
    text: &str,
    what: &str,
) -> Result<[f64; N], String> {
    let mut out = current;
    match index {
        Some(i) if i < N => out[i] = parse_number(text)?,
        Some(i) => return Err(format!("{what} has no element {i}")),
        None => out.copy_from_slice(&parse_list(text, N, what)?),
    }
    Ok(out)
}

fn to_raw<T: serde::Serialize>(value: &T) -> Result<Box<RawValue>, String> {
    RawValue::from_rust(value).map_err(|e| format!("cannot write the value: {e}"))
}

fn whole_number(text: &str, what: &str) -> Result<u32, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{what} must be a whole number"))
}

fn edit_engine(
    component: &str,
    raw: &RawValue,
    field: &str,
    text: &str,
) -> Result<Box<RawValue>, String> {
    let bad = |e: ron::error::SpannedError| format!("cannot read {component}: {e}");
    let (name, index) = split_field(field)?;
    let no_field = || format!("{component} has no field {field}");
    match component {
        "Name" => {
            if name != "value" || index.is_some() {
                return Err(no_field());
            }
            to_raw(&EntityName(text.to_string()))
        }
        "Transform" => {
            let mut t: Transform = ron::from_str(raw.get_ron()).map_err(bad)?;
            match name {
                "translation" => {
                    let v = merge(
                        t.translation.to_array().map(f64::from),
                        index,
                        text,
                        "translation",
                    )?;
                    t.translation = Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32);
                }
                "scale" => {
                    let v = merge(t.scale.to_array().map(f64::from), index, text, "scale")?;
                    if v.contains(&0.0) {
                        return Err("scale must not be 0".to_string());
                    }
                    t.scale = Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32);
                }
                "rotation" => {
                    let v = merge(
                        t.rotation.to_array().map(f64::from),
                        index,
                        text,
                        "rotation",
                    )?;
                    let q = Quat::from_xyzw(v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32);
                    if q.length() < 1e-6 {
                        return Err("rotation must not be zero".to_string());
                    }
                    t.rotation = q.normalize();
                }
                "rotation_euler" => {
                    let current = euler_degrees(t.rotation).map(f64::from);
                    let v = merge(current, index, text, "rotation_euler")?;
                    t.rotation = Quat::from_euler(
                        glam::EulerRot::XYZ,
                        (v[0] as f32).to_radians(),
                        (v[1] as f32).to_radians(),
                        (v[2] as f32).to_radians(),
                    );
                }
                _ => return Err(no_field()),
            }
            to_raw(&t)
        }
        "Sprite" => {
            let mut s: Sprite = ron::from_str(raw.get_ron()).map_err(bad)?;
            match name {
                "texture" if index.is_none() => s.texture = text.trim().to_string(),
                "size" => {
                    let v = merge([s.size.x as f64, s.size.y as f64], index, text, "size")?;
                    if v.iter().any(|x| *x < 0.0) {
                        return Err("size must not be negative".to_string());
                    }
                    s.size = Vec2::new(v[0] as f32, v[1] as f32);
                }
                "color" => {
                    let c = s.color;
                    let v = merge(
                        [c.r as f64, c.g as f64, c.b as f64, c.a as f64],
                        index,
                        text,
                        "color",
                    )?;
                    if v.iter().any(|x| *x < 0.0) {
                        return Err("color must not be negative".to_string());
                    }
                    s.color = ymer_core::Color {
                        r: v[0] as f32,
                        g: v[1] as f32,
                        b: v[2] as f32,
                        a: v[3] as f32,
                    };
                }
                "columns" | "rows" if index.is_none() => {
                    let n = whole_number(text, name)?;
                    if n < 1 {
                        return Err(format!("{name} must be at least 1"));
                    }
                    if name == "columns" {
                        s.columns = n
                    } else {
                        s.rows = n
                    }
                }
                "index" if index.is_none() => s.index = whole_number(text, "index")?,
                _ => return Err(no_field()),
            }
            to_raw(&s)
        }
        other => Err(format!("{other} cannot be edited in the editor yet")),
    }
}

/// Euler angles (XYZ order) of `q` in degrees.
pub(crate) fn euler_degrees(q: Quat) -> [f32; 3] {
    let (x, y, z) = q.to_euler(glam::EulerRot::XYZ);
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

fn edit_dynamic(
    component: &str,
    raw: &RawValue,
    field: &str,
    text: &str,
    declared: Declared,
) -> Result<Box<RawValue>, String> {
    let mut root: Value =
        serde_json::from_str(raw.get_ron()).map_err(|e| format!("cannot read {component}: {e}"))?;
    let (name, index) = split_field(field)?;
    let owner = declared.as_ref().map(|(_, owner)| owner.clone());
    let declared = declared
        .map(|(c, _)| c)
        .map(|c| (c, c.fields.iter().find(|f| f.name == name).map(|f| f.ty)));
    if let Some((_, None)) = declared
        && matches!(&root, Value::Object(map) if map.contains_key(name))
    {
        // In the scene but not in the schema: the module changed since the scene was saved.
        return Err(format!(
            "{component} has no field {name} in {}",
            owner.as_deref().unwrap_or("the module")
        ));
    }
    let slot = match &mut root {
        Value::Object(map) => map
            .get_mut(name)
            .ok_or_else(|| format!("{component} has no field {name}"))?,
        other if name == "value" => other,
        _ => return Err(format!("{component} has no field {name}")),
    };
    if let Some((_, Some(ty))) = declared {
        *slot = parse_typed(ty, slot, index, text, field)?;
    } else {
        match index {
            None => *slot = parse_like(slot, text, field)?,
            Some(i) => {
                let items = slot
                    .as_array_mut()
                    .ok_or_else(|| format!("{field} is not a list"))?;
                let item = items
                    .get_mut(i)
                    .ok_or_else(|| format!("{name} has no element {i}"))?;
                *item = parse_like(item, text, field)?;
            }
        }
    }
    let text = serde_json::to_string(&root).map_err(|e| e.to_string())?;
    RawValue::from_ron(&text)
        .map(ToOwned::to_owned)
        .map_err(|e| format!("cannot write the value: {e}"))
}

/// One value of the declared scalar type, range checked.
fn parse_scalar(scalar: Scalar, text: &str) -> Result<Value, String> {
    let t = text.trim();
    match scalar {
        Scalar::F32 => {
            let v = parse_number(t)?;
            if v.abs() > f32::MAX as f64 {
                return Err(format!("'{t}' is out of range for f32"));
            }
            serde_json::Number::from_f64(v)
                .map(Value::Number)
                .ok_or_else(|| format!("'{t}' is not a finite number"))
        }
        Scalar::I32 | Scalar::U32 => {
            let (low, high, kind) = if scalar == Scalar::I32 {
                (i32::MIN as i64, i32::MAX as i64, "i32")
            } else {
                (0, u32::MAX as i64, "u32")
            };
            let v: i64 = t
                .parse()
                .map_err(|_| format!("'{t}' is not a whole number ({kind})"))?;
            if v < low || v > high {
                return Err(format!("'{t}' must be between {low} and {high} ({kind})"));
            }
            Ok(Value::Number(v.into()))
        }
        Scalar::Bool => match t {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            other => Err(format!("'{other}' is not true or false")),
        },
    }
}

/// The new value of a field of the declared type `ty`: the whole field, or
/// element `index` of an array field (`current` is the field's present value).
fn parse_typed(
    ty: FieldType,
    current: &Value,
    index: Option<usize>,
    text: &str,
    field: &str,
) -> Result<Value, String> {
    match (ty, index) {
        // Entitetsreferenser redigeras inte i inspektören än (E-25).
        (FieldType::Entity, _) => Err(format!(
            "{field} is an entity reference and cannot be edited here"
        )),
        (FieldType::Scalar(scalar), None) => parse_scalar(scalar, text),
        (FieldType::Scalar(_), Some(_)) => Err(format!("{field} is not a list")),
        (FieldType::Array(scalar, n), Some(i)) => {
            let n = n as usize;
            if i >= n {
                return Err(format!(
                    "{} has no element {i}",
                    field.split('.').next().unwrap_or(field)
                ));
            }
            let mut items = match current {
                Value::Array(items) if items.len() == n => items.clone(),
                _ => return Err(format!("{field} is not a list of {n}")),
            };
            items[i] = parse_scalar(scalar, text)?;
            Ok(Value::Array(items))
        }
        (FieldType::Array(scalar, n), None) => {
            let inner = text
                .trim()
                .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')'));
            let parts: Vec<&str> = inner
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|p| !p.is_empty())
                .collect();
            if parts.len() != n as usize {
                return Err(format!("{field} expects {n} numbers, got {}", parts.len()));
            }
            parts
                .into_iter()
                .map(|p| parse_scalar(scalar, p))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array)
        }
    }
}

/// Parses `text` into the JSON shape `like` has.
fn parse_like(like: &Value, text: &str, what: &str) -> Result<Value, String> {
    match like {
        Value::Bool(_) => match text.trim() {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            other => Err(format!("'{other}' is not true or false")),
        },
        Value::Number(n) if n.is_f64() => {
            let v = parse_number(text)?;
            serde_json::Number::from_f64(v)
                .map(Value::Number)
                .ok_or_else(|| format!("'{}' is not a finite number", text.trim()))
        }
        Value::Number(_) => {
            let t = text.trim();
            t.parse::<i64>()
                .map(|v| Value::Number(v.into()))
                .map_err(|_| format!("'{t}' is not a whole number"))
        }
        Value::String(_) => Ok(Value::String(text.to_string())),
        Value::Array(items) => {
            let inner = text
                .trim()
                .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')'));
            let parts: Vec<&str> = inner
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|p| !p.is_empty())
                .collect();
            if parts.len() != items.len() {
                return Err(format!(
                    "{what} expects {} numbers, got {}",
                    items.len(),
                    parts.len()
                ));
            }
            items
                .iter()
                .zip(parts)
                .map(|(like, part)| parse_like(like, part, what))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array)
        }
        _ => serde_json::from_str(text)
            .map_err(|e| format!("'{}' is not valid JSON: {e}", text.trim())),
    }
}

// ------------------------------------------------------------- widgets

#[derive(Debug, Clone, PartialEq)]
pub enum EditKind {
    /// A draggable number; `integer` fields are stepped by whole numbers.
    Number {
        value: f64,
        integer: bool,
    },
    Text(String),
    Bool(bool),
}

/// One input widget of the inspector. `path` is the `field` argument for `set_field`.
#[derive(Debug, Clone, PartialEq)]
pub struct EditWidget {
    pub path: String,
    /// A short axis label such as `x`, empty for a lone widget.
    pub label: String,
    pub kind: EditKind,
}

/// One inspector line, with input widgets where the field is editable.
#[derive(Debug, Clone, PartialEq)]
pub enum InspectorItem {
    Component {
        name: String,
        dynamic: bool,
    },
    /// An editable field: one widget per element.
    Field {
        name: String,
        widgets: Vec<EditWidget>,
    },
    /// A field shown as text only.
    Static {
        name: String,
        value: String,
    },
}

fn number(path: String, label: &str, value: f64, integer: bool) -> EditWidget {
    EditWidget {
        path,
        label: label.to_string(),
        kind: EditKind::Number { value, integer },
    }
}

fn numbers(name: &str, labels: &[&str], values: &[f64]) -> InspectorItem {
    InspectorItem::Field {
        name: name.to_string(),
        widgets: labels
            .iter()
            .zip(values)
            .enumerate()
            .map(|(i, (l, v))| number(format!("{name}.{i}"), l, *v, false))
            .collect(),
    }
}

/// The widgets of one engine component, or `None` when it is read-only.
pub(crate) fn engine_items(component: &str, raw: &RawValue) -> Option<Vec<InspectorItem>> {
    match component {
        "Name" => {
            let name: EntityName = ron::from_str(raw.get_ron()).ok()?;
            Some(vec![InspectorItem::Field {
                name: "value".into(),
                widgets: vec![EditWidget {
                    path: "value".into(),
                    label: String::new(),
                    kind: EditKind::Text(name.0),
                }],
            }])
        }
        "Transform" => {
            let t: Transform = ron::from_str(raw.get_ron()).ok()?;
            let rot = euler_degrees(t.rotation).map(f64::from);
            let mut rotation = numbers("rotation_euler", &["x", "y", "z"], &rot);
            if let InspectorItem::Field { name, .. } = &mut rotation {
                *name = "rotation".into();
            }
            Some(vec![
                numbers(
                    "translation",
                    &["x", "y", "z"],
                    &t.translation.to_array().map(f64::from),
                ),
                rotation,
                numbers(
                    "scale",
                    &["x", "y", "z"],
                    &t.scale.to_array().map(f64::from),
                ),
            ])
        }
        "Sprite" => {
            let s: Sprite = ron::from_str(raw.get_ron()).ok()?;
            let c = s.color;
            let whole = |name: &str, v: u32| InspectorItem::Field {
                name: name.into(),
                widgets: vec![number(name.into(), "", v as f64, true)],
            };
            Some(vec![
                InspectorItem::Field {
                    name: "texture".into(),
                    widgets: vec![EditWidget {
                        path: "texture".into(),
                        label: String::new(),
                        kind: EditKind::Text(s.texture.clone()),
                    }],
                },
                numbers("size", &["w", "h"], &[s.size.x as f64, s.size.y as f64]),
                numbers(
                    "color",
                    &["r", "g", "b", "a"],
                    &[c.r as f64, c.g as f64, c.b as f64, c.a as f64],
                ),
                whole("columns", s.columns),
                whole("rows", s.rows),
                whole("index", s.index),
            ])
        }
        _ => None,
    }
}

/// The widgets of one module component, built from the shape of its JSON value.
pub(crate) fn dynamic_items(raw: &RawValue) -> Vec<InspectorItem> {
    let Ok(value) = serde_json::from_str::<Value>(raw.get_ron()) else {
        return vec![InspectorItem::Static {
            name: "value".into(),
            value: raw.get_ron().trim().into(),
        }];
    };
    let entries: Vec<(String, Value)> = match value {
        Value::Object(map) => map.into_iter().collect(),
        other => vec![("value".to_string(), other)],
    };
    entries
        .into_iter()
        .map(|(name, v)| dynamic_item(name, &v))
        .collect()
}

fn dynamic_item(name: String, value: &Value) -> InspectorItem {
    const AXES: [&str; 4] = ["x", "y", "z", "w"];
    let single = |kind| InspectorItem::Field {
        name: name.clone(),
        widgets: vec![EditWidget {
            path: name.clone(),
            label: String::new(),
            kind,
        }],
    };
    match value {
        Value::Number(n) => single(EditKind::Number {
            value: n.as_f64().unwrap_or(0.0),
            integer: !n.is_f64(),
        }),
        Value::Bool(b) => single(EditKind::Bool(*b)),
        Value::String(s) => single(EditKind::Text(s.clone())),
        Value::Array(items)
            if !items.is_empty() && items.len() <= 16 && items.iter().all(Value::is_number) =>
        {
            InspectorItem::Field {
                name: name.clone(),
                widgets: items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        number(
                            format!("{name}.{i}"),
                            // A longer list is no vector: its elements are numbered.
                            &if items.len() > AXES.len() {
                                i.to_string()
                            } else {
                                AXES[i].to_string()
                            },
                            v.as_f64().unwrap_or(0.0),
                            !v.is_f64(),
                        )
                    })
                    .collect(),
            }
        }
        other => single(EditKind::Text(other.to_string())),
    }
}
