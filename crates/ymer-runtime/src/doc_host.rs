//! Värd för ett `ymer-ui`-dokument i appen: samma gränssnitt på native och webben.
//!
//! Spelet ger en [`DocumentView`]. Varje frame bygger den dokumentet (eller `None` när inget ska
//! visas), värden lägger ut det, matar in pekaren från [`Input`], ger vyn tillbaka händelserna
//! och ritar resultatet i skärmrymd ovanpå spelet. Pekaren är "över gränssnittet" så länge
//! [`DocumentFocus::pointer_over`] är sann; spelet läser den innan det tolkar musklick.
//!
//! Det här är motorns enda väg för spelgränssnitt, och den fungerar på native och wasm32.

use bevy_ecs::prelude::*;
use ymer_core::{Input, Vec2 as CoreVec2};
use ymer_render::{Assets, DrawItem, Renderer};
use ymer_ui::prelude::*;
use ymer_ui::{FontAtlas, TextMeasure};

use crate::console::ConsoleLayer;
use crate::ui_backend::UiBackend;

/// Vy som inte visar något; används när bara konsolen finns.
pub struct NoView;

impl DocumentView for NoView {
    fn document(&mut self, _: &mut World) -> Option<Document> {
        None
    }
    fn handle(&mut self, _: &mut World, _: &Events) {}
}

/// Spelets vy med konsolen ovanpå: dokumenten läggs i en gemensam stapel så att de delar
/// layout, fokus och händelser.
struct WithConsole<'a> {
    game: &'a mut dyn DocumentView,
    console: &'a mut ConsoleLayer,
}

impl DocumentView for WithConsole<'_> {
    fn document(&mut self, world: &mut World) -> Option<Document> {
        let game = self.game.document(world);
        let Some(console) = self.console.node(world) else {
            return game;
        };
        let mut children = Vec::new();
        if let Some(game) = game {
            children.push(game.root);
        }
        children.push(console);
        Some(Document::new(
            Node::panel()
                .with_style(Style::stack().with_size(Size::Fill, Size::Fill))
                .with_children(children),
        ))
    }

    fn handle(&mut self, world: &mut World, events: &Events) {
        self.console.handle(world, events);
        self.game.handle(world, events);
    }

    fn viewport(&mut self, viewport: Rect) {
        self.game.viewport(viewport);
    }
}

/// Vad spelet implementerar.
pub trait DocumentView {
    /// Dokumentet att visa den här framen, eller `None` när inget gränssnitt är uppe.
    fn document(&mut self, world: &mut World) -> Option<Document>;
    /// Klick och andra händelser från dokumentet som `document` just gav.
    fn handle(&mut self, world: &mut World, events: &Events);
    /// Vyns storlek i logiska punkter, innan `document` anropas den här framen. Vyer som
    /// bygger sitt träd efter fönstrets storlek (spelmodulens UI) läser den; standard gör inget.
    fn viewport(&mut self, _viewport: Rect) {}
}

/// Ligger i världen medan en [`DocumentView`] används.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentFocus {
    /// Pekaren är över gränssnittet – spelet ska ignorera musklick.
    pub pointer_over: bool,
    /// Ett textfält har tangentbordsfokus: spelet ska inte tolka tangenter som rörelse.
    pub keyboard_captured: bool,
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

/// Tar emot ett tangenttryck från fönstersystemet: tangentens namn (`KeyCode`:s Debug-namn),
/// tryck/släpp, om det är en upprepning, och tecknen tangenten gav (layout- och shifttolkade).
/// Styrtecken räknas inte som text. Upprepning ger nytt "just pressed", så att Backspace och
/// pilar går att hålla nere i ett textfält.
pub fn apply_key_event(
    input: &mut Input,
    name: &str,
    pressed: bool,
    repeat: bool,
    text: Option<&str>,
) {
    if !pressed {
        input.release(name);
        return;
    }
    if repeat {
        input.repeat(name);
    } else {
        input.press(name);
    }
    if let Some(text) = text {
        let printable: String = text.chars().filter(|c| !c.is_control()).collect();
        input.push_text(&printable);
    }
}

/// Indata till gränssnittet för den här framen: pekaren plus skrivna tecken och
/// redigeringstangenter ur `Input`.
pub fn ui_input_from_core(input: &Input, scale: f32) -> ymer_ui::Input {
    use ymer_ui::Key;
    const KEYS: &[(&str, Key)] = &[
        ("Backspace", Key::Backspace),
        ("Delete", Key::Delete),
        ("ArrowLeft", Key::Left),
        ("ArrowRight", Key::Right),
        ("ArrowUp", Key::Up),
        ("ArrowDown", Key::Down),
        ("Home", Key::Home),
        ("End", Key::End),
        ("Enter", Key::Enter),
        ("NumpadEnter", Key::Enter),
        ("Tab", Key::Tab),
        ("Escape", Key::Escape),
    ];
    let mut keys: Vec<Key> = KEYS
        .iter()
        .filter(|(name, _)| input.just_pressed(name))
        .map(|(_, key)| *key)
        .collect();
    keys.dedup();
    let held = |names: &[&str]| names.iter().any(|name| input.is_down(name));
    let mut text = input.typed_text().to_string();
    // Ctrl+A, eller Cmd+A på en Mac. Ett "a" som ändå kom som text får inte ersätta markeringen.
    if input.just_pressed("KeyA")
        && held(&["ControlLeft", "ControlRight", "SuperLeft", "SuperRight"])
    {
        keys.push(Key::SelectAll);
        text.retain(|c| !matches!(c, 'a' | 'A'));
    }
    ymer_ui::Input {
        pointer: pointer_from_input(input, scale),
        text,
        keys,
        shift: held(&["ShiftLeft", "ShiftRight"]),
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
    run_ui_frame_with_input(
        view,
        state,
        world,
        viewport,
        &ymer_ui::Input::from_pointer(pointer),
        text,
    )
}

/// Som [`run_ui_frame`] men med tecken och tangenter också (se [`ui_input_from_core`]).
pub fn run_ui_frame_with_input(
    view: &mut dyn DocumentView,
    state: &mut State,
    world: &mut World,
    viewport: Rect,
    input: &ymer_ui::Input,
    text: &dyn TextMeasure,
) -> Option<DrawList> {
    view.viewport(viewport);
    let Some(mut document) = view.document(world) else {
        *state = State::default();
        set_focus(world, false, false);
        return None;
    };
    let laid_out = layout(&document, viewport, text);
    let events = state.update_measured(&mut document, &laid_out, input, text);
    set_focus(world, events.pointer_over_ui, events.keyboard_captured);
    view.handle(world, &events);
    Some(draw_with(&document, &laid_out, state, text))
}

fn set_focus(world: &mut World, over: bool, keyboard: bool) {
    world.insert_resource(DocumentFocus {
        pointer_over: over,
        keyboard_captured: keyboard,
    });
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
    console: Option<ConsoleLayer>,
}

impl DocHost {
    pub fn new(font: Vec<u8>, view: Box<dyn DocumentView>) -> Self {
        Self {
            font,
            view,
            state: State::default(),
            backend: None,
            pending: None,
            console: None,
        }
    }

    /// Lägger debugkonsolen som ett lager ovanpå vyn.
    pub fn with_console(mut self, console: ConsoleLayer) -> Self {
        self.console = Some(console);
        self
    }

    /// Byter ut vyn mot en som omsluter den gamla. Omslaget måste själv vidarebefordra
    /// [`DocumentView::viewport`] till den inre vyn (standardimplementationen gör inget), annars
    /// får t.ex. spelmodulens UI aldrig fönstrets storlek. Konsolen (`WithConsole`) gör det.
    pub fn wrap_view(&mut self, wrap: impl FnOnce(Box<dyn DocumentView>) -> Box<dyn DocumentView>) {
        let inner = std::mem::replace(&mut self.view, Box::new(NoView));
        self.view = wrap(inner);
    }

    pub fn console(&self) -> Option<&ConsoleLayer> {
        self.console.as_ref()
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
                self.console.as_mut(),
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
            self.console.as_mut(),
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
    console: Option<&mut ConsoleLayer>,
    state: &mut State,
    world: &mut World,
    size: (u32, u32),
    scale: f32,
    metrics: &dyn TextMeasure,
) -> Option<DrawList> {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let viewport = Rect::new(0.0, 0.0, size.0 as f32 / s, size.1 as f32 / s);
    let Some(console) = console else {
        let input = ui_input_from_core(world.resource::<Input>(), s);
        return run_ui_frame_with_input(view, state, world, viewport, &input, metrics);
    };
    console.begin_frame(&mut world.resource_mut::<Input>());
    if console.is_open() {
        // Fältet är konsolens enda skrivbara widget, så fokus hålls på det.
        if state.focused.as_deref() != Some(crate::console::INPUT_ID) {
            state.focused = Some(crate::console::INPUT_ID.to_string());
            state.caret = console.input_len();
        }
        if console.take_input_replaced() {
            state.caret = console.input_len();
        }
    } else if state.focused.as_deref() == Some(crate::console::INPUT_ID) {
        state.focused = None;
    }
    let input = ui_input_from_core(world.resource::<Input>(), s);
    let mut layered = WithConsole {
        game: view,
        console,
    };
    run_ui_frame_with_input(&mut layered, state, world, viewport, &input, metrics)
}
