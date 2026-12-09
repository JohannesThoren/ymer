//! Input as the editor window sees it, free of any windowing library: a small
//! event enum and a translator that turns events into calls on [`EditorApp`],
//! the same calls the headless tests make.

use ymer_ui::{Key, TextMeasure, Vec2};

use super::EditorApp;

/// A pointer press that moves farther than this many pixels before it is
/// released is a drag; anything shorter is a click.
pub const DRAG_THRESHOLD: f32 = 4.0;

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

/// What the window reports. Positions are in window pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    PointerMoved(Vec2),
    PointerButton {
        pressed: bool,
        button: MouseButton,
    },
    /// The wheel in pixels; positive scrolls the content down.
    Wheel(f32),
    /// Characters the user typed (already composed by the system).
    Text(String),
    /// A key press (also auto-repeat), with the modifiers held.
    Key {
        key: KeyInput,
        ctrl: bool,
        shift: bool,
    },
}

/// Remembers the pointer between events and turns a press, moves and a
/// release into a click or a drag.
#[derive(Debug, Default)]
pub struct InputTranslator {
    pointer: Vec2,
    press: Option<Vec2>,
    moved_far: bool,
}

impl InputTranslator {
    /// The pointer's last position, for hover drawing.
    pub fn pointer(&self) -> Vec2 {
        self.pointer
    }

    /// Applies one event to `app`. `size` is the window size in pixels.
    /// Returns whether anything may look different afterwards.
    pub fn translate(
        &mut self,
        app: &mut EditorApp,
        event: InputEvent,
        size: Vec2,
        measure: &dyn TextMeasure,
    ) -> bool {
        match event {
            InputEvent::PointerMoved(position) => {
                self.pointer = position;
                if let Some(origin) = self.press
                    && (position.x - origin.x).hypot(position.y - origin.y) > DRAG_THRESHOLD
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
                false
            }
            InputEvent::PointerButton {
                pressed: false,
                button: MouseButton::Left,
            } => {
                let Some(origin) = self.press.take() else {
                    return false;
                };
                if std::mem::take(&mut self.moved_far) {
                    app.drag(origin, self.pointer, size, measure);
                } else {
                    app.click_at(origin, size, measure);
                }
                true
            }
            InputEvent::PointerButton { .. } => false,
            InputEvent::Wheel(dy) => {
                app.wheel(self.pointer, dy, size, measure);
                true
            }
            InputEvent::Text(text) => {
                app.type_text(&text, size, measure);
                true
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
