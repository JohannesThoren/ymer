//! UI från en modul (se "UI export" i `docs/abi.md`): en byggare som skriver trädets JSON,
//! och [`UiCtx`] med det modulen får veta inför varje bildruta (klick, vyns storlek).
//!
//! ```ignore
//! ymer_core::declare_module!(init, ui);
//!
//! fn init(m: &mut ModuleBuilder) {
//!     m.ui(|ctx: &mut UiCtx| {
//!         if ctx.clicked("reset") { /* ... */ }
//!         Ui::new()
//!             .node(UiNode::label("Hej").anchor(Anchor::TopLeft).offset(8.0, 6.0))
//!             .node(UiNode::panel()
//!                 .anchor(Anchor::BottomRight).padding(8.0).gap(4.0)
//!                 .child(UiNode::button("reset", "Reset").size(Size::Px(120.0), Size::Px(32.0)))
//!                 .child(UiNode::bar(0.5)))
//!     });
//! }
//! ```
//!
//! Inget här anropar värden, så allt går att testa på native.

use super::json_str;

/// Var en nod hänger i en förälder med layouten `stack` (toppnivån är alltid en).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Anchor {
    fn name(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top_left",
            Anchor::TopCenter => "top_center",
            Anchor::TopRight => "top_right",
            Anchor::CenterLeft => "center_left",
            Anchor::Center => "center",
            Anchor::CenterRight => "center_right",
            Anchor::BottomLeft => "bottom_left",
            Anchor::BottomCenter => "bottom_center",
            Anchor::BottomRight => "bottom_right",
        }
    }
}

/// Storlek längs en axel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    /// Så stor som innehållet.
    Auto,
    /// Ta resten av platsen.
    Fill,
    /// Pixlar (logiska punkter).
    Px(f32),
    /// Procent av förälderns inneryta, 0 till 100.
    Percent(f32),
}

/// Hur barnen läggs ut (`panel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Column,
    Row,
    /// Barnen hänger i hörn och kanter med sina `anchor`.
    Stack,
    Wrap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    Center,
    /// Vänster men mitt i höjdled.
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
}

/// En nod i trädet. Byggs med kedjade anrop; fält som inte sätts får runtimens standardvärden.
#[derive(Clone, Debug, PartialEq)]
pub struct UiNode {
    kind: &'static str,
    /// Färdiga `"fält":värde`-par i JSON.
    fields: Vec<(&'static str, String)>,
    children: Vec<UiNode>,
    /// Färdig JSON för hela noden (se [`UiNode::prebuilt`]); då skrivs bara den.
    ready: Option<UiFragment>,
}

/// En nod med barn som färdig JSON, billig att klona. Skapas med [`UiNode::to_fragment`] och
/// läggs in i ett träd med [`UiNode::prebuilt`]; [`UiMemo`] sköter båda.
#[derive(Clone, Debug, PartialEq)]
pub struct UiFragment(std::rc::Rc<str>);

/// Minns en färdigbyggd nod så länge dess indata är desamma (P5). `ymer_ui` körs varje bildruta;
/// en del av UI:t som är en ren funktion av `key` behöver bara byggas när `key` ändrats:
///
/// ```ignore
/// let node = memo.node(&view.gold, |gold| UiNode::label(&gold.to_string()));
/// ```
///
/// Nyckeln måste täcka allt som `build` läser, annars visas gammal data.
#[derive(Clone, Debug)]
pub struct UiMemo<K> {
    last: Option<(K, UiFragment)>,
}

impl<K> Default for UiMemo<K> {
    fn default() -> Self {
        UiMemo { last: None }
    }
}

impl<K: Clone + PartialEq> UiMemo<K> {
    /// Noden för `key`: den minnade om nyckeln är densamma som sist, annars `build(key)`.
    pub fn node(&mut self, key: &K, build: impl FnOnce(&K) -> UiNode) -> UiNode {
        match &self.last {
            Some((k, ready)) if k == key => UiNode::prebuilt(ready),
            _ => {
                let ready = build(key).to_fragment();
                let node = UiNode::prebuilt(&ready);
                self.last = Some((key.clone(), ready));
                node
            }
        }
    }
}

impl<K> UiMemo<K> {
    /// Som [`UiMemo::node`], men utan att bygga nyckeln när den inte ändrats: `same` jämför den
    /// minnade nyckeln direkt mot indatat (inga kloner), och bara vid en ändring byggs den nya
    /// nyckeln med `key` och noden med `build`.
    pub fn node_with(
        &mut self,
        same: impl FnOnce(&K) -> bool,
        key: impl FnOnce() -> K,
        build: impl FnOnce(&K) -> UiNode,
    ) -> UiNode {
        if let Some((k, ready)) = &self.last
            && same(k)
        {
            return UiNode::prebuilt(ready);
        }
        let key = key();
        let ready = build(&key).to_fragment();
        let node = UiNode::prebuilt(&ready);
        self.last = Some((key, ready));
        node
    }
}

fn num(v: f32) -> String {
    let mut o = String::new();
    write_num(&mut o, v);
    o
}

/// Skriver `v` som JSON-tal, exakt som `Display` (`format!("{v}")`) gör, men heltal under 2^24
/// utan formatmaskineriet: i en wasm-tolk (3DS) kostar `format!` för ett flyttal tusentals
/// instruktioner, och nästan alla tal i ett UI-träd är heltal. JSON har inga NaN eller
/// oändligheter; de blir 0.
fn write_num(o: &mut String, v: f32) {
    if !v.is_finite() {
        o.push('0');
        return;
    }
    // Under 2^24 är varje heltal exakt, och `Display` skriver det kortaste som läses tillbaka
    // till samma värde, alltså just heltalets siffror (och "-0" för negativ nolla).
    if v.abs() < 16_777_216.0 && v == v.trunc() {
        if v.is_sign_negative() {
            o.push('-');
        }
        let mut n = v.abs() as u32;
        let mut digits = [0u8; 10];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        for &d in &digits[i..] {
            o.push(d as char);
        }
        return;
    }
    use core::fmt::Write as _;
    let _ = write!(o, "{v}");
}

/// `[a,b]` med två tal.
fn pair(a: f32, b: f32) -> String {
    let mut o = String::with_capacity(12);
    o.push('[');
    write_num(&mut o, a);
    o.push(',');
    write_num(&mut o, b);
    o.push(']');
    o
}

fn quoted(s: &str) -> String {
    let mut o = String::new();
    json_str(&mut o, s);
    o
}

impl UiNode {
    fn new(kind: &'static str) -> Self {
        UiNode {
            kind,
            fields: Vec::new(),
            children: Vec::new(),
            ready: None,
        }
    }

    /// Noden med barn som färdig JSON.
    pub fn to_fragment(&self) -> UiFragment {
        let mut o = String::new();
        self.write(&mut o);
        UiFragment(o.into())
    }

    /// En nod ur färdig JSON. Den är klar: fält och barn som sätts efteråt har ingen verkan.
    pub fn prebuilt(fragment: &UiFragment) -> Self {
        UiNode {
            ready: Some(fragment.clone()),
            ..Self::new("")
        }
    }

    fn set(mut self, name: &'static str, json: String) -> Self {
        self.fields.retain(|(n, _)| *n != name);
        self.fields.push((name, json));
        self
    }

    /// En yta med bakgrund och barn. Standardlayout: kolumn.
    pub fn panel() -> Self {
        Self::new("panel")
    }
    /// En panel som lägger barnen bredvid varandra.
    pub fn row() -> Self {
        Self::new("row")
    }
    /// En panel som lägger barnen under varandra.
    pub fn column() -> Self {
        Self::new("column")
    }
    pub fn label(text: &str) -> Self {
        Self::new("label").set("text", quoted(text))
    }
    /// En knapp. `id` rapporteras tillbaka via [`UiCtx::clicked`] och måste vara unikt.
    pub fn button(id: &str, text: &str) -> Self {
        Self::new("button")
            .set("id", quoted(id))
            .set("text", quoted(text))
    }
    /// E-13: ett enradigt textfält som visar `value`. När spelaren skriver rapporteras det nya
    /// värdet i nästa bildruta ([`UiCtx::changed`]); modulen sparar det och skickar det som
    /// `value` igen, annars hoppar fältet tillbaka.
    pub fn text_field(id: &str, value: &str) -> Self {
        Self::new("text_field")
            .set("id", quoted(id))
            .set("value", quoted(value))
    }
    /// Text som visas gråtonad när ett textfält är tomt.
    pub fn placeholder(self, text: &str) -> Self {
        self.set("placeholder", quoted(text))
    }
    /// Lösenordsfält: tecknen visas som stjärnor (värdet är fortfarande klartext).
    pub fn password(self, on: bool) -> Self {
        self.set("password", on.to_string())
    }
    /// En stapel som visar `value` (0 till 1).
    pub fn bar(value: f32) -> Self {
        Self::new("bar").set("value", num(value))
    }
    /// En bild: namnet på en textur i spelpaketet.
    pub fn image(name: &str) -> Self {
        Self::new("image").set("image", quoted(name))
    }
    /// Tom yta som tar plats.
    pub fn spacer() -> Self {
        Self::new("spacer")
    }

    /// Namn på noden. Knappar har redan ett.
    pub fn id(self, id: &str) -> Self {
        self.set("id", quoted(id))
    }
    pub fn anchor(self, anchor: Anchor) -> Self {
        self.set("anchor", quoted(anchor.name()))
    }
    /// E-35: skärmen en toppnod ritas på: 0 (standard) eller 1, den andra. En värd med en enda
    /// skärm ritar allt på den. Bara för toppnoder.
    pub fn screen(self, screen: u32) -> Self {
        self.set("screen", screen.to_string())
    }
    /// Förskjutning från ankaret.
    pub fn offset(self, x: f32, y: f32) -> Self {
        self.set("offset", pair(x, y))
    }
    pub fn size(self, width: Size, height: Size) -> Self {
        let axis = |s: Size| match s {
            Size::Auto => quoted("auto"),
            Size::Fill => quoted("fill"),
            Size::Px(v) => num(v),
            Size::Percent(p) => {
                let mut t = num(p);
                t.push('%');
                quoted(&t)
            }
        };
        let mut o = String::from("[");
        o.push_str(&axis(width));
        o.push(',');
        o.push_str(&axis(height));
        o.push(']');
        self.set("size", o)
    }
    /// Lika på alla sidor.
    pub fn padding(self, all: f32) -> Self {
        self.set("padding", num(all))
    }
    pub fn padding_xy(self, horizontal: f32, vertical: f32) -> Self {
        self.set("padding", pair(horizontal, vertical))
    }
    /// Mellanrum mellan barn.
    pub fn gap(self, gap: f32) -> Self {
        self.set("gap", num(gap))
    }
    /// Textfärg som `"#rrggbb"` eller `"#rrggbbaa"`.
    pub fn color(self, hex: &str) -> Self {
        self.set("color", quoted(hex))
    }
    /// Bakgrundsfärg (`"#rrggbb"` eller `"#rrggbbaa"`).
    pub fn background(self, hex: &str) -> Self {
        self.set("background", quoted(hex))
    }
    /// Fyllningsfärg för en stapel.
    pub fn fill(self, hex: &str) -> Self {
        self.set("fill", quoted(hex))
    }
    pub fn font_size(self, size: f32) -> Self {
        self.set("font_size", num(size))
    }
    pub fn radius(self, radius: f32) -> Self {
        self.set("radius", num(radius))
    }
    pub fn text_align(self, align: TextAlign) -> Self {
        let n = match align {
            TextAlign::Start => "start",
            TextAlign::Center => "center",
            TextAlign::Middle => "middle",
        };
        self.set("text_align", quoted(n))
    }
    pub fn layout(self, layout: Layout) -> Self {
        let n = match layout {
            Layout::Column => "column",
            Layout::Row => "row",
            Layout::Stack => "stack",
            Layout::Wrap => "wrap",
        };
        self.set("layout", quoted(n))
    }
    pub fn align(self, align: Align) -> Self {
        let n = match align {
            Align::Start => "start",
            Align::Center => "center",
            Align::End => "end",
            Align::Stretch => "stretch",
        };
        self.set("align", quoted(n))
    }
    pub fn justify(self, justify: Justify) -> Self {
        let n = match justify {
            Justify::Start => "start",
            Justify::Center => "center",
            Justify::End => "end",
            Justify::SpaceBetween => "space_between",
        };
        self.set("justify", quoted(n))
    }
    pub fn visible(self, visible: bool) -> Self {
        self.set("visible", visible.to_string())
    }
    /// Om noden tar pekaren (och klick) från spelet bakom. Etiketter, bilder och staplar gör det
    /// inte som standard; paneler och knappar med bakgrund gör det.
    pub fn hit_test(self, on: bool) -> Self {
        self.set("hit_test", on.to_string())
    }
    pub fn clip(self, clip: bool) -> Self {
        self.set("clip", clip.to_string())
    }
    /// Bakgrundsbild delad i nio: texturnamn, bildens storlek i pixlar och kantbredd.
    pub fn nine_slice(self, image: &str, width: f32, height: f32, border: f32) -> Self {
        let mut o = String::from("{\"image\":");
        json_str(&mut o, image);
        o.push_str(",\"size\":");
        o.push_str(&pair(width, height));
        o.push_str(",\"border\":");
        write_num(&mut o, border);
        o.push('}');
        self.set("nine_slice", o)
    }
    pub fn child(mut self, child: UiNode) -> Self {
        self.children.push(child);
        self
    }
    pub fn children(mut self, children: impl IntoIterator<Item = UiNode>) -> Self {
        self.children.extend(children);
        self
    }

    fn write(&self, o: &mut String) {
        if let Some(ready) = &self.ready {
            o.push_str(&ready.0);
            return;
        }
        o.push_str("{\"kind\":");
        json_str(o, self.kind);
        for (name, json) in &self.fields {
            o.push_str(",\"");
            o.push_str(name);
            o.push_str("\":");
            o.push_str(json);
        }
        if !self.children.is_empty() {
            o.push_str(",\"children\":[");
            for (i, c) in self.children.iter().enumerate() {
                if i > 0 {
                    o.push(',');
                }
                c.write(o);
            }
            o.push(']');
        }
        o.push('}');
    }
}

/// Modulens hela UI för en bildruta: toppnoder som runtimen lägger i en helskärmsyta, var och en
/// placerad med sitt `anchor`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ui {
    nodes: Vec<UiNode>,
}

impl Ui {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lägger till en toppnod.
    pub fn node(mut self, node: UiNode) -> Self {
        self.nodes.push(node);
        self
    }

    /// Genvägar för vanliga toppnoder: skapar noden och låter `style` sätta resten, t.ex.
    /// `ui.label("hej", |n| n.anchor(Anchor::TopLeft))`. Samma sak som `node(UiNode::...)`.
    pub fn label(self, text: &str, style: impl FnOnce(UiNode) -> UiNode) -> Self {
        self.node(style(UiNode::label(text)))
    }

    pub fn button(self, id: &str, text: &str, style: impl FnOnce(UiNode) -> UiNode) -> Self {
        self.node(style(UiNode::button(id, text)))
    }

    pub fn bar(self, value: f32, style: impl FnOnce(UiNode) -> UiNode) -> Self {
        self.node(style(UiNode::bar(value)))
    }

    pub fn panel(self, style: impl FnOnce(UiNode) -> UiNode) -> Self {
        self.node(style(UiNode::panel()))
    }

    /// Toppnodernas färdiga fragment, om *alla* är förbyggda (t.ex. av [`UiMemo`]); annars
    /// `None`. Samma fragment (`Rc::ptr_eq`) i samma ordning är samma träd, så en oförändrad
    /// bildruta känns igen utan att trädets JSON skrivs och jämförs byte för byte.
    pub(crate) fn fragments(&self) -> Option<Vec<std::rc::Rc<str>>> {
        self.nodes
            .iter()
            .map(|n| n.ready.as_ref().map(|r| r.0.clone()))
            .collect()
    }

    /// Trädet som JSON (schema 1, se `docs/abi.md`).
    pub fn finish_json(&self) -> String {
        let mut o = String::from("{\"version\":1,\"nodes\":[");
        for (i, n) in self.nodes.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            n.write(&mut o);
        }
        o.push_str("]}");
        o
    }
}

/// Det modulen får veta inför `ymer_ui`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiCtx {
    dt: f32,
    viewport: [f32; 2],
    scale: f32,
    clicked: Vec<String>,
    /// E-13: textfält vars värde ändrades: `(id, nytt värde)`.
    changed: Vec<(String, String)>,
    /// P5: runtimen har kvar modulens förra träd, så `=` räcker om det är detsamma.
    may_keep: bool,
    /// E-35: den andra skärmens storlek i punkter.
    second: Option<[f32; 2]>,
}

impl UiCtx {
    pub fn new(dt: f32, viewport: [f32; 2], scale: f32, clicked: Vec<String>) -> Self {
        UiCtx {
            dt,
            viewport,
            scale,
            clicked,
            changed: Vec::new(),
            may_keep: false,
            second: None,
        }
    }

    /// Tolkar indata-bloben från runtimen: `f32 width, f32 height, f32 scale, u32 count`, sedan
    /// per klick `u32 len` och UTF-8-bytes.
    pub fn from_blob(dt: f32, blob: &[u8]) -> Result<UiCtx, String> {
        fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
            if b.len() < n {
                return Err("UI-indata är för kort".into());
            }
            let (head, tail) = b.split_at(n);
            *b = tail;
            Ok(head)
        }
        let mut b = blob;
        let f = |b: &mut &[u8]| -> Result<f32, String> {
            Ok(f32::from_le_bytes(take(b, 4)?.try_into().unwrap()))
        };
        let (w, h, scale) = (f(&mut b)?, f(&mut b)?, f(&mut b)?);
        let count = u32::from_le_bytes(take(&mut b, 4)?.try_into().unwrap());
        let mut clicked = Vec::new();
        for _ in 0..count {
            let len = u32::from_le_bytes(take(&mut b, 4)?.try_into().unwrap()) as usize;
            let bytes = take(&mut b, len)?;
            clicked.push(String::from_utf8(bytes.to_vec()).map_err(|_| "klick-id är inte UTF-8")?);
        }
        // E-13: ändrade textfält; en äldre värd skickar inte delen alls.
        let mut changed = Vec::new();
        if !b.is_empty() {
            let count = u32::from_le_bytes(take(&mut b, 4)?.try_into().unwrap());
            for _ in 0..count {
                let mut pair = [String::new(), String::new()];
                for s in &mut pair {
                    let len = u32::from_le_bytes(take(&mut b, 4)?.try_into().unwrap()) as usize;
                    *s = String::from_utf8(take(&mut b, len)?.to_vec())
                        .map_err(|_| "textfältets id eller värde är inte UTF-8")?;
                }
                let [id, value] = pair;
                changed.push((id, value));
            }
        }
        // P5: flaggor (bit 0: förra trädet finns kvar, bit 1: den andra skärmens storlek följer);
        // en äldre värd skickar inte ordet.
        let flags = if b.is_empty() {
            0
        } else {
            u32::from_le_bytes(take(&mut b, 4)?.try_into().unwrap())
        };
        let second = if flags & 2 != 0 {
            Some([f(&mut b)?, f(&mut b)?])
        } else {
            None
        };
        Ok(UiCtx {
            may_keep: flags & 1 != 0,
            second,
            dt,
            viewport: [w, h],
            scale,
            clicked,
            changed,
        })
    }

    pub(super) fn may_keep(&self) -> bool {
        self.may_keep
    }

    /// E-13: textfältet `id`s nya värde, om spelaren ändrade det sedan förra bildrutan.
    pub fn changed(&self, id: &str) -> Option<&str> {
        self.changed
            .iter()
            .rev()
            .find(|(i, _)| i == id)
            .map(|(_, v)| v.as_str())
    }

    /// E-13: alla ändrade textfält sedan förra bildrutan, `(id, nytt värde)`.
    pub fn changes(&self) -> &[(String, String)] {
        &self.changed
    }

    /// Klickades noden `id` sedan förra bildrutan?
    pub fn clicked(&self, id: &str) -> bool {
        self.clicked.iter().any(|c| c == id)
    }

    /// Alla klickade id:n sedan förra bildrutan.
    pub fn clicks(&self) -> &[String] {
        &self.clicked
    }

    /// Vyns storlek i logiska punkter (samma enhet som `Size::Px`). Noll innan fönstret är klart.
    pub fn screen_size(&self) -> (f32, f32) {
        (self.viewport[0], self.viewport[1])
    }

    /// E-35: den andra skärmens storlek i logiska punkter, om värden har en (3DS:ens undre).
    /// Noder med [`UiNode::screen`]`(1)` ritas där, och pekaren (`mouse_position`) gäller den.
    pub fn second_screen(&self) -> Option<(f32, f32)> {
        self.second.map(|[w, h]| (w, h))
    }

    /// Fönstrets pixlar per logisk punkt.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Sekunder sedan förra bildrutan.
    pub fn dt(&self) -> f32 {
        self.dt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(w: f32, h: f32, s: f32, clicks: &[&str]) -> Vec<u8> {
        let mut o = Vec::new();
        for v in [w, h, s] {
            o.extend(v.to_le_bytes());
        }
        o.extend((clicks.len() as u32).to_le_bytes());
        for c in clicks {
            o.extend((c.len() as u32).to_le_bytes());
            o.extend(c.as_bytes());
        }
        o
    }

    #[test]
    fn shortcuts_match_add() {
        let a = Ui::new()
            .label("x", |n| n.anchor(Anchor::Center))
            .button("b", "B", |n| n)
            .bar(0.5, |n| n.fill("#ffffff"))
            .panel(|p| p.child(UiNode::spacer()));
        let b = Ui::new()
            .node(UiNode::label("x").anchor(Anchor::Center))
            .node(UiNode::button("b", "B"))
            .node(UiNode::bar(0.5).fill("#ffffff"))
            .node(UiNode::panel().child(UiNode::spacer()));
        assert_eq!(a, b);
    }

    /// P5 (3DS): talen skrivs utan `format!` när de är heltal (den vanliga fallet i UI:n:
    /// storlekar, förskjutningar, typsnitt), men texten är exakt den `Display` ger, så JSON:en
    /// är byte för byte densamma som förut.
    #[test]
    fn numbers_are_written_exactly_as_display_writes_them() {
        let mut values = vec![
            0.0f32,
            -0.0,
            1.0,
            -1.0,
            7.0,
            10.0,
            176.0,
            -10.0,
            1280.0,
            0.5,
            0.25,
            -0.75,
            1.5,
            12.345,
            1e-7,
            3.0e9,
            -2.5e10,
            16_777_215.0,
            16_777_216.0,
            16_777_217.0,
            123_456_789.0,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            f32::EPSILON,
        ];
        for i in -3000..3000 {
            values.push(i as f32);
            values.push(i as f32 / 8.0);
            values.push(i as f32 * 0.1);
        }
        for v in values {
            let mut fast = String::new();
            write_num(&mut fast, v);
            assert_eq!(fast, format!("{v}"), "{v:?}");
        }
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut o = String::new();
            write_num(&mut o, v);
            assert_eq!(o, "0");
        }
    }

    #[test]
    fn a_prebuilt_node_is_written_like_the_node_it_came_from() {
        let build = || {
            UiNode::panel()
                .id("hp")
                .offset(3.0, 4.5)
                .child(UiNode::label("50 \"hp\""))
        };
        let ready = UiNode::prebuilt(&build().to_fragment());
        assert_eq!(
            Ui::new().node(ready.clone()).finish_json(),
            Ui::new().node(build()).finish_json()
        );
        assert_eq!(
            Ui::new().node(UiNode::row().child(ready)).finish_json(),
            Ui::new().node(UiNode::row().child(build())).finish_json()
        );
    }

    #[test]
    fn a_memo_builds_only_when_the_key_changes() {
        let mut memo = UiMemo::default();
        let mut built = 0;
        let mut texts = Vec::new();
        for hp in [5, 5, 5, 4, 4, 5] {
            let node = memo.node(&hp, |hp| {
                built += 1;
                UiNode::label(&hp.to_string())
            });
            texts.push(Ui::new().node(node).finish_json());
        }
        assert_eq!(built, 3);
        assert_eq!(texts[0], texts[2]);
        assert_ne!(texts[2], texts[3]);
        assert_eq!(texts[5], texts[0]);
    }

    #[test]
    fn node_with_builds_the_key_only_when_the_input_changed() {
        let mut memo: UiMemo<String> = UiMemo::default();
        let (mut keys, mut builds) = (0, 0);
        for text in ["a", "a", "a", "b", "b", "a"] {
            memo.node_with(
                |k| k == text,
                || {
                    keys += 1;
                    text.to_string()
                },
                |k| {
                    builds += 1;
                    UiNode::label(k)
                },
            );
        }
        assert_eq!((keys, builds), (3, 3));
    }

    #[test]
    fn empty_ui_is_valid_json() {
        assert_eq!(Ui::new().finish_json(), r#"{"version":1,"nodes":[]}"#);
    }

    #[test]
    fn a_hud_serialises_to_the_documented_schema() {
        let ui = Ui::new()
            .node(
                UiNode::label("t = 3")
                    .id("clock")
                    .anchor(Anchor::TopLeft)
                    .offset(8.0, 6.5),
            )
            .node(
                UiNode::panel()
                    .anchor(Anchor::BottomRight)
                    .padding(8.0)
                    .gap(4.0)
                    .background("#202030cc")
                    .child(UiNode::button("reset", "Reset").size(Size::Px(120.0), Size::Auto))
                    .child(UiNode::bar(0.25).fill("#aa3333")),
            );
        assert_eq!(
            ui.finish_json(),
            concat!(
                r#"{"version":1,"nodes":["#,
                r#"{"kind":"label","text":"t = 3","id":"clock","anchor":"top_left","offset":[8,6.5]},"#,
                r##"{"kind":"panel","anchor":"bottom_right","padding":8,"gap":4,"background":"#202030cc","children":["##,
                r#"{"kind":"button","id":"reset","text":"Reset","size":[120,"auto"]},"#,
                r##"{"kind":"bar","value":0.25,"fill":"#aa3333"}]}"##,
                r#"]}"#
            )
        );
    }

    #[test]
    fn strings_are_escaped_and_setters_replace() {
        let n = UiNode::label("a\"b\\c\nd").font_size(10.0).font_size(12.0);
        let mut o = String::new();
        n.write(&mut o);
        assert_eq!(o, r#"{"kind":"label","text":"a\"b\\c\nd","font_size":12}"#);
    }

    #[test]
    fn non_finite_numbers_never_break_the_json() {
        let n = UiNode::bar(f32::NAN).offset(f32::INFINITY, 1.0);
        let mut o = String::new();
        n.write(&mut o);
        assert_eq!(o, r#"{"kind":"bar","value":0,"offset":[0,1]}"#);
    }

    #[test]
    fn sizes_and_enums_use_the_documented_names() {
        let n = UiNode::panel()
            .size(Size::Percent(50.0), Size::Fill)
            .layout(Layout::Stack)
            .align(Align::Stretch)
            .justify(Justify::SpaceBetween)
            .text_align(TextAlign::Middle)
            .nine_slice("ui/frame.png", 48.0, 48.0, 12.0);
        let mut o = String::new();
        n.write(&mut o);
        assert_eq!(
            o,
            concat!(
                r#"{"kind":"panel","size":["50%","fill"],"layout":"stack","align":"stretch","#,
                r#""justify":"space_between","text_align":"middle","#,
                r#""nine_slice":{"image":"ui/frame.png","size":[48,48],"border":12}}"#
            )
        );
    }

    #[test]
    fn ctx_parses_the_input_blob() {
        let ctx = UiCtx::from_blob(0.5, &blob(800.0, 600.0, 2.0, &["reset", "ok"])).unwrap();
        assert!(ctx.clicked("reset") && ctx.clicked("ok") && !ctx.clicked("nope"));
        assert_eq!(ctx.clicks(), ["reset", "ok"]);
        assert_eq!(ctx.screen_size(), (800.0, 600.0));
        assert_eq!((ctx.scale(), ctx.dt()), (2.0, 0.5));
    }

    #[test]
    fn ctx_rejects_bad_blobs_without_panicking() {
        assert!(UiCtx::from_blob(0.0, &[]).is_err());
        assert!(UiCtx::from_blob(0.0, &[0; 15]).is_err());
        let mut b = blob(1.0, 1.0, 1.0, &["abc"]);
        b.truncate(b.len() - 1);
        assert!(UiCtx::from_blob(0.0, &b).is_err());
        let mut b = blob(1.0, 1.0, 1.0, &["a"]);
        *b.last_mut().unwrap() = 0xff;
        assert!(UiCtx::from_blob(0.0, &b).unwrap_err().contains("UTF-8"));
        // Antal som inte ryms.
        let mut b = blob(1.0, 1.0, 1.0, &[]);
        b[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(UiCtx::from_blob(0.0, &b).is_err());
    }

    /// E-35: den andra skärmens storlek sist i blobben (flagga 2), och noden som ber om den.
    #[test]
    fn the_second_screen_is_read_and_asked_for() {
        let blob = |flags: u32, tail: &[f32]| {
            let mut b: Vec<u8> = [800.0f32, 480.0, 0.5]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            for v in [0, 0, flags] {
                b.extend(v.to_le_bytes());
            }
            b.extend(tail.iter().flat_map(|v| v.to_le_bytes()));
            b
        };
        let ctx = UiCtx::from_blob(0.0, &blob(3, &[640.0, 480.0])).unwrap();
        assert_eq!(ctx.second_screen(), Some((640.0, 480.0)));
        assert!(ctx.may_keep());
        let one = UiCtx::from_blob(0.0, &blob(1, &[])).unwrap();
        assert!(one.second_screen().is_none() && one.may_keep());
        assert!(UiCtx::from_blob(0.0, &blob(2, &[])).is_err(), "avklippt");
        let json = Ui::new().node(UiNode::label("x").screen(1)).finish_json();
        assert!(json.contains(r#""screen":1"#), "{json}");
    }
}
