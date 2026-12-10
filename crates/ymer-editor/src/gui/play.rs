//! What a running game gets from the editor besides `step`, done the way the
//! runner's window does it: the module's UI frame before each step (as
//! `DocHost::update`), the pointer, keys and typed text in the game's `Input`,
//! and the size of its "window" (the viewport).
//!
//! The UI is laid out in game points: the game's `game.ron` window fits the
//! viewport, so a 960 x 540 game's UI looks the same in a smaller viewport, only
//! smaller.

use std::collections::BTreeSet;

use anyhow::{Result, anyhow};
use ymer_core::{Input, Screen, Vec2};
use ymer_runtime::doc_host::{run_ui_frame_with_input, ui_input_from_core};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::game_ui::GameUiView;
use ymer_runtime::presentation::ui_font_bytes;
use ymer_ui::{Document, FontAtlas, Rect, State};

use super::viewport::GameUiLook;

/// The module's UI as the editor hosts it.
struct GameUi {
    font: Vec<u8>,
    /// Measures text for layout and hit tests (the runner's atlas does the same).
    metrics: FontAtlas,
    /// Hover, pressed and focus state between frames.
    state: State,
    view: GameUiView,
}

/// The editor's side of a running game's input.
#[derive(Default)]
pub(super) struct PlayInput {
    ui: Option<GameUi>,
    /// The viewport in physical pixels, once it has been drawn or pointed at.
    view: Option<(u32, u32)>,
    /// Keys the editor pressed in the game and has not released.
    keys: BTreeSet<String>,
    mouse_down: bool,
    /// The pointer is over the viewport.
    inside: bool,
    /// The game is paused: a click in the viewport picks, it does not reach the game.
    paused: bool,
}

/// Viewport pixels per game point: the game window (`game.ron`) fits the viewport.
pub(super) fn ui_scale(runtime: &GameRuntime, width: u32, height: u32) -> f32 {
    let window = &runtime.manifest().window;
    let scale = (width as f32 / window.width as f32).min(height as f32 / window.height as f32);
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

impl PlayInput {
    pub(super) fn new(runtime: &GameRuntime) -> Result<Self> {
        let ui = if runtime.module().has_ui() {
            let font = ui_font_bytes(runtime.manifest(), runtime.source().as_ref());
            let metrics = FontAtlas::from_font_bytes(font.clone(), 1024, 1024)
                .map_err(|e| anyhow!("the game's UI font: {e}"))?;
            Some(GameUi {
                font,
                metrics,
                state: State::default(),
                view: runtime.ui_view(),
            })
        } else {
            None
        };
        Ok(Self {
            ui,
            ..Self::default()
        })
    }

    pub(super) fn set_view(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.view = Some((width, height));
        }
    }

    /// The viewport size, or the game window's before the viewport is known.
    fn size(&self, runtime: &GameRuntime) -> (u32, u32) {
        let window = &runtime.manifest().window;
        self.view.unwrap_or((window.width, window.height))
    }

    /// As the runner's frame before the game's systems: the screen size, then the
    /// UI frame (layout, pointer, events to the module, `DocumentFocus`), which
    /// must see this frame's clicks before `Input::end_frame` clears them.
    pub(super) fn before_step(&mut self, runtime: &mut GameRuntime) {
        let (width, height) = self.size(runtime);
        let scale = ui_scale(runtime, width, height);
        let world = runtime.world_mut();
        world.insert_resource(Screen {
            size: Vec2::new(width as f32, height as f32),
        });
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        let input = ui_input_from_core(world.resource::<Input>(), scale);
        let points = Rect::new(0.0, 0.0, width as f32 / scale, height as f32 / scale);
        // The draw list is not kept: the viewport lays the UI out again when drawn.
        let _ = run_ui_frame_with_input(
            &mut ui.view,
            &mut ui.state,
            world,
            points,
            &input,
            &ui.metrics,
        );
    }

    /// What the viewport draws on top of the world, scaled by `scale`.
    pub(super) fn ui_look<'a>(
        &'a self,
        document: Option<&'a Document>,
        scale: f32,
    ) -> Option<GameUiLook<'a>> {
        let ui = self.ui.as_ref()?;
        Some(GameUiLook {
            document: document?,
            state: &ui.state,
            font: &ui.font,
            scale,
        })
    }

    pub(super) fn key(&mut self, runtime: &mut GameRuntime, code: &str, pressed: bool) {
        let mut input = runtime.world_mut().resource_mut::<Input>();
        if pressed {
            input.press(code);
            self.keys.insert(code.to_string());
        } else {
            input.release(code);
            self.keys.remove(code);
        }
    }

    /// The pointer at `pixel` (viewport pixels, origin top left), or outside the viewport.
    pub(super) fn pointer(&mut self, runtime: &mut GameRuntime, pixel: Option<Vec2>) {
        self.inside = pixel.is_some();
        // Outside, the game sees the pointer off its window, so nothing is hovered.
        let at = pixel.unwrap_or(Vec2::new(-1.0, -1.0));
        runtime
            .world_mut()
            .resource_mut::<Input>()
            .set_mouse_position(at);
    }

    /// Pausing lets go of a button the game holds (its release would come
    /// while the game does not listen).
    pub(super) fn set_paused(&mut self, paused: bool, runtime: &mut GameRuntime) {
        self.paused = paused;
        if paused && std::mem::take(&mut self.mouse_down) {
            runtime
                .world_mut()
                .resource_mut::<Input>()
                .release_mouse("Left");
        }
    }

    /// The left button: a press reaches the game only over the viewport and
    /// not while paused, the release of a press it got always does.
    pub(super) fn button(&mut self, runtime: &mut GameRuntime, pressed: bool) {
        let mut input = runtime.world_mut().resource_mut::<Input>();
        if pressed && self.inside && !self.mouse_down && !self.paused {
            input.press_mouse("Left");
            self.mouse_down = true;
        } else if !pressed && self.mouse_down {
            input.release_mouse("Left");
            self.mouse_down = false;
        }
    }

    pub(super) fn text(&mut self, runtime: &mut GameRuntime, text: &str) {
        let printable: String = text.chars().filter(|c| !c.is_control()).collect();
        runtime
            .world_mut()
            .resource_mut::<Input>()
            .push_text(&printable);
    }

    /// Releases every key and the button the game holds (the window lost the focus
    /// and will not report their releases).
    pub(super) fn release_all(&mut self, runtime: &mut GameRuntime) {
        let mut input = runtime.world_mut().resource_mut::<Input>();
        for key in std::mem::take(&mut self.keys) {
            input.release(key);
        }
        if std::mem::take(&mut self.mouse_down) {
            input.release_mouse("Left");
        }
    }
}
