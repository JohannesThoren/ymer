//! The editor window: a winit window that shows the software-rendered editor.
//!
//! Frames are drawn by [`SoftRenderer`](crate::gui::SoftRenderer), the same
//! renderer the screenshots use, so the window shows exactly what the tests
//! see. Each frame's RGBA pixels are uploaded to a wgpu texture and copied to
//! the window's surface by a fullscreen triangle ([`Presenter`]).
//!
//! # Scale (high-DPI)
//!
//! The window is sized and read in **physical** pixels, the editor is laid out
//! in **logical** ones: logical size = physical size / UI scale. The scale is
//! the window's `scale_factor()` (re-read on `ScaleFactorChanged`, when the
//! window moves to another monitor) unless the user fixed it (`--scale`,
//! `YMER_UI_SCALE`, Ctrl+= / Ctrl+- / Ctrl+0; see [`crate::settings`]). The
//! [`InputTranslator`] divides pointer positions and sizes by the scale, and
//! the software frame is rendered at the physical size, so the frame and the
//! surface are always 1:1 pixels: the presenter copies texels with
//! `textureLoad` (no sampling, no stretching).
//!
//! The window needs a display. [`run`] checks for one first and fails with a
//! plain error message instead of letting the windowing library decide.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::app::EditorApp;
use crate::app::input::{InputEvent, InputTranslator, KeyInput, MouseButton};
use crate::gui::{SoftRenderer, check_frame_size};
use crate::recents::{self, Recents};
use crate::settings::{self, ScaleSetting, Settings};
use ymer_ui::Vec2;

/// The frame time of a running game and of the idle window's clock.
const FRAME: Duration = Duration::from_millis(16);

/// Fails with a readable message when no window can be opened (Linux without
/// X11 or Wayland). Other platforms always have a display.
pub fn check_display() -> Result<()> {
    check_display_with(std::env::consts::OS, |key| std::env::var_os(key))
}

/// [`check_display`] with an injectable environment.
pub fn check_display_with(
    os: &str,
    get: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<()> {
    if os != "linux" && !os.ends_with("bsd") {
        return Ok(());
    }
    let set = |key: &str| get(key).is_some_and(|v| !v.is_empty());
    if set("DISPLAY") || set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") {
        return Ok(());
    }
    bail!(
        "no display: cannot open the editor window (neither DISPLAY nor WAYLAND_DISPLAY is set). \
         Run it in a graphical session."
    )
}

/// Opens the editor window and runs it until it is closed. `path` is a
/// project directory or `project.ymer`; without one, or when it is not a
/// project, the welcome screen shows.
pub fn run(path: Option<PathBuf>) -> Result<()> {
    run_with(path, None)
}

/// [`run`] with the UI scale from the command line (`--scale`), which wins
/// over `YMER_UI_SCALE` and the saved setting.
pub fn run_with(path: Option<PathBuf>, scale: Option<ScaleSetting>) -> Result<()> {
    // Bad input is reported before anything else, display or not.
    let from_env = settings::scale_from_env(|key| std::env::var_os(key)).map_err(|e| anyhow!(e))?;
    check_display()?;
    let recents =
        recents::default_file().map_or_else(Recents::in_memory, |file| Recents::load(&file));
    let settings =
        settings::default_file().map_or_else(Settings::in_memory, |f| Settings::load(&f));
    let mut app = EditorApp::launch(path.as_deref(), recents).with_settings(settings);
    if let Some(forced) = scale.or(from_env) {
        app.set_scale_setting(forced);
    }
    let event_loop =
        EventLoop::new().map_err(|err| anyhow!("no display: cannot open a window ({err})"))?;
    let mut handler = WindowApp::new(app)?;
    event_loop
        .run_app(&mut handler)
        .map_err(|err| anyhow!("the window stopped: {err}"))?;
    match handler.error.take() {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// The name a playing game knows a physical key by: winit's `KeyCode` debug
/// name, which is the web's `KeyboardEvent.code` (`KeyD`, `ArrowLeft`), as
/// `ymer-runner` names it. `None` for keys winit cannot identify.
pub fn game_key_code(key: &PhysicalKey) -> Option<String> {
    match key {
        PhysicalKey::Code(code) => Some(format!("{code:?}")),
        PhysicalKey::Unidentified(_) => None,
    }
}

/// Turns a key press into the events the editor wants: a `Key` for named keys
/// and Ctrl shortcuts, `Text` for typed characters.
///
/// `logical` is winit's logical key, `text` what the press typed (composed,
/// layout-aware), and `ctrl`/`shift` the modifiers held. Without Ctrl, typed
/// characters come from `text`, so an Å on a Swedish keyboard is an Å.
pub fn key_events(
    logical: &WinitKey,
    text: Option<&str>,
    ctrl: bool,
    shift: bool,
) -> Vec<InputEvent> {
    let key = |key| InputEvent::Key { key, ctrl, shift };
    let named = match logical {
        WinitKey::Named(named) => match named {
            NamedKey::Backspace => Some(KeyInput::Backspace),
            NamedKey::Delete => Some(KeyInput::Delete),
            NamedKey::ArrowLeft => Some(KeyInput::Left),
            NamedKey::ArrowRight => Some(KeyInput::Right),
            NamedKey::ArrowUp => Some(KeyInput::Up),
            NamedKey::ArrowDown => Some(KeyInput::Down),
            NamedKey::Home => Some(KeyInput::Home),
            NamedKey::End => Some(KeyInput::End),
            NamedKey::PageUp => Some(KeyInput::PageUp),
            NamedKey::PageDown => Some(KeyInput::PageDown),
            NamedKey::Enter => Some(KeyInput::Enter),
            NamedKey::Tab => Some(KeyInput::Tab),
            NamedKey::Escape => Some(KeyInput::Escape),
            _ => None,
        },
        _ => None,
    };
    if let Some(named) = named {
        return vec![key(named)];
    }
    if ctrl {
        // Ctrl+letter: a shortcut, never text (the system may give a control character).
        if let WinitKey::Character(c) = logical
            && let Some(c) = c.chars().next()
        {
            return vec![key(KeyInput::Char(c.to_ascii_lowercase()))];
        }
        return Vec::new();
    }
    // Space is a named key whose text is " ".
    match text {
        Some(text) if text.chars().all(|c| !c.is_control()) && !text.is_empty() => {
            vec![InputEvent::Text(text.to_string())]
        }
        _ => Vec::new(),
    }
}

struct WindowApp {
    app: EditorApp,
    translator: InputTranslator,
    renderer: SoftRenderer,
    window: Option<Arc<Window>>,
    presenter: Option<Presenter>,
    modifiers: ModifiersState,
    title: String,
    last_tick: Instant,
    error: Option<anyhow::Error>,
    /// The last frame size that was too large to draw, so the message shows once.
    reported_size: Option<(u32, u32)>,
}

impl WindowApp {
    fn new(app: EditorApp) -> Result<Self> {
        Ok(Self {
            app,
            translator: InputTranslator::default(),
            renderer: SoftRenderer::new()?,
            window: None,
            presenter: None,
            modifiers: ModifiersState::default(),
            title: String::new(),
            last_tick: Instant::now(),
            error: None,
            reported_size: None,
        })
    }

    /// The window's drawable size in physical pixels; 0 when it is minimised.
    fn physical_size(&self) -> (u32, u32) {
        self.window.as_ref().map_or((0, 0), |w| {
            let size = w.inner_size();
            (size.width, size.height)
        })
    }

    fn send(&mut self, event: InputEvent) {
        let (w, h) = self.physical_size();
        let size = Vec2::new(w.max(1) as f32, h.max(1) as f32);
        let changed =
            self.translator
                .translate(&mut self.app, event, size, self.renderer.measure());
        if changed && let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, err: anyhow::Error) {
        self.error = Some(err);
        event_loop.exit();
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let (width, height) = self.physical_size();
        // A minimised window has no area: nothing to draw until it is restored
        // (which sends a `Resized`).
        if width == 0 || height == 0 {
            return;
        }
        if let Err(err) = check_frame_size(width, height) {
            if self.reported_size != Some((width, height)) {
                eprintln!("error: {err}");
                self.reported_size = Some((width, height));
            }
            return;
        }
        self.reported_size = None;
        let pointer = self.translator.pointer();
        let image = match self.app.render(&mut self.renderer, width, height, pointer) {
            Ok(image) => image,
            Err(err) => return self.fail(event_loop, err.context("could not draw the editor")),
        };
        let mut again = false;
        if let Some(presenter) = &mut self.presenter {
            match presenter.present(image.as_raw(), width, height) {
                Ok(Presented::Retry) => again = true,
                Ok(Presented::Shown | Presented::Skipped) => {}
                Err(err) => return self.fail(event_loop, err),
            }
        }
        if again && let Some(window) = &self.window {
            window.request_redraw();
        }
        let title = self.app.window_title();
        if title != self.title {
            if let Some(window) = &self.window {
                window.set_title(&title);
            }
            self.title = title;
        }
    }
}

impl ApplicationHandler for WindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(self.app.window_title())
            .with_inner_size(LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(LogicalSize::new(640.0, 400.0));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => return self.fail(event_loop, anyhow!("could not open a window: {err}")),
        };
        match pollster::block_on(Presenter::new(window.clone())) {
            Ok(presenter) => self.presenter = Some(presenter),
            Err(err) => return self.fail(event_loop, err.context("could not start the graphics")),
        }
        self.title = self.app.window_title();
        // The scale factor the window starts with (a later change comes as an event).
        self.app.set_system_scale(window.scale_factor());
        window.request_redraw();
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                if self.app.request_exit() {
                    event_loop.exit();
                } else if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                // The system resizes the window to keep its logical size and
                // sends a `Resized` with the new physical size.
                self.send(InputEvent::ScaleFactorChanged(scale_factor));
            }
            WindowEvent::Resized(size) => {
                // Zero (minimised) is skipped inside; the surface keeps its size.
                if let Some(presenter) = &mut self.presenter {
                    presenter.resize(size.width, size.height);
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.send(InputEvent::PointerMoved(Vec2::new(
                    position.x as f32,
                    position.y as f32,
                )));
            }
            WindowEvent::CursorLeft { .. } => {
                self.send(InputEvent::PointerMoved(Vec2::new(-1.0, -1.0)));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.send(InputEvent::PointerButton {
                    pressed: state == ElementState::Pressed,
                    button: if button == winit::event::MouseButton::Left {
                        MouseButton::Left
                    } else {
                        MouseButton::Other
                    },
                });
            }
            WindowEvent::MouseWheel { delta, .. } => {
                // winit: positive y is the wheel turned up (content moves down);
                // the editor wants positive to scroll the content down.
                self.send(match delta {
                    MouseScrollDelta::LineDelta(_, y) => InputEvent::WheelLines(-y),
                    MouseScrollDelta::PixelDelta(p) => InputEvent::Wheel(-(p.y as f32)),
                });
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                if let Some(code) = game_key_code(&event.physical_key) {
                    self.send(InputEvent::GameKey {
                        code,
                        pressed: false,
                    });
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let Some(code) = game_key_code(&event.physical_key) {
                    self.send(InputEvent::GameKey {
                        code,
                        pressed: true,
                    });
                }
                let ctrl = self.modifiers.control_key() || self.modifiers.super_key();
                let shift = self.modifiers.shift_key();
                for input in key_events(&event.logical_key, event.text.as_deref(), ctrl, shift) {
                    self.send(input);
                }
            }
            WindowEvent::Focused(false) => self.send(InputEvent::FocusLost),
            WindowEvent::RedrawRequested => {
                self.redraw(event_loop);
            }
            _ => {}
        }
        if self.app.should_exit() {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        if self.app.tick(dt) {
            // A game is running: keep drawing at about 60 frames per second.
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + FRAME));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

/// Copies RGBA frames to a window surface: the frame is uploaded to a texture
/// and drawn as one fullscreen triangle, so any surface format works.
struct Presenter {
    instance: wgpu::Instance,
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    frame: Option<(wgpu::Texture, wgpu::BindGroup, u32, u32)>,
}

/// What [`Presenter::present`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presented {
    /// The frame is on its way to the screen.
    Shown,
    /// Nothing to show now (hidden window, nothing to draw to) and nothing to retry.
    Skipped,
    /// The surface was not ready (timeout); draw again.
    Retry,
}

const BLIT_SHADER: &str = r#"
@group(0) @binding(0) var frame: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers the screen.
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

// One texel per surface pixel, no filtering: the frame is rendered at the
// surface's physical size. A surface that is briefly bigger than the frame
// (a resize in flight) shows black past the frame, never a stretched picture.
fn pixel(p: vec4<f32>) -> vec4<f32> {
    let size = textureDimensions(frame);
    let xy = vec2<u32>(p.xy);
    if (xy.x >= size.x || xy.y >= size.y) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return textureLoad(frame, vec2<i32>(xy), 0);
}

// The picture already holds display-ready (sRGB) values.
@fragment
fn fs_plain(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return pixel(p);
}

// For an sRGB surface the hardware encodes on write, so decode first.
@fragment
fn fs_srgb(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let c = pixel(p).rgb;
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c <= vec3<f32>(0.04045)), 1.0);
}
"#;

impl Presenter {
    async fn new(window: Arc<Window>) -> Result<Self> {
        let size = window.inner_size();
        let (width, height) = (size.width.max(1), size.height.max(1));
        let descriptor = wgpu::InstanceDescriptor {
            backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        };
        let instance = wgpu::Instance::new(descriptor);
        let surface = instance
            .create_surface(window.clone())
            .context("could not create the window surface")?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .context("no graphics adapter can draw to this window")?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("editor device"),
                ..Default::default()
            })
            .await
            .context("could not open the graphics device")?;

        let caps = surface.get_capabilities(&adapter);
        // Prefer a plain format; an sRGB one works with the decoding fragment shader.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .context("the window surface reports no pixel format")?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or_default(),
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("editor blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("editor frame layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("editor blit layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("editor blit"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if format.is_srgb() {
                    "fs_srgb"
                } else {
                    "fs_plain"
                }),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Ok(Self {
            instance,
            window,
            surface,
            device,
            queue,
            config,
            pipeline,
            layout,
            frame: None,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    /// Takes the surface's next texture, mending the surface when it needs it.
    /// `Err` only for a surface that cannot be recreated.
    /// `Err(outcome)` inside is "nothing to draw to now": a retry after a
    /// timeout, a skip for a hidden window.
    fn next_target(
        &mut self,
    ) -> Result<std::result::Result<(wgpu::SurfaceTexture, bool), Presented>> {
        // One retry covers `Outdated` (a resize that was not configured yet)
        // and `Lost` (the surface is recreated).
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t) => return Ok(Ok((t, false))),
                // Usable now; configure again after presenting it.
                wgpu::CurrentSurfaceTexture::Suboptimal(t) => return Ok(Ok((t, true))),
                wgpu::CurrentSurfaceTexture::Outdated => {
                    self.surface.configure(&self.device, &self.config);
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    self.surface = self
                        .instance
                        .create_surface(self.window.clone())
                        .context("the window surface was lost and could not be recreated")?;
                    self.surface.configure(&self.device, &self.config);
                }
                wgpu::CurrentSurfaceTexture::Timeout => return Ok(Err(Presented::Retry)),
                wgpu::CurrentSurfaceTexture::Occluded | wgpu::CurrentSurfaceTexture::Validation => {
                    return Ok(Err(Presented::Skipped));
                }
            }
        }
        Ok(Err(Presented::Retry))
    }

    /// Shows `rgba` (`width` x `height`, 4 bytes per pixel) in the window. The
    /// frame must be the window's physical size: it is copied pixel for pixel.
    fn present(&mut self, rgba: &[u8], width: u32, height: u32) -> Result<Presented> {
        if width == 0 || height == 0 {
            return Ok(Presented::Skipped);
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            bail!(
                "the window ({width}x{height}) is larger than this graphics device can show (limit {limit})"
            );
        }
        if rgba.len() != width as usize * height as usize * 4 {
            bail!("the frame has the wrong size for {width}x{height} pixels");
        }
        if (self.config.width, self.config.height) != (width, height) {
            self.resize(width, height);
        }
        let reuse = matches!(&self.frame, Some((_, _, w, h)) if (*w, *h) == (width, height));
        if !reuse {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("editor frame"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("editor frame"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                }],
            });
            self.frame = Some((texture, group, width, height));
        }
        let Some((texture, group, _, _)) = &self.frame else {
            return Ok(Presented::Skipped);
        };
        let group = group.clone();
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        // A timeout is worth another try; a hidden window is redrawn when it shows again.
        let (target, reconfigure) = match self.next_target()? {
            Ok(target) => target,
            Err(outcome) => return Ok(outcome),
        };
        let view = target
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("editor present"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("editor present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        self.queue.present(target);
        if reconfigure {
            self.surface.configure(&self.device, &self.config);
        }
        Ok(Presented::Shown)
    }
}
