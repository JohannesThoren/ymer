//! GPU-lagret. Äger device, queue, rendermål och pipelines.
//! Vet inget om ECS – det matas med en färdig `RenderList`.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use winit::window::Window;
use ymer_core::{Mat4, MeshId, TextureId, Vec3};
use ymer_gfx::Backend;

// Ordförrådet bor i `ymer-gfx` men återexporteras här, så att allt som
// redan säger `ymer_render::RenderList` fortsätter göra det. Den som
// skriver en ny backend tar dem från `ymer-gfx` i stället och slipper
// dra in wgpu för att få tag på en matris.
pub use ymer_gfx::{self, DrawItem, MeshData, RenderList, Vertex};

/// Namnregistret ligger i `ymer-gfx` (det behövs utan wgpu); samma typ här.
pub mod assets {
    pub use ymer_gfx::assets::{Assets, PngTextures};
}
pub mod gltf_import;
pub use assets::Assets;
pub use gltf_import::{GltfAsset, GltfNode, import_gltf};
pub use wgpu;

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

// ------------------------------------------------------------ mesh-data

/// Vertexlayouten för wgpu. Själva typen bor i `ymer-gfx`; bara
/// beskrivningen av hur den ser ut för den här GPU:n hör hemma här.
const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 7 => Float32x2];

trait VertexLayout {
    fn layout() -> wgpu::VertexBufferLayout<'static>;
}

impl VertexLayout for Vertex {
    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &VERTEX_ATTRIBUTES,
        }
    }
}

pub struct GpuMesh {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    /// Halva storleken i objektrymd. Används för plockning och senare culling.
    half_extents: Vec3,
}

/// Enkelt register: `MeshId` är index i vektorn. Byts mot riktiga
/// asset-handtag med hot reload i milstolpe 5.
#[derive(Default)]
pub struct MeshRegistry {
    meshes: Vec<GpuMesh>,
}

impl MeshRegistry {
    pub fn add(&mut self, device: &wgpu::Device, data: &MeshData) -> MeshId {
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh vertices"),
            contents: bytemuck::cast_slice(&data.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh indices"),
            contents: bytemuck::cast_slice(&data.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        let mut max = Vec3::ZERO;
        for vertex in &data.vertices {
            max = max.max(Vec3::from(vertex.position).abs());
        }

        self.meshes.push(GpuMesh {
            vertex_buffer,
            index_buffer,
            index_count: data.indices.len() as u32,
            half_extents: max,
        });
        MeshId(self.meshes.len() as u32 - 1)
    }

    fn get(&self, id: MeshId) -> Option<&GpuMesh> {
        self.meshes.get(id.0 as usize)
    }

    /// Halva storleken i objektrymd, eller None om handtaget är okänt.
    pub fn half_extents(&self, id: MeshId) -> Option<Vec3> {
        self.meshes.get(id.0 as usize).map(|mesh| mesh.half_extents)
    }
}

// `primitives` bor i `ymer-gfx`: de är ren meshdata och behövs av
// varje backend, inte bara den här.
pub use ymer_gfx::primitives;

/// Texturer plus deras bindgrupper. Id 0 är en vit 1x1-pixel, så att
/// otexturerade objekt kan gå genom exakt samma pipeline.
#[derive(Default)]
pub struct TextureRegistry {
    bind_groups: Vec<wgpu::BindGroup>,
    /// Själva texturerna, för den som vill skriva om en på plats.
    /// Bindgruppen pekar på vyn, så ett innehållsbyte syns utan att
    /// gruppen behöver byggas om – och framför allt utan att id:t ändras.
    textures: Vec<wgpu::Texture>,
}

impl TextureRegistry {
    fn get(&self, id: TextureId) -> Option<&wgpu::BindGroup> {
        self.bind_groups.get(id.0 as usize)
    }

    pub fn len(&self) -> usize {
        self.bind_groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bind_groups.is_empty()
    }
}

// ----------------------------------------------------------- renderlista

/// wgpu-backenden, sedd genom den gräns alla backends delar.
///
/// Tunn med flit: `Renderer` kunde redan allt det här. Poängen med
/// traiten är inte vad den lägger till utan vad den *tar bort* — efter
/// den kan runtime och editor skrivas mot `Backend` i stället för mot
/// wgpu, och då finns det plats för en andra implementation.
impl Backend for Renderer {
    fn add_mesh(&mut self, data: &MeshData, _label: &str) -> MeshId {
        Renderer::add_mesh(self, data)
    }

    fn add_texture(&mut self, rgba: &[u8], width: u32, height: u32, label: &str) -> TextureId {
        Renderer::add_texture(self, rgba, width, height, label)
    }

    fn update_texture(&mut self, id: TextureId, rgba: &[u8], width: u32, height: u32) -> bool {
        Renderer::update_texture(self, id, rgba, width, height)
    }

    fn half_extents(&self, mesh: MeshId) -> Option<Vec3> {
        self.meshes.half_extents(mesh)
    }

    fn render(&mut self, list: &RenderList) -> anyhow::Result<()> {
        Renderer::render(self, list).map_err(anyhow::Error::from)
    }

    fn size(&self) -> (u32, u32) {
        Renderer::size(self)
    }
}

impl ymer_gfx::PngTextures for Renderer {
    fn add_texture_from_png(&mut self, bytes: &[u8], label: &str) -> anyhow::Result<TextureId> {
        Renderer::add_texture_from_png(self, bytes, label)
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    view_proj: [[f32; 4]; 4],
    light_dir: [f32; 4],
}

/// Bara en projektion: gränssnittet har ingen ljussättning att bära.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ScreenUniform {
    projection: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct InstanceRaw {
    model: [[f32; 4]; 4],
    color: [f32; 4],
    uv_transform: [f32; 4],
}

impl InstanceRaw {
    const ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
        8 => Float32x4
    ];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<InstanceRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

// -------------------------------------------------------------- renderer

/// Presentationsläget för en vsync-inställning. `Auto*` låter wgpu välja bland det ytan stöder.
pub fn present_mode_for(vsync: bool) -> wgpu::PresentMode {
    if vsync {
        wgpu::PresentMode::AutoVsync
    } else {
        wgpu::PresentMode::AutoNoVsync
    }
}

enum Target {
    Window {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    Offscreen {
        texture: wgpu::Texture,
        view: wgpu::TextureView,
        width: u32,
        height: u32,
    },
}

/// Hur texturer samplas när de skalas. `Nearest` ger skarpa pixlar (pixelart).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextureFilter {
    /// Mjuk interpolation. Standard.
    #[default]
    Linear,
    /// Närmaste granne: ingen blandning mellan texlar.
    Nearest,
}

impl TextureFilter {
    /// (förstoring, förminskning, mipmap) som wgpu vill ha dem.
    fn filter_modes(self) -> (wgpu::FilterMode, wgpu::FilterMode, wgpu::MipmapFilterMode) {
        match self {
            Self::Linear => (
                wgpu::FilterMode::Linear,
                wgpu::FilterMode::Linear,
                wgpu::MipmapFilterMode::Linear,
            ),
            Self::Nearest => (
                wgpu::FilterMode::Nearest,
                wgpu::FilterMode::Nearest,
                wgpu::MipmapFilterMode::Nearest,
            ),
        }
    }

    fn sampler(self, device: &wgpu::Device) -> wgpu::Sampler {
        let (mag, min, mipmap) = self.filter_modes();
        device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material sampler"),
            // Repeat så att plan kan kakla sin textur.
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: mag,
            min_filter: min,
            mipmap_filter: mipmap,
            ..Default::default()
        })
    }
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: Target,
    depth_view: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    sprite_pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    ui_pipeline: wgpu::RenderPipeline,
    ui_camera_buffer: wgpu::Buffer,
    ui_camera_bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    texture_filter: TextureFilter,
    pub meshes: MeshRegistry,
    pub textures: TextureRegistry,
    stats: FrameStats,
    capture_pending: bool,
    captured: Option<Capture>,
}

/// En avläst bild: rå pixlar radvis utan padding.
#[derive(Debug, Clone)]
pub struct Capture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// Pixlarna ligger som BGRA (annars RGBA).
    pub bgra: bool,
}

impl Renderer {
    /// Renderar till ett fönster.
    pub async fn new_windowed(window: Arc<Window>) -> anyhow::Result<Self> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let instance = create_instance().await;
        let surface = instance.create_surface(window)?;
        let (adapter, device, queue) = request_device(&instance, Some(&surface)).await?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);

        // COPY_SRC gör att en skärmdump kan läsas tillbaka; alla mål stöder det inte.
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            usage |= wgpu::TextureUsages::COPY_SRC;
        }
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            present_mode: present_mode_for(true),
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        Ok(Self::assemble(
            device,
            queue,
            Target::Window { surface, config },
            format,
            width,
            height,
        ))
    }

    /// Renderar till en textur i minnet – för CI, tester och skärmdumpar.
    pub async fn new_offscreen(width: u32, height: u32) -> anyhow::Result<Self> {
        let instance = create_instance().await;
        let (_adapter, device, queue) = request_device(&instance, None).await?;

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        Ok(Self::assemble(
            device,
            queue,
            Target::Offscreen {
                texture,
                view,
                width,
                height,
            },
            OFFSCREEN_FORMAT,
            width,
            height,
        ))
    }

    fn assemble(
        device: wgpu::Device,
        queue: wgpu::Queue,
        target: Target,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera uniform"),
            size: size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let ui_camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui screen uniform"),
            size: size_of::<ScreenUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera bind group"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let sampler = TextureFilter::default().sampler(&device);

        let pipeline = build_mesh_pipeline(
            &device,
            format,
            &camera_layout,
            &material_layout,
            DepthMode::Opaque,
        );
        let sprite_pipeline = build_mesh_pipeline(
            &device,
            format,
            &camera_layout,
            &material_layout,
            DepthMode::Transparent,
        );
        let overlay_pipeline = build_mesh_pipeline(
            &device,
            format,
            &camera_layout,
            &material_layout,
            DepthMode::Overlay,
        );
        let ui_camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui camera bind group"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ui_camera_buffer.as_entire_binding(),
            }],
        });

        let ui_pipeline = build_ui_pipeline(&device, format, &camera_layout, &material_layout);
        let depth_view = create_depth_view(&device, width, height);

        let instance_capacity = 256;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (instance_capacity * size_of::<InstanceRaw>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut renderer = Self {
            device,
            queue,
            target,
            depth_view,
            pipeline,
            sprite_pipeline,
            overlay_pipeline,
            camera_buffer,
            camera_bind_group,
            ui_pipeline,
            ui_camera_buffer,
            ui_camera_bind_group,
            instance_buffer,
            instance_capacity,
            material_layout,
            sampler,
            texture_filter: TextureFilter::default(),
            meshes: MeshRegistry::default(),
            textures: TextureRegistry::default(),
            stats: FrameStats::default(),
            capture_pending: false,
            captured: None,
        };

        // TextureId(0): vit pixel för allt otexturerat.
        renderer.add_texture(&[255, 255, 255, 255], 1, 1, "white");
        renderer
    }

    /// Laddar upp rå RGBA och returnerar handtaget.
    pub fn add_texture(&mut self, rgba: &[u8], width: u32, height: u32, label: &str) -> TextureId {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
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
            size,
        );

        let bind_group = self.material_bind_group(&texture, label);

        self.textures.bind_groups.push(bind_group);
        self.textures.textures.push(texture);
        TextureId(self.textures.bind_groups.len() as u32 - 1)
    }

    fn material_bind_group(&self, texture: &wgpu::Texture, label: &str) -> wgpu::BindGroup {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.material_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Väljer hur alla texturer samplas, även de som redan finns. `Nearest`
    /// ger skarp pixelart; `Linear` (standard) mjuk interpolation.
    pub fn set_texture_filter(&mut self, filter: TextureFilter) {
        if filter == self.texture_filter {
            return;
        }
        self.texture_filter = filter;
        self.sampler = filter.sampler(&self.device);

        let rebuilt: Vec<wgpu::BindGroup> = self
            .textures
            .textures
            .iter()
            .map(|texture| self.material_bind_group(texture, "material"))
            .collect();
        self.textures.bind_groups = rebuilt;
    }

    pub fn texture_filter(&self) -> TextureFilter {
        self.texture_filter
    }

    /// Skriver om en textur på plats, med samma id.
    ///
    /// För något som ändras under körning – en glyfatlas som fyllts på –
    /// är det inte bara billigare än en ny textur, utan nödvändigt: id:t
    /// kan redan ha hamnat i en halvbyggd ritlista, och en ny textur hade
    /// gjort de instanserna pekande på det gamla innehållet.
    ///
    /// Måtten måste stämma med texturens; annars görs ingenting och
    /// `false` returneras.
    pub fn update_texture(&mut self, id: TextureId, rgba: &[u8], width: u32, height: u32) -> bool {
        let Some(texture) = self.textures.textures.get(id.0 as usize) else {
            return false;
        };
        if texture.width() != width || texture.height() != height {
            return false;
        }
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
        true
    }

    /// Avkodar en PNG och laddar upp den.
    pub fn add_texture_from_png(&mut self, bytes: &[u8], label: &str) -> anyhow::Result<TextureId> {
        let decoded = image::load_from_memory(bytes)?.to_rgba8();
        let (width, height) = decoded.dimensions();
        Ok(self.add_texture(&decoded, width, height, label))
    }

    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn size(&self) -> (u32, u32) {
        match &self.target {
            Target::Window { config, .. } => (config.width, config.height),
            Target::Offscreen { width, height, .. } => (*width, *height),
        }
    }

    /// Färgformatet som render-passet skriver till – externa ritare måste matcha det.
    pub fn output_format(&self) -> wgpu::TextureFormat {
        match &self.target {
            Target::Window { config, .. } => config.format,
            Target::Offscreen { .. } => OFFSCREEN_FORMAT,
        }
    }

    pub fn aspect_ratio(&self) -> f32 {
        let (w, h) = self.size();
        w as f32 / h.max(1) as f32
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if let Target::Window { surface, config } = &mut self.target {
            config.width = width;
            config.height = height;
            surface.configure(&self.device, config);
        }
        self.depth_view = create_depth_view(&self.device, width, height);
    }

    /// Slår vsync på eller av och konfigurerar om ytan. Ingen effekt för offscreen-mål.
    pub fn set_vsync(&mut self, vsync: bool) {
        if let Target::Window { surface, config } = &mut self.target {
            let mode = present_mode_for(vsync);
            if config.present_mode != mode {
                config.present_mode = mode;
                surface.configure(&self.device, config);
            }
        }
    }

    /// Laddar upp en mesh och returnerar dess handtag.
    pub fn add_mesh(&mut self, data: &MeshData) -> MeshId {
        self.meshes.add(&self.device, data)
    }

    /// Ritar en frame. Övergående surface-tillstånd hanteras internt;
    /// bara en förlorad surface bubblar upp.
    pub fn render(&mut self, list: &RenderList) -> Result<(), RenderError> {
        let frame = match &self.target {
            Target::Window { surface, config } => match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) => Some(frame),
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                    surface.configure(&self.device, config);
                    Some(frame)
                }
                wgpu::CurrentSurfaceTexture::Outdated => {
                    surface.configure(&self.device, config);
                    return Ok(());
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return Ok(());
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    log::warn!("valideringsfel vid get_current_texture, hoppar över framen");
                    return Ok(());
                }
                wgpu::CurrentSurfaceTexture::Lost => return Err(RenderError::SurfaceLost),
            },
            Target::Offscreen { .. } => None,
        };

        let frame_view = frame.as_ref().map(|f| {
            f.texture
                .create_view(&wgpu::TextureViewDescriptor::default())
        });
        let color_view = match (&frame_view, &self.target) {
            (Some(view), _) => view,
            (None, Target::Offscreen { view, .. }) => view,
            (None, Target::Window { .. }) => unreachable!("fönstermål har alltid en frame"),
        };

        self.queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::bytes_of(&CameraUniform {
                view_proj: list.view_proj.to_cols_array_2d(),
                light_dir: list.light_dir.extend(0.0).to_array(),
            }),
        );

        // Sortera per mesh så att allt med samma mesh kan ritas i ett anrop.
        // Overlay-objekten ligger sist i samma buffert.
        let mut stats = FrameStats::default();
        let phase = web_time::Instant::now();

        // Tre faser i en enda instansbuffert: ogenomskinligt, sprites,
        // overlay. De två yttre sorteras på (textur, mesh) för att minimera
        // materialbyten – sprites får *inte* sorteras om, deras ordning är
        // bakifrån-och-fram och avgör blandningen.
        let mut items = list.items.clone();
        items.sort_by_key(|item| (item.texture, item.mesh));
        let opaque_range = 0..items.len();

        items.extend_from_slice(&list.sprite_items);
        let sprite_range = opaque_range.end..items.len();

        let mut overlay_draws = list.overlay_items.clone();
        overlay_draws.sort_by_key(|item| (item.texture, item.mesh));
        items.extend_from_slice(&overlay_draws);
        let overlay_range = sprite_range.end..items.len();

        // Gränssnittet sorteras på material precis som resten, men *utan*
        // att blandas med dem: det ritas i ett eget pass med en annan
        // kamera. Ordningen inom listan bevaras för överlappande paneler,
        // så bara grannar med samma material slås ihop.
        items.extend_from_slice(&list.ui_items);
        let ui_range = overlay_range.end..items.len();

        stats.drawn = items.len();

        stats.prepare = phase.elapsed();
        let phase = web_time::Instant::now();

        let instances: Vec<InstanceRaw> = items
            .iter()
            .map(|item| InstanceRaw {
                model: item.transform.to_cols_array_2d(),
                color: item.color.to_array(),
                uv_transform: item.uv_transform,
            })
            .collect();

        if instances.len() > self.instance_capacity {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: (self.instance_capacity * size_of::<InstanceRaw>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !instances.is_empty() {
            self.queue
                .write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(&instances));
        }

        // Pixlar in, klippkoordinater ut. Origo uppe till vänster och y
        // nedåt, så att musens koordinater och gränssnittets är samma.
        let (screen_width, screen_height) = self.size();
        self.queue.write_buffer(
            &self.ui_camera_buffer,
            0,
            bytemuck::bytes_of(&ScreenUniform {
                // Byggd för hand i stället för med en hjälpfunktion:
                // konventionerna skiljer sig mellan grafik-API:er, och
                // här syns det exakt vad som händer. x går 0..bredd till
                // -1..1, y går 0..höjd till 1..-1 (nedåt i bild), och z
                // lämnas som den är – djupet är ändå avstängt.
                projection: Mat4::from_cols_array_2d(&[
                    [2.0 / screen_width.max(1) as f32, 0.0, 0.0, 0.0],
                    [0.0, -2.0 / screen_height.max(1) as f32, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [-1.0, 1.0, 0.0, 1.0],
                ])
                .to_cols_array_2d(),
            }),
        );

        stats.upload = phase.elapsed();
        let phase = web_time::Instant::now();

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });

        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("main pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: list.clear_color.r as f64,
                                g: list.clear_color.g as f64,
                                b: list.clear_color.b as f64,
                                a: list.clear_color.a as f64,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();

            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(1, self.instance_buffer.slice(..));

            // E-34: världen bara inom spelytan (kanterna behåller clear-färgen). En sax, inte
            // en viewport: projektionen täcker hela fönstret, så pixlar och klick räknas som
            // förut. Gränssnittet nedan ritar åter i hela fönstret.
            let scissor = list.scissor.and_then(|[x, y, w, h]| {
                let x0 = x.min(screen_width);
                let y0 = y.min(screen_height);
                let x1 = x.saturating_add(w).clamp(x0, screen_width);
                let y1 = y.saturating_add(h).clamp(y0, screen_height);
                ((x0, y0, x1, y1) != (0, 0, screen_width, screen_height)).then_some((
                    x0,
                    y0,
                    x1 - x0,
                    y1 - y0,
                ))
            });
            if let Some((x, y, w, h)) = scissor {
                pass.set_scissor_rect(x, y, w, h);
            }

            // Ett draw-anrop per sammanhängande körning av samma
            // (textur, mesh). Listan är sorterad, så materialbytena blir
            // så få som möjligt.
            let mut bound: Option<TextureId> = None;
            let draw = |pass: &mut wgpu::RenderPass<'static>,
                        bound: &mut Option<TextureId>,
                        from: usize,
                        to: usize| {
                let item = items[from];
                if *bound != Some(item.texture) {
                    match self.textures.get(item.texture) {
                        Some(material) => {
                            pass.set_bind_group(1, material, &[]);
                            *bound = Some(item.texture);
                        }
                        None => log::warn!("okänd textur {:?}", item.texture),
                    }
                }
                if let Some(mesh) = self.meshes.get(item.mesh) {
                    pass.set_vertex_buffer(0, mesh.vertex_buffer.slice(..));
                    pass.set_index_buffer(mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.index_count, 0, from as u32..to as u32);
                } else {
                    log::warn!("okänd mesh {:?} i renderlistan", item.mesh);
                }
            };

            let mut draw_calls = 0usize;
            let run = |pass: &mut wgpu::RenderPass<'static>,
                       bound: &mut Option<TextureId>,
                       range: std::ops::Range<usize>,
                       calls: &mut usize| {
                let mut start = range.start;
                while start < range.end {
                    let key = (items[start].texture, items[start].mesh);
                    let mut end = start + 1;
                    // Sammanhängande körningar med samma material slås ihop
                    // till ett anrop. För sprites bevarar det ordningen,
                    // eftersom bara grannar slås ihop.
                    while end < range.end && (items[end].texture, items[end].mesh) == key {
                        end += 1;
                    }
                    draw(pass, bound, start, end);
                    *calls += 1;
                    start = end;
                }
            };

            run(&mut pass, &mut bound, opaque_range, &mut draw_calls);

            if !sprite_range.is_empty() {
                pass.set_pipeline(&self.sprite_pipeline);
                run(&mut pass, &mut bound, sprite_range, &mut draw_calls);
            }

            stats.draw_calls = draw_calls;

            if !overlay_range.is_empty() {
                pass.set_pipeline(&self.overlay_pipeline);
                run(&mut pass, &mut bound, overlay_range, &mut draw_calls);
            }

            // Gränssnittet sist, med den ortografiska pixelmatrisen i
            // stället för scenens kamera. Bind group 0 byts, inte bara
            // pipelinen – det är kameran som skiljer dem åt.
            if !ui_range.is_empty() {
                if scissor.is_some() {
                    pass.set_scissor_rect(0, 0, screen_width, screen_height);
                }
                pass.set_pipeline(&self.ui_pipeline);
                pass.set_bind_group(0, &self.ui_camera_bind_group, &[]);
                // Materialet kan vara bundet sedan tidigare pass, men med
                // en annan bind group 0; tvinga fram en ny bindning.
                bound = None;
                run(&mut pass, &mut bound, ui_range, &mut draw_calls);
            }
        }

        stats.record = phase.elapsed();
        let phase = web_time::Instant::now();

        self.queue.submit(std::iter::once(encoder.finish()));
        stats.submit = phase.elapsed();
        self.stats = stats;

        if std::mem::take(&mut self.capture_pending) {
            self.captured = self.read_current(frame.as_ref().map(|f| &f.texture));
        }
        if let Some(frame) = frame {
            self.queue.present(frame);
        }
        Ok(())
    }

    /// Ber om en skärmdump av nästa ritade bild; hämta den med `take_capture`.
    pub fn request_capture(&mut self) {
        self.capture_pending = true;
    }

    /// Den senast begärda skärmdumpen, om den hunnit tas.
    pub fn take_capture(&mut self) -> Option<Capture> {
        self.captured.take()
    }

    /// Läser tillbaka bilden som just ritats (fönstrets bild eller offscreen-målet).
    fn read_current(&self, frame: Option<&wgpu::Texture>) -> Option<Capture> {
        let (texture, width, height) = match (&self.target, frame) {
            (Target::Window { config, .. }, Some(t)) => {
                if !config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
                    log::warn!("skärmdump stöds inte: ytan saknar COPY_SRC");
                    return None;
                }
                (t, config.width, config.height)
            }
            (
                Target::Offscreen {
                    texture,
                    width,
                    height,
                    ..
                },
                _,
            ) => (texture, *width, *height),
            _ => return None,
        };
        let bgra = matches!(
            self.output_format(),
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        match self.read_texture(texture, width, height) {
            Ok(pixels) => Some(Capture {
                width,
                height,
                pixels,
                bgra,
            }),
            Err(err) => {
                log::error!("skärmdump misslyckades: {err}");
                None
            }
        }
    }

    /// Läser tillbaka offscreen-målet som rå RGBA (radvis, utan padding).
    pub fn capture_rgba(&self) -> anyhow::Result<Vec<u8>> {
        let Target::Offscreen {
            texture,
            width,
            height,
            ..
        } = &self.target
        else {
            anyhow::bail!("capture_rgba kräver ett offscreen-mål");
        };
        self.read_texture(texture, *width, *height)
    }

    fn read_texture(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> anyhow::Result<Vec<u8>> {
        // copy_texture_to_buffer kräver att bytes_per_row är multipel av 256.
        let unpadded = width * 4;
        let padded = unpadded.div_ceil(256) * 256;

        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |result| {
            if let Err(err) = result {
                log::error!("kunde inte mappa readback-buffern: {err}");
            }
        });
        self.device.poll(wgpu::PollType::wait_indefinitely())?;

        let mapped = slice
            .get_mapped_range()
            .map_err(|err| anyhow::anyhow!("{err}"))?;
        let mut pixels = Vec::with_capacity((unpadded * height) as usize);
        for row in 0..height {
            let start = (row * padded) as usize;
            pixels.extend_from_slice(&mapped[start..start + unpadded as usize]);
        }
        Ok(pixels)
    }
}

/// Vad som faktiskt hände under senaste framen.
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameStats {
    pub drawn: usize,
    pub culled: usize,
    pub draw_calls: usize,
    /// Kopiering och sortering av ritlistan.
    pub prepare: std::time::Duration,
    /// Bygga och ladda upp instansbufferten.
    pub upload: std::time::Duration,
    /// Spela in render-passet.
    pub record: std::time::Duration,
    /// Skicka till GPU:n.
    pub submit: std::time::Duration,
}

/// Fel som anroparen faktiskt måste agera på.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("surface förlorad – måste skapas om")]
    SurfaceLost,
}

// ------------------------------------------------------------- interna

async fn create_instance() -> wgpu::Instance {
    // WGPU_BACKEND=vulkan i miljön styr backend; annars plattformens primära.
    // I webbläsaren: WebGPU i första hand, WebGL2 som reserv.
    #[cfg(target_arch = "wasm32")]
    let default_backends = wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL;
    #[cfg(not(target_arch = "wasm32"))]
    let default_backends = wgpu::Backends::PRIMARY;
    let descriptor = wgpu::InstanceDescriptor {
        backends: wgpu::Backends::from_env().unwrap_or(default_backends),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    };

    // `Instance::new` väljer WebGPU så fort `navigator.gpu` finns, även om
    // webbläsaren sedan inte ger någon adapter (blocklistad GPU). Kontrollera
    // adapter först så att WebGL2-reserven faktiskt används.
    #[cfg(target_arch = "wasm32")]
    {
        wgpu::util::new_instance_with_webgpu_detection(descriptor).await
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        wgpu::Instance::new(descriptor)
    }
}

async fn request_device(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> anyhow::Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        })
        .await?;

    let info = adapter.get_info();
    log::info!(
        "adapter: {} ({:?}, {:?})",
        info.name,
        info.device_type,
        info.backend
    );

    // WebGL2 klarar inte standardgränserna; ta de nedskalade och behåll adapterns upplösning.
    let required_limits = if info.backend == wgpu::Backend::Gl {
        wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
    } else {
        wgpu::Limits::default()
    };

    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("engine device"),
            required_features: wgpu::Features::empty(),
            required_limits,
            ..Default::default()
        })
        .await?;

    Ok((adapter, device, queue))
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Hur en pipeline förhåller sig till djupbufferten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DepthMode {
    /// Ogenomskinligt: testar och skriver djup.
    Opaque,
    /// Genomskinligt: testar djup men skriver inte, så sprites bakom
    /// varandra blandas korrekt istället för att klippa bort varandra.
    Transparent,
    /// Gizmos: ritar alltid, skriver inget djup.
    Overlay,
}

impl DepthMode {
    /// Fragmentshaderns ingång. Sprites (`sprite_items`, det genomskinliga
    /// passet) är platt grafik och ritas i sin egen färg utan solen; meshar
    /// och gizmos ljussätts (E-32). Samma regel som `ymer-render-soft`.
    fn fragment_entry(self) -> &'static str {
        match self {
            DepthMode::Transparent => "fs_unlit",
            DepthMode::Opaque | DepthMode::Overlay => "fs_main",
        }
    }
}

/// Pipeline för gränssnitt: ingen ljussättning, inget djuptest.
///
/// Egen shader och egen kamera. Mesh-shadern skulle skugga en HUD efter
/// en ljusriktning i världen, och scenens kamera skulle få knappar att
/// glida omkring när spelaren vrider sig.
fn build_ui_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_layout: &wgpu::BindGroupLayout,
    material_layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ui shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui.wgsl").into()),
    });

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("ui layout"),
        bind_group_layouts: &[Some(camera_layout), Some(material_layout)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ui pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(Vertex::layout()), Some(InstanceRaw::layout())],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            // Kvadraten kan vändas av en negativ skala; ett gränssnitt
            // ska synas ändå.
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn build_mesh_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    camera_layout: &wgpu::BindGroupLayout,
    material_layout: &wgpu::BindGroupLayout,
    depth_mode: DepthMode,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("mesh shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/mesh.wgsl").into()),
    });

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("mesh layout"),
        bind_group_layouts: &[Some(camera_layout), Some(material_layout)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(match depth_mode {
            DepthMode::Opaque => "mesh pipeline",
            DepthMode::Transparent => "sprite pipeline",
            DepthMode::Overlay => "overlay pipeline",
        }),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(Vertex::layout()), Some(InstanceRaw::layout())],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(depth_mode.fragment_entry()),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            // Sprites får synas bakifrån: en vänd sprite (flip_x via negativ
            // skala) skulle annars försvinna helt.
            cull_mode: match depth_mode {
                DepthMode::Opaque => Some(wgpu::Face::Back),
                _ => None,
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(depth_mode == DepthMode::Opaque),
            depth_compare: Some(match depth_mode {
                DepthMode::Opaque | DepthMode::Transparent => wgpu::CompareFunction::Less,
                DepthMode::Overlay => wgpu::CompareFunction::Always,
            }),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod lighting_tests {
    use super::*;

    #[test]
    fn sprites_use_the_unlit_fragment_and_meshes_the_lit_one() {
        assert_eq!(DepthMode::Transparent.fragment_entry(), "fs_unlit");
        assert_eq!(DepthMode::Opaque.fragment_entry(), "fs_main");
        assert_eq!(DepthMode::Overlay.fragment_entry(), "fs_main");
    }

    /// Ingen GPU behövs: naga (som wgpu själv använder) tolkar och validerar shadern, så ett
    /// stavfel i `fs_unlit` syns här och inte först när en pipeline skapas.
    #[test]
    fn the_mesh_shader_validates_and_has_both_fragment_entries() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("shaders/mesh.wgsl"))
            .expect("mesh.wgsl tolkas");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("mesh.wgsl valideras");
        for name in ["fs_main", "fs_unlit"] {
            assert!(
                module
                    .entry_points
                    .iter()
                    .any(|e| e.name == name && e.stage == naga::ShaderStage::Fragment),
                "mesh.wgsl saknar fragmentingången {name}"
            );
        }
    }
}

#[cfg(test)]
mod texture_filter_tests {
    use super::*;

    #[test]
    fn nearest_samples_without_blending() {
        assert_eq!(
            TextureFilter::Nearest.filter_modes(),
            (
                wgpu::FilterMode::Nearest,
                wgpu::FilterMode::Nearest,
                wgpu::MipmapFilterMode::Nearest
            )
        );
    }

    #[test]
    fn linear_is_default_and_blends() {
        assert_eq!(TextureFilter::default(), TextureFilter::Linear);
        assert_eq!(
            TextureFilter::Linear.filter_modes(),
            (
                wgpu::FilterMode::Linear,
                wgpu::FilterMode::Linear,
                wgpu::MipmapFilterMode::Linear
            )
        );
    }
}
