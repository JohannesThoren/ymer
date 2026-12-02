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

#[cfg(not(target_arch = "wasm32"))]
pub mod console;
/// Demoscen för exempel och tester. Inte en del av motorn – bakom en
/// feature-flagga så att den inte följer med i bibliotek eller spel.
#[cfg(feature = "demo")]
pub mod demo;
pub mod doc_host;
#[cfg(feature = "scripting")]
pub mod scripts;
#[cfg(not(target_arch = "wasm32"))]
pub mod ui;
pub mod ui_backend;
#[cfg(feature = "scripting")]
pub use scripts::ScriptHost;
#[cfg(not(target_arch = "wasm32"))]
pub use ui::UiFocus;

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
    #[cfg(not(target_arch = "wasm32"))]
    console_enabled: bool,
    #[cfg(not(target_arch = "wasm32"))]
    console_scripting: Option<console::ConsoleScripting>,
    #[cfg(not(target_arch = "wasm32"))]
    console: Option<console::DebugConsole>,
    #[cfg(feature = "scripting")]
    scripts: Option<scripts::ScriptHost>,
    #[cfg(feature = "scripting")]
    script_registry: Option<ymer_scene::TypeRegistry>,
    doc_host: Option<doc_host::DocHost>,
    #[cfg(not(target_arch = "wasm32"))]
    ui: Option<ui::UiFn>,
    #[cfg(not(target_arch = "wasm32"))]
    game_ui: Option<ui::GameUi>,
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
            #[cfg(not(target_arch = "wasm32"))]
            console_enabled: false,
            #[cfg(not(target_arch = "wasm32"))]
            console_scripting: None,
            #[cfg(not(target_arch = "wasm32"))]
            console: None,
            #[cfg(feature = "scripting")]
            scripts: None,
            #[cfg(feature = "scripting")]
            script_registry: None,
            doc_host: None,
            #[cfg(not(target_arch = "wasm32"))]
            ui: None,
            #[cfg(not(target_arch = "wasm32"))]
            game_ui: None,
        }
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

    /// Kör TypeScript-skript varje frame. Skripten hämtas från värden,
    /// som i sin tur läser från disk eller ur ett arkiv.
    #[cfg(feature = "scripting")]
    pub fn with_scripts(
        mut self,
        host: scripts::ScriptHost,
        registry: ymer_scene::TypeRegistry,
    ) -> Self {
        self.scripts = Some(host);
        self.script_registry = Some(registry);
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

    /// Ritar spelets eget gränssnitt varje frame. Stängningen får en
    /// `egui::Context` och hela `World`, så en HUD kan läsa resurser och
    /// knappar kan ändra dem direkt.
    ///
    /// Medan UI:t är uppe sätts [`UiFocus`] i världen. Ett spel som tolkar
    /// musklick ska läsa den först, annars går ett klick på en knapp
    /// *också* vidare till spelvärlden.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_ui(mut self, ui: impl FnMut(&mut egui::Ui, &mut World) + 'static) -> Self {
        self.ui = Some(Box::new(ui));
        self
    }

    /// Aktiverar debug-konsolen: `` ` `` togglar en overlay som visar
    /// `console.log` från skript. Utan `with_console_scripting` visar den
    /// bara loggen – kommandoraden svarar med ett felmeddelande.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_debug_console(mut self) -> Self {
        self.console_enabled = true;
        self
    }

    /// Som `with_debug_console`, men kommandoraden kan också köra kod:
    /// varje rad blir en engångs-QuickJS-körning med samma `engine.*`-API
    /// som vanliga skript. `wasm` är innehållet i `script_host.wasm`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_console_scripting(
        mut self,
        wasm: Vec<u8>,
        registry: ymer_scene::TypeRegistry,
    ) -> Self {
        self.console_enabled = true;
        self.console_scripting = Some(console::ConsoleScripting { wasm, registry });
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

    /// Det som sker när renderaren finns: assets, setup och (native) UI.
    fn finish_init(&mut self, window: Arc<Window>, mut renderer: Renderer) {
        self.assets = Assets::new(&mut renderer);

        if let Some(setup) = self.setup.take() {
            setup(&mut self.world, &mut renderer, &mut self.assets);
        }

        if let Some(host) = &mut self.doc_host {
            host.prepare_world(&mut self.world);
            host.init(&mut renderer, &self.assets);
        }

        // egui-winit stöder inte wasm32, så spel-UI och debugkonsol finns bara native.
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.ui.is_some() {
                self.world.insert_resource(ui::UiFocus::default());
                self.game_ui = Some(ui::GameUi::new(
                    renderer.device(),
                    renderer.output_format(),
                    &window,
                ));
            }

            if self.console_enabled {
                self.console = Some(console::DebugConsole::new(
                    renderer.device(),
                    renderer.output_format(),
                    &window,
                    self.console_scripting.take(),
                ));
            }
        }

        // Webben skapar renderaren asynkront, så ett Resized-event kan ha kommit
        // före den fanns och gått förlorat. Synka storleken här.
        let size = window.inner_size();
        renderer.resize(size.width, size.height);

        self.renderer = Some(renderer);
        self.window = Some(window);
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
        // Konsolen ser eventet först. Öppen eller ej, den kan konsumera
        // (backtick togglar alltid; när öppen tar den all input så att
        // spelet inte rör sig medan man skriver ett kommando).
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(window) = self.window.clone()
                && let Some(console) = &mut self.console
                && console.handle_window_event(&window, &event)
            {
                window.request_redraw();
                return;
            }
        }

        // Spelets UI ser eventet efter konsolen men före spelvärlden. Tar
        // egui hand om det – ett klick på en knapp, text i ett fält – ska
        // spelet inte se samma händelse.
        //
        // Resize och stängning går alltid vidare: de är fönstrets, inte
        // UI:ts, och egui rapporterar ändå att den "konsumerat" dem.
        #[cfg(not(target_arch = "wasm32"))]
        let ui_consumed = match (self.window.clone(), &mut self.game_ui) {
            (Some(window), Some(game_ui)) => game_ui.handle_window_event(&window, &event),
            _ => false,
        };
        #[cfg(target_arch = "wasm32")]
        let ui_consumed = false;
        if ui_consumed
            && !matches!(
                event,
                WindowEvent::CloseRequested
                    | WindowEvent::Resized(_)
                    | WindowEvent::RedrawRequested
            )
        {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            return;
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    // KeyCode:s Debug-namn är samma som webbens KeyboardEvent.code.
                    let name = format!("{code:?}");
                    let mut input = self.world.resource_mut::<Input>();
                    match event.state {
                        ElementState::Pressed => input.press(name),
                        ElementState::Released => input.release(name),
                    }
                }
                // Esc avslutar bara native: på webben stoppar exit() hela
                // runnern och canvasen fryser tills sidan laddas om.
                #[cfg(not(target_arch = "wasm32"))]
                if let winit::event::KeyEvent {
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
                self.world
                    .resource_mut::<Input>()
                    .set_mouse_position(position);
            }

            WindowEvent::MouseInput { state, button, .. } => {
                let name = format!("{button:?}");
                let mut input = self.world.resource_mut::<Input>();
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
                if let Some(mut time) = self.world.get_resource_mut::<Time>() {
                    time.tick();
                }
                // Skripten körs före hierarkipropageringen i schemat, så
                // att det de flyttar syns samma frame.
                #[cfg(feature = "scripting")]
                {
                    if let (Some(host), Some(registry)) = (&mut self.scripts, &self.script_registry)
                    {
                        let dt = self.world.resource::<Time>().delta_seconds();
                        if let Err(err) = host.tick(&mut self.world, registry, dt) {
                            log::error!("skriptfel: {err:#}");
                        }
                    }
                }

                // Schemat kör efteråt och propagerar hierarkin, så att
                // det skripten flyttade syns samma frame.
                // Gränssnittets steg först: det läser klickkanterna som `end_frame` rensar, och
                // spelsystemen ska se aktuell `DocumentFocus`.
                if let (Some(host), Some(renderer)) = (&mut self.doc_host, &self.renderer) {
                    let scale = self
                        .window
                        .as_ref()
                        .map_or(1.0, |w| w.scale_factor() as f32);
                    host.update(&mut self.world, renderer.size(), scale);
                }
                self.schedule.run(&mut self.world);
                self.world.resource_mut::<Input>().end_frame();

                if let Some(renderer) = &mut self.renderer {
                    let (width, height) = renderer.size();
                    self.world.insert_resource(ymer_core::Screen {
                        size: Vec2::new(width as f32, height as f32),
                    });

                    let mut list =
                        build_render_list(&mut self.world, renderer.aspect_ratio(), &self.assets);
                    if let Some(host) = &mut self.doc_host {
                        let scale = self
                            .window
                            .as_ref()
                            .map_or(1.0, |w| w.scale_factor() as f32);
                        let items = host.render(renderer, &self.assets, scale);
                        list.ui_items.extend(items);
                    }

                    // Konsolen och spelets UI ritas aldrig samtidigt:
                    // konsolen tar all input när den är öppen, så att visa
                    // en HUD under den vore missvisande.
                    #[cfg(target_arch = "wasm32")]
                    let render_result = renderer.render(&list);
                    #[cfg(not(target_arch = "wasm32"))]
                    let render_result = match (&mut self.console, &self.window) {
                        (Some(console), Some(window)) if console.is_open() => {
                            console.update(window, &mut self.world, renderer.size());
                            renderer.render_with_overlay(&list, Some(console.overlay_mut()))
                        }
                        _ => match (&mut self.game_ui, &mut self.ui, &self.window) {
                            (Some(game_ui), Some(ui), Some(window)) => {
                                game_ui.update(window, &mut self.world, renderer.size(), ui);
                                renderer.render_with_overlay(&list, Some(game_ui.overlay_mut()))
                            }
                            _ => renderer.render(&list),
                        },
                    };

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
