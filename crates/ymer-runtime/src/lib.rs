//! Limmet: äger fönstret, ECS-världen, renderaren och spelloopen.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use bevy_ecs::schedule::{IntoScheduleConfigs, ScheduleLabel};
use bevy_ecs::system::ScheduleSystem;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
#[cfg(target_arch = "wasm32")]
use winit::event_loop::EventLoopProxy;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{Window, WindowId};
use ymer_core::{
    Camera, GlobalTransform, Input, Mat4, MeshInstance, Time, Vec2, Vec3, propagate_transforms,
};
use ymer_render::{Assets, DrawItem, RenderList, Renderer};

pub mod console;
/// Demoscen för exempel och tester. Inte en del av motorn – bakom en
/// feature-flagga så att den inte följer med i bibliotek eller spel.
#[cfg(feature = "demo")]
pub mod demo;
pub mod doc_host;
#[cfg(not(target_arch = "wasm32"))]
pub mod game_runtime;
pub mod launcher;
pub mod manifest;
pub mod mod_store;
#[cfg(not(target_arch = "wasm32"))]
pub mod runner;
pub mod screenshot;
pub mod settings;
pub mod ui_backend;
pub mod ui_resources;
#[cfg(target_arch = "wasm32")]
pub mod web_mods;

pub use ui_resources::{UiDocument, UiEvents};

pub mod prelude {
    pub use crate::{App, AppConfig, Update, build_render_list};
    pub use bevy_ecs::prelude::*;
    pub use ymer_core::{
        Camera, Color, GlobalTransform, Mat4, MeshId, MeshInstance, Quat, Time, Transform, Vec3,
        propagate_transforms,
    };
    pub use ymer_render::{MeshData, Renderer, primitives};
}

/// Schemat som körs en gång per frame, före rendering.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct Update;

pub struct AppConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            title: "engine".into(),
            width: 1280,
            height: 720,
        }
    }
}

/// Typsnittet för gränssnitt som motorn själv ritar (debugkonsolen) när spelet inte gav något.
const DEFAULT_FONT: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");

fn default_store() -> Box<dyn settings::SettingsStore> {
    #[cfg(not(target_arch = "wasm32"))]
    return Box::new(settings::FileStore::new("settings.ron"));
    #[cfg(target_arch = "wasm32")]
    return Box::new(settings::LocalStorageStore::new("ymer.settings"));
}

type SetupFn = Box<dyn FnOnce(&mut World, &mut Renderer, &mut Assets)>;

/// Händelser som skickas till appen utifrån event-loopen.
pub enum AppEvent {
    /// Renderaren är klar. I webbläsaren skapas den asynkront, eftersom
    /// `resumed` inte kan blockera där.
    RendererReady(Box<Renderer>),
    /// Renderaren kunde inte skapas (ingen adapter, ingen WebGPU/WebGL2).
    RendererFailed(String),
}

/// Byggs upp innan event-loopen startar; fönster och GPU skapas först i `resumed`.
pub struct App {
    config: AppConfig,
    world: World,
    schedule: Schedule,
    setup: Option<SetupFn>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    assets: Assets,
    #[cfg(target_arch = "wasm32")]
    proxy: Option<EventLoopProxy<AppEvent>>,
    /// Debugkonsolen; läggs som ett lager i `doc_host` när renderaren finns.
    console: Option<console::ConsoleLayer>,
    doc_host: Option<doc_host::DocHost>,
    /// Launchern; `Some` tills `finish_init` har lagt den i världen.
    launcher: Option<launcher::LauncherConfig>,
    settings_store: Option<Box<dyn settings::SettingsStore>>,
    /// Var tillagda modpaket sparas (webben). `None` = inget att spara i.
    mod_store: Option<Box<dyn mod_store::ModStore>>,
    /// Svar från webbläsarens filväljare och IndexedDB på väg till launchern.
    #[cfg(target_arch = "wasm32")]
    web_inbox: web_mods::WebInbox,
    /// Spelarens val av gränssnittsskala, multiplicerad med skärmens skalfaktor.
    ui_scale: f32,
    /// Ett laddat spel: när det finns är dess värld den som uppdateras och ritas.
    #[cfg(not(target_arch = "wasm32"))]
    game: Option<game_runtime::GameRuntime>,
    /// Satt när modulens `step` har felat; spelet står då still i stället för att spamma loggen.
    #[cfg(not(target_arch = "wasm32"))]
    game_failed: bool,
}

/// Världen som körs och ritas: spelets egen om ett spel är laddat, annars appens.
fn active_world<'a>(
    #[cfg(not(target_arch = "wasm32"))] game: &'a mut Option<game_runtime::GameRuntime>,
    world: &'a mut World,
) -> &'a mut World {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(game) = game {
        return game.world_mut();
    }
    world
}

macro_rules! world {
    ($app:expr) => {{
        #[cfg(not(target_arch = "wasm32"))]
        let w = active_world(&mut $app.game, &mut $app.world);
        #[cfg(target_arch = "wasm32")]
        let w = active_world(&mut $app.world);
        w
    }};
}

impl App {
    pub fn new(config: AppConfig) -> Self {
        let mut world = World::new();
        world.insert_resource(Time::new());
        world.insert_resource(Input::default());
        world.insert_resource(ymer_core::Screen::default());
        world.insert_resource(ymer_core::ConsoleLog::default());
        world.insert_resource(ymer_core::Gravity::default());

        let mut schedule = Schedule::new(Update);
        // Hierarkin måste räknas om efter att spelsystemen flyttat saker.
        // Sprite-animationen kör före, så att rutbytet syns samma frame.
        // Fysiken före hierarkin, så att GlobalTransform räknas om med
        // de slutliga positionerna.
        schedule.add_systems(
            (
                ymer_core::animate_sprites,
                ymer_core::step_physics,
                propagate_transforms,
            )
                .chain(),
        );

        Self {
            config,
            world,
            schedule,
            setup: None,
            window: None,
            renderer: None,
            assets: Assets::default(),
            #[cfg(target_arch = "wasm32")]
            proxy: None,
            console: None,
            doc_host: None,
            launcher: None,
            settings_store: None,
            mod_store: None,
            #[cfg(target_arch = "wasm32")]
            web_inbox: web_mods::WebInbox::default(),
            ui_scale: 1.0,
            #[cfg(not(target_arch = "wasm32"))]
            game: None,
            #[cfg(not(target_arch = "wasm32"))]
            game_failed: false,
        }
    }

    /// Kör ett laddat spel i fönstret. Varje frame: Time tickas, spelmodulens system
    /// stegas (`GameRuntime::step`), sedan appens schema (animation, fysik, transformer), och
    /// spelets värld ritas. Texturer och modeller läses ur spelpaketet när renderaren finns;
    /// scenens entiteter pekar på dem med namn, så de behöver inte spawnas om.
    /// Spelets system står stilla medan en launcher visas, som appens egna.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_game(mut self, mut game: game_runtime::GameRuntime) -> Self {
        let world = game.world_mut();
        world.insert_resource(ymer_core::Screen::default());
        if !world.contains_resource::<ymer_core::Gravity>() {
            world.insert_resource(ymer_core::Gravity::default());
        }
        self.game = Some(game);
        self
    }

    /// Scenbygge som körs när GPU:n finns – meshes måste laddas upp någonstans.
    pub fn with_setup(
        mut self,
        setup: impl FnOnce(&mut World, &mut Renderer, &mut Assets) + 'static,
    ) -> Self {
        self.setup = Some(Box::new(setup));
        self
    }

    /// Tömmer de systemen `App::new` lägger in (sprite-animation, fysik,
    /// transformer), för spel som själva äger ordningen – till exempel för
    /// att pausa fysiken. Spelet måste då lägga till det det behöver.
    pub fn without_default_systems(mut self) -> Self {
        self.schedule = Schedule::new(Update);
        self
    }

    pub fn add_systems<M>(mut self, systems: impl IntoScheduleConfigs<ScheduleSystem, M>) -> Self {
        self.schedule.add_systems(systems);
        self
    }

    /// Visar ett `ymer-ui`-dokument ovanpå spelet, på native och webben. Spelet ger typsnittet
    /// (TTF-bytes) och en [`doc_host::DocumentView`]. Läs [`doc_host::DocumentFocus`] innan musklick
    /// tolkas, så att ett klick på en knapp inte också når spelvärlden.
    pub fn with_document(
        mut self,
        font: Vec<u8>,
        view: impl doc_host::DocumentView + 'static,
    ) -> Self {
        self.doc_host = Some(doc_host::DocHost::new(font, Box::new(view)));
        self
    }

    /// Aktiverar debug-konsolen: `` ` `` togglar en panel (ritad med `ymer-ui`, på native och
    /// webben) som visar loggen. Kommandoraden kör ingen kod.
    pub fn with_debug_console(mut self) -> Self {
        self.console = Some(console::ConsoleLayer::new());
        self
    }

    /// Startar med en inbyggd meny (Spela, Inställningar och – om `config.mods` är `Some` –
    /// Mods). Spelets `with_setup` körs först när spelaren trycker Spela, så mod-valet hinner
    /// göras innan världen byggs: setup läser det ur [`launcher::LauncherState`] i världen.
    pub fn with_launcher(mut self, config: launcher::LauncherConfig) -> Self {
        self.launcher = Some(config);
        self
    }

    /// Var launchern sparar inställningar. Standard: `settings.ron` bredvid programmet på
    /// native, `localStorage` på webben.
    pub fn with_settings_store(mut self, store: Box<dyn settings::SettingsStore>) -> Self {
        self.settings_store = Some(store);
        self
    }

    /// Var mods som spelaren lägger till i launchern sparas. På webben är standard
    /// IndexedDB, med minnet som reserv när den saknas (privat läge).
    pub fn with_mod_store(mut self, store: Box<dyn mod_store::ModStore>) -> Self {
        self.mod_store = Some(store);
        self
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// Native: blockerar tills fönstret stängs. Webben: startar loopen och
    /// returnerar direkt; webbläsaren driver den vidare.
    pub fn run(mut self) -> anyhow::Result<()> {
        let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
        event_loop.set_control_flow(ControlFlow::Poll);
        #[cfg(not(target_arch = "wasm32"))]
        {
            event_loop.run_app(&mut self)?;
        }
        #[cfg(target_arch = "wasm32")]
        {
            use winit::platform::web::EventLoopExtWebSys;
            self.proxy = Some(event_loop.create_proxy());
            event_loop.spawn_app(self);
        }
        Ok(())
    }

    /// Gör det launchern bad om och som kräver fönster, renderare eller disk.
    fn process_launcher(&mut self, event_loop: &ActiveEventLoop) {
        let Some((requests, settings)) = self
            .world
            .get_resource_mut::<launcher::LauncherState>()
            .map(|mut state| (std::mem::take(&mut state.requests), state.settings.clone()))
        else {
            return;
        };

        #[cfg(target_arch = "wasm32")]
        {
            let events = self.web_inbox.drain();
            if !events.is_empty()
                && let Some(store) = self.mod_store.as_mut()
            {
                mod_store::apply_web_events(world!(self), store.as_mut(), events);
            }
        }
        if let Some(id) = &requests.remove_mod
            && let Some(store) = self.mod_store.as_mut()
        {
            mod_store::apply_remove_request(world!(self), store.as_mut(), id);
        }
        #[cfg(target_arch = "wasm32")]
        if requests.add_mod {
            web_mods::pick_pak_files(self.web_inbox.clone());
        }
        if requests.apply {
            self.ui_scale = settings.ui_scale;
            if let Some(renderer) = &mut self.renderer {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(window) = &self.window {
                    settings.apply(window, renderer);
                }
                #[cfg(target_arch = "wasm32")]
                settings.apply_renderer(renderer);
            }
        }
        if requests.save
            && let Some(store) = &self.settings_store
            && let Err(err) = store.save(&settings)
        {
            log::warn!("kunde inte spara inställningarna: {err}");
        }
        if requests.play
            && let (Some(setup), Some(renderer)) = (self.setup.take(), self.renderer.as_mut())
        {
            if let Some(store) = &self.mod_store {
                mod_store::stage_stored_mods(world!(self), store.as_ref());
            }
            setup(world!(self), renderer, &mut self.assets);
        }
        if requests.quit {
            event_loop.exit();
        }
    }

    /// Spelets egna system körs inte medan launchern visas.
    fn game_running(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let world = self.game.as_ref().map_or(&self.world, |g| g.world());
        #[cfg(target_arch = "wasm32")]
        let world = &self.world;
        world
            .get_resource::<launcher::LauncherState>()
            .is_none_or(launcher::LauncherState::is_playing)
    }

    /// Kör spelmodulens system en gång med framens `dt`. Ett fel loggas en gång och stoppar
    /// modulen; fönstret, UI och renderingen lever vidare så att felet går att läsa.
    #[cfg(not(target_arch = "wasm32"))]
    fn step_game(&mut self) {
        if self.game_failed {
            return;
        }
        let Some(game) = &mut self.game else {
            return;
        };
        let dt = game.world().resource::<Time>().delta_seconds();
        if let Err(err) = game.step(dt) {
            log::error!("spelmodulen stoppades: {err:#}");
            self.game_failed = true;
        }
    }

    /// Det som sker när renderaren finns: assets, setup och (native) UI.
    fn finish_init(&mut self, window: Arc<Window>, mut renderer: Renderer) {
        self.assets = Assets::new(&mut renderer);
        // Ett spel läser sina texturer och modeller ur paketet, före allt annat.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(game) = &self.game {
            runner::load_game_assets(&mut renderer, &mut self.assets, game.source().as_ref());
        }

        // Med launcher väntar setup på Spela; utan den körs den direkt.
        let launcher_config = self.launcher.take();
        if launcher_config.is_none()
            && let Some(setup) = self.setup.take()
        {
            setup(world!(self), &mut renderer, &mut self.assets);
        }
        if let Some(config) = launcher_config {
            let store = self.settings_store.take().unwrap_or_else(default_store);
            let settings = store.load();
            self.ui_scale = settings.ui_scale;
            #[cfg(not(target_arch = "wasm32"))]
            settings.apply(&window, &mut renderer);
            #[cfg(target_arch = "wasm32")]
            settings.apply_renderer(&mut renderer);
            #[cfg(target_arch = "wasm32")]
            if config.mods.as_ref().is_some_and(|m| m.can_add) && self.mod_store.is_none() {
                match web_mods::IndexedDbStore::new(self.web_inbox.clone()) {
                    Ok(store) => {
                        web_mods::IndexedDbStore::restore(self.web_inbox.clone());
                        self.mod_store = Some(Box::new(store));
                    }
                    Err(reason) => {
                        self.web_inbox
                            .push(mod_store::WebModEvent::Unavailable(reason));
                        self.mod_store = Some(Box::<mod_store::MemoryStore>::default());
                    }
                }
            }
            world!(self)
                .insert_resource(launcher::LauncherState::new(config, settings));
            self.settings_store = Some(store);
            let host = self.doc_host.get_or_insert_with(|| {
                doc_host::DocHost::new(DEFAULT_FONT.to_vec(), Box::new(doc_host::NoView))
            });
            host.wrap_view(|game| Box::new(launcher::Launcher::new(game)));
        }

        // Konsolen behöver ett gränssnittslager: finns ingen dokumentvy skapas en tom,
        // med motorns inbyggda typsnitt.
        if let Some(console) = self.console.take() {
            let host = self.doc_host.take().unwrap_or_else(|| {
                doc_host::DocHost::new(DEFAULT_FONT.to_vec(), Box::new(doc_host::NoView))
            });
            self.doc_host = Some(host.with_console(console));
        }
        if let Some(host) = &mut self.doc_host {
            host.prepare_world(world!(self));
            host.init(&mut renderer, &self.assets);
        }

        // Webben skapar renderaren asynkront, så ett Resized-event kan ha kommit
        // före den fanns och gått förlorat. Synka storleken här.
        let size = window.inner_size();
        renderer.resize(size.width, size.height);

        self.renderer = Some(renderer);
        self.window = Some(window);
    }
}

/// Sparar en begärd skärmdump som PNG (native); på webben finns ingen fil att skriva till.
fn save_capture(renderer: &mut ymer_render::Renderer) {
    let Some(shot) = renderer.take_capture() else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = std::env::var_os("YMER_SCREENSHOT_DIR")
            .map_or_else(|| std::path::PathBuf::from("screenshots"), Into::into);
        match screenshot::save(&dir, shot.width, shot.height, shot.pixels, shot.bgra) {
            Ok(path) => log::info!("skärmdump sparad: {}", path.display()),
            Err(err) => log::error!("kunde inte spara skärmdumpen: {err}"),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = shot;
        log::warn!("skärmdumpar sparas inte på webben ännu");
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title(self.config.title.clone())
            .with_inner_size(LogicalSize::new(self.config.width, self.config.height));
        #[cfg(target_arch = "wasm32")]
        let attributes = {
            use winit::platform::web::WindowAttributesExtWebSys;
            attributes.with_append(true)
        };

        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                log::error!("kunde inte skapa fönster: {err}");
                event_loop.exit();
                return;
            }
        };

        #[cfg(not(target_arch = "wasm32"))]
        {
            match pollster::block_on(Renderer::new_windowed(window.clone())) {
                Ok(renderer) => self.finish_init(window, renderer),
                Err(err) => {
                    log::error!("kunde inte initiera renderaren: {err:#}");
                    event_loop.exit();
                }
            }
        }

        // Webben kan inte blockera: renderaren skapas asynkront och
        // levereras tillbaka som en AppEvent.
        #[cfg(target_arch = "wasm32")]
        {
            self.window = Some(window.clone());
            let Some(proxy) = self.proxy.clone() else {
                log::error!("ingen EventLoopProxy – App::run sätter den på webben");
                return;
            };
            wasm_bindgen_futures::spawn_local(async move {
                let event = match Renderer::new_windowed(window).await {
                    Ok(renderer) => AppEvent::RendererReady(Box::new(renderer)),
                    Err(err) => AppEvent::RendererFailed(format!("{err:#}")),
                };
                let _ = proxy.send_event(event);
            });
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::RendererReady(renderer) => {
                if let Some(window) = self.window.clone() {
                    self.finish_init(window, *renderer);
                }
            }
            AppEvent::RendererFailed(message) => {
                log::error!("kunde inte initiera renderaren: {message}");
                show_fatal(&format!(
                    "Kunde inte starta grafiken: {message}\n\nDen här webbläsaren behöver WebGPU eller WebGL2."
                ));
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    // F12 tar en skärmdump av nästa bild (sparas i `screenshots/`).
                    if code == winit::keyboard::KeyCode::F12
                        && event.state == ElementState::Pressed
                        && !event.repeat
                        && let Some(renderer) = &mut self.renderer
                    {
                        renderer.request_capture();
                    }
                    // KeyCode:s Debug-namn är samma som webbens KeyboardEvent.code.
                    let name = format!("{code:?}");
                    let mut input = world!(self).resource_mut::<Input>();
                    doc_host::apply_key_event(
                        &mut input,
                        &name,
                        event.state == ElementState::Pressed,
                        event.repeat,
                        event.text.as_deref(),
                    );
                }
                // Esc avslutar bara native: på webben stoppar exit() hela
                // runnern och canvasen fryser tills sidan laddas om.
                // Med launcher hanterar den Esc själv (paus, tillbaka, avsluta).
                #[cfg(not(target_arch = "wasm32"))]
                if self.launcher.is_none()
                    && !world!(self).contains_resource::<launcher::LauncherState>()
                    && let winit::event::KeyEvent {
                        physical_key: PhysicalKey::Code(winit::keyboard::KeyCode::Escape),
                        state: ElementState::Pressed,
                        ..
                    } = event
                {
                    event_loop.exit();
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                let position = Vec2::new(position.x as f32, position.y as f32);
                world!(self)
                    .resource_mut::<Input>()
                    .set_mouse_position(position);
            }

            WindowEvent::MouseInput { state, button, .. } => {
                let name = format!("{button:?}");
                let mut input = world!(self).resource_mut::<Input>();
                match state {
                    ElementState::Pressed => input.press_mouse(name),
                    ElementState::Released => input.release_mouse(&name),
                }
            }

            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
            }

            WindowEvent::RedrawRequested => {
                // Webben skapar renderaren asynkront; spelet startar först när den finns.
                if self.renderer.is_none() {
                    return;
                }
                if let Some(mut time) = world!(self).get_resource_mut::<Time>() {
                    time.tick();
                }
                // Schemat kör efteråt och propagerar hierarkin, så att
                // det skripten flyttade syns samma frame.
                // Gränssnittets steg först: det läser klickkanterna som `end_frame` rensar, och
                // spelsystemen ska se aktuell `DocumentFocus`.
                if let (Some(host), Some(renderer)) = (&mut self.doc_host, &self.renderer) {
                    let scale = self
                        .window
                        .as_ref()
                        .map_or(1.0, |w| w.scale_factor() as f32)
                        * self.ui_scale;
                    host.update(world!(self), renderer.size(), scale);
                }
                self.process_launcher(event_loop);
                if self.game_running() {
                    #[cfg(not(target_arch = "wasm32"))]
                    self.step_game();
                    self.schedule.run(world!(self));
                }
                world!(self).resource_mut::<Input>().end_frame();

                if let Some(renderer) = &mut self.renderer {
                    let (width, height) = renderer.size();
                    world!(self).insert_resource(ymer_core::Screen {
                        size: Vec2::new(width as f32, height as f32),
                    });

                    let mut list =
                        build_render_list(world!(self), renderer.aspect_ratio(), &self.assets);
                    if let Some(host) = &mut self.doc_host {
                        let scale = self
                            .window
                            .as_ref()
                            .map_or(1.0, |w| w.scale_factor() as f32)
                            * self.ui_scale;
                        let items = host.render(renderer, &self.assets, scale);
                        list.ui_items.extend(items);
                    }

                    let render_result = renderer.render(&list);
                    save_capture(renderer);

                    if let Err(err) = render_result {
                        // Milstolpe 2 återskapar inte surfacen ännu.
                        log::error!("renderfel: {err}");
                        event_loop.exit();
                    }
                }
            }

            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

/// Plockar ut allt ritbart ur världen. Det här är gränssnittet mellan ECS
/// och GPU – renderaren ser aldrig en `World`.
pub fn build_render_list(world: &mut World, aspect: f32, assets: &Assets) -> RenderList {
    build_render_list_with_view(world, aspect, assets, None)
}

/// Som `build_render_list`, men med möjlighet att rendera genom en annan
/// vy än scenens kamera. Editorn använder det för sin egen vykamera, så
/// att den aldrig behöver röra kameraentiteten i scenen.
pub fn build_render_list_with_view(
    world: &mut World,
    aspect: f32,
    assets: &Assets,
    view_override: Option<(Mat4, Vec3)>,
) -> RenderList {
    let mut list = RenderList::default();

    let camera = {
        let mut query = world.query::<(&Camera, &GlobalTransform)>();
        query
            .iter(world)
            .next()
            .map(|(camera, global)| (*camera, *global))
    };

    match (view_override, camera) {
        (Some((view_proj, _)), _) => list.view_proj = view_proj,
        (None, Some((camera, global))) => {
            // Vyn är kamerans världstransform inverterad.
            list.view_proj = camera.projection(aspect) * global.0.inverse();
        }
        (None, None) => log::warn!("ingen kamera i världen – renderar från origo"),
    }

    let mut query = world.query::<(&MeshInstance, &GlobalTransform)>();
    for (instance, global) in query.iter(world) {
        list.items.push(DrawItem::new(
            // Namnen slås upp här, en gång per frame och entitet.
            assets.mesh(&instance.mesh),
            assets.texture(&instance.texture),
            global.0,
            instance.color,
        ));
    }

    // --- sprites ---------------------------------------------------------
    // Kvadraten är 1x1, så storleken blir en skalning ovanpå entitetens
    // egen transform. Det gör att en sprite kan vara barn till något och
    // ärva rotation som vanligt.
    let quad = assets.mesh(ymer_core::BUILTIN_QUAD);
    let camera_position = camera
        .map(|(_, global)| global.translation())
        .unwrap_or(Vec3::ZERO);

    let mut sprites: Vec<(f32, DrawItem)> = Vec::new();
    let mut query = world.query::<(&ymer_core::Sprite, &GlobalTransform)>();
    for (sprite, global) in query.iter(world) {
        let scale = Mat4::from_scale(Vec3::new(sprite.size.x, sprite.size.y, 1.0));
        let transform = global.0 * scale;

        let distance = (global.translation() - camera_position).length_squared();
        sprites.push((
            distance,
            DrawItem {
                mesh: quad,
                texture: assets.texture(&sprite.texture),
                transform,
                color: sprite.color,
                uv_transform: sprite.uv_transform(),
            },
        ));
    }

    // Bakifrån och fram: genomskinlighet blandas bara rätt om det som är
    // längst bort ritas först. Sorteringen sker här, inte i renderaren,
    // eftersom det är här kamerans position är känd.
    sprites.sort_by(|a, b| b.0.total_cmp(&a.0));
    list.sprite_items = sprites.into_iter().map(|(_, item)| item).collect();

    list
}

/// Initierar loggning; `RUST_LOG=info` som standard.
pub fn init_logging() {
    #[cfg(not(target_arch = "wasm32"))]
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // Panik och loggar till webbläsarens konsol, annars är fel tysta.
    #[cfg(target_arch = "wasm32")]
    {
        console_error_panic_hook::set_once();
        let _ = console_log::init_with_level(log::Level::Info);
    }
}

/// Visar ett startfel för användaren. Native: bara loggen. Webben: text i
/// sidan, så att ett fel inte ser ut som en tom canvas.
fn show_fatal(message: &str) {
    #[cfg(target_arch = "wasm32")]
    if let Some(body) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.body())
    {
        body.set_inner_text(message);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = message;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use ymer_core::{Collider, GlobalTransform, RigidBody, Transform, Vec3};

    /// Kör en frame med en rörlig kropp och returnerar dess x-position.
    fn x_after_one_frame(mut app: App) -> f32 {
        let body = app
            .world
            .spawn((
                Transform::default(),
                GlobalTransform::default(),
                Collider::default(),
                RigidBody {
                    velocity: Vec3::new(10.0, 0.0, 0.0),
                    ..RigidBody::floating()
                },
            ))
            .id();
        app.world
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(100));
        app.schedule.run(&mut app.world);
        app.world.get::<Transform>(body).unwrap().translation.x
    }

    #[test]
    fn default_app_runs_physics() {
        assert!(x_after_one_frame(App::new(AppConfig::default())) > 0.5);
    }

    #[test]
    fn without_default_systems_leaves_scheduling_to_the_game() {
        let app = App::new(AppConfig::default()).without_default_systems();
        assert_eq!(x_after_one_frame(app), 0.0);
    }
}
