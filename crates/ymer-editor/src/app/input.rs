//! Input as the editor window sees it, free of any windowing library: a small
//! event enum and a translator that turns events into calls on [`EditorApp`],
//! the same calls the headless tests make.

use ymer_ui::{Key, TextMeasure, Vec2};

use super::EditorApp;

/// A pointer press that moves farther than this many logical pixels before it
/// is released is a drag; anything shorter is a click.
pub const DRAG_THRESHOLD: f32 = 4.0;

/// Logical pixels a wheel "line" scrolls.
pub const LINE_PIXELS: f32 = 40.0;

/// A key the editor reacts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyInput {
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Tab,
    Escape,
    /// A letter or digit pressed together with Ctrl (a shortcut).
    Char(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Other,
}

/// What the window reports. Positions and sizes are in physical window pixels;
/// the translator divides them by the app's UI scale, so the app and the GUI
/// only ever see logical pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    PointerMoved(Vec2),
    PointerButton {
        pressed: bool,
        button: MouseButton,
    },
    /// The wheel in physical pixels (a touchpad); positive scrolls the content down.
    Wheel(f32),
    /// The wheel in lines (a mouse wheel notch); positive scrolls the content
    /// down. A line is [`LINE_PIXELS`] logical pixels at any scale.
    WheelLines(f32),
    /// The window's scale factor changed (moved to another monitor, or the
    /// system's scaling setting changed).
    ScaleFactorChanged(f64),
    /// Characters the user typed (already composed by the system).
    Text(String),
    /// A key press (also auto-repeat), with the modifiers held.
    Key {
        key: KeyInput,
        ctrl: bool,
        shift: bool,
    },
    /// A physical key went down or up, named like `KeyboardEvent.code`
    /// (`KeyD`, `ArrowLeft`). Only a playing game uses it; the window sends
    /// it besides the editor's own `Key`/`Text` events.
    GameKey {
        code: String,
        pressed: bool,
    },
    /// The window lost the keyboard focus: releases will not be reported, so a
    /// running game lets go of every key and button.
    FocusLost,
}

/// Physical pixels to logical ones.
fn logical(physical: Vec2, scale: f32) -> Vec2 {
    Vec2::new(physical.x / scale, physical.y / scale)
}

/// Remembers the pointer between events and turns a press, moves and a
/// release into a click or a drag.
#[derive(Debug)]
pub struct InputTranslator {
    /// Physical pixels, as the window reported them.
    pointer: Vec2,
    press: Option<Vec2>,
    moved_far: bool,
    /// The UI scale of the last event, which `pointer()` divides by.
    scale: f32,
}

impl Default for InputTranslator {
    fn default() -> Self {
        Self {
            pointer: Vec2::ZERO,
            press: None,
            moved_far: false,
            scale: 1.0,
        }
    }
}

impl InputTranslator {
    /// The pointer's last position in logical pixels, for hover drawing.
    pub fn pointer(&self) -> Vec2 {
        logical(self.pointer, self.scale)
    }

    /// Applies one event to `app`. `size` is the window's physical size in
    /// pixels. Returns whether anything may look different afterwards.
    pub fn translate(
        &mut self,
        app: &mut EditorApp,
        event: InputEvent,
        size: Vec2,
        measure: &dyn TextMeasure,
    ) -> bool {
        if let InputEvent::ScaleFactorChanged(factor) = event {
            app.set_system_scale(factor);
            self.scale = app.scale();
            return true;
        }
        // Everything below is in logical pixels.
        self.scale = app.scale();
        let scale = self.scale;
        let size = logical(size, scale);
        match event {
            InputEvent::ScaleFactorChanged(_) => false,
            InputEvent::PointerMoved(position) => {
                self.pointer = position;
                // A running game sees the pointer too (its UI hovers).
                app.game_pointer(logical(position, scale), size, measure);
                if let Some(origin) = self.press
                    && (position.x - origin.x).hypot(position.y - origin.y) / scale > DRAG_THRESHOLD
                {
                    self.moved_far = true;
                }
                // Hover changes what is drawn.
                true
            }
            InputEvent::PointerButton {
                pressed: true,
                button: MouseButton::Left,
            } => {
                self.press = Some(self.pointer);
                self.moved_far = false;
                app.game_button(true);
                false
            }
            InputEvent::PointerButton {
                pressed: false,
                button: MouseButton::Left,
            } => {
                app.game_button(false);
                let Some(origin) = self.press.take() else {
                    return false;
                };
                if std::mem::take(&mut self.moved_far) {
                    app.drag(
                        logical(origin, scale),
                        logical(self.pointer, scale),
                        size,
                        measure,
                    );
                } else {
                    app.click_at(logical(origin, scale), size, measure);
                }
                true
            }
            InputEvent::PointerButton { .. } => false,
            InputEvent::Wheel(dy) => {
                app.wheel(logical(self.pointer, scale), dy / scale, size, measure);
                true
            }
            InputEvent::WheelLines(lines) => {
                app.wheel(
                    logical(self.pointer, scale),
                    lines * LINE_PIXELS,
                    size,
                    measure,
                );
                true
            }
            InputEvent::Text(text) => {
                app.type_text(&text, size, measure);
                app.game_text(&text);
                true
            }
            InputEvent::FocusLost => {
                app.focus_lost();
                false
            }
            InputEvent::GameKey { code, pressed } => {
                // The next tick redraws a playing game anyway.
                app.game_key(&code, pressed);
                false
            }
            InputEvent::Key { key, ctrl, shift } => {
                match key {
                    KeyInput::Char(c) => {
                        // Without Ctrl a character arrives as `Text`; a bare
                        // `Char` is not a shortcut.
                        if !ctrl || !app.shortcut(c, ctrl, shift) {
                            return false;
                        }
                    }
                    KeyInput::PageUp => app.page(false, shift),
                    KeyInput::PageDown => app.page(true, shift),
                    named => {
                        let key = match named {
                            KeyInput::Backspace => Key::Backspace,
                            KeyInput::Delete => Key::Delete,
                            KeyInput::Left => Key::Left,
                            KeyInput::Right => Key::Right,
                            KeyInput::Up => Key::Up,
                            KeyInput::Down => Key::Down,
                            KeyInput::Home => Key::Home,
                            KeyInput::End => Key::End,
                            KeyInput::Enter => Key::Enter,
                            KeyInput::Tab => Key::Tab,
                            _ => Key::Escape,
                        };
                        app.key(key, shift, ctrl, size, measure);
                    }
                }
                true
            }
        }
    }
}
