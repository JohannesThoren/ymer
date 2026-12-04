//! Den inbyggda launchern: en startmeny som ritas av `ymer-ui` och fungerar likadant på native
//! och webben. Spelaren väljer Spela, ställer in upplösning m.m. och – om spelet har mods
//! påslaget – väljer mods, innan spelet startar.
//!
//! Tillståndet bor i världen som [`LauncherState`]; vyn ([`Launcher`]) är en [`DocumentView`]
//! som ritar menyn tills spelaren trycker Spela och därefter lämnar över skärmen till spelets
//! egen vy. [`crate::App`] läser `requests` varje frame och gör det som kräver fönster,
//! renderare eller disk.

use bevy_ecs::prelude::*;
use ymer_ui::prelude::*;

use crate::doc_host::DocumentView;
use crate::mod_store::WebModEvent;
use crate::settings::{Settings, WindowMode};

/// Vad spelet berättar om sig självt för launchern.
#[derive(Debug, Clone, Default)]
pub struct LauncherConfig {
    pub title: String,
    /// `Some` när spelet har mods påslaget – annars finns ingen mods-meny.
    pub mods: Option<ModSupport>,
    /// Spelet har en egen skärm mellan huvudmenyn och spelet (inloggning, lobby, …). Då öppnar
    /// Spela den i stället för att starta; spelet startar själv med `LauncherState::begin_play`.
    pub game_screen: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ModSupport {
    pub entries: Vec<ModEntry>,
    /// Spelaren kan lägga till och ta bort paket i launchern (webben). På native ligger
    /// paketen i en mapp som spelaren hanterar själv.
    pub can_add: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModEntry {
    /// Filnamnet i mods-mappen – det är så spelet hittar paketet igen.
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// Paketet gick inte att läsa. Det visas, men går aldrig att slå på.
    pub error: Option<String>,
}

impl ModEntry {
    /// En listpost för ett `.pak` i minnet. Ett paket som inte går att läsa (eller tomma bytes)
    /// blir en felpost: den visas men går aldrig att slå på. `name` är filnamnet och blir id.
    pub fn from_pak(name: &str, bytes: &[u8]) -> ModEntry {
        Self::from_pak_with_manifest(name, bytes).0
    }

    /// Som `from_pak`, men ger också paketets manifest-id när det gick att läsa.
    pub fn from_pak_with_manifest(name: &str, bytes: &[u8]) -> (ModEntry, Option<String>) {
        let loaded = if bytes.is_empty() {
            Err("filen är tom".to_string())
        } else if bytes.len() > crate::mod_store::MAX_PAK_BYTES {
            Err("filen är för stor".to_string())
        } else {
            ymer_mod::ModPack::from_pak_bytes(bytes.to_vec()).map_err(|e| e.to_string())
        };
        match loaded {
            Ok(pack) => (
                ModEntry {
                    id: name.to_string(),
                    name: format!("{} ({})", pack.manifest.name, pack.manifest.version),
                    enabled: false,
                    error: None,
                },
                Some(pack.manifest.id),
            ),
            Err(error) => (
                ModEntry {
                    id: name.to_string(),
                    name: name.to_string(),
                    enabled: false,
                    error: Some(error),
                },
                None,
            ),
        }
    }
}

impl ModSupport {
    /// Lägger till en post, eller ersätter den med samma id. Listan hålls sorterad på id.
    pub fn upsert(&mut self, entry: ModEntry) {
        match self.entries.iter_mut().find(|e| e.id == entry.id) {
            Some(slot) => *slot = entry,
            None => {
                self.entries.push(entry);
                self.entries.sort_by(|a, b| a.id.cmp(&b.id));
            }
        }
    }

    /// Tar bort posten; `true` om den fanns.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    /// Listar mods i en mapp: varje `*.pak` och varje undermapp med `mod.json`, sorterade på
    /// filnamn. Mappen saknas = inga mods. `enabled` är de sparade valen; mods som inte står
    /// där börjar avstängda, och trasiga paket är alltid avstängda.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn scan_dir(dir: &std::path::Path, enabled: &[String]) -> Self {
        let Ok(read) = std::fs::read_dir(dir) else {
            return Self::default();
        };
        let mut paths: Vec<_> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        let mut entries = Vec::new();
        for path in paths {
            let is_pak = path.is_file() && path.extension().is_some_and(|e| e == "pak");
            let is_folder = path.is_dir() && path.join("mod.json").is_file();
            let loaded = if is_pak {
                ymer_mod::ModPack::from_pak_file(&path)
            } else if is_folder {
                ymer_mod::ModPack::from_dir(&path)
            } else {
                continue;
            };
            let Some(id) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            entries.push(match loaded {
                Ok(pack) => ModEntry {
                    name: format!("{} ({})", pack.manifest.name, pack.manifest.version),
                    enabled: enabled.contains(&id),
                    error: None,
                    id,
                },
                Err(e) => ModEntry {
                    name: id.clone(),
                    enabled: false,
                    error: Some(e.to_string()),
                    id,
                },
            });
        }
        Self {
            entries,
            can_add: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Main,
    Settings,
    Mods,
    /// Spelets egen förspelsskärm (se `LauncherConfig::game_screen`): spelets vy visas och
    /// hanterar sina egna händelser, men spelet har inte startat än.
    Game,
    /// Launchern är klar och spelets egen vy visas.
    Playing,
}

/// Vad launchern ber appen göra. Appen läser och nollställer dem varje frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Requests {
    /// Lägg `settings` på fönster och renderare nu.
    pub apply: bool,
    /// Skriv `settings` till lagringen.
    pub save: bool,
    /// Starta spelet (kör dess setup).
    pub play: bool,
    pub quit: bool,
    /// Öppna filväljaren och lägg till paket (bara när `ModSupport::can_add`).
    pub add_mod: bool,
    /// Ta bort paketet med detta id ur lagringen.
    pub remove_mod: Option<String>,
}

/// Förinställda gränssnittsskalor. Ett reglage skulle ändra sin egen storlek medan man drar
/// i det, så skalan väljs ur en lista.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiScalePreset(&'static str, f32);

impl UiScalePreset {
    pub const ALL: [UiScalePreset; 5] = [
        UiScalePreset("Liten (75 %)", 0.75),
        UiScalePreset("Normal (100 %)", 1.0),
        UiScalePreset("Stor (125 %)", 1.25),
        UiScalePreset("Större (150 %)", 1.5),
        UiScalePreset("Extra stor (200 %)", 2.0),
    ];

    pub fn label(self) -> &'static str {
        self.0
    }

    pub fn value(self) -> f32 {
        self.1
    }

    fn nearest(scale: f32) -> usize {
        Self::ALL
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (a.1 - scale)
                    .abs()
                    .partial_cmp(&(b.1 - scale).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(1, |(i, _)| i)
    }
}

const RESOLUTIONS: [(u32, u32); 5] = [
    (1280, 720),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];
const WINDOW_MODES: [(WindowMode, &str); 2] = [
    (WindowMode::Windowed, "Fönster"),
    (WindowMode::Fullscreen, "Helskärm"),
];

/// Förinställningarna plus, om den sparade upplösningen inte finns bland dem, den också.
fn resolution_options(current: (u32, u32)) -> Vec<(u32, u32)> {
    let mut list = RESOLUTIONS.to_vec();
    if !list.contains(&current) {
        list.insert(0, current);
    }
    list
}

fn resolution_label((w, h): (u32, u32)) -> String {
    format!("{w} × {h}")
}

#[derive(Resource, Debug, Clone)]
pub struct LauncherState {
    pub screen: Screen,
    pub settings: Settings,
    pub config: LauncherConfig,
    pub requests: Requests,
    /// En rad under mods-listan, t.ex. varför en tillagd fil inte kunde läsas.
    pub notice: Option<String>,
    /// Varning som alltid visas på Mods-skärmen (t.ex. att mods inte sparas), till skillnad
    /// från `notice` som försvinner vid nästa klick.
    pub storage_warning: Option<String>,
    /// Spelet har startat och menyn är en pausmeny: Spela heter Fortsätt och startar inte om
    /// spelets setup.
    pub paused: bool,
    /// Manifest-id per fil, för paket som lästs i minnet. Två påslagna paket med samma id får
    /// inte köras tillsammans.
    manifest_ids: std::collections::HashMap<String, String>,
}

impl LauncherState {
    pub fn new(mut config: LauncherConfig, settings: Settings) -> Self {
        // De sparade valen gäller; ett trasigt paket är aldrig påslaget.
        if let Some(mods) = &mut config.mods {
            for entry in &mut mods.entries {
                entry.enabled = entry.error.is_none() && settings.enabled_mods.contains(&entry.id);
            }
        }
        Self {
            screen: Screen::Main,
            settings,
            config,
            requests: Requests::default(),
            notice: None,
            storage_warning: None,
            paused: false,
            manifest_ids: Default::default(),
        }
    }

    /// Tar emot en händelse från webbläsarens mod-lager och uppdaterar listan. Returnerar de
    /// filer appen ska skriva till lagret (bara paket som går att läsa).
    pub fn apply_web_event(&mut self, event: WebModEvent) -> Vec<(String, Vec<u8>)> {
        let mut to_store = Vec::new();
        match event {
            WebModEvent::Restored(files) => {
                for (name, bytes) in files {
                    self.upsert_pak(&name, &bytes);
                }
            }
            WebModEvent::Picked(files) => {
                for (name, bytes) in files {
                    let replaced = self.has_mod(&name);
                    let entry = self.upsert_pak(&name, &bytes);
                    if let Some(error) = &entry.error {
                        self.notice = Some(format!("{name} kan inte läsas: {error}"));
                    } else {
                        if replaced {
                            self.notice =
                                Some(format!("{name} ersatte en tidigare fil med samma namn."));
                        }
                        to_store.push((name, bytes));
                    }
                }
            }
            WebModEvent::StoreFailed(msg) => {
                self.notice = Some(format!(
                    "Modden minns inte till nästa gång, sparandet misslyckades: {msg}"
                ));
            }
            WebModEvent::Rejected(text) => self.notice = Some(text),
            WebModEvent::Unavailable(_) => {
                self.storage_warning =
                    Some("Mods sparas inte i den här webbläsaren (privat läge?).".to_string());
            }
        }
        self.enforce_unique_manifest_ids();
        self.settings.enabled_mods = self.enabled_mods();
        to_store
    }

    /// Av påslagna paket med samma manifest-id (eller vanillans id) får bara det första vara på;
    /// annars skulle spelet tyst falla tillbaka till vanilla och släppa alla mods.
    fn enforce_unique_manifest_ids(&mut self) {
        let ids = &self.manifest_ids;
        let Some(mods) = &mut self.config.mods else {
            return;
        };
        let mut seen = vec!["askr".to_string()];
        let mut refused = Vec::new();
        for entry in mods.entries.iter_mut().filter(|e| e.enabled) {
            let Some(manifest) = ids.get(&entry.id) else {
                continue;
            };
            if seen.contains(manifest) {
                entry.enabled = false;
                refused.push((entry.id.clone(), manifest.clone()));
            } else {
                seen.push(manifest.clone());
            }
        }
        if let Some((file, manifest)) = refused.pop() {
            self.notice = Some(format!(
                "{file} har samma mod-id ({manifest}) som en annan påslagen mod och kan inte slås på."
            ));
        }
    }

    fn has_mod(&self, id: &str) -> bool {
        self.config
            .mods
            .as_ref()
            .is_some_and(|m| m.entries.iter().any(|e| e.id == id))
    }

    /// Läser ett paket och lägger in det i listan; sparat val gäller, trasiga är aldrig på.
    fn upsert_pak(&mut self, name: &str, bytes: &[u8]) -> ModEntry {
        let (mut entry, manifest) = ModEntry::from_pak_with_manifest(name, bytes);
        match manifest {
            Some(id) => {
                self.manifest_ids.insert(name.to_string(), id);
            }
            None => {
                self.manifest_ids.remove(name);
            }
        }
        entry.enabled =
            entry.error.is_none() && self.settings.enabled_mods.iter().any(|m| m == name);
        if let Some(mods) = &mut self.config.mods {
            mods.upsert(entry.clone());
        }
        entry
    }

    /// Tar bort ett paket ur listan och ur de sparade valen, och ber appen spara. Själva
    /// lagringen rensar appen via `requests.remove_mod`.
    pub fn remove_mod(&mut self, id: &str) {
        if let Some(mods) = &mut self.config.mods {
            mods.remove(id);
        }
        self.settings.enabled_mods = self.enabled_mods();
        self.requests.save = true;
    }

    /// Id:n på de mods spelaren slagit på, i listans ordning.
    pub fn enabled_mods(&self) -> Vec<String> {
        self.config
            .mods
            .as_ref()
            .map(|m| {
                m.entries
                    .iter()
                    .filter(|e| e.enabled)
                    .map(|e| e.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Esc: i spelet öppnas pausmenyn, i en undermeny går man tillbaka, och på pausmenyn
    /// fortsätter spelet. På startmenyn avslutar Esc bara native (på webben fryser exit()
    /// sidan).
    pub fn on_escape(&mut self) {
        match self.screen {
            Screen::Playing => {
                self.screen = Screen::Main;
                self.paused = true;
            }
            Screen::Settings | Screen::Mods => {
                self.notice = None;
                self.screen = Screen::Main;
                self.requests.save = true;
            }
            Screen::Game => self.screen = Screen::Main,
            Screen::Main if self.paused => self.screen = Screen::Playing,
            Screen::Main => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.requests.quit = true;
                    self.requests.save = true;
                }
            }
        }
    }

    /// Startar spelet (kör dess setup) från spelets egen skärm.
    pub fn begin_play(&mut self) {
        self.screen = Screen::Playing;
        self.requests.play = !self.paused;
        self.requests.save = true;
    }

    pub fn is_playing(&self) -> bool {
        self.screen == Screen::Playing
    }
}

const BACKDROP: Color = Color::rgb(0.055, 0.063, 0.086);
const CARD: Color = Color::rgb(0.105, 0.118, 0.155);
// Byggstenarna är publika så att spelets egna skärmar (`Screen::Game`) ser ut som launchern.
pub const BUTTON: Color = Color::rgb(0.18, 0.22, 0.32);
pub const ACCENT: Color = Color::rgb(0.25, 0.45, 0.85);
pub const MUTED: Color = Color::rgb(0.6, 0.63, 0.72);
const WIDTH: f32 = 360.0;

/// En textrad.
pub fn text(label: impl Into<String>, size: f32, color: Color) -> Node {
    Node::label(label).with_style(Style::default().with_color(color).with_font_size(size))
}

/// En knapp som fyller bredden.
pub fn button(id: &str, label: &str, color: Color) -> Node {
    Node::button(id, label).with_style(
        Style::default()
            .with_size(Size::Fill, Size::Fixed(42.0))
            .with_background(color)
            .with_radius(6.0)
            .with_font_size(17.0)
            .with_text_align(TextAlign::Center),
    )
}

/// En etikett ovanför ett reglage eller fält.
pub fn field(label: &str, widget: Node) -> Node {
    Node::panel()
        .with_style(
            Style::column()
                .with_gap(4.0)
                .with_size(Size::Fill, Size::Auto),
        )
        .with_child(text(label, 13.0, MUTED))
        .with_child(widget)
}

fn dropdown(id: &str, options: Vec<String>, selected: usize) -> Node {
    Node::dropdown(id, options, Some(selected)).with_style(
        Style::default()
            .with_size(Size::Fill, Size::Fixed(32.0))
            .with_padding(Edges::symmetric(8.0, 0.0))
            .with_background(BUTTON)
            .with_radius(4.0),
    )
}

/// En helskärmsmeny: titel, valfri undertitel och innehållet i ett kort mitt på skärmen.
pub fn screen(title: &str, subtitle: Option<&str>, body: Vec<Node>) -> Document {
    let mut card = Node::panel()
        .with_style(
            Style::column()
                .with_gap(12.0)
                .with_padding(Edges::all(28.0))
                .with_background(CARD)
                .with_radius(12.0)
                .with_size(Size::Fixed(WIDTH), Size::Auto)
                .with_anchor(Anchor::Center),
        )
        .with_child(text(title, 30.0, Color::rgb(0.96, 0.97, 1.0)));
    if let Some(subtitle) = subtitle {
        card = card.with_child(text(subtitle, 14.0, MUTED));
    }
    Document::new(
        Node::panel()
            .with_style(
                Style::stack()
                    .with_size(Size::Fill, Size::Fill)
                    .with_background(BACKDROP),
            )
            .with_child(card.with_children(body)),
    )
}

fn main_screen(state: &LauncherState) -> Document {
    let play = if state.paused { "Fortsätt" } else { "Spela" };
    let mut body = vec![button("launcher.play", play, ACCENT)];
    if state.config.mods.is_some() {
        body.push(button("launcher.mods", "Mods", BUTTON));
    }
    body.push(button("launcher.settings", "Inställningar", BUTTON));
    // Webbläsarfliken stängs inte av en knapp.
    #[cfg(not(target_arch = "wasm32"))]
    body.push(button("launcher.quit", "Avsluta", BUTTON));
    screen(&state.config.title, None, body)
}

fn settings_screen(state: &LauncherState) -> Document {
    let s = &state.settings;
    let mode = WINDOW_MODES
        .iter()
        .position(|(m, _)| *m == s.window_mode)
        .unwrap_or(0);
    let resolutions = resolution_options(s.resolution);
    let res_at = resolutions
        .iter()
        .position(|r| *r == s.resolution)
        .unwrap_or(0);
    screen(
        "Inställningar",
        None,
        vec![
            field(
                "Fönsterläge",
                dropdown(
                    "set.mode",
                    WINDOW_MODES.iter().map(|(_, l)| l.to_string()).collect(),
                    mode,
                ),
            ),
            field(
                "Upplösning",
                dropdown(
                    "set.res",
                    resolutions.iter().map(|r| resolution_label(*r)).collect(),
                    res_at,
                ),
            ),
            field(
                "Gränssnittsskala",
                dropdown(
                    "set.scale",
                    UiScalePreset::ALL
                        .iter()
                        .map(|p| p.label().to_string())
                        .collect(),
                    UiScalePreset::nearest(s.ui_scale),
                ),
            ),
            Node::checkbox("set.vsync", "Vertikal synk (vsync)", s.vsync),
            button("launcher.back", "Tillbaka", BUTTON),
        ],
    )
}

/// Mods-listans höjd; fler mods än så rullar.
const MODS_LIST_HEIGHT: f32 = 260.0;

fn mods_screen(state: &LauncherState) -> Document {
    let entries = state
        .config
        .mods
        .as_ref()
        .map(|m| m.entries.as_slice())
        .unwrap_or_default();
    let can_add = state.config.mods.as_ref().is_some_and(|m| m.can_add);
    let mut rows: Vec<Node> = Vec::new();
    if entries.is_empty() {
        rows.push(text("Inga mods hittades.", 15.0, MUTED).with_id("mods.empty"));
    }
    for entry in entries {
        let label = match &entry.error {
            Some(error) => text(
                format!("{} – kan inte läsas: {error}", entry.name),
                13.0,
                Color::rgb(0.85, 0.45, 0.42),
            ),
            None => Node::checkbox(
                format!("mod:{}", entry.id),
                entry.name.clone(),
                entry.enabled,
            ),
        };
        if can_add {
            rows.push(
                Node::panel()
                    .with_style(Style::row().with_gap(8.0).with_size(Size::Fill, Size::Auto))
                    .with_child(
                        Node::panel()
                            .with_style(Style::column().with_size(Size::Fill, Size::Auto))
                            .with_child(label),
                    )
                    .with_child(
                        Node::button(format!("mods.remove:{}", entry.id), "Ta bort").with_style(
                            Style::default()
                                .with_size(Size::Fixed(84.0), Size::Fixed(26.0))
                                .with_background(BUTTON)
                                .with_radius(4.0)
                                .with_font_size(13.0)
                                .with_text_align(TextAlign::Center),
                        ),
                    ),
            );
        } else {
            rows.push(label);
        }
    }
    // Listan rullar i en egen yta med fast höjd, så att "Tillbaka" alltid syns.
    let list = Node::scroll("mods.list")
        .with_style(
            Style::column()
                .with_gap(10.0)
                .with_clip(true)
                .with_size(Size::Fill, Size::Fixed(MODS_LIST_HEIGHT)),
        )
        .with_children(rows);
    let mut body = vec![list];
    if let Some(warning) = &state.storage_warning {
        body.push(
            text(warning.clone(), 13.0, Color::rgb(0.9, 0.7, 0.35)).with_id("mods.storage_warning"),
        );
    }
    if let Some(notice) = &state.notice {
        body.push(text(notice.clone(), 13.0, MUTED).with_id("mods.notice"));
    }
    if can_add {
        body.push(button("mods.add", "Lägg till mod (.pak)", BUTTON));
    }
    let when = if state.paused {
        "Ändringar i mods gäller nästa gång du startar spelet."
    } else {
        "Ändringar gäller när du trycker Spela."
    };
    body.push(text(when, 12.0, MUTED));
    body.push(button("launcher.back", "Tillbaka", BUTTON));
    screen("Mods", None, body)
}

/// Vyn: launchermenyn först, sedan spelets egen vy.
pub struct Launcher {
    game: Box<dyn DocumentView>,
}

impl Launcher {
    pub fn new(game: Box<dyn DocumentView>) -> Self {
        Self { game }
    }
}

impl DocumentView for Launcher {
    fn document(&mut self, world: &mut World) -> Option<Document> {
        let Some(state) = world.get_resource::<LauncherState>() else {
            return self.game.document(world);
        };
        match state.screen {
            Screen::Playing | Screen::Game => self.game.document(world),
            Screen::Main => Some(main_screen(state)),
            Screen::Settings => Some(settings_screen(state)),
            Screen::Mods => Some(mods_screen(state)),
        }
    }

    fn handle(&mut self, world: &mut World, events: &Events) {
        // Esc hör till launchern även medan spelet kör, men inte när ett textfält har fokus.
        let escape = !events.keyboard_captured
            && world
                .get_resource::<ymer_core::Input>()
                .is_some_and(|input| input.just_pressed("Escape"));
        if escape && let Some(mut state) = world.get_resource_mut::<LauncherState>() {
            state.on_escape();
            return;
        }
        let in_menu = world
            .get_resource::<LauncherState>()
            .is_some_and(|state| !matches!(state.screen, Screen::Playing | Screen::Game));
        if in_menu {
            handle_menu(&mut world.resource_mut::<LauncherState>(), events);
        } else {
            self.game.handle(world, events);
        }
    }
}

fn handle_menu(state: &mut LauncherState, events: &Events) {
    if events.was_clicked("launcher.play") && state.screen == Screen::Main {
        if state.config.game_screen && !state.paused {
            state.screen = Screen::Game;
        } else {
            // Efter en paus är spelet redan startat; setup körs bara första gången.
            state.begin_play();
        }
    }
    if events.was_clicked("launcher.settings") && state.screen == Screen::Main {
        state.screen = Screen::Settings;
    }
    if events.was_clicked("launcher.mods")
        && state.screen == Screen::Main
        && state.config.mods.is_some()
    {
        state.screen = Screen::Mods;
    }
    if events.was_clicked("launcher.quit") && state.screen == Screen::Main {
        state.requests.quit = true;
        state.requests.save = true;
    }
    if state.screen == Screen::Mods && state.config.mods.as_ref().is_some_and(|m| m.can_add) {
        if events.was_clicked("mods.add") {
            state.notice = None;
            state.requests.add_mod = true;
        }
        let removed = state
            .config
            .mods
            .as_ref()
            .into_iter()
            .flat_map(|m| m.entries.iter())
            .find(|e| events.was_clicked(&format!("mods.remove:{}", e.id)))
            .map(|e| e.id.clone());
        if let Some(id) = removed {
            state.notice = None;
            state.remove_mod(&id);
            state.requests.remove_mod = Some(id);
        }
    }
    if events.was_clicked("launcher.back") && state.screen != Screen::Main {
        state.notice = None;
        state.screen = Screen::Main;
        state.requests.save = true;
    }

    for (id, value) in &events.values {
        match (id.as_str(), value) {
            ("set.vsync", NodeValue::Bool(on)) => {
                state.settings.vsync = *on;
                state.requests.apply = true;
            }
            ("set.mode", NodeValue::Index(Some(i))) => {
                if let Some((mode, _)) = WINDOW_MODES.get(*i) {
                    state.settings.window_mode = *mode;
                    state.requests.apply = true;
                }
            }
            ("set.res", NodeValue::Index(Some(i))) => {
                if let Some(res) = resolution_options(state.settings.resolution).get(*i) {
                    state.settings.resolution = *res;
                    state.requests.apply = true;
                }
            }
            ("set.scale", NodeValue::Index(Some(i))) => {
                if let Some(preset) = UiScalePreset::ALL.get(*i) {
                    state.settings.ui_scale = preset.value();
                    state.requests.apply = true;
                }
            }
            (id, NodeValue::Bool(on)) if id.starts_with("mod:") => {
                let mod_id = &id["mod:".len()..];
                if let Some(entry) = state
                    .config
                    .mods
                    .as_mut()
                    .and_then(|m| m.entries.iter_mut().find(|e| e.id == mod_id))
                {
                    entry.enabled = *on && entry.error.is_none();
                }
                state.enforce_unique_manifest_ids();
                // Valet sparas med inställningarna, i listans ordning.
                state.settings.enabled_mods = state.enabled_mods();
            }
            _ => {}
        }
    }
}
