//! UI över modulgränsen: modulen lämnar ett UI-träd som JSON (`ymer_ui`, se `docs/abi.md`),
//! runtimen bygger ett `ymer-ui`-träd av det, ritar det och skickar tillbaka klick.
//!
//! [`parse_ui_tree`] är hela schemat och dess validering. Fel namnger noden och fältet och
//! ger aldrig panik. [`GameUiView`] är den `DocumentView` som fönstret (`DocHost`) ritar;
//! den delar tillstånd med [`crate::game_runtime::GameRuntime`] som bygger trädet varje
//! bildruta och läser klicken nästa gång.
//!
//! E-30: en skärm är en entitet med motorkomponenten [`ymer_core::Ui`]. Dess träd kommer från
//! en `.ui`-fil ([`parse_ui_file`], samma schema i RON, se `docs/ui-format.md`) eller, utan
//! fil, från modulens `ymer_ui`. [`compose_screens`] lägger de synliga skärmarnas toppnoder i
//! en rot, i `layer`-ordning.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Result, anyhow, bail, ensure};
use bevy_ecs::prelude::{Entity, World};
use serde_json::{Map, Value};
use ymer_core::{AssetSource, ConsoleLog, LogLevel, Ui, UiAnchor};
use ymer_ui::prelude::*;
use ymer_ui::style::NineSlice;

use crate::doc::DocumentView;

/// Schemaversionen i fältet `version`.
pub const UI_SCHEMA_VERSION: u64 = 1;
/// Högsta antal noder i ett träd.
pub const MAX_NODES: usize = 2000;
/// Högsta djup (toppnoderna har djup 1).
pub const MAX_DEPTH: usize = 24;
/// Största JSON-blob som tas emot, i byte.
pub const MAX_BYTES: usize = 1 << 20;

/// Namnet på rotnoden runtimen lägger runt modulens toppnoder.
pub const ROOT_ID: &str = "ymer_ui_root";

// ------------------------------------------------------------------ delat tillstånd

#[derive(Default)]
pub(crate) struct UiShared {
    pub document: Option<Document>,
    pub clicks: Vec<String>,
    /// E-13: ändrade textfält `(id, värde)`, ett per id (det senaste), i första ändringens ordning.
    pub changes: Vec<(String, String)>,
    /// Senaste vyn i logiska punkter, om fönstret har gett den.
    pub viewport: Option<[f32; 2]>,
    /// E-30: modulens senaste träd (toppnoderna), tolkat med sin skärms ankare.
    pub module_nodes: Option<Vec<Node>>,
    /// P5: ankaret som `module_nodes` tolkades med, om modulens senaste svar godtogs. Då får
    /// modulen svara `=` (samma träd) i stället för att skicka det igen.
    pub module_anchor: Option<UiAnchor>,
    /// P5: skärmarna som `document` byggdes av; `None` när det måste byggas om.
    pub composed: Option<Vec<(Entity, Ui)>>,
    /// E-35: den andra skärmens storlek i punkter; `None` på en enhet med en skärm.
    pub second_viewport: Option<[f32; 2]>,
    /// E-35: noderna med `screen: 1`, när det finns en andra skärm.
    pub second: Option<Document>,
    /// Räknas upp varje gång `document` och `second` byggs om.
    pub revision: u64,
    /// E-30: tolkade `.ui`-filer per (sökväg, ankare); `None` är en fil som inte gick att
    /// läsa (felet är redan loggat). Läses en gång per körning.
    pub files: HashMap<(String, UiAnchor), Option<Vec<Node>>>,
}

impl UiShared {
    /// E-13: lägger en ändring i kön; samma id två gånger behåller bara det senaste värdet.
    pub(crate) fn push_change(&mut self, id: &str, value: &str) {
        match self.changes.iter_mut().find(|(i, _)| i == id) {
            Some((_, v)) => *v = value.to_string(),
            None => self.changes.push((id.to_string(), value.to_string())),
        }
    }
}

pub(crate) type SharedUi = Arc<Mutex<UiShared>>;

pub(crate) fn lock(shared: &SharedUi) -> MutexGuard<'_, UiShared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// Fönstrets vy över modulens UI. Skapas av `GameRuntime::ui_view`.
#[derive(Clone)]
pub struct GameUiView {
    pub(crate) shared: SharedUi,
}

impl DocumentView for GameUiView {
    fn document(&mut self, _: &mut World) -> Option<Document> {
        lock(&self.shared).document.clone()
    }

    fn handle(&mut self, _: &mut World, events: &Events) {
        if events.clicked.is_empty() && events.texts.is_empty() {
            return;
        }
        let mut shared = lock(&self.shared);
        shared.clicks.extend(events.clicked.iter().cloned());
        for (id, text) in &events.texts {
            shared.push_change(id, text);
        }
    }

    fn viewport(&mut self, viewport: Rect) {
        lock(&self.shared).viewport = Some([viewport.width, viewport.height]);
    }
}

// ------------------------------------------------------------------ schema

/// Standardvärden som gör en knapp, en stapel eller en panel användbar utan stil.
const BUTTON_BG: Color = Color::rgb(0.24, 0.29, 0.40);
const BAR_BG: Color = Color::rgba(0.0, 0.0, 0.0, 0.5);
const BAR_FILL: Color = Color::rgb(0.29, 0.64, 0.87);
const FIELD_BG: Color = Color::rgb(0.11, 0.13, 0.19);

/// Tolkar modulens JSON till ett nodträd: en helskärms-`stack`-panel (`ROOT_ID`) som bär
/// toppnoderna, var och en placerad med sitt `anchor`.
///
/// ```json
/// { "version": 1, "nodes": [ { "kind": "label", "text": "Hej", "anchor": "top_left" } ] }
/// ```
///
/// Varje nod har `kind` (`panel`, `row`, `column`, `label`, `button`, `image`, `bar`,
/// `spacer`, `text_field`) och valfria fält; okända fält är fel. Se `docs/abi.md` för hela listan.
pub fn parse_ui_tree(json: &[u8]) -> Result<Node> {
    parse_ui_tree_anchored(json, Anchor::TopLeft)
}

/// Som [`parse_ui_tree`], men toppnoder utan eget `anchor` får `anchor` (E-30: skärmens).
pub(crate) fn parse_ui_tree_anchored(json: &[u8], anchor: Anchor) -> Result<Node> {
    ensure!(
        json.len() <= MAX_BYTES,
        "UI-trädet är {} byte, gränsen är {MAX_BYTES}",
        json.len()
    );
    let value: Value = serde_json::from_slice(json).map_err(|e| anyhow!("ogiltig JSON: {e}"))?;
    tree_from_value(value, anchor)
}

/// E-30: tolkar en `.ui`-fil. Det är samma schema som `ymer_ui`-trädet (`docs/abi.md`) och
/// samma gränser (1 MiB, [`MAX_NODES`] noder, djup [`MAX_DEPTH`]), skrivet i RON:
///
/// ```ron
/// (version: 1, nodes: [
///     (kind: "label", id: "hp", text: "HP", anchor: "top_left", offset: [8, 8]),
/// ])
/// ```
///
/// Fel namnger noden och fältet, som för modulens träd. Formatet står i `docs/ui-format.md`.
pub fn parse_ui_file(bytes: &[u8]) -> Result<Node> {
    parse_ui_file_anchored(bytes, Anchor::TopLeft)
}

/// Som [`parse_ui_file`], men toppnoder utan eget `anchor` får `anchor` (skärmens, se
/// [`anchor_of`]). Editorn visar scenens skärmar med den.
pub fn parse_ui_file_anchored(bytes: &[u8], anchor: Anchor) -> Result<Node> {
    ensure!(
        bytes.len() <= MAX_BYTES,
        "UI-filen är {} byte, gränsen är {MAX_BYTES}",
        bytes.len()
    );
    let text = std::str::from_utf8(bytes).map_err(|e| anyhow!("UI-filen är inte UTF-8: {e}"))?;
    let value: Value = ron::from_str(text).map_err(|e| anyhow!("ogiltig RON: {e}"))?;
    tree_from_value(value, anchor)
}

/// Rotnoden runtimen lägger runt toppnoderna: en helskärms-`stack` som inte tar klick.
fn root(children: Vec<Node>) -> Node {
    Node::panel()
        .with_id(ROOT_ID)
        .with_style(
            Style::stack()
                .with_size(Size::Fill, Size::Fill)
                .without_hit_test(),
        )
        .with_children(children)
}

fn tree_from_value(value: Value, anchor: Anchor) -> Result<Node> {
    let Value::Object(mut top) = value else {
        bail!("roten måste vara ett objekt med fältet \"nodes\"");
    };
    if let Some(v) = top.remove("version") {
        ensure!(
            v.as_u64() == Some(UI_SCHEMA_VERSION),
            "fältet \"version\": förväntade {UI_SCHEMA_VERSION}, fick {v}"
        );
    }
    let Some(nodes) = top.remove("nodes") else {
        bail!("fältet \"nodes\" saknas");
    };
    if let Some(extra) = top.keys().next() {
        bail!("okänt fält {extra:?} i roten");
    }
    let Value::Array(nodes) = nodes else {
        bail!("fältet \"nodes\" måste vara en lista");
    };
    let mut parser = Parser {
        default_anchor: anchor,
        ..Parser::default()
    };
    let mut children = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        children.push(parser.node(node, &format!("nodes[{i}]"), 1)?);
    }
    Ok(root(children))
}

#[derive(Default)]
struct Parser {
    count: usize,
    ids: HashSet<String>,
    /// Ankaret för toppnoder utan eget (E-30).
    default_anchor: Anchor,
}

const KINDS: &[&str] = &[
    "panel",
    "row",
    "column",
    "label",
    "button",
    "image",
    "bar",
    "spacer",
    "text_field",
];

impl Parser {
    fn node(&mut self, value: &Value, path: &str, depth: usize) -> Result<Node> {
        let Value::Object(map) = value else {
            bail!("{path}: en nod måste vara ett objekt");
        };
        self.count += 1;
        ensure!(self.count <= MAX_NODES, "{path}: fler än {MAX_NODES} noder");
        ensure!(depth <= MAX_DEPTH, "{path}: djupare än {MAX_DEPTH} nivåer");
        let mut f = Fields {
            map: map.clone(),
            path: path.to_string(),
        };

        let kind = match f.take("kind") {
            Some(Value::String(k)) if KINDS.contains(&k.as_str()) => k,
            Some(other) => bail!(
                "{}: fältet \"kind\" ska vara en av {KINDS:?}, fick {other}",
                f.path
            ),
            None => bail!("{}: fältet \"kind\" saknas", f.path),
        };
        let id = match f.take("id") {
            Some(Value::String(s)) => s,
            Some(other) => bail!("{}: fältet \"id\" ska vara en sträng, fick {other}", f.path),
            None => String::new(),
        };
        if !id.is_empty() {
            f.path = format!("{path} ({id:?})");
            ensure!(
                self.ids.insert(id.clone()),
                "{}: id:t används redan",
                f.path
            );
        }

        let mut style = match kind.as_str() {
            "row" => Style::row(),
            "column" | "panel" | "spacer" => Style::column(),
            "button" => Style::default()
                .with_background(BUTTON_BG)
                .with_padding(Edges::new(12.0, 12.0, 6.0, 6.0))
                .with_text_align(TextAlign::Center)
                .with_radius(4.0),
            "bar" => Style::default()
                .with_size(Size::Fixed(120.0), Size::Fixed(10.0))
                .with_background(BAR_BG)
                .with_radius(2.0),
            "text_field" => Style::default()
                .with_background(FIELD_BG)
                .with_padding(Edges::new(6.0, 6.0, 4.0, 4.0))
                .with_radius(3.0),
            _ => Style::default(),
        };
        if depth == 1 {
            style.anchor = self.default_anchor;
        }
        // Etiketter, bilder och staplar tar inte klick som standard (spelet bakom ska nås).
        if matches!(kind.as_str(), "label" | "image" | "bar" | "spacer") {
            style.hit_test = false;
        }

        // Fält som bara gäller vissa nodslag.
        let text = f.take("text");
        let image = f.take("image");
        let value_field = f.take("value");
        let fill = f.take("fill");
        let layout = f.take("layout");
        let children = f.take("children");
        let placeholder = f.take("placeholder");
        let password = f.take("password");
        let only = |present: bool, field: &str, kinds: &[&str], f: &Fields| -> Result<()> {
            ensure!(
                !present || kinds.contains(&kind.as_str()),
                "{}: fältet {field:?} gäller bara för {kinds:?}, inte {kind:?}",
                f.path
            );
            Ok(())
        };
        only(text.is_some(), "text", &["label", "button"], &f)?;
        only(image.is_some(), "image", &["image"], &f)?;
        only(value_field.is_some(), "value", &["bar", "text_field"], &f)?;
        only(placeholder.is_some(), "placeholder", &["text_field"], &f)?;
        only(password.is_some(), "password", &["text_field"], &f)?;
        only(fill.is_some(), "fill", &["bar"], &f)?;
        only(layout.is_some(), "layout", &["panel"], &f)?;
        only(
            children.is_some(),
            "children",
            &["panel", "row", "column"],
            &f,
        )?;

        // Gemensamma stilfält.
        if let Some(v) = f.take("anchor") {
            style.anchor = f.choice(
                "anchor",
                &v,
                &[
                    ("top_left", Anchor::TopLeft),
                    ("top_center", Anchor::TopCenter),
                    ("top_right", Anchor::TopRight),
                    ("center_left", Anchor::CenterLeft),
                    ("center", Anchor::Center),
                    ("center_right", Anchor::CenterRight),
                    ("bottom_left", Anchor::BottomLeft),
                    ("bottom_center", Anchor::BottomCenter),
                    ("bottom_right", Anchor::BottomRight),
                ],
            )?;
        }
        if let Some(v) = f.take("offset") {
            let [x, y] = f.pair("offset", &v)?;
            style.offset = Vec2::new(f.number("offset", &x)?, f.number("offset", &y)?);
        }
        if let Some(v) = f.take("screen") {
            ensure!(
                depth == 1,
                "{}: fältet \"screen\" gäller bara för toppnoder",
                f.path
            );
            style.screen = match v.as_u64() {
                Some(n @ 0..=1) => n as u8,
                _ => bail!("{}: fältet \"screen\" ska vara 0 eller 1, fick {v}", f.path),
            };
        }
        if let Some(v) = f.take("size") {
            let [w, h] = f.pair("size", &v)?;
            style.width = f.size_axis(&w)?;
            style.height = f.size_axis(&h)?;
        }
        if let Some(v) = f.take("padding") {
            style.padding = f.edges("padding", &v)?;
        }
        if let Some(v) = f.take("gap") {
            style.gap = f.non_negative("gap", &v)?;
        }
        if let Some(v) = f.take("color") {
            style.color = f.color("color", &v)?;
        }
        if let Some(v) = f.take("background") {
            style.background = Some(f.color("background", &v)?);
        }
        if let Some(v) = f.take("font_size") {
            let size = f.number("font_size", &v)?;
            ensure!(
                (MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&size),
                "{}: fältet \"font_size\" måste vara mellan {MIN_FONT_SIZE} och {MAX_FONT_SIZE}, fick {size}",
                f.path
            );
            style.font_size = size;
        }
        if let Some(v) = f.take("radius") {
            style.radius = f.non_negative("radius", &v)?;
        }
        if let Some(v) = f.take("text_align") {
            style.text_align = f.choice(
                "text_align",
                &v,
                &[
                    ("start", TextAlign::Start),
                    ("center", TextAlign::Center),
                    ("middle", TextAlign::Middle),
                ],
            )?;
        }
        if let Some(v) = f.take("align") {
            style.align = f.choice(
                "align",
                &v,
                &[
                    ("start", Align::Start),
                    ("center", Align::Center),
                    ("end", Align::End),
                    ("stretch", Align::Stretch),
                ],
            )?;
        }
        if let Some(v) = f.take("justify") {
            style.justify = f.choice(
                "justify",
                &v,
                &[
                    ("start", Justify::Start),
                    ("center", Justify::Center),
                    ("end", Justify::End),
                    ("space_between", Justify::SpaceBetween),
                ],
            )?;
        }
        if let Some(v) = f.take("visible") {
            style.visible = f.boolean("visible", &v)?;
        }
        if let Some(v) = f.take("hit_test") {
            style.hit_test = f.boolean("hit_test", &v)?;
        }
        if let Some(v) = f.take("clip") {
            style.clip = f.boolean("clip", &v)?;
        }
        if let Some(v) = f.take("nine_slice") {
            style.background_image = Some(f.nine_slice(&v)?);
        }
        if let Some(v) = layout {
            style.layout = f.choice(
                "layout",
                &v,
                &[
                    ("column", Layout::Column),
                    ("row", Layout::Row),
                    ("stack", Layout::Stack),
                    ("wrap", Layout::Wrap),
                ],
            )?;
        }

        if let Some(extra) = f.map.keys().next() {
            bail!("{}: okänt fält {extra:?}", f.path);
        }

        let mut node = match kind.as_str() {
            "label" => Node::label(f.string("text", text, "")?),
            "button" => {
                ensure!(!id.is_empty(), "{}: en knapp måste ha ett id", f.path);
                Node::button("", f.string("text", text, "")?)
            }
            "image" => {
                let source = f.string("image", image, "")?;
                ensure!(!source.is_empty(), "{}: fältet \"image\" saknas", f.path);
                Node::image(source)
            }
            "bar" => {
                let v = match value_field {
                    Some(v) => f.number("value", &v)?,
                    None => 0.0,
                };
                let fill = match fill {
                    Some(v) => f.color("fill", &v)?,
                    None => BAR_FILL,
                };
                Node::bar(v.clamp(0.0, 1.0), fill)
            }
            "spacer" => Node::spacer(),
            "text_field" => {
                ensure!(!id.is_empty(), "{}: ett textfält måste ha ett id", f.path);
                let mut node = Node::text_input("", f.string("value", value_field, "")?)
                    .with_placeholder(f.string("placeholder", placeholder, "")?);
                if let Some(v) = password
                    && f.boolean("password", &v)?
                {
                    node = node.secret();
                }
                node
            }
            _ => Node::panel(),
        }
        .with_id(id)
        .with_style(style);

        if let Some(children) = children {
            let Value::Array(list) = children else {
                bail!("{}: fältet \"children\" måste vara en lista", f.path);
            };
            for (i, child) in list.iter().enumerate() {
                node.children.push(self.node(
                    child,
                    &format!("{path}.children[{i}]"),
                    depth + 1,
                )?);
            }
        }
        Ok(node)
    }
}

/// Fälten i ett nodobjekt; det som tas ur kartan är tolkat, resten är okänt.
struct Fields {
    map: Map<String, Value>,
    path: String,
}

/// Största tillåtna belopp för ett tal i modulens UI-träd (förskjutning, storlek, marginal ...).
const MAX_UI_NUMBER: f64 = 1.0e6;
const MIN_FONT_SIZE: f32 = 1.0;
const MAX_FONT_SIZE: f32 = 512.0;

impl Fields {
    fn take(&mut self, name: &str) -> Option<Value> {
        self.map.remove(name)
    }

    fn err(&self, field: &str, msg: impl std::fmt::Display) -> anyhow::Error {
        anyhow!("{}: fältet {field:?} {msg}", self.path)
    }

    fn number(&self, field: &str, v: &Value) -> Result<f32> {
        match v.as_f64() {
            Some(n) if n.is_finite() && n.abs() <= MAX_UI_NUMBER => Ok(n as f32),
            Some(n) if n.is_finite() => {
                Err(self.err(field, format!("ligger utanför ±{MAX_UI_NUMBER}, fick {n}")))
            }
            _ => Err(self.err(field, format!("ska vara ett tal, fick {v}"))),
        }
    }

    fn non_negative(&self, field: &str, v: &Value) -> Result<f32> {
        let n = self.number(field, v)?;
        ensure!(
            n >= 0.0,
            "{}: fältet {field:?} får inte vara negativt, fick {n}",
            self.path
        );
        Ok(n)
    }

    fn boolean(&self, field: &str, v: &Value) -> Result<bool> {
        v.as_bool()
            .ok_or_else(|| self.err(field, format!("ska vara true eller false, fick {v}")))
    }

    fn string(&self, field: &str, v: Option<Value>, default: &str) -> Result<String> {
        match v {
            None => Ok(default.to_string()),
            Some(Value::String(s)) => Ok(s),
            Some(other) => Err(self.err(field, format!("ska vara en sträng, fick {other}"))),
        }
    }

    fn color(&self, field: &str, v: &Value) -> Result<Color> {
        v.as_str().and_then(Color::from_hex).ok_or_else(|| {
            self.err(
                field,
                format!("ska vara en färg som \"#rrggbb\" eller \"#rrggbbaa\", fick {v}"),
            )
        })
    }

    fn choice<T: Copy>(&self, field: &str, v: &Value, options: &[(&str, T)]) -> Result<T> {
        let found = v
            .as_str()
            .and_then(|s| options.iter().find(|(name, _)| *name == s));
        match found {
            Some((_, value)) => Ok(*value),
            None => {
                let names: Vec<&str> = options.iter().map(|(n, _)| *n).collect();
                Err(self.err(field, format!("ska vara en av {names:?}, fick {v}")))
            }
        }
    }

    fn pair(&self, field: &str, v: &Value) -> Result<[Value; 2]> {
        match v.as_array().map(Vec::as_slice) {
            Some([a, b]) => Ok([a.clone(), b.clone()]),
            _ => Err(self.err(
                field,
                format!("ska vara en lista med två element, fick {v}"),
            )),
        }
    }

    /// `"auto"`, `"fill"`, `"50%"` eller ett tal i pixlar.
    fn size_axis(&self, v: &Value) -> Result<Size> {
        match v {
            Value::String(s) if s == "auto" => Ok(Size::Auto),
            Value::String(s) if s == "fill" => Ok(Size::Fill),
            Value::String(s) if s.ends_with('%') => {
                let pct: f32 = s[..s.len() - 1]
                    .trim()
                    .parse()
                    .ok()
                    .filter(|p: &f32| p.is_finite() && (0.0..=100.0).contains(p))
                    .ok_or_else(|| self.err("size", format!("har en ogiltig procentsats {v}")))?;
                Ok(Size::Fraction(pct / 100.0))
            }
            Value::Number(_) => Ok(Size::Fixed(self.non_negative("size", v)?)),
            _ => Err(self.err(
                "size",
                format!("ska vara ett tal, \"auto\", \"fill\" eller \"NN%\", fick {v}"),
            )),
        }
    }

    /// Ett tal (alla sidor), `[horisontellt, vertikalt]` eller `[vänster, upp, höger, ner]`.
    fn edges(&self, field: &str, v: &Value) -> Result<Edges> {
        match v {
            Value::Number(_) => Ok(Edges::all(self.non_negative(field, v)?)),
            Value::Array(a) => {
                let n: Vec<f32> = a
                    .iter()
                    .map(|x| self.non_negative(field, x))
                    .collect::<Result<_>>()?;
                match n.as_slice() {
                    [h, v] => Ok(Edges::new(*h, *h, *v, *v)),
                    [l, t, r, b] => Ok(Edges::new(*l, *r, *t, *b)),
                    _ => Err(self.err(field, "ska ha ett, två eller fyra tal")),
                }
            }
            _ => Err(self.err(field, format!("ska vara ett tal eller en lista, fick {v}"))),
        }
    }

    fn nine_slice(&self, v: &Value) -> Result<NineSlice> {
        let Value::Object(m) = v else {
            return Err(self.err("nine_slice", "ska vara ett objekt"));
        };
        if let Some(extra) = m
            .keys()
            .find(|k| !["image", "size", "border"].contains(&k.as_str()))
        {
            return Err(self.err("nine_slice", format!("har okänt fält {extra:?}")));
        }
        let Some(Value::String(image)) = m.get("image") else {
            return Err(self.err("nine_slice", "saknar \"image\" (ett texturnamn)"));
        };
        let size = m.get("size").ok_or_else(|| {
            self.err("nine_slice", "saknar \"size\" ([bredd, höjd] i bildpixlar)")
        })?;
        let [w, h] = self.pair("nine_slice.size", size)?;
        let (w, h) = (
            self.non_negative("nine_slice.size", &w)?,
            self.non_negative("nine_slice.size", &h)?,
        );
        let border = m
            .get("border")
            .ok_or_else(|| self.err("nine_slice", "saknar \"border\" (kantbredd i bildpixlar)"))?;
        let border = self.non_negative("nine_slice.border", border)?;
        ensure!(
            border * 2.0 <= w.min(h) && w > 0.0 && h > 0.0,
            "{}: fältet \"nine_slice\": border {border} ryms inte i bilden {w}x{h}",
            self.path
        );
        Ok(NineSlice::new(image.clone(), (w, h), border))
    }
}

// ------------------------------------------------------------------ skärmar (E-30)

/// `ymer_core::UiAnchor` som `ymer-ui`:s ankare.
pub fn anchor_of(anchor: UiAnchor) -> Anchor {
    match anchor {
        UiAnchor::TopLeft => Anchor::TopLeft,
        UiAnchor::TopCenter => Anchor::TopCenter,
        UiAnchor::TopRight => Anchor::TopRight,
        UiAnchor::CenterLeft => Anchor::CenterLeft,
        UiAnchor::Center => Anchor::Center,
        UiAnchor::CenterRight => Anchor::CenterRight,
        UiAnchor::BottomLeft => Anchor::BottomLeft,
        UiAnchor::BottomCenter => Anchor::BottomCenter,
        UiAnchor::BottomRight => Anchor::BottomRight,
    }
}

/// Skärmarna i ritordning: `layer`, sedan entiteten.
fn screens(world: &mut World) -> Vec<(Entity, Ui)> {
    let mut q = world.query::<(Entity, &Ui)>();
    let mut out: Vec<(Entity, Ui)> = q.iter(world).map(|(e, ui)| (e, ui.clone())).collect();
    out.sort_by_key(|(e, ui)| (ui.layer, *e));
    out
}

/// Var modulens träd ritas: `None` om det är dolt, annars ankaret för dess toppnoder.
/// Utan skärm utan fil visas det som före E-30 (överst till vänster, ovanpå lager 0). Med
/// sådana skärmar hör det till den första synliga; är alla dolda är trädet dolt.
pub(crate) fn module_screen(world: &mut World) -> Option<UiAnchor> {
    let screens = screens(world);
    let mut fileless = screens
        .iter()
        .filter(|(_, ui)| ui.source.is_empty())
        .peekable();
    if fileless.peek().is_none() {
        return Some(UiAnchor::TopLeft);
    }
    fileless.find(|(_, ui)| ui.visible).map(|(_, ui)| ui.anchor)
}

/// Bygger dokumentet som ritas: de synliga skärmarnas toppnoder i en rot, i ritordning.
/// Modulens träd (`shared.module_nodes`) ligger på den första synliga skärmen utan fil, eller
/// på lager 0 om det inte finns någon skärm utan fil. En fil som inte går att läsa eller tolka
/// loggas en gång i konsolen och hoppas över. Inget att rita ger `None`.
pub(crate) fn compose_screens(world: &mut World, source: &dyn AssetSource, shared: &mut UiShared) {
    let screens = screens(world);
    // P5: samma skärmar och samma träd ger samma dokument (`.ui`-filer läses en gång).
    if shared.composed.as_ref() == Some(&screens) {
        return;
    }
    let has_fileless = screens.iter().any(|(_, ui)| ui.source.is_empty());
    let mut module = shared.module_nodes.clone();
    let mut layers: Vec<(i32, Vec<Node>)> = Vec::new();
    if !has_fileless && let Some(nodes) = module.take() {
        layers.push((0, nodes));
    }
    for (_, ui) in &screens {
        if !ui.visible {
            continue;
        }
        if ui.source.is_empty() {
            if let Some(nodes) = module.take() {
                layers.push((ui.layer, nodes));
            }
            continue;
        }
        let key = (ui.source.clone(), ui.anchor);
        if !shared.files.contains_key(&key) {
            let parsed = source
                .read(&ui.source)
                .map_err(|e| anyhow!("kunde inte läsa: {e}"))
                .and_then(|bytes| parse_ui_file_anchored(&bytes, anchor_of(ui.anchor)));
            let nodes = match parsed {
                Ok(root) => Some(root.children),
                Err(err) => {
                    if let Some(mut console) = world.get_resource_mut::<ConsoleLog>() {
                        console.push(
                            LogLevel::Error,
                            format!("UI-filen {:?}: {err:#}", ui.source),
                            "ui",
                        );
                    }
                    None
                }
            };
            shared.files.insert(key.clone(), nodes);
        }
        if let Some(Some(nodes)) = shared.files.get(&key) {
            layers.push((ui.layer, nodes.clone()));
        }
    }
    // Stabil sortering: modulens implicita lager 0 före skärmar på samma lager som bara
    // finns i världen, annars i ritordning.
    layers.sort_by_key(|(layer, _)| *layer);
    let any = !layers.is_empty();
    let nodes = layers.into_iter().flat_map(|(_, nodes)| nodes);
    shared.revision += 1;
    if shared.second_viewport.is_some() {
        let (second, main): (Vec<Node>, Vec<Node>) = nodes.partition(|n| n.style.screen == 1);
        let document = |nodes: Vec<Node>| (!nodes.is_empty()).then(|| Document::new(root(nodes)));
        shared.document = document(main);
        shared.second = document(second);
    } else {
        shared.document = any.then(|| Document::new(root(nodes.collect())));
        shared.second = None;
    }
    shared.composed = Some(screens);
}
