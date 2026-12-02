//! Värd för ett `ymer-ui`-dokument i appen: samma gränssnitt på native och webben.
//!
//! Spelet ger en [`DocumentView`]. Varje frame bygger den dokumentet (eller `None` när inget ska
//! visas), värden lägger ut det, matar in pekaren från [`Input`], ger vyn tillbaka händelserna
//! och ritar resultatet i skärmrymd ovanpå spelet. Pekaren är "över gränssnittet" så länge
//! [`DocumentFocus::pointer_over`] är sann; spelet läser den innan det tolkar musklick.
//!
//! Till skillnad från egui-vägen (`App::with_ui`) beror det här inte på winit-egui och fungerar
//! därför på wasm32.

use bevy_ecs::prelude::*;
use ymer_core::{Input, Vec2 as CoreVec2};
use ymer_render::{Assets, DrawItem, Renderer};
use ymer_ui::prelude::*;
use ymer_ui::{FontAtlas, TextMeasure};

use crate::ui_backend::UiBackend;

/// Vad spelet implementerar.
pub trait DocumentView {
    /// Dokumentet att visa den här framen, eller `None` när inget gränssnitt är uppe.
    fn document(&mut self, world: &mut World) -> Option<Document>;
    /// Klick och andra händelser från dokumentet som `document` just gav.
    fn handle(&mut self, world: &mut World, events: &Events);
}

/// Ligger i världen medan en [`DocumentView`] används.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentFocus {
    /// Pekaren är över gränssnittet – spelet ska ignorera musklick.
    pub pointer_over: bool,
}

/// Pekaren för den här framen ur `Input`, omräknad från pixlar till logiska punkter.
pub fn pointer_from_input(input: &Input, scale: f32) -> Pointer {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let CoreVec2 { x, y } = input.mouse_position;
    Pointer {
        position: ymer_ui::Vec2::new(x / s, y / s),
        down: input.mouse_is_down("Left"),
        pressed: input.mouse_just_pressed("Left"),
        released: input.mouse_just_released("Left"),
        ..Default::default()
    }
}

/// En frame utan GPU: bygg, lägg ut, mata in pekaren, skicka händelserna till vyn, rita.
/// Ger `None` när vyn inte visar något (och då är pekaren inte över gränssnittet).
pub fn run_ui_frame(
    view: &mut dyn DocumentView,
    state: &mut State,
    world: &mut World,
    viewport: Rect,
    pointer: Pointer,
    text: &dyn TextMeasure,
) -> Option<DrawList> {
    let Some(mut document) = view.document(world) else {
        *state = State::default();
        set_focus(world, false);
        return None;
    };
    let laid_out = layout(&document, viewport, text);
    let events = state.update(&mut document, &laid_out, pointer);
    set_focus(world, events.pointer_over_ui);
    view.handle(world, &events);
    Some(draw_with(&document, &laid_out, state, text))
}

fn set_focus(world: &mut World, over: bool) {
    world.insert_resource(DocumentFocus { pointer_over: over });
}

/// Hör ihop med `App`: typsnittet, vyn och GPU-delen som skapas när renderaren finns.
///
/// Per frame i `App`: [`DocHost::update`] FÖRE spelets schema och `Input::end_frame` (annars har
/// klickkanterna redan rensats, och spelsystemen ser aktuell [`DocumentFocus`]), sedan
/// [`DocHost::render`] efter att renderlistan byggts.
pub struct DocHost {
    font: Vec<u8>,
    view: Box<dyn DocumentView>,
    state: State,
    backend: Option<UiBackend>,
    pending: Option<DrawList>,
}

impl DocHost {
    pub fn new(font: Vec<u8>, view: Box<dyn DocumentView>) -> Self {
        Self {
            font,
            view,
            state: State::default(),
            backend: None,
            pending: None,
        }
    }

    /// Lägger [`DocumentFocus`] i världen från start, så spelsystem kan läsa den redan frame 1.
    pub fn prepare_world(&self, world: &mut World) {
        world.insert_resource(DocumentFocus::default());
    }

    /// Skapar glyfatlas och GPU-resurser. Anropas när renderaren finns.
    pub fn init(&mut self, renderer: &mut Renderer, assets: &Assets) {
        let font = std::mem::take(&mut self.font);
        match FontAtlas::from_font_bytes(font, 1024, 1024) {
            Ok(atlas) => self.backend = Some(UiBackend::new(atlas, renderer, assets)),
            Err(e) => log::error!("kunde inte läsa gränssnittets typsnitt: {e}"),
        }
    }

    /// UI-steget: bygg, lägg ut, mata in pekaren, ge vyn händelserna och spara ritlistan till
    /// [`DocHost::render`]. Utan typsnitt (se `init`) görs inget.
    pub fn update(&mut self, world: &mut World, size: (u32, u32), scale: f32) {
        let Some(backend) = self.backend.as_ref() else {
            return;
        };
        // Atlasen mäter texten; lånet måste släppas innan `self` används igen.
        let list = {
            let metrics: &dyn TextMeasure = backend.atlas();
            run_step(
                self.view.as_mut(),
                &mut self.state,
                world,
                size,
                scale,
                metrics,
            )
        };
        self.pending = list;
    }

    /// Som [`DocHost::update`] men med egen textmätning (utan GPU, för tester).
    pub fn update_with(
        &mut self,
        world: &mut World,
        size: (u32, u32),
        scale: f32,
        metrics: &dyn TextMeasure,
    ) {
        self.pending = run_step(
            self.view.as_mut(),
            &mut self.state,
            world,
            size,
            scale,
            metrics,
        );
    }

    /// Ritar framens lista som renderarens skärmitems. `build` först, sedan `upload`: det är
    /// `build` som rastrerar nya glyfer, och de måste vara i atlasen innan den laddas upp.
    pub fn render(
        &mut self,
        renderer: &mut Renderer,
        assets: &Assets,
        scale: f32,
    ) -> Vec<DrawItem> {
        let (Some(backend), Some(list)) = (self.backend.as_mut(), self.pending.take()) else {
            return Vec::new();
        };
        let s = if scale > 0.0 { scale } else { 1.0 };
        let items = backend.build(&list, assets, s);
        backend.upload(renderer);
        items
    }
}

fn run_step(
    view: &mut dyn DocumentView,
    state: &mut State,
    world: &mut World,
    size: (u32, u32),
    scale: f32,
    metrics: &dyn TextMeasure,
) -> Option<DrawList> {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let viewport = Rect::new(0.0, 0.0, size.0 as f32 / s, size.1 as f32 / s);
    let pointer = pointer_from_input(world.resource::<Input>(), s);
    run_ui_frame(view, state, world, viewport, pointer, metrics)
}
