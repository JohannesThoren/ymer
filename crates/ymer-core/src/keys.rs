//! Tangentkoder i ABI v2 (`docs/abi.md`). Koderna är stabila; nya tangenter får nya koder,
//! befintliga ändras aldrig. Värden översätter en kod till `KeyboardEvent.code`-namn
//! (som `Input` använder), gästen använder samma uppräkning som `guest::Key`.
//! Ingen beroende av motorn, så modulen kan ta in den med bara `guest`.

macro_rules! keys {
    ($($(#[$m:meta])* $name:ident = $code:literal => [$($web:literal),+];)+) => {
        /// En tangent som ett spel kan fråga efter. Talet är ABI-koden.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u32)]
        pub enum Key {
            $($(#[$m])* $name = $code,)+
        }

        impl Key {
            /// Alla tangenter, i kodordning.
            pub const ALL: &'static [Key] = &[$(Key::$name),+];

            /// Tangenten med ABI-koden `code`, om den finns.
            pub fn from_code(code: u32) -> Option<Key> {
                match code {
                    $($code => Some(Key::$name),)+
                    _ => None,
                }
            }

            /// `KeyboardEvent.code`-namnen som räknas som den här tangenten
            /// (Shift och Ctrl finns till vänster och höger).
            pub fn web_codes(self) -> &'static [&'static str] {
                match self {
                    $(Key::$name => &[$($web),+],)+
                }
            }
        }
    };
}

keys! {
    A = 1 => ["KeyA"]; B = 2 => ["KeyB"]; C = 3 => ["KeyC"]; D = 4 => ["KeyD"];
    E = 5 => ["KeyE"]; F = 6 => ["KeyF"]; G = 7 => ["KeyG"]; H = 8 => ["KeyH"];
    I = 9 => ["KeyI"]; J = 10 => ["KeyJ"]; K = 11 => ["KeyK"]; L = 12 => ["KeyL"];
    M = 13 => ["KeyM"]; N = 14 => ["KeyN"]; O = 15 => ["KeyO"]; P = 16 => ["KeyP"];
    Q = 17 => ["KeyQ"]; R = 18 => ["KeyR"]; S = 19 => ["KeyS"]; T = 20 => ["KeyT"];
    U = 21 => ["KeyU"]; V = 22 => ["KeyV"]; W = 23 => ["KeyW"]; X = 24 => ["KeyX"];
    Y = 25 => ["KeyY"]; Z = 26 => ["KeyZ"];
    Digit0 = 30 => ["Digit0"]; Digit1 = 31 => ["Digit1"]; Digit2 = 32 => ["Digit2"];
    Digit3 = 33 => ["Digit3"]; Digit4 = 34 => ["Digit4"]; Digit5 = 35 => ["Digit5"];
    Digit6 = 36 => ["Digit6"]; Digit7 = 37 => ["Digit7"]; Digit8 = 38 => ["Digit8"];
    Digit9 = 39 => ["Digit9"];
    ArrowLeft = 40 => ["ArrowLeft"]; ArrowRight = 41 => ["ArrowRight"];
    ArrowUp = 42 => ["ArrowUp"]; ArrowDown = 43 => ["ArrowDown"];
    Space = 50 => ["Space"]; Enter = 51 => ["Enter", "NumpadEnter"];
    Escape = 52 => ["Escape"];
    Shift = 53 => ["ShiftLeft", "ShiftRight"];
    Ctrl = 54 => ["ControlLeft", "ControlRight"];
    // E-13: redigeringstangenter, funktionstangenter och det numeriska tangentbordet.
    Backspace = 55 => ["Backspace"]; Tab = 56 => ["Tab"]; Delete = 57 => ["Delete"];
    Home = 58 => ["Home"]; End = 59 => ["End"];
    F1 = 60 => ["F1"]; F2 = 61 => ["F2"]; F3 = 62 => ["F3"]; F4 = 63 => ["F4"];
    F5 = 64 => ["F5"]; F6 = 65 => ["F6"]; F7 = 66 => ["F7"]; F8 = 67 => ["F8"];
    F9 = 68 => ["F9"]; F10 = 69 => ["F10"]; F11 = 70 => ["F11"]; F12 = 71 => ["F12"];
    Numpad0 = 72 => ["Numpad0"]; Numpad1 = 73 => ["Numpad1"]; Numpad2 = 74 => ["Numpad2"];
    Numpad3 = 75 => ["Numpad3"]; Numpad4 = 76 => ["Numpad4"]; Numpad5 = 77 => ["Numpad5"];
    Numpad6 = 78 => ["Numpad6"]; Numpad7 = 79 => ["Numpad7"]; Numpad8 = 80 => ["Numpad8"];
    Numpad9 = 81 => ["Numpad9"];
}

/// `KeyboardEvent.code` för ABI-koden, tom för okända koder.
pub fn web_codes(code: u32) -> &'static [&'static str] {
    Key::from_code(code).map_or(&[], Key::web_codes)
}

/// Musknappens namn som `Input` använder (winits `MouseButton`-debugnamn).
pub fn mouse_button_name(button: u32) -> Option<&'static str> {
    match button {
        0 => Some("Left"),
        1 => Some("Right"),
        2 => Some("Middle"),
        3 => Some("Back"),
        4 => Some("Forward"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_are_unique() {
        for &k in Key::ALL {
            assert_eq!(Key::from_code(k as u32), Some(k));
        }
        let mut codes: Vec<u32> = Key::ALL.iter().map(|&k| k as u32).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), Key::ALL.len());
    }

    #[test]
    fn documented_codes_are_stable() {
        assert_eq!(Key::A as u32, 1);
        assert_eq!(Key::W as u32, 23);
        assert_eq!(Key::Digit0 as u32, 30);
        assert_eq!(Key::ArrowLeft as u32, 40);
        assert_eq!(Key::Space as u32, 50);
        assert_eq!(Key::Ctrl as u32, 54);
        // E-13: appended after Ctrl.
        assert_eq!(Key::Backspace as u32, 55);
        assert_eq!(Key::Tab as u32, 56);
        assert_eq!(Key::Delete as u32, 57);
        assert_eq!(Key::Home as u32, 58);
        assert_eq!(Key::End as u32, 59);
        assert_eq!(Key::F1 as u32, 60);
        assert_eq!(Key::F12 as u32, 71);
        assert_eq!(Key::Numpad0 as u32, 72);
        assert_eq!(Key::Numpad9 as u32, 81);
        assert_eq!(Key::F5.web_codes(), ["F5"]);
        assert_eq!(Key::Numpad7.web_codes(), ["Numpad7"]);
        assert_eq!(Key::Backspace.web_codes(), ["Backspace"]);
        assert_eq!(Key::W.web_codes(), ["KeyW"]);
        assert_eq!(Key::Shift.web_codes(), ["ShiftLeft", "ShiftRight"]);
        assert_eq!(web_codes(999), &[] as &[&str]);
        assert_eq!(mouse_button_name(1), Some("Right"));
        assert_eq!(mouse_button_name(9), None);
    }
}
