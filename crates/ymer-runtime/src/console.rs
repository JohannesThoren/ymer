//! Debug-konsolen. Toggla med `` ` `` (backtick/grave; samma fysiska tangent som § på svensk
//! layout). Byggd på `ymer-ui` och ett lager i [`crate::doc_host::DocHost`], så den fungerar
//! likadant på native och webben och ritas ovanpå spelets eget gränssnitt.
//!
//! Två saker hålls medvetet isär: `ConsoleLog` (i `ymer-core`) är bara en delad buffert som
//! `console.log` i skript skriver till – den finns oavsett om någon UI visar den. Den här
//! modulen är UI:t plus kommandoexekveringen ovanpå.

use bevy_ecs::prelude::*;
use ymer_core::{ConsoleLog, Input, LogLevel};
use ymer_ui::prelude::*;

/// Id:t på konsolens inmatningsfält.
pub const INPUT_ID: &str = "console.input";
/// Så många loggrader visas.
const VISIBLE_LINES: usize = 14;
const BACK: Color = Color {
    r: 0.07,
    g: 0.08,
    b: 0.11,
    a: 0.94,
};

pub struct ConsoleLayer {
    open: bool,
    input: String,
    history: Vec<String>,
    history_cursor: Option<usize>,
    /// Texten i fältet byttes av koden (historik): markören ska flyttas till slutet.
    input_replaced: bool,
}

impl Default for ConsoleLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleLayer {
    pub fn new() -> Self {
        Self {
            open: false,
            input: String::new(),
            history: Vec::new(),
            history_cursor: None,
            input_replaced: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Antal tecken i fältet.
    pub fn input_len(&self) -> usize {
        self.input.chars().count()
    }

    /// Sant en gång efter att koden bytt fältets text (så att markören kan flyttas).
    pub fn take_input_replaced(&mut self) -> bool {
        std::mem::take(&mut self.input_replaced)
    }

    /// Första steget varje frame: backtick öppnar/stänger, och medan den är öppen
    /// bläddrar ↑/↓ i historiken. Backtick och § skrivs aldrig in i fältet.
    pub fn begin_frame(&mut self, input: &mut Input) {
        let toggled = input.just_pressed("Backquote");
        if toggled {
            self.open = !self.open;
        }
        if toggled || self.open {
            input.strip_typed(&['`', '§']);
        }
        if !self.open {
            return;
        }
        if input.just_pressed("ArrowUp") {
            self.navigate_history(-1);
        }
        if input.just_pressed("ArrowDown") {
            self.navigate_history(1);
        }
    }

    /// Konsolens ritbara del, eller `None` när den är stängd.
    pub fn node(&self, world: &World) -> Option<Node> {
        if !self.open {
            return None;
        }
        let entries: Vec<_> = world
            .get_resource::<ConsoleLog>()
            .map(|log| log.entries().cloned().collect())
            .unwrap_or_default();
        let skip = entries.len().saturating_sub(VISIBLE_LINES);
        let lines = entries.iter().skip(skip).map(|e| {
            let color = match e.level {
                LogLevel::Error => Color::rgb(0.94, 0.35, 0.35),
                LogLevel::Warn => Color::rgb(0.9, 0.75, 0.3),
                LogLevel::Info => Color::rgb(0.47, 0.7, 0.94),
                LogLevel::Log => Color::rgb(0.88, 0.89, 0.92),
            };
            Node::label(format!("[{}] {}", e.source, e.message))
                .with_style(Style::default().with_color(color).with_font_size(14.0))
        });
        let status = "bara loggvisning";
        let panel = Node::panel()
            .with_style(
                Style::column()
                    .with_gap(4.0)
                    .with_padding(Edges::all(8.0))
                    .with_background(BACK)
                    .with_size(Size::Fill, Size::Auto)
                    .with_anchor(Anchor::TopCenter),
            )
            .with_child(
                Node::label(format!("Debug-konsol  ({status})")).with_style(
                    Style::default()
                        .with_color(Color::rgb(0.6, 0.62, 0.7))
                        .with_font_size(13.0),
                ),
            )
            .with_children(lines)
            .with_child(
                Node::text_input(INPUT_ID, self.input.clone())
                    .with_placeholder("engine.find(\"Player\") … Enter kör, ↑/↓ bläddrar historik")
                    .with_style(Style::default().with_size(Size::Fill, Size::Fixed(26.0))),
            );
        Some(panel)
    }

    /// Händelser från framens dokument: ny text i fältet, Enter kör kommandot.
    pub fn handle(&mut self, world: &mut World, events: &Events) {
        if !self.open {
            return;
        }
        for (id, text) in &events.texts {
            if id == INPUT_ID {
                self.input = text.chars().filter(|c| *c != '`' && *c != '§').collect();
            }
        }
        if events.was_submitted(INPUT_ID) {
            let command = std::mem::take(&mut self.input);
            self.input_replaced = true;
            if !command.trim().is_empty() {
                self.run_command(world, &command);
                self.history.push(command);
                self.history_cursor = None;
            }
        }
    }

    fn navigate_history(&mut self, delta: i32) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.history_cursor {
            None if delta < 0 => self.history.len() - 1,
            Some(index) => index
                .saturating_add_signed(delta as isize)
                .min(self.history.len() - 1),
            None => return,
        };
        self.history_cursor = Some(next);
        self.input = self.history[next].clone();
        self.input_replaced = true;
    }

    fn run_command(&mut self, world: &mut World, command: &str) {
        // Ekot skrivs oavsett scripting, så man ser vad man körde.
        if let Some(mut log) = world.get_resource_mut::<ConsoleLog>() {
            log.push(LogLevel::Log, format!("> {command}"), "console");
        }

        if let Some(mut log) = world.get_resource_mut::<ConsoleLog>() {
            log.push(
                LogLevel::Error,
                "kommandoraden kör ingen kod i den här versionen",
                "console",
            );
        }
    }
}
