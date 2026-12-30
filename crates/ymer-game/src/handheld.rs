//! Värden för en handhållen enhet med två skärmar (Nintendo 3DS), utan något ur libctru.
//!
//! Övre skärmen (400x240) visar världen och modulens UI, den undre (320x240) noderna med
//! `screen: 1` (E-35) och tar emot tryck. Fönstrets motsvarighet är `ymer_runtime::doc_host`.
//! Ordningen per bildruta: [`Handheld::input`], [`Handheld::step`], [`Handheld::draw`].
//!
//! Allt här går att köra på skrivbordet (`tests/handheld.rs`, Askrs `module/e2e/tests/n3ds.rs`);
//! `3ds/src/bin/askr-3ds.rs` lägger till HID, GPU, klocka och SD-kort.

use anyhow::{Result, anyhow};
use bevy_ecs::system::RunSystemOnce;
use ymer_core::{Input, Screen, Vec2, propagate_transforms};
use ymer_gfx::{Assets, Backend, RenderList};
use ymer_ui::{Anchor, Document, FontAtlas, LaidOut, Node, Pointer, Rect, Size, State, Style};

use crate::doc::{DocumentFocus, DocumentView};
use crate::font::ui_font_bytes;
use crate::game_runtime::GameRuntime;
use crate::render::{Interpolation, active_camera, build_render_list_interpolated};
use crate::ui_backend::UiBackend;

pub const TOP: (u32, u32) = (400, 240);
pub const BOTTOM: (u32, u32) = (320, 240);
/// Pixlar per UI-punkt: spelets UI-bilder är exakt halverade (Askrs G4), så 1 bildpixel = 1 pixel.
pub const UI_SCALE: f32 = 0.5;
/// Under det här går DejaVu inte att läsa på skärmarna.
pub const MIN_TEXT_PX: f32 = 8.0;
/// Glyfatlasens sida i texlar (256 KiB i RGBA8). Räcker till ett dussin storlekar av 8 till 14
/// pixlar; varje ny glyf laddar upp hela atlasen, så den hålls liten.
const ATLAS: u32 = 256;
/// Pekarens plats när ingen rör skärmen: utanför allt.
const AWAY: Vec2 = Vec2::new(-10_000.0, -10_000.0);

/// Knapparnas bitar, samma som libctru:s `KEY_*`.
pub mod pad {
    pub const A: u32 = 1 << 0;
    pub const B: u32 = 1 << 1;
    pub const SELECT: u32 = 1 << 2;
    pub const START: u32 = 1 << 3;
    pub const DRIGHT: u32 = 1 << 4;
    pub const DLEFT: u32 = 1 << 5;
    pub const DUP: u32 = 1 << 6;
    pub const DDOWN: u32 = 1 << 7;
    pub const R: u32 = 1 << 8;
    pub const L: u32 = 1 << 9;
    pub const X: u32 = 1 << 10;
    pub const Y: u32 = 1 << 11;
    pub const TOUCH: u32 = 1 << 20;
    pub const CPAD_RIGHT: u32 = 1 << 28;
    pub const CPAD_LEFT: u32 = 1 << 29;
    pub const CPAD_UP: u32 = 1 << 30;
    pub const CPAD_DOWN: u32 = 1 << 31;
}

/// Tangenten (`KeyCode`-namn) som varje knapp trycker. START och pekskärmen är värdens egna.
const KEYS: [(u32, &str); 11] = [
    (pad::DUP | pad::CPAD_UP, "KeyW"),
    (pad::DLEFT | pad::CPAD_LEFT, "KeyA"),
    (pad::DDOWN | pad::CPAD_DOWN, "KeyS"),
    (pad::DRIGHT | pad::CPAD_RIGHT, "KeyD"),
    (pad::A, "Digit1"),
    (pad::B, "Digit2"),
    (pad::X, "Digit3"),
    (pad::Y, "Digit4"),
    (pad::R, "KeyI"),
    (pad::L, "Escape"),
    (pad::SELECT, "KeyM"),
];

/// Tangenterna som `buttons` håller nere, sorterade.
pub fn keys_for(buttons: u32) -> Vec<&'static str> {
    let mut keys: Vec<&str> = KEYS
        .iter()
        .filter(|(bits, _)| buttons & bits != 0)
        .map(|(_, key)| *key)
        .collect();
    keys.sort_unstable();
    keys
}

/// Ett dokument med sin utläggning.
struct Page {
    document: Document,
    laid_out: LaidOut,
}

/// Se modulen.
pub struct Handheld {
    ui: UiBackend,
    state: State,
    held: Vec<&'static str>,
    /// Trycket som pågår, i den undre skärmens pixlar.
    touch: Option<[f32; 2]>,
    /// Den undre skärmens sida, som trycken prövas mot.
    page: Option<Page>,
    /// `GameRuntime::ui_revision` som listorna byggdes av.
    revision: Option<u64>,
    /// Pekaren ändrade något på den undre skärmen (en nedtryckt knapp).
    stale: bool,
    status: String,
    /// Så många av `bottom.ui_items` hör till sidan; resten är statusraden.
    page_items: usize,
    top: RenderList,
    bottom: RenderList,
    /// Visas på den undre skärmen när spelet inte har något där. Klicken går till spelet.
    pub idle: Option<Document>,
    /// Ändras varje gång en skärms `ui_items` byts (övre, undre): värden kan behålla bunten och
    /// GPU-minnet för gränssnittet (`Sprites::batch_ui`) så länge stämpeln är densamma.
    ui_stamp: [u64; 2],
    /// Platserna före senaste steget (se [`Handheld::draw_at`]).
    interpolation: Interpolation,
    /// Ett steg har körts sedan världens transformer senast räknades om.
    fresh: bool,
    /// Visas på den övre skärmen när scenen saknar kamera och spelet inte har något där (en meny).
    pub title: Option<Document>,
}

impl Handheld {
    /// `assets` är spelets bilder, redan laddade i `backend` (`render::load_assets`). Sätter
    /// skärmarnas storlek i `rt`.
    pub fn new(rt: &mut GameRuntime, backend: &mut impl Backend, assets: &Assets) -> Result<Self> {
        let font = ui_font_bytes(rt.manifest(), rt.source().as_ref());
        let atlas = FontAtlas::from_font_bytes(font, ATLAS, ATLAS).map_err(|e| anyhow!(e))?;
        let mut ui = UiBackend::new(atlas, backend, assets);
        ui.set_low_res(MIN_TEXT_PX);
        let points = |(w, h): (u32, u32)| [w as f32 / UI_SCALE, h as f32 / UI_SCALE];
        rt.set_ui_viewport(points(TOP));
        rt.set_second_screen(Some(points(BOTTOM)));
        rt.world_mut().insert_resource(Screen {
            size: Vec2::new(TOP.0 as f32, TOP.1 as f32),
        });
        Ok(Handheld {
            ui,
            state: State::default(),
            held: Vec::new(),
            touch: None,
            page: None,
            revision: None,
            stale: false,
            status: String::new(),
            page_items: 0,
            top: RenderList::default(),
            bottom: RenderList::default(),
            idle: None,
            ui_stamp: [0; 2],
            interpolation: Interpolation::default(),
            fresh: true,
            title: None,
        })
    }

    /// Knapparna som hålls nere (bitar ur [`pad`]) och trycket på den undre skärmen i pixlar.
    pub fn input(&mut self, rt: &mut GameRuntime, buttons: u32, touch: Option<[f32; 2]>) {
        let keys = keys_for(buttons);
        let (pressed, released) = (
            touch.is_some() && self.touch.is_none(),
            touch.is_none() && self.touch.is_some(),
        );
        // Det släppta trycket gäller där pennan lyftes.
        let at = touch.or(self.touch).map_or(AWAY, |[x, y]| Vec2::new(x, y));
        {
            let mut input = rt.world_mut().resource_mut::<Input>();
            for key in self.held.iter().filter(|k| !keys.contains(k)) {
                input.release(*key);
            }
            for key in &keys {
                input.press(*key);
            }
            input.set_mouse_position(at);
            if pressed {
                input.press_mouse("Left");
            }
            if released {
                input.release_mouse("Left");
            }
        }
        self.held = keys;
        self.touch = touch;

        if let Some(page) = &mut self.page {
            let pointer = Pointer {
                position: ymer_ui::Vec2::new(at.x / UI_SCALE, at.y / UI_SCALE),
                down: touch.is_some(),
                pressed,
                released,
                ..Default::default()
            };
            let hovered = self.state.hovered.clone();
            let events = self.state.update_measured(
                &mut page.document,
                &page.laid_out,
                &ymer_ui::Input::from_pointer(pointer),
                &self.ui.metrics(UI_SCALE),
            );
            rt.ui_view().handle(rt.world_mut(), &events);
            self.stale |= touch.is_some() || released || self.state.hovered != hovered;
        }
        // Pekaren gäller den undre skärmen, aldrig världen på den övre.
        rt.world_mut().insert_resource(DocumentFocus {
            pointer_over: true,
            keyboard_captured: false,
        });
    }

    /// Senaste ritlistorna (övre, undre), som [`Handheld::draw_at`] gav dem.
    pub fn lists(&self) -> (&RenderList, &RenderList) {
        (&self.top, &self.bottom)
    }

    /// Stämpeln för skärmens (0 övre, 1 undre) `ui_items`: oförändrad stämpel betyder oförändrad lista.
    /// Börjar på 0 (inget ritat än) och ökar sedan; två skärmar får aldrig samma stämpel.
    pub fn ui_stamp(&self, screen: usize) -> u64 {
        self.ui_stamp[screen]
    }

    /// Mitten på noden `id` på den undre skärmen i pixlar, som den ligger nu (för tester).
    pub fn center_of(&self, id: &str) -> Option<[f32; 2]> {
        let c = self.page.as_ref()?.laid_out.rect(id)?.center();
        Some([c.x * UI_SCALE, c.y * UI_SCALE])
    }

    /// Ett steg av spelet; indata som bara gäller en bildruta är sedan förbrukad.
    pub fn step(&mut self, rt: &mut GameRuntime, dt: f32) -> Result<()> {
        // Transformerna är som förra ritningen lämnade dem: läget före det här steget.
        if !self.fresh {
            self.interpolation.snapshot(rt.world_mut());
        } else {
            // Inget färdigräknat att blanda från (första steget, eller flera steg i rad).
            self.interpolation.clear();
        }
        self.fresh = true;
        let result = rt.step(dt);
        rt.world_mut().resource_mut::<Input>().end_frame();
        result
    }

    /// De två skärmarnas ritlistor (övre, undre), med `status` som en rad längst ned på den undre.
    /// UI:t läggs ut igen bara när det ändrats. Nya glyfer laddas upp i `backend`.
    pub fn draw(
        &mut self,
        rt: &mut GameRuntime,
        backend: &mut impl Backend,
        assets: &Assets,
        status: &str,
    ) -> (&RenderList, &RenderList) {
        // Världen kan ha ändrats utanför `step` (tester): räkna om.
        self.fresh = true;
        self.draw_at(rt, backend, assets, status, 1.0)
    }

    /// Som [`Handheld::draw`], men sprites och kameran ritas `alpha` av vägen från läget före
    /// senaste steget (0) till läget efter det (1). Ritning utan nytt steg (fri bildtakt) räknar inte
    /// om transformerna igen. `alpha` 1 är exakt det senaste läget.
    pub fn draw_at(
        &mut self,
        rt: &mut GameRuntime,
        backend: &mut impl Backend,
        assets: &Assets,
        status: &str,
        alpha: f32,
    ) -> (&RenderList, &RenderList) {
        if std::mem::take(&mut self.fresh)
            && let Err(err) = rt.world_mut().run_system_once(propagate_transforms)
        {
            log::error!("could not update transforms: {err}");
        }
        self.interpolation.alpha = alpha.clamp(0.0, 1.0);
        let camera = active_camera(rt.world_mut()).is_some();
        let hud = std::mem::take(&mut self.top.ui_items);
        self.top = if camera {
            build_render_list_interpolated(
                rt.world_mut(),
                TOP.0,
                TOP.1,
                assets,
                &self.interpolation,
            )
        } else {
            RenderList::default()
        };
        self.top.clear_color = rt.manifest().clear_color;
        self.top.ui_items = hud;

        let revision = Some(rt.ui_revision());
        let changed = self.revision != revision;
        let next = self.ui_stamp[0].max(self.ui_stamp[1]) + 1;
        if changed {
            self.ui_stamp[0] = next;
            let title = || self.title.clone().filter(|_| !camera);
            self.top.ui_items = match rt.ui_document().or_else(title) {
                Some(document) => {
                    let page = lay_out(&self.ui, document, TOP);
                    items(&mut self.ui, &page, &State::default(), assets)
                }
                None => Vec::new(),
            };
            self.page = rt
                .ui_document_second()
                .or_else(|| self.idle.clone())
                .map(|document| lay_out(&self.ui, document, BOTTOM));
            self.revision = revision;
        }
        if changed || self.stale || self.status != status {
            self.ui_stamp[1] = next + 1;
            if changed || self.stale {
                self.bottom.ui_items = match &self.page {
                    Some(page) => items(&mut self.ui, page, &self.state, assets),
                    None => Vec::new(),
                };
                self.page_items = self.bottom.ui_items.len();
            }
            self.bottom.ui_items.truncate(self.page_items);
            if !status.is_empty() {
                let row = lay_out(&self.ui, status_row(status), BOTTOM);
                let row = items(&mut self.ui, &row, &State::default(), assets);
                self.bottom.ui_items.extend(row);
            }
            self.status = status.to_string();
            self.stale = false;
            self.bottom.clear_color = rt.manifest().clear_color;
        }
        self.ui.upload(backend);
        (&self.top, &self.bottom)
    }
}

fn lay_out(ui: &UiBackend, document: Document, (w, h): (u32, u32)) -> Page {
    let viewport = Rect::new(0.0, 0.0, w as f32 / UI_SCALE, h as f32 / UI_SCALE);
    Page {
        laid_out: ymer_ui::layout(&document, viewport, &ui.metrics(UI_SCALE)),
        document,
    }
}

fn items(
    ui: &mut UiBackend,
    page: &Page,
    state: &State,
    assets: &Assets,
) -> Vec<ymer_gfx::DrawItem> {
    let draw = ymer_ui::draw_with(&page.document, &page.laid_out, state, &ui.metrics(UI_SCALE));
    ui.build(&draw, assets, UI_SCALE)
}

fn status_row(text: &str) -> Document {
    let mut style = Style::default()
        .with_anchor(Anchor::BottomLeft)
        .without_hit_test();
    style.offset = ymer_ui::Vec2::new(4.0, -2.0);
    style.color = ymer_ui::Color::rgb(0.35, 0.40, 0.48);
    Document::new(
        Node::panel()
            .with_style(
                Style::stack()
                    .with_size(Size::Fill, Size::Fill)
                    .without_hit_test(),
            )
            .with_child(Node::label(text).with_style(style)),
    )
}

/// En sida för [`Handheld::idle`] eller [`Handheld::title`]: en rubrik, rader under den och
/// knappar `(id, text)` längst ned. Knapparnas klick går till spelet.
pub fn plain_page(title: &str, lines: &[&str], buttons: &[(&str, &str)]) -> Document {
    let text = |t: &str, size: f32, v: f32| {
        let mut style = Style::default().with_font_size(size);
        style.color = ymer_ui::Color::rgb(v, v, v * 1.1);
        Node::label(t).with_style(style)
    };
    let mut column = Style::column()
        .with_anchor(Anchor::Center)
        .with_offset(ymer_ui::Vec2::new(0.0, -12.0));
    column.gap = 12.0;
    column.align = ymer_ui::Align::Center;
    let mut children = vec![text(title, 32.0, 0.8)];
    children.extend(lines.iter().map(|l| text(l, 18.0, 0.35)));
    children.extend(buttons.iter().map(|(id, label)| {
        let mut style = Style::default()
            .with_size(Size::Fixed(280.0), Size::Fixed(88.0))
            .with_background(ymer_ui::Color::rgb(0.03, 0.035, 0.05))
            .with_text_align(ymer_ui::TextAlign::Center)
            .with_font_size(24.0);
        style.color = ymer_ui::Color::rgb(0.8, 0.8, 0.88);
        Node::button(*id, *label).with_style(style)
    }));
    Document::new(
        Node::panel()
            .with_style(Style::stack().with_size(Size::Fill, Size::Fill))
            .with_child(Node::panel().with_style(column).with_children(children)),
    )
}
