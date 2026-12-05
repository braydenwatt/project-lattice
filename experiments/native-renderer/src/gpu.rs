use crate::{
    assets::{AssetStats, Assets, Detail},
    lighting::Lighting,
    lod::SpanBatch,
    mesh::{Vertex, ATTRIBUTES},
    stream::{Prepared, Stream},
};
use anyhow::{anyhow, ensure, Context, Result};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use image::{imageops, RgbaImage};
use serde::Serialize;
use std::{collections::HashSet, ops::Range, time::Instant};
use wgpu::util::DeviceExt;

pub const SAMPLES: u32 = 4;
pub const OFFSCREEN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(u8)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Treatment {
    Baseline,
    Clear,
    #[default]
    Amber,
    Blue,
    Neutral,
}

#[derive(Clone, Copy)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub fov: f32,
}

impl Camera {
    pub const fn overview() -> Self {
        Self {
            eye: Vec3::new(444.0, 112.0, -211.0),
            target: Vec3::new(527.0, 78.0, -283.0),
            fov: 55.0,
        }
    }
    pub const fn waterfront() -> Self {
        Self {
            eye: Vec3::new(483.0, 102.0, -316.0),
            target: Vec3::new(537.0, 75.0, -284.0),
            fov: 58.0,
        }
    }
    pub fn tour(self, phase: f32) -> Self {
        // Follow the river east and then return to the starting ridge.
        let t = (1.0 - (std::f32::consts::TAU * phase.clamp(0.0, 1.0)).cos()) * 0.5;
        let offset = Vec3::new(285.0, 20.0, -105.0) * t;
        Self {
            eye: self.eye + offset,
            target: self.target + offset,
            fov: self.fov,
        }
    }

    pub fn orbit(&mut self, yaw: f32, pitch: f32) {
        let offset = self.eye - self.target;
        let distance = offset.length();
        let heading = offset.x.atan2(offset.z) + yaw;
        let elevation = ((offset.y / distance).asin() + pitch).clamp(0.10, 1.35);
        self.eye = self.target
            + distance
                * Vec3::new(
                    heading.sin() * elevation.cos(),
                    elevation.sin(),
                    heading.cos() * elevation.cos(),
                );
    }
    pub fn zoom(&mut self, zoom: f32) {
        let offset = self.eye - self.target;
        self.eye = self.target + offset.normalize() * (offset.length() * zoom).clamp(50.0, 192.0);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    view_proj: [[f32; 4]; 4],
    inverse: [[f32; 4]; 4],
    eye: [f32; 4],
    params: [f32; 4],
    grid: [f32; 4],
    mask: [[u32; 4]; 8],
    light_matrix: [[f32; 4]; 4],
    sun: [f32; 4],
    effects: [f32; 4],
    lod_bounds: [f32; 4],
    lod_config: [f32; 4],
    fade: [[u32; 4]; 64],
}

pub struct ContextGpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub timestamps: bool,
}

impl ContextGpu {
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        layers: u32,
    ) -> Result<Self> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: surface,
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
            })
            .await
            .context("no native wgpu adapter available")?;
        let supported = adapter.limits();
        ensure!(
            layers <= supported.max_texture_array_layers,
            "the adapter supports {} texture layers and this scene uses {layers}",
            supported.max_texture_array_layers
        );
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let limits = wgpu::Limits {
            max_texture_array_layers: layers.max(256),
            max_buffer_size: supported.max_buffer_size,
            ..wgpu::Limits::default()
        };
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("Strata native"),
                    required_limits: limits,
                    required_features: if timestamps {
                        wgpu::Features::TIMESTAMP_QUERY
                    } else {
                        wgpu::Features::empty()
                    },
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                },
                None,
            )
            .await?;
        Ok(Self {
            adapter,
            device,
            queue,
            timestamps,
        })
    }

    pub fn wait(&self) {
        let _ = self.device.poll(wgpu::Maintain::Wait);
    }
}

pub struct Targets {
    _msaa: wgpu::Texture,
    _depth: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    pub size: [u32; 2],
}

impl Targets {
    pub fn new(device: &wgpu::Device, size: [u32; 2], format: wgpu::TextureFormat) -> Self {
        let msaa = target(
            device,
            size,
            format,
            SAMPLES,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
            "4× color",
        );
        let depth = target(
            device,
            size,
            DEPTH,
            SAMPLES,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
            "4× depth",
        );
        let color_view = msaa.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        Self {
            _msaa: msaa,
            _depth: depth,
            color_view,
            depth_view,
            size,
        }
    }
}

pub fn target(
    device: &wgpu::Device,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    samples: u32,
    usage: wgpu::TextureUsages,
    label: &str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

const TILE_SLOTS: usize = 1024;
const LOD_SLOT: usize = TILE_SLOTS - 1;
const DETAIL_BUDGET: u64 = 120 * 1024 * 1024;

struct TileDraw {
    coord: [i32; 2],
    slot: usize,
    min: Vec3,
    max: Vec3,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    format: wgpu::IndexFormat,
    opaque: Range<u32>,
    alpha: Range<u32>,
    fade_start: Option<Instant>,
}

impl TileDraw {
    fn upload(gpu: &ContextGpu, origins: &wgpu::Buffer, detail: Detail, slot: usize) -> Self {
        Self::upload_prepared(gpu, origins, &Prepared::new(detail), slot)
    }

    fn upload_prepared(
        gpu: &ContextGpu,
        origins: &wgpu::Buffer,
        prepared: &Prepared,
        slot: usize,
    ) -> Self {
        let Prepared {
            detail,
            compact,
            index_count,
        } = prepared;
        let origin = Vec3::new(detail.origin[0] as f32, 0.0, detail.origin[1] as f32);
        let vertex = buffer(
            &gpu.device,
            bytemuck::cast_slice(&detail.mesh.vertices),
            wgpu::BufferUsages::VERTEX,
            "resident tile vertices",
        );
        let supports_u16 = compact.is_some();
        let indices = if let Some(compact) = compact {
            buffer(
                &gpu.device,
                bytemuck::cast_slice(compact),
                wgpu::BufferUsages::INDEX,
                "tile u16 indices",
            )
        } else {
            buffer(
                &gpu.device,
                bytemuck::cast_slice(&detail.mesh.indices),
                wgpu::BufferUsages::INDEX,
                "tile u32 indices",
            )
        };
        gpu.queue.write_buffer(
            origins,
            slot as u64 * 16,
            bytemuck::bytes_of(&origin.extend(0.).to_array()),
        );
        Self {
            coord: detail.coord,
            slot,
            min: origin + detail.mesh.min,
            max: origin + detail.mesh.max,
            vertices: vertex,
            indices,
            format: if supports_u16 {
                wgpu::IndexFormat::Uint16
            } else {
                wgpu::IndexFormat::Uint32
            },
            opaque: 0..detail.mesh.opaque_count,
            alpha: detail.mesh.opaque_count..*index_count,
            fade_start: None,
        }
    }
    fn bytes(&self) -> u64 {
        self.vertices.size() + self.indices.size()
    }
    fn bind(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), self.format);
    }
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, range: Range<u32>) {
        pass.draw_indexed(range, 0, self.slot as u32..self.slot as u32 + 1);
    }
}

#[derive(Default, Serialize)]
pub struct StreamingStats {
    pub uploads: u64,
    pub evictions: u64,
    pub peak_bytes: u64,
    pub resident_bytes: u64,
    pub worst_request_to_upload_ms: f64,
    pub worst_worker_ms: f64,
    pub worst_ready_to_upload_ms: f64,
    pub bytes_uploaded: u64,
    pub max_bytes_per_frame: u64,
}

#[derive(Default, Serialize)]
pub struct FrameStats {
    pub visible_tiles: usize,
    pub culled_tiles: usize,
    pub draw_calls: usize,
    pub triangles_submitted: u32,
}

#[derive(Serialize)]
pub struct GpuStats {
    pub asset: AssetStats,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
    pub index_u16_tiles: usize,
    pub material_texture_bytes: u64,
    pub low_texture_bytes: u64,
}

struct AnimatedLayer {
    layer: u32,
    frames: Vec<(Vec<RgbaImage>, u32)>,
    total_ticks: u32,
    current: usize,
}

fn mip_chain(frame: &RgbaImage, size: u32, crisp: bool) -> Vec<RgbaImage> {
    let mut levels = vec![if frame.dimensions() == (size, size) {
        frame.clone()
    } else {
        imageops::resize(frame, size, size, imageops::FilterType::Nearest)
    }];
    while levels.last().unwrap().width() > 1 {
        let parent = levels.last().unwrap();
        let next = parent.width() / 2;
        levels.push(if crisp {
            box_mip(parent)
        } else {
            imageops::resize(parent, next, next, imageops::FilterType::Triangle)
        });
    }
    levels
}

// A 2×2 box in linear light. Coverage weights prevent transparent RGB
// from bleeding into the visible colors of the next mip.
fn box_mip(parent: &RgbaImage) -> RgbaImage {
    let decode = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let encode = |c: f32| {
        let c = if c <= 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (255.0 * c).round() as u8
    };
    let size = parent.width() / 2;
    RgbaImage::from_fn(size, size, |x, y| {
        let mut coverage = 0.0;
        let mut rgb = [0.0; 3];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let pixel = parent.get_pixel(x * 2 + dx, y * 2 + dy);
            let a = f32::from(pixel[3]) / 255.0;
            coverage += a;
            for c in 0..3 {
                rgb[c] += decode(pixel[c]) * a;
            }
        }
        image::Rgba([
            encode(rgb[0] / coverage.max(0.0001)),
            encode(rgb[1] / coverage.max(0.0001)),
            encode(rgb[2] / coverage.max(0.0001)),
            (coverage * 63.75_f32).round() as u8,
        ])
    })
}

pub struct Scene {
    crisp: bool,
    draw_heightfield: bool,
    lighting: Lighting,
    enhanced: bool,
    animate: bool,
    started: Instant,
    animated: Vec<AnimatedLayer>,
    shadow: wgpu::RenderPipeline,
    shadow_target: wgpu::TextureView,
    shadow_group: wgpu::BindGroup,
    shadow_hour: Option<f32>,
    treatment: Treatment,
    view_data: View,
    view_buffer: wgpu::Buffer,
    view_group: wgpu::BindGroup,
    assets_group: wgpu::BindGroup,
    sky: wgpu::RenderPipeline,
    opaque: wgpu::RenderPipeline,
    alpha: wgpu::RenderPipeline,
    low: wgpu::RenderPipeline,
    ocean_backdrop: wgpu::RenderPipeline,
    span_opaque: wgpu::RenderPipeline,
    span_alpha: wgpu::RenderPipeline,
    span_mesh: Option<TileDraw>,
    span_batches: Vec<SpanBatch>,
    relief: std::collections::HashMap<[i32; 2], f32>,
    shoreline: HashSet<[i32; 2]>,
    aware: bool,
    pub voxel_lod_bytes: u64,
    stream: Option<Stream>,
    pub streaming: StreamingStats,
    mip_bias: f32,
    anisotropic: bool,
    low_vertices: wgpu::Buffer,
    low_indices: wgpu::Buffer,
    _detail_origins: wgpu::Buffer,
    _low_origins: wgpu::Buffer,
    block_texture: wgpu::Texture,
    low_texture: wgpu::Texture,
    low_index_count: u32,
    low_tiles: u32,
    tiles: Vec<TileDraw>,
    pub stats: GpuStats,
}

fn buffer(
    device: &wgpu::Device,
    contents: &[u8],
    usage: wgpu::BufferUsages,
    label: &str,
) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents,
        usage,
    })
}

fn texture_array(
    gpu: &ContextGpu,
    size: [u32; 2],
    layers: u32,
    mips: u32,
    label: &str,
) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: layers,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn write_layer(gpu: &ContextGpu, texture: &wgpu::Texture, layer: u32, mip: u32, image: &RgbaImage) {
    let [width, height] = [image.width(), image.height()];
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: mip,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            aspect: wgpu::TextureAspect::All,
        },
        image.as_raw(),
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
}

fn texture_layout(binding: u32, stages: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        count: None,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
    }
}

fn storage_layout(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        count: None,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
    }
}

const LOW_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x2];

fn low_grid(size: [i32; 2]) -> (Vec<[f32; 2]>, Vec<u16>) {
    const STEPS: u16 = 50;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for z in 0..=STEPS {
        for x in 0..=STEPS {
            vertices.push([
                0.5 + x as f32 * (size[0] + 1) as f32 / STEPS as f32,
                0.5 + z as f32 * (size[1] + 1) as f32 / STEPS as f32,
            ]);
        }
    }
    for z in 0..STEPS {
        for x in 0..STEPS {
            let a = x + z * (STEPS + 1);
            let b = a + STEPS + 1;
            indices.extend([a, b, a + 1, b, b + 1, a + 1]);
        }
    }
    (vertices, indices)
}

impl Scene {
    pub fn new(gpu: &ContextGpu, assets: Assets, format: wgpu::TextureFormat) -> Result<Self> {
        let device = &gpu.device;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nearest pixel, linear mip"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let anisotropic = std::env::var("STRATA_ANISO").as_deref() != Ok("off")
            && gpu
                .adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING);
        let grazing_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("block texels at grazing angles"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: if anisotropic { 4 } else { 1 },
            ..Default::default()
        });
        let size = assets
            .textures
            .iter()
            .map(|t| t.image.width().max(t.image.height()))
            .max()
            .context("missing textures")?
            .next_power_of_two();
        let mips = size.ilog2() + 1;
        let block_texture = texture_array(
            gpu,
            [size, size],
            assets.textures.len() as u32,
            mips,
            "local block texture array",
        );
        let lighting = Lighting::from_env();
        let crisp = std::env::var("STRATA_TEXTURES").as_deref() != Ok("v01");
        let mut material_flags = Vec::new();
        let mut animated = Vec::new();
        let mut block_bytes = 0;
        for (layer, frame) in assets.textures.into_iter().enumerate() {
            material_flags.push(u32::from(frame.water));
            let first = mip_chain(&frame.image, size, crisp);
            for (mip, image) in first.iter().enumerate() {
                write_layer(gpu, &block_texture, layer as u32, mip as u32, image);
                block_bytes += image.as_raw().len() as u64;
            }
            if lighting.animate && frame.animation.len() > 1 {
                let frames: Vec<_> = frame
                    .animation
                    .iter()
                    .map(|(image, ticks)| (mip_chain(image, size, crisp), *ticks))
                    .collect();
                animated.push(AnimatedLayer {
                    layer: layer as u32,
                    total_ticks: frames.iter().map(|(_, ticks)| ticks).sum(),
                    frames,
                    current: 0,
                });
            }
        }
        let material_flags = buffer(
            device,
            bytemuck::cast_slice(&material_flags),
            wgpu::BufferUsages::STORAGE,
            "Material classes",
        );
        let low_tiles = assets.low.len() as u32;
        let low_texture = texture_array(
            gpu,
            [501, 1002],
            low_tiles,
            1,
            "local terrain height and color",
        );
        let mut low_origins = Vec::new();
        for (layer, tile) in assets.low.into_iter().enumerate() {
            low_origins.push([tile.origin[0] as f32, 0.0, tile.origin[1] as f32, 0.0]);
            write_layer(gpu, &low_texture, layer as u32, 0, &tile.texture);
        }

        let detail_origins = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("resident tile origins"),
            size: (TILE_SLOTS * 16) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut tiles = Vec::new();
        let mut resident_bytes = 0;
        let aware = assets.lod.as_ref().is_some_and(|lod| lod.step == 2.);
        let stream = assets.stream.map(Stream::new);
        for detail in assets.detail {
            if detail.mesh.indices.is_empty() {
                continue;
            }
            let budget = detail.mesh.vertices.len() as u64 * std::mem::size_of::<Vertex>() as u64
                + detail.mesh.indices.len() as u64 * 4;
            if tiles.len() == LOD_SLOT
                || (stream.is_some() && resident_bytes + budget > DETAIL_BUDGET)
            {
                break;
            }
            let tile = TileDraw::upload(gpu, &detail_origins, detail, tiles.len());
            resident_bytes += tile.bytes();
            tiles.push(tile);
        }
        let vertex_bytes = tiles.iter().map(|t| t.vertices.size()).sum();
        let index_size = tiles.iter().map(|t| t.indices.size()).sum();
        let index_u16_tiles = tiles
            .iter()
            .filter(|t| t.format == wgpu::IndexFormat::Uint16)
            .count();
        let low_origins = buffer(
            device,
            bytemuck::cast_slice(&low_origins),
            wgpu::BufferUsages::STORAGE,
            "backdrop tile origins",
        );
        let (lp, li) = low_grid(assets.low_size);
        let low_vertices = buffer(
            device,
            bytemuck::cast_slice(&lp),
            wgpu::BufferUsages::VERTEX,
            "shared low-detail grid",
        );
        let low_indices = buffer(
            device,
            bytemuck::cast_slice(&li),
            wgpu::BufferUsages::INDEX,
            "shared low-detail indices",
        );

        let mut span_mesh = None;
        let mut span_batches = Vec::new();
        let mut relief = std::collections::HashMap::new();
        let mut shoreline = HashSet::new();
        let mut lod_bounds = [0.; 4];
        let mut lod_config = [0.; 4];
        let mut surface = None;
        let coverage = if let Some(lod) = assets.lod {
            lod_bounds = lod.bounds;
            lod_config[0] = lod.step;
            lod_config[3] = match std::env::var("STRATA_LOD_VIEW").as_deref() {
                Ok("geometry") => 1.,
                Ok("material") => 2.,
                _ => 0.,
            };
            span_mesh = Some(TileDraw::upload(gpu, &detail_origins, lod.detail, LOD_SLOT));
            span_batches = lod.batches;
            relief = lod.relief;
            shoreline = lod.shoreline;
            surface = lod.surfaces;
            let mut data = lod.coverage;
            data.extend(lod.palette);
            data
        } else {
            vec![0]
        };
        let surface_size = surface.as_ref().map_or([1, 1, 1], |value| value.size);
        lod_config[2] = if surface.is_some() { 1. } else { 0. };
        let surface_extent = wgpu::Extent3d {
            width: surface_size[0],
            height: surface_size[1],
            depth_or_array_layers: surface_size[2],
        };
        let surface_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("saved block-resolution material planes"),
            size: surface_extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        if let Some(surface) = &surface {
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &surface_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &surface.bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(surface_size[0]),
                    rows_per_image: Some(surface_size[1]),
                },
                surface_extent,
            );
        }
        let surface_view = surface_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let span_coverage = buffer(
            device,
            bytemuck::cast_slice(&coverage),
            wgpu::BufferUsages::STORAGE,
            "saved span coverage",
        );
        let voxel_lod_bytes = span_mesh.as_ref().map_or(0, TileDraw::bytes)
            + surface.as_ref().map_or(0, |s| s.bytes.len() as u64);
        let view_data = View {
            grid: assets.detail_grid_origin,
            lod_bounds,
            lod_config,
            mask: assets.mask,
            ..View::zeroed()
        };
        let view_buffer = buffer(
            device,
            bytemuck::bytes_of(&view_data),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            "camera and detail mask",
        );
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                count: None,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            }],
        });
        let view_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera"),
            layout: &view_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_buffer.as_entire_binding(),
            }],
        });
        let assets_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tile resources"),
            entries: &[
                texture_layout(0, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    count: None,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                },
                storage_layout(2),
                texture_layout(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
                storage_layout(4),
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ..storage_layout(5)
                },
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ..storage_layout(6)
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    count: None,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    count: None,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                },
            ],
        });
        let array_desc = wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        };
        let block_view = block_texture.create_view(&array_desc);
        let low_view = low_texture.create_view(&array_desc);
        let assets_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile resources"),
            layout: &assets_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&block_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: detail_origins.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&low_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: low_origins.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: material_flags.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: span_coverage.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(&grazing_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&surface_view),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("native sky, tiles and fog"),
            source: wgpu::ShaderSource::Wgsl(include_str!("world.wgsl").into()),
        });
        let shadow_map = target(
            device,
            [lighting.shadow_size; 2],
            DEPTH,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            "Sun depth",
        );
        let shadow_target = shadow_map.create_view(&Default::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Sample sun depth"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    count: None,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    count: None,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                },
            ],
        });
        let shadow_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Read sun depth"),
            layout: &shadow_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&shadow_target),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world pipeline layout"),
            bind_group_layouts: &[&view_layout, &assets_layout, &shadow_layout],
            push_constant_ranges: &[],
        });
        let detail_layout = [wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBUTES,
        }];
        let depth_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Shadow caster layout"),
            bind_group_layouts: &[&view_layout, &assets_layout],
            push_constant_ranges: &[],
        });
        let shadow = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Directional sunlight depth"),
            layout: Some(&depth_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("shadow_vertex"),
                compilation_options: Default::default(),
                buffers: &detail_layout,
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("shadow_fragment"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 1.5,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let low_layout = [wgpu::VertexBufferLayout {
            array_stride: 8,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &LOW_ATTRS,
        }];
        let make =
            |label, vertex, fragment, buffers: &[wgpu::VertexBufferLayout<'_>], blend, sky| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vertex),
                        compilation_options: Default::default(),
                        buffers,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fragment),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState {
                        cull_mode: if sky { None } else { Some(wgpu::Face::Back) },
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH,
                        depth_write_enabled: !sky,
                        depth_compare: if sky {
                            wgpu::CompareFunction::Always
                        } else {
                            wgpu::CompareFunction::LessEqual
                        },
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: SAMPLES,
                        ..Default::default()
                    },
                    multiview: None,
                    cache: None,
                })
            };
        let sky = make("sky", "sky_vertex", "sky_fragment", &[], None, true);
        let low = make(
            "low detail",
            "low_vertex",
            "low_fragment",
            &low_layout,
            None,
            false,
        );
        let ocean_backdrop = make(
            "Ocean over uncovered seabed",
            "ocean_backdrop_vertex",
            "ocean_backdrop_fragment",
            &[],
            None,
            true,
        );
        let opaque = make(
            "opaque and cutout",
            "detail_vertex",
            "detail_fragment",
            &detail_layout,
            None,
            false,
        );
        let alpha = make(
            "translucent water and glass",
            "detail_vertex",
            "detail_fragment",
            &detail_layout,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            false,
        );

        let span_opaque = make(
            "saved spans opaque",
            "detail_vertex",
            "span_fragment",
            &detail_layout,
            None,
            false,
        );
        let span_alpha = make(
            "saved spans transparent",
            "detail_vertex",
            "span_fragment",
            &detail_layout,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            false,
        );
        Ok(Self {
            treatment: Treatment::Baseline,
            crisp,
            draw_heightfield: std::env::var("STRATA_HEIGHTFIELD").as_deref() != Ok("off"),
            lighting,
            enhanced: std::env::var("STRATA_LIGHTING").as_deref() != Ok("legacy"),
            animate: true,
            started: Instant::now(),
            animated,
            shadow,
            shadow_group,
            shadow_target,
            shadow_hour: None,
            view_data,
            view_buffer,
            view_group,
            assets_group,
            sky,
            opaque,
            alpha,
            low,
            ocean_backdrop,
            span_opaque,
            span_alpha,
            span_mesh,
            span_batches,
            relief,
            shoreline,
            aware,
            voxel_lod_bytes,
            stream,
            anisotropic,
            streaming: StreamingStats {
                resident_bytes,
                peak_bytes: resident_bytes,
                ..Default::default()
            },
            mip_bias: std::env::var("STRATA_MIP_BIAS")
                .ok()
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|bias| (-0.55..=0.0).contains(bias))
                .unwrap_or(-0.25),
            low_vertices,
            low_indices,
            _detail_origins: detail_origins,
            _low_origins: low_origins,
            block_texture,
            low_texture,
            low_index_count: li.len() as u32,
            low_tiles,
            tiles,
            stats: GpuStats {
                asset: assets.stats,
                vertex_bytes,
                index_bytes: index_size,
                index_u16_tiles,
                material_texture_bytes: block_bytes,
                low_texture_bytes: 501 * 1002 * 4 * low_tiles as u64,
            },
        })
    }

    pub fn set_treatment(&mut self, treatment: Treatment) {
        self.treatment = treatment;
    }

    pub fn has_pending_tiles(&self) -> bool {
        self.stream.as_ref().is_some_and(|stream| {
            !stream.pending.is_empty() || self.tiles.iter().any(|tile| tile.fade_start.is_some())
        })
    }

    pub fn set_animate(&mut self, animate: bool) {
        self.animate = animate;
    }

    fn animate_materials(&mut self, gpu: &ContextGpu, elapsed: f32) {
        let clock = (elapsed * 20.0) as u32;
        for layer in &mut self.animated {
            let mut tick = clock % layer.total_ticks;
            let mut frame = 0;
            while tick >= layer.frames[frame].1 {
                tick -= layer.frames[frame].1;
                frame += 1;
            }
            if frame != layer.current {
                for (mip, texture) in layer.frames[frame].0.iter().enumerate() {
                    write_layer(gpu, &self.block_texture, layer.layer, mip as u32, texture);
                }
                layer.current = frame;
            }
        }
    }

    fn encode_shadows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        matrix: Mat4,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let planes = frustum(matrix);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Cached sunlight depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_target,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timestamps,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.shadow);
        pass.set_bind_group(0, &self.view_group, &[]);
        pass.set_bind_group(1, &self.assets_group, &[]);
        for tile in &self.tiles {
            if !tile.opaque.is_empty() && visible_aabb(&planes, tile.min, tile.max) {
                tile.bind(&mut pass);
                tile.draw(&mut pass, tile.opaque.clone());
            }
        }
    }

    fn update_residency(&mut self, gpu: &ContextGpu, camera: Camera) {
        let Some(stream) = &mut self.stream else {
            return;
        };
        let now = Instant::now();
        let center = [
            (camera.target.x - 2.).div_euclid(32.) as i32,
            (camera.target.z - 2.).div_euclid(32.) as i32,
        ];
        let center_changed = stream.center != Some(center);
        if center_changed {
            stream.center = Some(center);
            stream.deferred.clear();
        }
        let aware = self.aware;
        let reach = if aware { 9 } else { 7 };
        let offset = stream
            .camera_target
            .replace(camera.target)
            .map_or(Vec3::ZERO, |old| camera.target - old);
        stream.camera_step = stream.camera_step.lerp(offset.clamp_length_max(18.), 0.28);
        let lead = (stream.camera_step * 8.).clamp_length_max(72.);
        let forward = (camera.target - camera.eye).normalize_or_zero();
        let distance = |coord: [i32; 2]| {
            (coord[0] - center[0])
                .abs()
                .max((coord[1] - center[1]).abs())
        };
        let relief = &self.relief;
        let shoreline = &self.shoreline;
        let tile_point = |coord: [i32; 2]| {
            Vec3::new(
                (coord[0] * 32 + 18) as f32,
                85.,
                (coord[1] * 32 + 18) as f32,
            )
        };
        let in_cone = |offset: Vec3, depth: f32| depth > 1. && depth > offset.length() * 0.64;
        let score = |coord: [i32; 2]| {
            let rank = distance(coord) as f32;
            if !aware || rank <= 3. {
                return rank;
            }
            let offset = tile_point(coord) - camera.eye;
            let depth = offset.dot(forward);
            if in_cone(offset, depth) {
                let error =
                    (relief.get(&coord).copied().unwrap_or(0.) * 600. / depth.max(32.)).min(90.);
                let shore = if shoreline.contains(&coord) { 0.9 } else { 0. };
                (rank - error * 0.036 - shore).max(3.25)
            } else {
                rank + 1.5
            }
        };
        let prefetch = |coord: [i32; 2]| {
            let offset = tile_point(coord) - camera.eye;
            let future = offset - lead;
            if distance(coord) <= 3 || !in_cone(future, future.dot(forward)) {
                return 0.;
            }
            (offset.length() - future.length()).clamp(0., 72.) / 64.
        };
        let eviction_margin = if aware { 1.75 } else { 0. };

        let mut changed = center_changed;
        if center_changed {
            self.tiles.retain(|tile| {
                let keep = distance(tile.coord) <= reach + 2;
                if !keep {
                    self.streaming.resident_bytes -= tile.bytes();
                    self.streaming.evictions += 1;
                    changed = true;
                }
                keep
            });
        }
        let upload_limit = if aware { 2 } else { 1 };
        let byte_limit = 960 * 1024;
        let mut uploaded = 0;
        for _ in 0..upload_limit {
            if stream.ready.is_none() {
                stream.ready = stream.completed.try_recv().ok();
            }
            let Some(ready) = stream.ready.as_ref() else {
                break;
            };
            let cost = ready.detail.as_ref().map_or(0, |tile| tile.bytes());
            if uploaded > 0 && uploaded + cost > byte_limit {
                break;
            }
            let ready = stream.ready.take().unwrap();
            let coord = ready.coord;
            stream.pending.remove(&coord);
            let Some(detail) = ready.detail else {
                stream.missing.insert(coord);
                continue;
            };
            if distance(coord) > reach || cost > DETAIL_BUDGET {
                continue;
            }
            let rank = score(coord);
            if self.streaming.resident_bytes + cost > DETAIL_BUDGET {
                let mut eligible: Vec<_> = self
                    .tiles
                    .iter()
                    .filter_map(|tile| {
                        let old = score(tile.coord);
                        (old > rank + eviction_margin).then_some((old, tile.coord, tile.bytes()))
                    })
                    .collect();
                eligible.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                let mut reclaimed = 0;
                let mut evict = HashSet::new();
                for (_, key, bytes) in eligible {
                    evict.insert(key);
                    reclaimed += bytes;
                    if self.streaming.resident_bytes + cost - reclaimed <= DETAIL_BUDGET {
                        break;
                    }
                }
                if self.streaming.resident_bytes + cost - reclaimed > DETAIL_BUDGET {
                    stream.deferred.insert(coord);
                    continue;
                }
                self.tiles.retain(|tile| !evict.contains(&tile.coord));
                self.streaming.resident_bytes -= reclaimed;
                self.streaming.evictions += evict.len() as u64;
            }
            if let Some(slot) =
                (0..LOD_SLOT).find(|&i| !self.tiles.iter().any(|tile| tile.slot == i))
            {
                let mut tile = TileDraw::upload_prepared(gpu, &self._detail_origins, &detail, slot);
                tile.fade_start = aware.then_some(now);
                uploaded += tile.bytes();
                self.streaming.resident_bytes += tile.bytes();
                self.streaming.peak_bytes =
                    self.streaming.peak_bytes.max(self.streaming.resident_bytes);
                self.streaming.uploads += 1;
                self.streaming.worst_request_to_upload_ms = self
                    .streaming
                    .worst_request_to_upload_ms
                    .max(ready.queued.elapsed().as_secs_f64() * 1000.);
                self.streaming.worst_worker_ms = self
                    .streaming
                    .worst_worker_ms
                    .max(ready.decoded.duration_since(ready.queued).as_secs_f64() * 1000.);
                self.streaming.worst_ready_to_upload_ms = self
                    .streaming
                    .worst_ready_to_upload_ms
                    .max(ready.decoded.elapsed().as_secs_f64() * 1000.);
                self.tiles.push(tile);
                changed = true;
            }
        }
        self.streaming.bytes_uploaded += uploaded;
        self.streaming.max_bytes_per_frame = self.streaming.max_bytes_per_frame.max(uploaded);

        let queue_limit = if aware { 2 } else { 8 };
        if stream.pending.len() < queue_limit {
            let resident: HashSet<_> = self.tiles.iter().map(|tile| tile.coord).collect();
            let full = self.streaming.resident_bytes + 2 * 1024 * 1024 >= DETAIL_BUDGET;
            let farthest = resident
                .iter()
                .map(|&coord| score(coord))
                .fold(0., f32::max);
            let mut wanted = Vec::new();
            for z in -reach..=reach {
                for x in -reach..=reach {
                    let coord = [center[0] + x, center[1] + z];
                    if stream.pending.contains(&coord)
                        || stream.missing.contains(&coord)
                        || stream.deferred.contains(&coord)
                        || resident.contains(&coord)
                    {
                        continue;
                    }
                    let rank = score(coord);
                    if full && rank + eviction_margin >= farthest {
                        continue;
                    }
                    let ahead = (x as f32 * forward.x + z as f32 * forward.z).max(0.);
                    wanted.push((
                        if aware {
                            rank - prefetch(coord)
                        } else {
                            (x * x + z * z) as f32 - 2.4 * ahead
                        },
                        coord,
                    ));
                }
            }
            wanted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            for (_, coord) in wanted.into_iter().take(queue_limit - stream.pending.len()) {
                if !stream.request(coord) {
                    break;
                }
            }
        }

        let base = [center[0] - 16, center[1] - 16];
        if changed {
            self.view_data.grid = [
                (base[0] * 32 + 2) as f32,
                (base[1] * 32 + 2) as f32,
                32.,
                32.,
            ];
            self.view_data.mask = [[0; 4]; 8];
        }
        if aware {
            self.view_data.fade = [[0; 4]; 64];
        }
        for tile in &mut self.tiles {
            let x = (tile.coord[0] - base[0]) as usize;
            let z = (tile.coord[1] - base[1]) as usize;
            if x >= 32 || z >= 32 {
                continue;
            }
            if changed {
                self.view_data.mask[z / 4][z % 4] |= 1 << x;
            }
            if aware {
                let fade = tile.fade_start.map_or(255, |start| {
                    (now.saturating_duration_since(start).as_secs_f32() * (255. / 0.16)).min(255.)
                        as u32
                });
                if fade == 255 {
                    tile.fade_start = None;
                }
                self.view_data.fade[z * 2 + x / 16][x % 16 / 4] |= fade << ((x % 4) * 8);
            }
        }
    }

    pub fn encode(
        &mut self,
        gpu: &ContextGpu,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        targets: &Targets,
        camera: Camera,
        mut timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
        cull: bool,
    ) -> FrameStats {
        self.update_residency(gpu, camera);
        let aspect = targets.size[0] as f32 / targets.size[1] as f32;
        let view = Mat4::look_at_rh(camera.eye, camera.target, Vec3::Y);
        let proj = Mat4::perspective_rh(camera.fov.to_radians(), aspect, 0.09, 515.0);
        let matrix = proj * view;
        self.view_data.view_proj = matrix.to_cols_array_2d();
        self.view_data.inverse = matrix.inverse().to_cols_array_2d();
        self.view_data.eye = camera.eye.extend(1.0).to_array();
        self.view_data.params = [
            camera.eye.distance(camera.target),
            view.y_axis.z,
            self.treatment as u8 as f32,
            if self.crisp { self.mip_bias } else { 0.0 },
        ];
        let active =
            !matches!(self.treatment, Treatment::Baseline | Treatment::Neutral) && self.enhanced;
        let elapsed = if self.animate && self.lighting.animate && active {
            self.started.elapsed().as_secs_f32()
        } else {
            0.0
        };
        if active {
            self.animate_materials(gpu, elapsed);
        }
        let (hour, sun, energy) = self.lighting.sun(self.treatment);
        let light_matrix = Lighting::shadow_matrix(sun);
        self.view_data.light_matrix = light_matrix.to_cols_array_2d();
        self.view_data.sun = sun.extend(energy).to_array();
        self.view_data.lod_config[1] = if self.anisotropic { 1.0 } else { 0.0 };
        self.view_data.eye[3] = u32::from(self.aware && self.stream.is_some()) as f32;
        self.view_data.effects = [
            self.lighting.shadow_size as f32,
            u32::from(self.lighting.water) as f32,
            elapsed,
            if active && self.lighting.clouds {
                2.0
            } else {
                u32::from(active) as f32
            },
        ];
        gpu.queue
            .write_buffer(&self.view_buffer, 0, bytemuck::bytes_of(&self.view_data));

        if active
            && energy > 0.001
            && self.lighting.shadow_size > 1
            && (self.shadow_hour != Some(hour) || self.lighting.redraw_shadows)
        {
            let depth_timestamp = if self.lighting.redraw_shadows {
                timestamps
                    .as_mut()
                    .map(|stamps| wgpu::RenderPassTimestampWrites {
                        query_set: stamps.query_set,
                        beginning_of_pass_write_index: stamps.beginning_of_pass_write_index.take(),
                        end_of_pass_write_index: None,
                    })
            } else {
                None
            };
            self.encode_shadows(encoder, light_matrix, depth_timestamp);
            self.shadow_hour = Some(hour);
        }

        let planes = frustum(matrix);
        let visible: Vec<_> = self
            .tiles
            .iter()
            .enumerate()
            .filter(|(_, tile)| !cull || visible_aabb(&planes, tile.min, tile.max))
            .collect();
        let mut stats = FrameStats {
            visible_tiles: visible.len(),
            culled_tiles: self.tiles.len() - visible.len(),
            ..Default::default()
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Strata world (sky, LOD, detail)"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.color_view,
                resolve_target: Some(target_view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timestamps,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.view_group, &[]);
        pass.set_bind_group(1, &self.assets_group, &[]);
        pass.set_bind_group(2, &self.shadow_group, &[]);
        pass.set_pipeline(&self.sky);
        pass.draw(0..3, 0..1);
        stats.draw_calls = 1;
        stats.triangles_submitted = 1;
        if self.draw_heightfield {
            pass.set_pipeline(&self.ocean_backdrop);
            pass.draw(0..6, 0..self.low_tiles);
            stats.draw_calls += 1;
            stats.triangles_submitted += self.low_tiles * 2;
            pass.set_pipeline(&self.low);
            pass.set_vertex_buffer(0, self.low_vertices.slice(..));
            pass.set_index_buffer(self.low_indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..self.low_index_count, 0, 0..self.low_tiles);
            stats.draw_calls += 1;
            stats.triangles_submitted += self.low_index_count / 3 * self.low_tiles;
        }

        pass.set_pipeline(&self.opaque);
        let draw = |pass: &mut wgpu::RenderPass<'_>,
                    stats: &mut FrameStats,
                    tile: &TileDraw,
                    range: &Range<u32>| {
            if range.is_empty() {
                return;
            }
            tile.bind(pass);
            tile.draw(pass, range.clone());
            stats.draw_calls += 1;
            stats.triangles_submitted += (range.end - range.start) / 3;
        };
        // On the aligned hybrid grid, a fully installed exact tile owns the whole batch.
        let exact: HashSet<_> = if self.aware {
            self.tiles
                .iter()
                .filter(|tile| tile.fade_start.is_none())
                .map(|tile| tile.coord)
                .collect()
        } else {
            HashSet::new()
        };
        let span_visible = |batch: &SpanBatch| {
            !exact.contains(&batch.coord) && (!cull || visible_aabb(&planes, batch.min, batch.max))
        };
        let batches: Vec<_> = self
            .span_batches
            .iter()
            .filter(|batch| span_visible(batch))
            .collect();
        let draw_spans = |pass: &mut wgpu::RenderPass<'_>, stats: &mut FrameStats, alpha| {
            if let Some(span) = &self.span_mesh {
                span.bind(pass);
                let mut run = 0..0;
                let flush =
                    |pass: &mut wgpu::RenderPass<'_>, stats: &mut FrameStats, run: &Range<u32>| {
                        if !run.is_empty() {
                            span.draw(pass, run.clone());
                            stats.draw_calls += 1;
                            stats.triangles_submitted += (run.end - run.start) / 3;
                        }
                    };
                for batch in &batches {
                    let range = if alpha { &batch.alpha } else { &batch.opaque };
                    if range.is_empty() {
                        continue;
                    }
                    if range.start == run.end {
                        run.end = range.end;
                    } else {
                        flush(pass, stats, &run);
                        run = range.clone();
                    }
                }
                flush(pass, stats, &run);
            }
        };
        if self.span_mesh.is_some() {
            pass.set_pipeline(&self.span_opaque);
            draw_spans(&mut pass, &mut stats, false);
            pass.set_pipeline(&self.opaque);
        }
        for &(_, tile) in &visible {
            draw(&mut pass, &mut stats, tile, &tile.opaque);
        }

        let mut blended = visible;
        let dist = |tile: &TileDraw| (0.5 * (tile.min + tile.max)).distance_squared(camera.eye);
        blended.sort_by(|(_, a), (_, b)| dist(b).total_cmp(&dist(a)));
        if self.span_mesh.is_some() {
            pass.set_pipeline(&self.span_alpha);
            draw_spans(&mut pass, &mut stats, true);
        }
        pass.set_pipeline(&self.alpha);
        for (_, tile) in blended {
            draw(&mut pass, &mut stats, tile, &tile.alpha);
        }
        stats
    }

    pub fn release(self) {
        self.low_vertices.destroy();
        self.low_indices.destroy();
        self._detail_origins.destroy();
        self._low_origins.destroy();
        self.view_buffer.destroy();
        self.block_texture.destroy();
        self.low_texture.destroy();
    }
}

fn frustum(matrix: Mat4) -> [Vec4; 6] {
    let row = |i| {
        Vec4::new(
            matrix.x_axis[i],
            matrix.y_axis[i],
            matrix.z_axis[i],
            matrix.w_axis[i],
        )
    };
    let w = row(3);
    [
        w + row(0),
        w - row(0),
        w + row(1),
        w - row(1),
        row(2),
        w - row(2),
    ]
}

fn visible_aabb(planes: &[Vec4; 6], min: Vec3, max: Vec3) -> bool {
    planes.iter().all(|plane| {
        let normal = plane.truncate();
        let far = Vec3::select(normal.cmpge(Vec3::ZERO), max, min);
        normal.dot(far) + plane.w >= 0.0
    })
}

pub fn read_buffer(gpu: &ContextGpu, buffer: &wgpu::Buffer) -> Result<Vec<u8>> {
    let map = buffer.slice(..);
    let (send, receive) = std::sync::mpsc::channel();
    map.map_async(wgpu::MapMode::Read, move |result| {
        let _ = send.send(result);
    });
    gpu.wait();
    receive
        .recv()
        .map_err(|_| anyhow!("GPU readback callback was dropped"))??;
    let data = map.get_mapped_range().to_vec();
    buffer.unmap();
    Ok(data)
}

pub fn snapshot(gpu: &ContextGpu, target: &wgpu::Texture, size: [u32; 2]) -> Result<RgbaImage> {
    let row = size[0] * 4;
    let pitch = row.div_ceil(256) * 256;
    let bytes = u64::from(pitch) * u64::from(size[1]);
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("PNG readback"),
        size: bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    commands.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: Some(size[1]),
            },
        },
        wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([commands.finish()]);
    let pixels: Vec<_> = read_buffer(gpu, &staging)?
        .chunks_exact(pitch as usize)
        .flat_map(|slice| slice[..row as usize].iter().copied())
        .collect();
    RgbaImage::from_raw(size[0], size[1], pixels).context("invalid GPU readback size")
}

#[cfg(test)]
mod mip_tests {
    use super::*;

    #[test]
    fn mip_uses_linear_light_and_ignores_transparent_rgb() {
        let mut tile = RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 0]));
        tile.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
        tile.put_pixel(1, 0, image::Rgba([0, 0, 0, 255]));
        assert_eq!(box_mip(&tile).get_pixel(0, 0).0, [188, 188, 188, 128]);
    }
}
