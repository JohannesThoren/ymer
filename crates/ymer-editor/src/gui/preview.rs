//! Looking at a file that is not a scene: a `.ui` file as the game draws it, with
//! its nodes and their fields, or an image. Read-only.
//!
//! A UI is laid out on [`Page`]s: one the size of the game's window, or the two
//! screens of a 3DS for a file of that platform (`screen: 1` is the lower one; a
//! desktop window draws those nodes with the others). The pages are fitted into the viewport, one above the other.

use std::collections::HashSet;

use image::RgbaImage;
use serde_json::Value;
use ymer_runtime::handheld::{BOTTOM, MIN_TEXT_PX, TOP, UI_SCALE};
use ymer_runtime::platform::Platform;
use ymer_ui::prelude::*;
use ymer_ui::{Document, FontAtlas, LaidOut};

/// Room left for the tag in the viewport's corner, above the pages.
const TOP_MARGIN: f32 = 30.0;
const MARGIN: f32 = 8.0;
/// Between two pages, in points.
const PAGE_GAP: f32 = 16.0;

/// What the viewport shows instead of the scene.
pub enum Preview {
    Ui(UiPreview),
    Image(ImagePreview),
}

impl Preview {
    pub fn path(&self) -> &str {
        match self {
            Preview::Ui(ui) => &ui.path,
            Preview::Image(image) => &image.path,
        }
    }
}

pub struct ImagePreview {
    pub path: String,
    pub(super) image: RgbaImage,
}

/// One node of a `.ui` file, in file order (parents before children).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNodeInfo {
    /// 0 for a top node.
    pub depth: usize,
    pub kind: String,
    pub id: String,
    /// The text or picture it shows, to tell nodes without an id apart.
    pub shows: String,
    /// The fields as the file has them; fields of a nested struct as `nine_slice.image`.
    pub fields: Vec<(String, String)>,
}

impl UiNodeInfo {
    pub fn label(&self) -> String {
        let name = if self.id.is_empty() {
            &self.shows
        } else {
            &self.id
        };
        if name.is_empty() {
            self.kind.clone()
        } else {
            format!("{}  {name}", self.kind)
        }
    }
}

pub struct UiPreview {
    pub path: String,
    pub nodes: Vec<UiNodeInfo>,
    /// The node the inspector shows, by position in `nodes`.
    pub selected: Option<usize>,
    pub(super) pages: Vec<Page>,
    /// Where each node is: its page and its visible rectangle there, in points.
    /// `None` for a hidden node.
    rects: Vec<Option<(usize, Rect)>>,
}

/// A screen with its UI, in points.
pub struct Page {
    pub size: Vec2,
    /// Its size in the device's own pixels.
    pub pixels: (u32, u32),
    pub document: Document,
    /// Text is never drawn smaller than this, in points (0: any size).
    pub min_text: f32,
}

/// Measures text like the game does on a page with a smallest text size.
pub(super) struct PageText<'a> {
    pub atlas: &'a FontAtlas,
    pub min: f32,
}

impl TextMeasure for PageText<'_> {
    fn measure(&self, text: &str, size: f32) -> Vec2 {
        self.atlas.measure(text, size.max(self.min))
    }
    fn ascent(&self, size: f32) -> f32 {
        self.atlas.ascent(size.max(self.min))
    }
}

impl Page {
    pub(super) fn lay_out(&self, at: Vec2, atlas: &FontAtlas) -> LaidOut {
        let text = PageText {
            atlas,
            min: self.min_text,
        };
        layout(
            &self.document,
            Rect::new(at.x, at.y, self.size.x, self.size.y),
            &text,
        )
    }
}

/// The pages `nodes` (a tree's top nodes) are drawn on.
pub(super) fn pages(platform: Platform, window: (u32, u32), nodes: Vec<Node>) -> Vec<Page> {
    let document = |nodes: Vec<Node>| {
        Document::new(
            Node::panel()
                .with_style(Style::stack().with_size(Size::Fill, Size::Fill))
                .with_children(nodes),
        )
    };
    if platform != Platform::Nintendo3ds {
        return vec![Page {
            size: Vec2::new(window.0 as f32, window.1 as f32),
            pixels: window,
            document: document(nodes),
            min_text: 0.0,
        }];
    }
    let (lower, upper): (Vec<Node>, Vec<Node>) =
        nodes.into_iter().partition(|n| n.style.screen == 1);
    [(TOP, upper), (BOTTOM, lower)]
        .into_iter()
        .map(|(pixels, nodes)| Page {
            size: Vec2::new(pixels.0 as f32, pixels.1 as f32) * (1.0 / UI_SCALE),
            pixels,
            document: document(nodes),
            min_text: MIN_TEXT_PX / UI_SCALE,
        })
        .collect()
}

/// Where the pages go in a `width` x `height` viewport: the corner of each in
/// viewport pixels, and the pixels per point they share.
pub(super) fn frames(pages: &[Page], width: u32, height: u32) -> (Vec<Vec2>, f32) {
    let widest = pages.iter().map(|p| p.size.x).fold(1.0, f32::max);
    let gaps = PAGE_GAP * pages.len().saturating_sub(1) as f32;
    let tall = pages.iter().map(|p| p.size.y).sum::<f32>() + gaps;
    let room = Vec2::new(
        (width as f32 - 2.0 * MARGIN).max(1.0),
        (height as f32 - TOP_MARGIN - MARGIN).max(1.0),
    );
    let scale = (room.x / widest).min(room.y / tall.max(1.0));
    let mut y = TOP_MARGIN + (room.y - tall * scale) / 2.0;
    let mut corners = Vec::new();
    for page in pages {
        let x = (width as f32 - page.size.x * scale) / 2.0;
        corners.push(Vec2::new(x.round(), y.round()));
        y += (page.size.y + PAGE_GAP) * scale;
    }
    (corners, scale)
}

/// The names of the pictures the pages use.
pub(super) fn images_of(pages: &[Page], names: &mut HashSet<String>) {
    for node in pages.iter().flat_map(|p| p.document.root.walk()) {
        if let ymer_ui::Kind::Image { source } = &node.kind {
            names.insert(source.clone());
        }
        if let Some(image) = &node.style.background_image {
            names.insert(image.source.clone());
        }
    }
}

impl UiPreview {
    /// Reads a `.ui` file's bytes. `font` is the game's UI font and `window` its
    /// window, as `game.ron` has them.
    pub(super) fn read(
        path: &str,
        bytes: &[u8],
        platform: Platform,
        window: (u32, u32),
        font: &[u8],
    ) -> Result<Self, String> {
        let mut root = ymer_runtime::game_ui::parse_ui_file(bytes).map_err(|e| format!("{e:#}"))?;
        // It parsed as a tree, so it is a value with a list of nodes too.
        let value: Value = ron::de::from_bytes(bytes).map_err(|e| e.to_string())?;
        let mut nodes = Vec::new();
        for node in value["nodes"].as_array().into_iter().flatten() {
            describe(node, 0, &mut nodes);
        }
        // Ids that find every node again, also those the file gives none.
        let mut next = 0;
        for node in &mut root.children {
            number(node, &mut next);
        }
        let pages = pages(platform, window, root.children);
        let atlas = FontAtlas::from_font_bytes(font.to_vec(), 1024, 1024)
            .map_err(|e| format!("the game's UI font: {e}"))?;
        let laid_out: Vec<LaidOut> = pages
            .iter()
            .map(|p| p.lay_out(Vec2::ZERO, &atlas))
            .collect();
        let rects = (0..nodes.len())
            .map(|i| {
                laid_out.iter().enumerate().find_map(|(page, l)| {
                    let rect = l.visible_rect(&node_id(i))?;
                    (!rect.is_empty()).then_some((page, rect))
                })
            })
            .collect();
        Ok(Self {
            path: path.to_string(),
            nodes,
            selected: None,
            pages,
            rects,
        })
    }

    /// The node's rectangle in a `width` x `height` viewport.
    pub(super) fn node_rect(&self, index: usize, width: u32, height: u32) -> Option<Rect> {
        let (page, rect) = (*self.rects.get(index)?)?;
        let (corners, scale) = frames(&self.pages, width, height);
        let at = corners[page] + rect.position() * scale;
        Some(Rect::from_pos_size(at, rect.size() * scale))
    }

    /// The topmost node under a viewport pixel: the last in file order.
    pub(super) fn node_at(&self, pixel: Vec2, width: u32, height: u32) -> Option<usize> {
        (0..self.nodes.len()).rev().find(|i| {
            self.node_rect(*i, width, height)
                .is_some_and(|r| r.contains(pixel))
        })
    }
}

fn node_id(index: usize) -> String {
    format!("n{index}")
}

fn number(node: &mut Node, next: &mut usize) {
    node.id = node_id(*next);
    *next += 1;
    for child in &mut node.children {
        number(child, next);
    }
}

fn describe(value: &Value, depth: usize, out: &mut Vec<UiNodeInfo>) {
    let text = |key: &str| value[key].as_str().unwrap_or("").to_string();
    let shows = match (&value["text"], &value["image"]) {
        (Value::String(text), _) if !text.is_empty() => format!("{text:?}"),
        (_, Value::String(image)) => image.rsplit('/').next().unwrap_or(image).to_string(),
        _ => String::new(),
    };
    let mut fields = Vec::new();
    for (name, field) in value.as_object().into_iter().flatten() {
        match field {
            _ if name == "children" || name == "kind" => {}
            Value::Object(inner) => {
                for (key, field) in inner {
                    fields.push((format!("{name}.{key}"), shown(field)));
                }
            }
            _ => fields.push((name.clone(), shown(field))),
        }
    }
    out.push(UiNodeInfo {
        depth,
        kind: text("kind"),
        id: text("id"),
        shows,
        fields,
    });
    for child in value["children"].as_array().into_iter().flatten() {
        describe(child, depth + 1, out);
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(shown).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// `image` as large as whole pixels allow in the middle of the viewport, over a
/// checkerboard where it is transparent.
pub(super) fn draw_image(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (iw, ih) = (image.width().max(1), image.height().max(1));
    let room = (width as f32 / iw as f32).min((height as f32 - 2.0 * TOP_MARGIN) / ih as f32);
    let scale = if room >= 1.0 {
        room.floor()
    } else {
        room.max(1.0e-3)
    };
    let (w, h) = (iw as f32 * scale, ih as f32 * scale);
    let (x0, y0) = (
        ((width as f32 - w) / 2.0).floor(),
        ((height as f32 - h) / 2.0).floor(),
    );
    RgbaImage::from_fn(width, height, |x, y| {
        let (u, v) = ((x as f32 + 0.5 - x0) / scale, (y as f32 + 0.5 - y0) / scale);
        if u < 0.0 || v < 0.0 || u >= iw as f32 || v >= ih as f32 {
            return image::Rgba([20, 22, 28, 255]);
        }
        let p = image.get_pixel(u as u32, v as u32);
        let check = if (x / 8 + y / 8) % 2 == 0 { 52 } else { 66 };
        let mix = |c: u8| {
            let a = u32::from(p[3]);
            ((u32::from(c) * a + check * (255 - a)) / 255) as u8
        };
        image::Rgba([mix(p[0]), mix(p[1]), mix(p[2]), 255])
    })
}
