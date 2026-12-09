//! Redigering av ett textfält: markör, markering, tangenter och var i
//! texten en punkt hamnar.
//!
//! Allt räknas i tecken, inte byte: en å är två byte och skulle annars
//! klyvas av backsteg. Och allt som har med lägen att göra mäts med samma
//! [`TextMeasure`] som layouten och ritaren fick – annars hamnar markören
//! bredvid det tecken man klickade på så fort typsnittet är proportionellt.

use crate::geom::Vec2;
use crate::state::{Input, Key};
use crate::text::TextMeasure;

/// En text under redigering, med markör och markeringens andra ände.
pub(crate) struct Edit<'a> {
    pub chars: Vec<char>,
    pub caret: usize,
    /// Där markeringen började. Markeringen är spannet mellan den och
    /// markören; är de lika finns ingen.
    pub anchor: Option<usize>,
    pub multiline: bool,
    pub measure: &'a dyn TextMeasure,
    pub size: f32,
}

/// Det i en frames tangenter som fältet självt inte kan avgöra vad det betyder.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub changed: bool,
    pub enter: bool,
    pub tab: bool,
    pub escape: bool,
}

impl Edit<'_> {
    pub fn selection(&self) -> Option<(usize, usize)> {
        selection(self.anchor, self.caret)
    }

    /// Tar bort det markerade. Markeringen hävs i båda fallen.
    fn delete_selection(&mut self) -> bool {
        let removed = match self.selection() {
            Some((start, end)) => {
                self.chars.drain(start..end);
                self.caret = start;
                true
            }
            None => false,
        };
        self.anchor = None;
        removed
    }

    /// Flyttar markören; med `extend` växer markeringen i stället för att hävas.
    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.caret);
        } else {
            self.anchor = None;
        }
        self.caret = to.min(self.chars.len());
    }

    fn insert(&mut self, ch: char) {
        self.delete_selection();
        self.chars.insert(self.caret, ch);
        self.caret += 1;
    }

    pub fn apply(&mut self, input: &Input) -> Outcome {
        let mut out = Outcome::default();
        self.caret = self.caret.min(self.chars.len());
        let shift = input.shift;

        for key in &input.keys {
            match key {
                Key::SelectAll => {
                    self.anchor = Some(0);
                    self.caret = self.chars.len();
                }
                Key::Backspace => {
                    if self.delete_selection() {
                        out.changed = true;
                    } else if self.caret > 0 {
                        self.chars.remove(self.caret - 1);
                        self.caret -= 1;
                        out.changed = true;
                    }
                }
                Key::Delete => {
                    if self.delete_selection() {
                        out.changed = true;
                    } else if self.caret < self.chars.len() {
                        self.chars.remove(self.caret);
                        out.changed = true;
                    }
                }
                // Utan skift läggs markören i markeringens kant, som i alla
                // andra fält – inte ett steg förbi den.
                Key::Left => match self.selection() {
                    Some((start, _)) if !shift => self.move_to(start, false),
                    _ => self.move_to(self.caret.saturating_sub(1), shift),
                },
                Key::Right => match self.selection() {
                    Some((_, end)) if !shift => self.move_to(end, false),
                    _ => self.move_to(self.caret + 1, shift),
                },
                Key::Home => self.move_to(line_start(&self.chars, self.caret), shift),
                Key::End => self.move_to(line_end(&self.chars, self.caret), shift),
                Key::Up | Key::Down if self.multiline => {
                    let to = self.vertical(*key == Key::Down);
                    self.move_to(to, shift);
                }
                // En rad har inget över eller under sig. Markeringen hävs ändå,
                // så att den som byter ut texten på pil upp (konsolens historik)
                // inte får en gammal markering över den nya texten.
                Key::Up | Key::Down => {
                    if !shift {
                        self.anchor = None;
                    }
                }
                Key::Enter if self.multiline => {
                    self.insert('\n');
                    out.changed = true;
                }
                Key::Enter => out.enter = true,
                Key::Tab => out.tab = true,
                Key::Escape => {
                    self.anchor = None;
                    out.escape = true;
                }
            }
        }

        for ch in input.text.chars() {
            // Styrtecken kommer som tangenter, inte som text.
            if ch.is_control() {
                continue;
            }
            self.insert(ch);
            out.changed = true;
        }
        out
    }

    /// Markörens nya plats en rad upp eller ned, så nära samma x som möjligt.
    /// Från första raden uppåt hamnar den först, från sista nedåt sist.
    fn vertical(&self, down: bool) -> usize {
        let start = line_start(&self.chars, self.caret);
        let x = width(&self.chars[start..self.caret], self.measure, self.size);
        if down {
            let end = line_end(&self.chars, self.caret);
            if end >= self.chars.len() {
                return self.chars.len();
            }
            let next = end + 1;
            nearest_in_line(&self.chars, next, x, self.measure, self.size)
        } else {
            if start == 0 {
                return 0;
            }
            let previous = line_start(&self.chars, start - 1);
            nearest_in_line(&self.chars, previous, x, self.measure, self.size)
        }
    }
}

pub(crate) fn selection(anchor: Option<usize>, caret: usize) -> Option<(usize, usize)> {
    let anchor = anchor?;
    (anchor != caret).then(|| (anchor.min(caret), anchor.max(caret)))
}

/// Första tecknet på raden som `index` står på.
pub(crate) fn line_start(chars: &[char], index: usize) -> usize {
    let index = index.min(chars.len());
    chars[..index]
        .iter()
        .rposition(|&c| c == '\n')
        .map_or(0, |newline| newline + 1)
}

/// Platsen före radbrytningen (eller textens slut) på raden `index` står på.
pub(crate) fn line_end(chars: &[char], index: usize) -> usize {
    let index = index.min(chars.len());
    chars[index..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(chars.len(), |offset| index + offset)
}

/// Raden (från noll) och x-läget för platsen `index`.
pub(crate) fn position(
    chars: &[char],
    index: usize,
    measure: &dyn TextMeasure,
    size: f32,
) -> (usize, f32) {
    let index = index.min(chars.len());
    let start = line_start(chars, index);
    let row = chars[..start].iter().filter(|&&c| c == '\n').count();
    (row, width(&chars[start..index], measure, size))
}

pub(crate) fn width(chars: &[char], measure: &dyn TextMeasure, size: f32) -> f32 {
    measure.measure(&chars.iter().collect::<String>(), size).x
}

/// Platsen på raden som börjar vid `start` som ligger närmast `x`.
fn nearest_in_line(
    chars: &[char],
    start: usize,
    x: f32,
    measure: &dyn TextMeasure,
    size: f32,
) -> usize {
    let end = line_end(chars, start);
    let mut previous = 0.0f32;
    for index in start..end {
        let next = width(&chars[start..=index], measure, size);
        if next >= x {
            // Mellan två tecken: det närmaste vinner, lika långt ger det första.
            return if x - previous <= next - x {
                index
            } else {
                index + 1
            };
        }
        previous = next;
    }
    end
}

/// Platsen i texten närmast punkten `at`, räknad från textens övre vänstra
/// hörn. En rad: bara x räknas. Flera: raden väljs först, klampad till de
/// rader som finns, så ett klick under sista raden hamnar på den.
pub(crate) fn index_at(
    chars: &[char],
    multiline: bool,
    at: Vec2,
    line_height: f32,
    measure: &dyn TextMeasure,
    size: f32,
) -> usize {
    let mut start = 0;
    if multiline && line_height > 0.0 {
        let rows = chars.iter().filter(|&&c| c == '\n').count();
        let row = ((at.y / line_height).floor().max(0.0) as usize).min(rows);
        for _ in 0..row {
            start = line_end(chars, start) + 1;
        }
    }
    nearest_in_line(chars, start, at.x, measure, size)
}

/// Ordet kring platsen `index`: en följd bokstäver, siffror eller `_`. Står
/// platsen på något annat blir det det enda tecknet.
pub(crate) fn word_at(chars: &[char], index: usize) -> (usize, usize) {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let index = index.min(chars.len());
    let at = if index < chars.len() && word(chars[index]) {
        index
    } else if index > 0 && word(chars[index - 1]) {
        index - 1
    } else if index < chars.len() {
        return (index, index + 1);
    } else {
        return (index, index);
    };
    let start = chars[..at]
        .iter()
        .rposition(|&c| !word(c))
        .map_or(0, |i| i + 1);
    let end = chars[at..]
        .iter()
        .position(|&c| !word(c))
        .map_or(chars.len(), |i| at + i);
    (start, end)
}
