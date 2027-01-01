// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    sprite_atlas::{SpriteAtlas, SpriteId},
    transform::Transform,
    viewport::Viewport,
};
use bytemuck::{offset_of, Pod, Zeroable};
use std::sync::Arc;
use async_channel::{Receiver, Sender};
use wesl::include_wesl;
use winit::window::Window;

struct DynGpuBuffer<T: Pod> {
    size: u64,
    capacity: u64,
    buffer: Option<wgpu::Buffer>,
    usages: wgpu::BufferUsages,

    _marker: std::marker::PhantomData<T>
}

impl<T: Pod> DynGpuBuffer<T> {
    fn new(usages: wgpu::BufferUsages) -> Self {
        Self {
            size: 0,
            capacity: 0,
            buffer: None,
            usages,

            _marker: std::marker::PhantomData
        }
    }
    
    pub fn grow(&mut self, device: &wgpu::Device, min_capacity: u64) {
        if min_capacity <= self.capacity { return; }

        let el_size = size_of::<T>() as u64;

        // Double the instance count capacity, or use min_capacity (with a sensible default minimum like 64)
        let new_capacity = std::cmp::max(
            min_capacity,
            std::cmp::max(self.capacity * 2, 64),
        );

        let new_size = new_capacity * el_size;

        self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(format!("dyn buffer of {}", std::any::type_name::<T>()).as_str()),
            size: new_size,
            usage: self.usages,
            mapped_at_creation: false,
        }));

        self.capacity = new_capacity;
    }

    pub fn write_elements(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        start_pos: u64,
        elements: &[T],
    ) -> anyhow::Result<()> {
        if elements.len() == 0 {
            return Ok(());
        }

        let required_capacity: u64 = start_pos + elements.len() as u64;

        if required_capacity >= self.capacity {
            self.grow(device, required_capacity);
        }

        let Some(buffer) = &self.buffer else {
            anyhow::bail!("failed to create buffer");
        };

        self.size = std::cmp::max(required_capacity, self.size);

        let el_size = size_of::<T>() as u64;

        queue.write_buffer_with(
                buffer,
                el_size * start_pos,
                std::num::NonZero::new(el_size * elements.len() as u64)
                    .ok_or(anyhow::anyhow!("element must not be zero size"))?,
            )
            .ok_or(anyhow::anyhow!("failed to write buffer"))?
            .copy_from_slice(bytemuck::cast_slice(elements));

        Ok(())
    }

    pub fn buffer(&self) -> Option<&wgpu::Buffer> {
        self.buffer.as_ref()
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn resize(&mut self, device: &wgpu::Device, new_size: u64) {
        self.grow(device, new_size);
        self.size = new_size;
    }

    pub fn capacity(&self) -> u64 {
        self.capacity
    }
}

enum BufferReadbackState {
    Available,
    Mapping,
    Ready
}

struct BufferReadbackManager {
    staging_buffers: [(BufferReadbackState, wgpu::Buffer); Self::NUM_STAGING_BUFFERS],
    size: u64,

    tx: Sender<(usize, anyhow::Result<()>)>,
    rx: Receiver<(usize, anyhow::Result<()>)>,
}

impl BufferReadbackManager {
    const NUM_STAGING_BUFFERS: usize = 3;

    pub fn new(device: &wgpu::Device, size: u64) -> Self {
        let staging_buffers = std::array::from_fn(|_| {
            (BufferReadbackState::Available, device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback staging buffer"),
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false
            }))
        });

        let (tx, rx) = async_channel::bounded(Self::NUM_STAGING_BUFFERS);

        Self {
            staging_buffers,
            size,
            tx, rx
        }
    }

    pub fn resize(&mut self, new_size: u64) {
        self.size = new_size;
    }

    pub fn read<T: Pod>(&mut self, dst: &mut [T]) -> bool {
        while let Ok((index, result)) = self.rx.try_recv() {
            match result {
                Ok(()) => {
                    self.staging_buffers[index].0 = BufferReadbackState::Ready;
                }
                Err(err) => {
                    log::error!("Buffer readback failed: {err}");
                    self.staging_buffers[index].0 = BufferReadbackState::Available;
                }
            }
        }

        let Some(slot) = self.staging_buffers.iter_mut()
            .find(|slot| matches!(slot.0, BufferReadbackState::Ready))
        else {
            log::warn!("no ready buffer");
            return false;
        };

        if dst.len() * size_of::<T>() > self.size as usize {
            slot.0 = BufferReadbackState::Available;
            log::warn!("requested too much data");
            return false;
        }
        if slot.1.size() < self.size {
            log::warn!("buffer size stale");
            slot.0 = BufferReadbackState::Available;
            return false;
        }

        let success = if let Ok(view) = slot.1.get_mapped_range(..(dst.len() * size_of::<T>()) as u64) {
            let size_t = size_of::<T>();
            (0..dst.len()).all(|i| {
                if let Ok(t) = bytemuck::try_pod_read_unaligned::<T>(&view[i*size_t..(i+1)*size_t]) {
                    dst[i] = t;
                    true
                } else {
                    log::warn!("bytemuck conversion failed");
                    false
                }
            })
        } else {
            log::warn!("get mapped range failed");
            false
        };

        slot.1.unmap();
        slot.0 = BufferReadbackState::Available;

        success
    }

    pub fn read_from_buffer(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, buffer: &wgpu::Buffer) -> anyhow::Result<()> {
        let Some((index, slot)) = self.staging_buffers.iter_mut()
            .enumerate()
            .find(|(_, slot)| matches!(slot.0, BufferReadbackState::Available))
        else {
            log::warn!("no available buffer");
            return Ok(());
        };

        if slot.1.size() < self.size {
            slot.1 = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback staging buffer"),
                size: self.size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false

            });
        }

        anyhow::ensure!(
            self.size >= buffer.size(),
            format!("source buffer too large, ({}, max {})", buffer.size(), self.size)
        );

        anyhow::ensure!(
            buffer.size() % wgpu::COPY_BUFFER_ALIGNMENT == 0,
            "size must be a multiple of wgpu::COPY_BUFFER_ALIGNMENT"
        );

        let size = buffer.size();

        encoder.copy_buffer_to_buffer(buffer, 0, &slot.1, 0, Some(size));

        let tx = self.tx.clone();

        encoder.map_buffer_on_submit(&slot.1, wgpu::MapMode::Read, ..size, move |result| {
            if let Err(e) = tx.try_send((index, result.map_err(anyhow::Error::from))) {
                log::error!("failed to send mapped buffer: {}", e);
            }
        });

        slot.0 = BufferReadbackState::Mapping;

        Ok(())
    }
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct GBufferSpriteInstanceInput {
    pub tint_rg: glam::Vec2,
    pub tint_ba: glam::Vec2,
    pub glow_rg: glam::Vec2,
    pub glow_ba: glam::Vec2,
    pub size: glam::Vec2,
    pub position: glam::Vec2,
    pub rotation: f32,
    pub texture_offset: [u32; 2],
    pub sensor_id: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct GBufferSensorInstanceInput {
    pub tint_rg: glam::Vec2,
    pub tint_ba: glam::Vec2,
    pub glow_rg: glam::Vec2,
    pub glow_ba: glam::Vec2,
    pub position: glam::Vec2,
    pub rotation: f32,
    pub width: f32,
    pub sensor_id: u32,

}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct GBufferDoorInstanceInput {
    pub glow_rg: glam::Vec2,
    pub glow_ba: glam::Vec2,
    pub position: glam::Vec2,
    pub rotation: f32,
    pub width: f32,
    pub openness: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct Uniforms {
    pub time: f32,

    pub brightness: f32,
    _pad0: f32,

    pub light_segment_workgroups: u32,

    pub viewport_center: glam::Vec2,
    pub viewport_size: glam::Vec2,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct LightSegmentVertex {
    pub position: glam::Vec2,
    pub color_rg: glam::Vec2,
    pub color_ba: glam::Vec2,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct LightInfo {
    pub kind: u16, // 0 = area light 1 = spot light
    pub size: u16, // width in px    half angle (unorm 0-pi)
    pub rotation: f32,
    pub position: glam::Vec2,
    pub color: glam::Vec4,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct LightWorkgroupArgs {
    pub light_id: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct LightsBuffer {
    pub lights: [LightInfo; Renderer::MAX_LIGHTS],
    pub wg_args: [LightWorkgroupArgs; Renderer::LIGHT_WORKGROUPS as usize],
}

#[allow(unused)]
pub struct Renderer {
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    is_surface_configured: bool,
    device: wgpu::Device,
    pub queue: wgpu::Queue,

    uniforms: Uniforms,
    uniforms_dirty: bool,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,

    pub sprite_atlas: SpriteAtlas,
    sprite_atlas_type_view: wgpu::TextureView,
    sprite_atlas_albd_view: wgpu::TextureView,
    sprite_atlas_norm_view: wgpu::TextureView,
    sprite_atlas_bind_group: wgpu::BindGroup,

    gbuffer_sprite_instance_buffer: DynGpuBuffer<GBufferSpriteInstanceInput>,
    gbuffer_sensor_instance_buffer: DynGpuBuffer<GBufferSensorInstanceInput>,
    gbuffer_door_instance_buffer: DynGpuBuffer<GBufferDoorInstanceInput>,

    gbuffer_type: wgpu::Texture,
    gbuffer_albd: wgpu::Texture,
    gbuffer_norm: wgpu::Texture,
    gbuffer_type_view: wgpu::TextureView,
    gbuffer_albd_view: wgpu::TextureView,
    gbuffer_norm_view: wgpu::TextureView,
    gbuffer_glow_view: wgpu::TextureView,

    gbuffer_bind_group: wgpu::BindGroup,

    lights_buffer: wgpu::Buffer,

    light_segment_vertices: wgpu::Buffer,
    light_segment_indirect_args: wgpu::Buffer,

    light_segment_bind_group: wgpu::BindGroup,

    sensor_readings: DynGpuBuffer<glam::Vec4>,
    sensor_readback_manager: BufferReadbackManager,
    cpu_sensor_readings: Vec<glam::Vec4>,

    sensor_bind_group_layout: wgpu::BindGroupLayout,
    sensor_bind_group: wgpu::BindGroup,

    light_map: wgpu::Texture,
    light_map_msaa: wgpu::Texture,

    light_map_accum: wgpu::Texture,
    clear_light_map_accum: bool,

    light_map_sampler: wgpu::Sampler,
    light_map_view: wgpu::TextureView,
    light_map_msaa_view: wgpu::TextureView,
    light_accum_global_view: wgpu::TextureView,
    light_accum_mip_views: [wgpu::TextureView; Self::LIGHT_MAP_MIP_COUNT as usize],

    light_map_bind_group: wgpu::BindGroup,
    light_accum_bind_group: wgpu::BindGroup,

    light_accum_mip_bind_group_0: wgpu::BindGroup,
    light_accum_mip_bind_group_1: wgpu::BindGroup,

    frame_buffer: wgpu::Texture,

    // see render_pipeline.excalidraw
    gbuffer_sprite_pipeline: wgpu::RenderPipeline,
    gbuffer_sensor_pipeline: wgpu::RenderPipeline,
    gbuffer_door_pipeline: wgpu::RenderPipeline,
    light_segment_pipeline: wgpu::ComputePipeline,
    light_draw_pipeline: wgpu::RenderPipeline,
    light_accum_pipeline: wgpu::RenderPipeline,
    light_accum_mip_pipeline: wgpu::ComputePipeline,
    compositor_pipeline: wgpu::RenderPipeline,

    egui_ctx: egui::Context,
    egui_renderer: egui_wgpu::Renderer,
    pub egui_output: Option<egui::FullOutput>,


    random_seed: u32
}

impl Renderer {
    const SPRITE_TYPE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;
    const SPRITE_ALBD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const SPRITE_NORM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    const SPRITE_ATLAS_WIDTH: u32 = 1024;
    const SPRITE_ATLAS_HEIGHT: u32 = 1024;

    const GBUFFER_TYPE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;
    const GBUFFER_ALBD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const GBUFFER_NORM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const GBUFFER_GLOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    const MAX_LIGHTS: usize = 32;

    const LIGHT_WORKGROUPS: u64 = 3 * 12;
    const LIGHT_WORKGROUP_SIZE: u64 = 64;
    const LIGHT_MAX_SEGMENTS_PER_INVOC: u64 = 10;

    const LIGHT_SEGMENT_VERTICES_SIZE: u64 = 2
        * Self::LIGHT_WORKGROUPS
        * Self::LIGHT_WORKGROUP_SIZE
        * Self::LIGHT_MAX_SEGMENTS_PER_INVOC;

    const LIGHT_SMEARING: f64 = 0.9;

    const LIGHT_MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    const LIGHT_MAP_MIP_COUNT: u64 = 9;

    const FRAME_BUFFER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    const WORLD_BUFFER_WIDTH: u32 = 1024;
    const WORLD_BUFFER_HEIGHT: u32 = 1024;

    fn create_world_buffer_with_usages(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        usages: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gbuffer"),
            size: wgpu::Extent3d {
                width: Self::WORLD_BUFFER_WIDTH,
                height: Self::WORLD_BUFFER_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 11,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | usages,
            view_formats: &[format],
        })
    }
    fn create_world_buffer(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::Texture {
        Self::create_world_buffer_with_usages(device, format, wgpu::TextureUsages::empty())
    }

    pub async fn new(window: Arc<Window>, egui_ctx: egui::Context) -> anyhow::Result<Self> {
        let size = window.inner_size();

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            flags: Default::default(),
            memory_budget_thresholds: Default::default(),
            backend_options: Default::default(),
            display: None,
        });

        let surface = instance.create_surface(window.clone())?;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: true,
            })
            .await?;

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("sightglass main rendering device"),
                required_features: wgpu::Features::empty(),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                required_limits: wgpu::Limits::default(),
                memory_hints: Default::default(),
                trace: wgpu::Trace::Off,
            })
            .await?;

        let surface_caps = surface.get_capabilities(&adapter);

        let surface_format = surface_caps
            .formats
            .iter()
            .find(|f| !f.is_srgb())
            .copied()
            .unwrap_or(surface_caps.formats[0]);

        log::info!("{:#?}", surface_format);

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width,
            height: size.height,
            present_mode: wgpu::PresentMode::AutoNoVsync,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniform buffer"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let uniform_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("uniform bind group layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZero::new(size_of::<Uniforms>() as u64),
                    },
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    count: None,
                }],
            });

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("uniform bind group"),
            layout: &uniform_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniform_buffer,
                    offset: 0,
                    size: None,
                }),
            }],
        });

        let sprite_atlas_type = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sprite atlas type"),
            size: wgpu::Extent3d {
                width: Self::SPRITE_ATLAS_WIDTH,
                height: Self::SPRITE_ATLAS_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::SPRITE_TYPE_FORMAT,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[Self::SPRITE_TYPE_FORMAT],
        });

        let sprite_atlas_albd = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sprite atlas albd"),
            size: wgpu::Extent3d {
                width: Self::SPRITE_ATLAS_WIDTH,
                height: Self::SPRITE_ATLAS_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::SPRITE_ALBD_FORMAT,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[Self::SPRITE_ALBD_FORMAT],
        });

        let sprite_atlas_norm = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sprite altas norm"),
            size: wgpu::Extent3d {
                width: Self::SPRITE_ATLAS_WIDTH,
                height: Self::SPRITE_ATLAS_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::SPRITE_NORM_FORMAT,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[Self::SPRITE_NORM_FORMAT],
        });

        let sprite_atlas_type_view =
            sprite_atlas_type.create_view(&wgpu::TextureViewDescriptor::default());
        let sprite_atlas_albd_view =
            sprite_atlas_albd.create_view(&wgpu::TextureViewDescriptor::default());
        let sprite_atlas_norm_view =
            sprite_atlas_norm.create_view(&wgpu::TextureViewDescriptor::default());

        let sprite_atlas_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sprite atlas bind group layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        // type
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Uint,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        // albd
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        // norm
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });

        let sprite_atlas_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprite atlas bind group"),
            layout: &sprite_atlas_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    // type
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&sprite_atlas_type_view),
                },
                wgpu::BindGroupEntry {
                    // albd
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&sprite_atlas_albd_view),
                },
                wgpu::BindGroupEntry {
                    // norm
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&sprite_atlas_norm_view),
                },
            ],
        });

        let gbuffer_type = Self::create_world_buffer(&device, Self::GBUFFER_TYPE_FORMAT);
        let gbuffer_albd = Self::create_world_buffer(&device, Self::GBUFFER_ALBD_FORMAT);
        let gbuffer_norm = Self::create_world_buffer(&device, Self::GBUFFER_NORM_FORMAT);
        let gbuffer_glow = Self::create_world_buffer(&device, Self::GBUFFER_GLOW_FORMAT);

        let gbuffer_type_view = gbuffer_type.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let gbuffer_albd_view = gbuffer_albd.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let gbuffer_norm_view = gbuffer_norm.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let gbuffer_glow_view = gbuffer_glow.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });

        let gbuffer_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("gbuffer bind group layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        // type
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Uint,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        // albd
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        // norm
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        // glow
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });

        let gbuffer_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gbuffer bind group"),
            layout: &gbuffer_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&gbuffer_type_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&gbuffer_albd_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&gbuffer_norm_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&gbuffer_glow_view),
                },
            ],
        });

        let gbuffer_sprite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gbuffer sprite"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("gbuffer_sprite").into()),
        });

        let gbuffer_sprite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gbuffer sprite pipeline layout"),
                bind_group_layouts: &[
                    Some(&uniform_bind_group_layout),
                    Some(&sprite_atlas_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let gbuffer_sprite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gbuffer sprite pipeline"),
            layout: Some(&gbuffer_sprite_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &gbuffer_sprite_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<GBufferSpriteInstanceInput>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            // tint
                            format: wgpu::VertexFormat::Float32x4,
                            offset: offset_of!(GBufferSpriteInstanceInput, tint_rg) as u64,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            // glow
                            format: wgpu::VertexFormat::Float32x4,
                            offset: offset_of!(GBufferSpriteInstanceInput, glow_rg) as u64,
                            shader_location: 1,
                        },
                        wgpu::VertexAttribute {
                            // size
                            format: wgpu::VertexFormat::Float32x2,
                            offset: offset_of!(GBufferSpriteInstanceInput, size) as u64,
                            shader_location: 2,
                        },
                        wgpu::VertexAttribute {
                            // position
                            format: wgpu::VertexFormat::Float32x2,
                            offset: offset_of!(GBufferSpriteInstanceInput, position) as u64,
                            shader_location: 3,
                        },
                        wgpu::VertexAttribute {
                            // rotation
                            format: wgpu::VertexFormat::Float32,
                            offset: offset_of!(GBufferSpriteInstanceInput, rotation) as u64,
                            shader_location: 4,
                        },
                        wgpu::VertexAttribute {
                            // texture_offset
                            format: wgpu::VertexFormat::Uint32x2,
                            offset: offset_of!(GBufferSpriteInstanceInput, texture_offset) as u64,
                            shader_location: 5,
                        },
                        wgpu::VertexAttribute {
                            // sensor_id
                            format: wgpu::VertexFormat::Uint32,
                            offset: offset_of!(GBufferSpriteInstanceInput, sensor_id) as u64,
                            shader_location: 6,
                        },
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &gbuffer_sprite_shader,
                entry_point: Some("fs_main"),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        // type
                        format: Self::GBUFFER_TYPE_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // albd
                        format: Self::GBUFFER_ALBD_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // norm
                        format: Self::GBUFFER_NORM_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // glow
                        format: Self::GBUFFER_GLOW_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        let gbuffer_sensor_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gbuffer sensor"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("gbuffer_sensor").into()),
        });

        let gbuffer_sensor_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gbuffer sensor pipeline layout"),
                bind_group_layouts: &[
                    Some(&uniform_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let gbuffer_sensor_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gbuffer sensor pipeline"),
            layout: Some(&gbuffer_sensor_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &gbuffer_sensor_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<GBufferSensorInstanceInput>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            // tint
                            format: wgpu::VertexFormat::Float32x4,
                            offset: offset_of!(GBufferSensorInstanceInput, tint_rg) as u64,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            // glow
                            format: wgpu::VertexFormat::Float32x4,
                            offset: offset_of!(GBufferSensorInstanceInput, glow_rg) as u64,
                            shader_location: 1,
                        },
                        wgpu::VertexAttribute {
                            // position
                            format: wgpu::VertexFormat::Float32x2,
                            offset: offset_of!(GBufferSensorInstanceInput, position) as u64,
                            shader_location: 2,
                        },
                        wgpu::VertexAttribute {
                            // rotation
                            format: wgpu::VertexFormat::Float32,
                            offset: offset_of!(GBufferSensorInstanceInput, rotation) as u64,
                            shader_location: 3,
                        },
                        wgpu::VertexAttribute {
                            // width
                            format: wgpu::VertexFormat::Float32,
                            offset: offset_of!(GBufferSensorInstanceInput, width) as u64,
                            shader_location: 4,
                        },
                        wgpu::VertexAttribute {
                            // sensor_id
                            format: wgpu::VertexFormat::Uint32,
                            offset: offset_of!(GBufferSensorInstanceInput, sensor_id) as u64,
                            shader_location: 5
                        },
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &gbuffer_sensor_shader,
                entry_point: Some("fs_main"),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        // type
                        format: Self::GBUFFER_TYPE_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // albd
                        format: Self::GBUFFER_ALBD_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // norm
                        format: Self::GBUFFER_NORM_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // glow
                        format: Self::GBUFFER_GLOW_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        let gbuffer_door_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gbuffer door"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("gbuffer_door").into()),
        });

        let gbuffer_door_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gbuffer door pipeline layout"),
                bind_group_layouts: &[
                    Some(&uniform_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let gbuffer_door_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gbuffer door pipeline"),
            layout: Some(&gbuffer_door_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &gbuffer_door_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<GBufferDoorInstanceInput>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            // glow
                            format: wgpu::VertexFormat::Float32x4,
                            offset: offset_of!(GBufferDoorInstanceInput, glow_rg) as u64,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            // position
                            format: wgpu::VertexFormat::Float32x2,
                            offset: offset_of!(GBufferDoorInstanceInput, position) as u64,
                            shader_location: 1,
                        },
                        wgpu::VertexAttribute {
                            // rotation
                            format: wgpu::VertexFormat::Float32,
                            offset: offset_of!(GBufferDoorInstanceInput, rotation) as u64,
                            shader_location: 2,
                        },
                        wgpu::VertexAttribute {
                            // width
                            format: wgpu::VertexFormat::Float32,
                            offset: offset_of!(GBufferDoorInstanceInput, width) as u64,
                            shader_location: 3,
                        },
                        wgpu::VertexAttribute {
                            // openness
                            format: wgpu::VertexFormat::Float32,
                            offset: offset_of!(GBufferDoorInstanceInput, openness) as u64,
                            shader_location:4 
                        },
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &gbuffer_door_shader,
                entry_point: Some("fs_main"),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        // type
                        format: Self::GBUFFER_TYPE_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // albd
                        format: Self::GBUFFER_ALBD_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // norm
                        format: Self::GBUFFER_NORM_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        // glow
                        format: Self::GBUFFER_GLOW_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        let light_segment_vertices_size =
            size_of::<LightSegmentVertex>() as u64 * Self::LIGHT_SEGMENT_VERTICES_SIZE;
        let light_segment_vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light segment vertices"),
            size: light_segment_vertices_size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });

        let light_segment_indirect_args = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light segment indirect args"),
            size: size_of::<wgpu::util::DrawIndirectArgs>() as u64,
            usage: wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let lights_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light buffer"),
            size: size_of::<LightsBuffer>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let light_segment_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("light segment bind group layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            // indirect args
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZero::new(
                                size_of::<wgpu::util::DrawIndirectArgs>()
                                as u64),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            // vertices
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZero::new(light_segment_vertices_size),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            // lights
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZero::new(
                                size_of::<LightsBuffer>()
                                as u64),
                        },
                        count: None,
                    },
                ],
            });

        let light_segment_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light segment bind group"),
            layout: &light_segment_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    // indirect args
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &light_segment_indirect_args,
                        offset: 0,
                        size: std::num::NonZero::new(
                            size_of::<wgpu::util::DrawIndirectArgs>() as u64
                        ),
                    }),
                },
                wgpu::BindGroupEntry {
                    // vertices
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &light_segment_vertices,
                        offset: 0,
                        size: std::num::NonZero::new(light_segment_vertices_size),
                    }),
                },
                wgpu::BindGroupEntry {
                    // lights
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &lights_buffer,
                        offset: 0,
                        size: std::num::NonZero::new(
                            size_of::<LightsBuffer>() as u64
                        ),
                    }),
                },
            ],
        });

        let mut sensor_readings = DynGpuBuffer::new(wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE);
        sensor_readings.resize(&device, 1);
        let sensor_readback_manager = BufferReadbackManager::new(&device, sensor_readings.capacity() * size_of::<glam::Vec4>() as u64);
        let cpu_sensor_readings = vec![glam::Vec4::default()];

        let sensor_bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sensor bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None
                    },
                    count: None
                }
            ],
        });

        let sensor_bind_group = Self::create_sensor_bind_group(
            &device, &sensor_bind_group_layout,
            sensor_readings.buffer().ok_or(anyhow::anyhow!("no sensor buffer"))?);

        let light_map = Self::create_world_buffer(&device, Self::LIGHT_MAP_FORMAT);
        let light_map_msaa = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("light map msaa"),
            size: wgpu::Extent3d {
                width: Self::WORLD_BUFFER_WIDTH,
                height: Self::WORLD_BUFFER_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 4,
            dimension: wgpu::TextureDimension::D2,
            format: Self::LIGHT_MAP_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });

        let light_map_accum = Self::create_world_buffer_with_usages(
            &device,
            Self::LIGHT_MAP_FORMAT,
            wgpu::TextureUsages::STORAGE_BINDING,
        );

        let light_map_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("light map sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let light_map_view = light_map.create_view(&wgpu::TextureViewDescriptor {
            mip_level_count: Some(1),
            ..Default::default()
        });

        let light_map_msaa_view =
            light_map_msaa.create_view(&wgpu::TextureViewDescriptor::default());

        let light_accum_global_view =
            light_map_accum.create_view(&wgpu::TextureViewDescriptor::default());

        let light_accum_mip_views: [wgpu::TextureView; Self::LIGHT_MAP_MIP_COUNT as usize] =
            std::array::from_fn(|i| {
                light_map_accum.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: i as u32,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            });

        let light_map_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("light map bind group layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });

        let light_map_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light map bind group"),
            layout: &light_map_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&light_map_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&light_map_view),
                },
            ],
        });

        let light_accum_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light accum bind group"),
            layout: &light_map_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&light_map_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&light_accum_global_view),
                },
            ],
        });

        let light_segment_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("light segment"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("light_segment").into()),
        });

        let light_segment_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("light segment pipeline layout"),
                bind_group_layouts: &[
                    Some(&uniform_bind_group_layout),
                    Some(&gbuffer_bind_group_layout),
                    Some(&light_segment_bind_group_layout),
                    Some(&sensor_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let light_segment_pipeline =
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("light segment pipeline"),
                layout: Some(&light_segment_pipeline_layout),
                module: &light_segment_shader,
                entry_point: Some("cs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });

        let light_draw_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("light draw"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("light_draw").into()),
        });

        let light_draw_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("light draw pipeline layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            });

        let light_draw_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("light draw pipeline"),
            layout: Some(&light_draw_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &light_draw_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<LightSegmentVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: offset_of!(LightSegmentVertex, position) as u64,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: offset_of!(LightSegmentVertex, color_rg) as u64,
                            shader_location: 1,
                        },
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                mask: !0,
                count: 4,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(wgpu::FragmentState {
                module: &light_draw_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: Self::LIGHT_MAP_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::all(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let light_accum_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("light accum"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("light_accum").into()),
        });

        let light_accum_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("light accum pipeline layout"),
                bind_group_layouts: &[
                    Some(&uniform_bind_group_layout),
                    Some(&gbuffer_bind_group_layout),
                    Some(&light_map_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let light_accum_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("light accum pipeline"),
            layout: Some(&light_accum_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &light_accum_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                mask: !0,
                count: 1,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(wgpu::FragmentState {
                module: &light_accum_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: Self::LIGHT_MAP_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusConstant,
                            dst_factor: wgpu::BlendFactor::Constant,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::all(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let light_accum_mip_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("light accum mip bind group layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        visibility: wgpu::ShaderStages::COMPUTE,
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: Self::LIGHT_MAP_FORMAT,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        visibility: wgpu::ShaderStages::COMPUTE,
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: Self::LIGHT_MAP_FORMAT,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        visibility: wgpu::ShaderStages::COMPUTE,
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: Self::LIGHT_MAP_FORMAT,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        visibility: wgpu::ShaderStages::COMPUTE,
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: Self::LIGHT_MAP_FORMAT,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        visibility: wgpu::ShaderStages::COMPUTE,
                        count: None,
                    },
                ],
            });

        let light_accum_mip_bind_group_0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light accum mip bind group 0"),
            layout: &light_accum_mip_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[3]),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[4]),
                },
            ],
        });
        let light_accum_mip_bind_group_1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light accum mip bind group 1"),
            layout: &light_accum_mip_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[4]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[5]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[6]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[7]),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&light_accum_mip_views[8]),
                },
            ],
        });

        let light_accum_mip_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("light accum mip"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("light_accum_mip").into()),
        });

        let light_accum_mip_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("light accum mip pipeline layout"),
                bind_group_layouts: &[Some(&light_accum_mip_bind_group_layout)],
                immediate_size: 0,
            });

        let light_accum_mip_pipeline =
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("light accum mip pipeline"),
                layout: Some(&light_accum_mip_pipeline_layout),
                module: &light_accum_mip_shader,
                entry_point: Some("cs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });

        let frame_buffer = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame buffer"),
            size: wgpu::Extent3d {
                width: surface_config.width,
                height: surface_config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::FRAME_BUFFER_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[Self::FRAME_BUFFER_FORMAT],
        });

        let compositor_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compositor"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("compositor").into()),
        });

        let compositor_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("compositor pipeline layout"),
                bind_group_layouts: &[
                    Some(&uniform_bind_group_layout),
                    Some(&gbuffer_bind_group_layout),
                    Some(&light_map_bind_group_layout),
                    Some(&sensor_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let compositor_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("compositor pipeline"),
            layout: Some(&compositor_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &compositor_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &compositor_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_config.format, //Self::FRAME_BUFFER_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        let egui_renderer = egui_wgpu::Renderer::new(&device, surface_config.format, egui_wgpu::RendererOptions {
            ..Default::default()
        });

        Ok(Self {
            surface,
            surface_config,
            is_surface_configured: false,
            device,
            queue,

            uniforms: Uniforms::default(),
            uniforms_dirty: true,
            uniform_buffer,
            uniform_bind_group,

            sprite_atlas: SpriteAtlas::new(sprite_atlas_type, sprite_atlas_albd, sprite_atlas_norm),

            sprite_atlas_type_view,
            sprite_atlas_albd_view,
            sprite_atlas_norm_view,

            sprite_atlas_bind_group,

            gbuffer_sprite_instance_buffer:
                DynGpuBuffer::new(wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST),
            gbuffer_sensor_instance_buffer:
                DynGpuBuffer::new(wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST),
            gbuffer_door_instance_buffer:
                DynGpuBuffer::new(wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST),

            gbuffer_type,
            gbuffer_albd,
            gbuffer_norm,
            gbuffer_type_view,
            gbuffer_albd_view,
            gbuffer_norm_view,
            gbuffer_glow_view,

            gbuffer_bind_group,

            light_segment_vertices,
            light_segment_indirect_args,
            lights_buffer,
            light_segment_bind_group,

            sensor_readings,
            sensor_readback_manager,
            cpu_sensor_readings,

            sensor_bind_group_layout,
            sensor_bind_group,

            light_map_msaa,
            light_map,

            light_map_accum,
            clear_light_map_accum: true,

            light_map_sampler,
            light_map_view,
            light_map_msaa_view,
            light_accum_global_view,
            light_accum_mip_views,

            light_map_bind_group,
            light_accum_bind_group,

            light_accum_mip_bind_group_0,
            light_accum_mip_bind_group_1,

            frame_buffer,

            gbuffer_sprite_pipeline,
            gbuffer_sensor_pipeline,
            gbuffer_door_pipeline,
            light_segment_pipeline,
            light_draw_pipeline,
            light_accum_pipeline,
            light_accum_mip_pipeline,
            compositor_pipeline,

            egui_ctx,
            egui_renderer,
            egui_output: None,

            random_seed: 67
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.surface_config.width = width;
            self.surface_config.height = height;
            self.surface.configure(&self.device, &self.surface_config);
            self.is_surface_configured = true;
        }
    }

    pub fn render(&mut self) -> anyhow::Result<()> {
        if !self.is_surface_configured {
            return Ok(());
        }

        self.uniforms.light_segment_workgroups = Self::LIGHT_WORKGROUPS as u32;
        if self.uniforms_dirty {
            self.upload_uniforms();
        }

        let Some(output) = (match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(surface_texture) => Some(surface_texture),
            wgpu::CurrentSurfaceTexture::Suboptimal(surface_texture) => Some(surface_texture),
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => {
                None
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.surface_config);
                None
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                // where did it go
                anyhow::bail!("Lost surface/device");
            }
        }) else {
            if let Some(mut egui_output) = self.egui_output.take() {
                for (id, deltas) in &egui_output.textures_delta.set {
                    for delta in deltas {
                        self.egui_renderer.update_texture(
                            &self.device,
                            &self.queue,
                            *id,
                            delta,
                        );
                    }
                }

                for id in &egui_output.textures_delta.free {
                    self.egui_renderer.free_texture(id);
                }

                egui_output.textures_delta.clear();
            }

            return Ok(());
        };

        let frame_buffer_view = self
            .frame_buffer
            .create_view(&wgpu::TextureViewDescriptor::default());

        let output_view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("main render encoder"),
            });

        if !self.sensor_readback_manager.read(&mut self.cpu_sensor_readings) {
            log::warn!("failed to read sensors");
        }

        {
            let mut gbuffer_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gbuffer pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.gbuffer_type_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: 0.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.gbuffer_albd_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: 0.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.gbuffer_norm_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: 0.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.gbuffer_glow_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: 0.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: None,
                multiview_mask: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            // draw sprites
            if self.gbuffer_sprite_instance_buffer.size() > 0 {
                gbuffer_pass.set_pipeline(&self.gbuffer_sprite_pipeline);
                gbuffer_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                gbuffer_pass.set_bind_group(1, &self.sprite_atlas_bind_group, &[]);
                gbuffer_pass.set_vertex_buffer(0,
                    self.gbuffer_sprite_instance_buffer
                    .buffer().ok_or(anyhow::anyhow!("no instance buffer"))?
                    .slice(..));
                gbuffer_pass.draw(0..4, 0..(self.gbuffer_sprite_instance_buffer.size() as u32));
            }

            // draw sensors
            if self.gbuffer_sensor_instance_buffer.size() > 0 {
                gbuffer_pass.set_pipeline(&self.gbuffer_sensor_pipeline);
                gbuffer_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                gbuffer_pass.set_vertex_buffer(0,
                    self.gbuffer_sensor_instance_buffer
                    .buffer().ok_or(anyhow::anyhow!("no instance buffer"))?
                    .slice(..));
                gbuffer_pass.draw(0..2, 0..(self.gbuffer_sensor_instance_buffer.size() as u32));
            }
            
            // draw doors
            if self.gbuffer_door_instance_buffer.size() > 0 {
                gbuffer_pass.set_pipeline(&self.gbuffer_door_pipeline);
                gbuffer_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                gbuffer_pass.set_vertex_buffer(0,
                    self.gbuffer_door_instance_buffer
                    .buffer().ok_or(anyhow::anyhow!("no instance buffer"))?
                    .slice(..));
                gbuffer_pass.draw(0..2, 0..(self.gbuffer_door_instance_buffer.size() as u32));
            }
        }

        // reset the indirect args (specifically vertex count)
        self.queue.write_buffer(
            &self.light_segment_indirect_args,
            0,
            bytemuck::cast_slice(&[wgpu::util::DrawIndirectArgs {
                first_vertex: 0,
                vertex_count: 0,
                first_instance: 0,
                instance_count: 1,
            }]),
        );

        if let Some(sensor_buf) = self.sensor_readings.buffer() {
            encoder.clear_buffer(sensor_buf, 0, None);
        }

        {
            let mut light_segment_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("light segment pass"),
                timestamp_writes: None,
            });

            light_segment_pass.set_pipeline(&self.light_segment_pipeline);
            light_segment_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
            light_segment_pass.set_bind_group(1, &self.gbuffer_bind_group, &[]);
            light_segment_pass.set_bind_group(2, &self.light_segment_bind_group, &[]);
            light_segment_pass.set_bind_group(3, &self.sensor_bind_group, &[]);

            light_segment_pass.dispatch_workgroups(Self::LIGHT_WORKGROUPS as u32, 1, 1);
        }

        if let Some(sensor_buf) = self.sensor_readings.buffer() {
            self.sensor_readback_manager.read_from_buffer(&self.device,
                &mut encoder, sensor_buf)?;
        } else {
            log::warn!("no sensor buffer");
        }

        {
            let mut light_draw_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("light draw pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.light_map_msaa_view,
                    depth_slice: None,
                    resolve_target: Some(&self.light_map_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                multiview_mask: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            light_draw_pass.set_pipeline(&self.light_draw_pipeline);
            light_draw_pass.set_vertex_buffer(0, self.light_segment_vertices.slice(..));
            light_draw_pass.draw_indirect(&self.light_segment_indirect_args, 0);
        }

        {
            let mut light_accum_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("light accum pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.light_accum_mip_views[0],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if self.clear_light_map_accum {
                            self.clear_light_map_accum = false;
                            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                multiview_mask: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            light_accum_pass.set_pipeline(&self.light_accum_pipeline);
            light_accum_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
            light_accum_pass.set_bind_group(1, &self.gbuffer_bind_group, &[]);
            light_accum_pass.set_bind_group(2, &self.light_map_bind_group, &[]);

            light_accum_pass.set_blend_constant(wgpu::Color {
                r: Self::LIGHT_SMEARING,
                g: Self::LIGHT_SMEARING,
                b: Self::LIGHT_SMEARING,
                a: 1.0,
            });

            light_accum_pass.draw(0..4, 0..1);
        }

        {
            let mut light_accum_mip_pass =
                encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("light accum mip pass"),
                    ..Default::default()
                });

            light_accum_mip_pass.set_pipeline(&self.light_accum_mip_pipeline);
            light_accum_mip_pass.set_bind_group(0, &self.light_accum_mip_bind_group_0, &[]);
            light_accum_mip_pass.dispatch_workgroups(
                Self::WORLD_BUFFER_WIDTH / 16,
                Self::WORLD_BUFFER_HEIGHT / 16,
                1,
            );
        }
        {
            let mut light_accum_mip_pass =
                encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("light accum mip pass"),
                    ..Default::default()
                });

            light_accum_mip_pass.set_pipeline(&self.light_accum_mip_pipeline);
            light_accum_mip_pass.set_bind_group(0, &self.light_accum_mip_bind_group_1, &[]);
            light_accum_mip_pass.dispatch_workgroups(
                Self::WORLD_BUFFER_WIDTH / 16,
                Self::WORLD_BUFFER_HEIGHT / 16,
                1,
            );
        }

        {
            let mut compositor_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("compositor pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output_view, //&frame_buffer_view
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                multiview_mask: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            compositor_pass.set_pipeline(&self.compositor_pipeline);
            compositor_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
            compositor_pass.set_bind_group(1, &self.gbuffer_bind_group, &[]);
            compositor_pass.set_bind_group(2, &self.light_accum_bind_group, &[]);
            compositor_pass.set_bind_group(3, &self.sensor_bind_group, &[]);
            compositor_pass.draw(0..4, 0..1);
        }
        
        if let Some(mut egui_output) = self.egui_output.take() {
            let paint_jobs = self.egui_ctx.tessellate(
                egui_output.shapes, egui_output.pixels_per_point);

            for (id, deltas) in &egui_output.textures_delta.set {
                for delta in deltas {
                    self.egui_renderer.update_texture(
                        &self.device,
                        &self.queue,
                        *id,
                        delta,
                    );
                }
            }

            let screen_descriptor = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [
                    self.surface_config.width, self.surface_config.height,
                ],
                pixels_per_point: egui_output.pixels_per_point
            };

            self.egui_renderer.update_buffers(
                &self.device, &self.queue,
                &mut encoder, &paint_jobs,
                &screen_descriptor);

            let egui_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui render pass"),
                color_attachments: &[Some(
                    wgpu::RenderPassColorAttachment {
                        view: &output_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    },
                )],
                depth_stencil_attachment: None,
                multiview_mask: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            self.egui_renderer.render(
                &mut egui_pass.forget_lifetime(),
                &paint_jobs, &screen_descriptor
            );

            for id in &egui_output.textures_delta.free {
                self.egui_renderer.free_texture(id);
            }

            egui_output.textures_delta.clear();
        }
        
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(output);

        Ok(())
    }

    pub fn set_viewport(&mut self, viewport: &Viewport) {
        self.uniforms.viewport_center = viewport.center;
        self.uniforms.viewport_size.x = viewport.width;
        self.uniforms.viewport_size.y =
            viewport.width * self.surface_config.height as f32 / self.surface_config.width as f32;

        self.uniforms_dirty = true;
    }

    pub fn set_time(&mut self, time: f32) {
        self.uniforms.time = time;
        self.uniforms_dirty = true;
    }

    fn upload_uniforms(&mut self) {
        self.queue.write_buffer(
            &self.uniform_buffer,
            0,
            bytemuck::cast_slice(&[self.uniforms]),
        );
        self.uniforms_dirty = false;
    }

    fn ensure_sensor(&mut self, id: u64) -> anyhow::Result<()> {
        let size = id + 1;
        if size as usize <= self.cpu_sensor_readings.len() {
            return Ok(());
        }

        self.sensor_readings.grow(&self.device, size);

        self.sensor_bind_group = Self::create_sensor_bind_group(
            &self.device, &self.sensor_bind_group_layout,
            self.sensor_readings.buffer().ok_or(anyhow::anyhow!("no sensor buffer"))?);

        self.sensor_readback_manager.resize(self.sensor_readings.capacity() * size_of::<glam::Vec4>() as u64);
        self.cpu_sensor_readings.resize(size as usize, glam::Vec4::default());

        log::debug!("using {} sensors, buffer capacity {}",
            size, self.sensor_readings.capacity() * size_of::<glam::Vec4>() as u64);

        Ok(())
    }

    fn update_sprites(&mut self, ecs_world: &hecs::World) -> anyhow::Result<()> {
        use crate::entity::components::{SpriteSensor, Tint, Glow};
        use glam::Vec3Swizzles;
        let instances: Vec<_> = ecs_world
            .query::<(Option<&Transform>, Option<&SpriteSensor>, Option<&Tint>, Option<&Glow>, &SpriteId)>()
            .iter()
            .map(|(transform, sensor, tint, glow, sprite_id)| {
                let transform = transform.unwrap_or(&Transform::IDENTITY);
                let tint = tint.unwrap_or(&Tint { color: glam::Vec3::ONE }).color;
                let glow = glow.unwrap_or(&Glow { color: glam::Vec3::ZERO }).color;

                if let Some(sensor) = sensor {
                    if let Err(e) = self.ensure_sensor(sensor.id as u64) {
                        log::error!("error resizing sensor resources: {e}");
                    }
                }

                GBufferSpriteInstanceInput {
                    tint_rg: tint.xy(),
                    tint_ba: glam::Vec2::new(tint.z, 1.0),
                    glow_rg: glow.xy(),
                    glow_ba: glam::Vec2::new(glow.z, 0.0),
                    position: transform.position,
                    rotation: transform.rotation,
                    size: glam::UVec2::from(self.sprite_atlas.get_size(sprite_id).unwrap_or((0, 0)))
                        .as_vec2(),
                    texture_offset: self
                        .sprite_atlas
                        .get_offset(sprite_id)
                        .unwrap_or((0, 0))
                        .into(),
                    sensor_id: sensor.unwrap_or(&SpriteSensor { id: 0 }).id
                }
            }).collect();

        self.gbuffer_sprite_instance_buffer.resize(&self.device, instances.len() as u64);
        self.gbuffer_sprite_instance_buffer.write_elements(&self.device, &self.queue, 0, &instances)?;

        Ok(())
    }

    fn update_sensors(&mut self, ecs_world: &hecs::World) -> anyhow::Result<()> {
        use crate::entity::components::{LineSensor, Tint, Glow};
        use glam::Vec3Swizzles;
        let instances : Vec<_> = ecs_world
            .query::<(Option<&Transform>, Option<&Tint>, Option<&Glow>, &LineSensor)>()
            .iter()
            .map(|(transform, tint, glow, sensor)| {
                let transform = transform.unwrap_or(&Transform::IDENTITY);
                let tint = tint.unwrap_or(&Tint { color: glam::Vec3::ONE }).color;
                let glow = glow.unwrap_or(&Glow { color: glam::Vec3::ZERO }).color;

                if let Err(e) = self.ensure_sensor(sensor.id as u64) {
                    log::error!("error resizing sensor resources: {e}");
                }

                GBufferSensorInstanceInput {
                    tint_rg: tint.xy(),
                    tint_ba: glam::Vec2::new(tint.z, 1.0),
                    glow_rg: glow.xy(),
                    glow_ba: glam::Vec2::new(glow.z, 0.0),
                    position: transform.position,
                    rotation: transform.rotation,
                    width: sensor.width,
                    sensor_id: sensor.id,
                }
            }).collect();

        self.gbuffer_sensor_instance_buffer.resize(&self.device, instances.len() as u64);
        self.gbuffer_sensor_instance_buffer.write_elements(&self.device, &self.queue, 0, &instances)?;


        Ok(())
    }

    fn update_doors(&mut self, ecs_world: &hecs::World) -> anyhow::Result<()> {
        use crate::entity::components::{Door, Glow};
        use glam::Vec3Swizzles;
        let instances: Vec<_> = ecs_world
            .query::<(Option<&Glow>, Option<&Transform>, &Door)>()
            .iter()
            .map(|(glow, transform, door)| {
                let transform = transform.unwrap_or(&Transform::IDENTITY);
                let glow = glow.unwrap_or(&Glow { color: glam::Vec3::ZERO }).color;

                GBufferDoorInstanceInput {
                    glow_rg: glow.xy(),
                    glow_ba: glam::Vec2::new(glow.z, 0.0),
                    position: transform.position,
                    rotation: transform.rotation,
                    width: door.width,
                    openness: door.openness,
                }
            }).collect();

        self.gbuffer_door_instance_buffer.resize(&self.device, instances.len() as u64);
        self.gbuffer_door_instance_buffer.write_elements(&self.device, &self.queue, 0, &instances)?;

        Ok(())
    }

    fn allocate_light_workgroups(weights: &[f32], total_weight: f32, rand: f32) -> Vec<usize> {
        let mut cumulative_norm_weight = 0.0;
        let mut previous = 0;

        let mut allocations = Vec::with_capacity(weights.len());

        let distributable = (Self::LIGHT_WORKGROUPS - weights.len() as u64) as usize;

        for (i, &weight) in weights.iter().enumerate() {
            cumulative_norm_weight += weight / total_weight;

            let boundary = if i == weights.len() - 1 {
                distributable
            } else {
                (cumulative_norm_weight * distributable as f32 + rand)
                    .floor() as usize
            };

            allocations.push(boundary - previous + 1);
            previous = boundary;
        }

        allocations
    }

    fn update_lights(&mut self, ecs_world: &hecs::World) -> anyhow::Result<()> {
        use crate::entity::components::{AreaLight, SpotLight};
        let mut light_buf = LightsBuffer::zeroed();

        let mut light_weights = [0.0; Self::MAX_LIGHTS];
        let mut total_weight = 0.0;

        let mut i: usize = 0;
        for (transform, area_light) in ecs_world.query::<(Option<&Transform>, &AreaLight)>().iter() {
            let transform = transform.unwrap_or(&Transform::IDENTITY);
            light_buf.lights[i] = LightInfo {
                kind: 0,
                size: area_light.width as u16,
                position: transform.position,
                rotation: transform.rotation,
                color: glam::Vec4::from((area_light.color, 0.0))
            };
            let weight = area_light.width;
            light_weights[i] = weight;
            total_weight += weight;

            i += 1;

            if i >= Self::MAX_LIGHTS {
                break;
            }
        }
        for (transform, spot_light) in ecs_world.query::<(Option<&Transform>, &SpotLight)>().iter() {
            let transform = transform.unwrap_or(&Transform::IDENTITY);
            light_buf.lights[i] = LightInfo {
                kind: 1,
                size: (spot_light.half_angle * (65536.0 / 180.0)) as u16,
                position: transform.position,
                rotation: transform.rotation,
                color: glam::Vec4::from((spot_light.color, 0.0))
            };
            let weight = 2.0 * spot_light.half_angle;
            light_weights[i] = weight;
            total_weight += weight;

            i += 1;

            if i >= Self::MAX_LIGHTS {
                break;
            }
        }

        let wg_allocations = Self::allocate_light_workgroups(&light_weights[..i], total_weight, self.random_f32());

        let mut wg_id = 0;
        let mut light_id = 0;
        for num_workgroups in wg_allocations {
            if num_workgroups > 0 {
                light_buf.lights[light_id as usize].color.w = 1.0 / (num_workgroups * Self::LIGHT_WORKGROUP_SIZE as usize) as f32;
            }

            for wg_args in &mut light_buf.wg_args[wg_id..wg_id+num_workgroups as usize] {
                wg_args.light_id = light_id;
            }
            wg_id += num_workgroups;
            light_id += 1;
        }

        self.queue.write_buffer_with(
            &self.lights_buffer,
            0,
            std::num::NonZero::new(size_of::<LightsBuffer>() as u64)
                .ok_or(anyhow::anyhow!("light buffer must not be zero size"))?,
        ).ok_or(anyhow::anyhow!("failed to write buffer"))?.copy_from_slice(bytemuck::bytes_of(&light_buf));
        Ok(())
    }

    pub fn update_entities(&mut self, ecs_world: &hecs::World) -> anyhow::Result<()> {
        self.update_sprites(ecs_world)?;
        self.update_sensors(ecs_world)?;
        self.update_doors(ecs_world)?;
        self.update_lights(ecs_world)?;
        Ok(())
    }

    pub fn get_sensor(&self, id: u64) -> anyhow::Result<glam::Vec4> {
        self.cpu_sensor_readings.get(id as usize)
            .map_or(Err(anyhow::anyhow!("no such sensor")), |v| Ok(v.clone()))
    }

    fn create_sensor_bind_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sensor bind group"),
            layout: layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer,
                        offset: 0,
                        size: None
                    }),
                },
            ]
        })
    }

    fn random_f32(&mut self) -> f32 {
        self.random_seed ^= self.random_seed >> 16;
        self.random_seed  = self.random_seed.wrapping_mul(0x7feb352d);
        self.random_seed ^= self.random_seed >> 15;
        self.random_seed  = self.random_seed.wrapping_mul(0x846ca68b);
        self.random_seed ^= self.random_seed >> 16;

        (self.random_seed >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    pub fn clear_light_map(&mut self) {
        self.clear_light_map_accum = true;
    }

    pub fn set_brightness(&mut self, brightness: f32) {
        self.uniforms.brightness = brightness;
        self.uniforms_dirty = true;
    }
    pub fn brightness(&self) -> f32 {
        self.uniforms.brightness
    }
}
