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
use wesl::include_wesl;
use winit::window::Window;

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct GBufferInstanceInput {
    pub size: glam::Vec2,
    pub position: glam::Vec2,
    pub rotation: f32,
    pub texture_offset: [u32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
struct Uniforms {
    pub time: f32,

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

    gbuffer_instance_count: u64,
    gbuffer_instance_capacity: u64,
    gbuffer_instance_buffer: wgpu::Buffer,

    gbuffer_type: wgpu::Texture,
    gbuffer_albd: wgpu::Texture,
    gbuffer_norm: wgpu::Texture,
    gbuffer_type_view: wgpu::TextureView,
    gbuffer_albd_view: wgpu::TextureView,
    gbuffer_norm_view: wgpu::TextureView,

    gbuffer_bind_group: wgpu::BindGroup,

    lights_buffer: wgpu::Buffer,

    light_segment_vertices: wgpu::Buffer,
    light_segment_indirect_args: wgpu::Buffer,

    light_segment_bind_group: wgpu::BindGroup,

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
    gbuffer_pipeline: wgpu::RenderPipeline,
    light_segment_pipeline: wgpu::ComputePipeline,
    light_draw_pipeline: wgpu::RenderPipeline,
    light_accum_pipeline: wgpu::RenderPipeline,
    light_accum_mip_pipeline: wgpu::ComputePipeline,
    compositor_pipeline: wgpu::RenderPipeline,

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

    pub async fn new(window: Arc<Window>) -> anyhow::Result<Self> {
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

        let gbuffer_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gbuffer instance buffer"),
            size: 0,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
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
            ],
        });

        let gbuffer_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gbuffer"),
            source: wgpu::ShaderSource::Wgsl(include_wesl!("gbuffer").into()),
        });

        let gbuffer_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gbuffer pipeline layout"),
                bind_group_layouts: &[
                    Some(&uniform_bind_group_layout),
                    Some(&sprite_atlas_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let gbuffer_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gbuffer pipeline"),
            layout: Some(&gbuffer_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &gbuffer_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<GBufferInstanceInput>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            // size
                            format: wgpu::VertexFormat::Float32x2,
                            offset: offset_of!(GBufferInstanceInput, size) as u64,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            // position
                            format: wgpu::VertexFormat::Float32x2,
                            offset: offset_of!(GBufferInstanceInput, position) as u64,
                            shader_location: 1,
                        },
                        wgpu::VertexAttribute {
                            // rotation
                            format: wgpu::VertexFormat::Float32,
                            offset: offset_of!(GBufferInstanceInput, rotation) as u64,
                            shader_location: 2,
                        },
                        wgpu::VertexAttribute {
                            // texture_offset
                            format: wgpu::VertexFormat::Uint32x2,
                            offset: offset_of!(GBufferInstanceInput, texture_offset) as u64,
                            shader_location: 3,
                        },
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &gbuffer_shader,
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

            gbuffer_instance_count: 0,
            gbuffer_instance_capacity: 0,
            gbuffer_instance_buffer,

            gbuffer_type,
            gbuffer_albd,
            gbuffer_norm,
            gbuffer_type_view,
            gbuffer_albd_view,
            gbuffer_norm_view,

            gbuffer_bind_group,

            light_segment_vertices,
            light_segment_indirect_args,
            lights_buffer,
            light_segment_bind_group,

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

            gbuffer_pipeline,
            light_segment_pipeline,
            light_draw_pipeline,
            light_accum_pipeline,
            light_accum_mip_pipeline,
            compositor_pipeline,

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

        let output = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(surface_texture) => surface_texture,
            wgpu::CurrentSurfaceTexture::Suboptimal(surface_texture) => surface_texture,
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => {
                // Skip this frame
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.surface_config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                // where did it go
                anyhow::bail!("Lost surface/device");
            }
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
                ],
                depth_stencil_attachment: None,
                multiview_mask: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            if self.gbuffer_instance_count > 0 {
                gbuffer_pass.set_pipeline(&self.gbuffer_pipeline);
                gbuffer_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                gbuffer_pass.set_bind_group(1, &self.sprite_atlas_bind_group, &[]);
                gbuffer_pass.set_vertex_buffer(0, self.gbuffer_instance_buffer.slice(..));
                gbuffer_pass.draw(0..4, 0..(self.gbuffer_instance_count as u32));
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

        {
            let mut light_segment_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("light segment pass"),
                timestamp_writes: None,
            });

            light_segment_pass.set_pipeline(&self.light_segment_pipeline);
            light_segment_pass.set_bind_group(0, &self.uniform_bind_group, &[]);
            light_segment_pass.set_bind_group(1, &self.gbuffer_bind_group, &[]);
            light_segment_pass.set_bind_group(2, &self.light_segment_bind_group, &[]);

            light_segment_pass.dispatch_workgroups(Self::LIGHT_WORKGROUPS as u32, 1, 1);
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
            compositor_pass.draw(0..4, 0..1);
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

    fn grow_gbuffer_instance_buffer(&mut self, min_capacity: u64) {
        let instance_size = size_of::<GBufferInstanceInput>() as u64;

        // Double the instance count capacity, or use min_capacity (with a sensible default minimum like 64)
        let new_capacity = std::cmp::max(
            min_capacity,
            std::cmp::max(self.gbuffer_instance_capacity * 2, 64),
        );

        let new_size = new_capacity * instance_size;

        self.gbuffer_instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gbuffer instance buffer"),
            size: new_size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        self.gbuffer_instance_capacity = new_capacity;
    }

    fn write_gbuffer_instances(
        &mut self,
        start_pos: u64,
        instances: &[GBufferInstanceInput],
    ) -> anyhow::Result<()> {
        if instances.len() == 0 {
            return Ok(());
        }

        let required_capacity: u64 = start_pos + instances.len() as u64;

        if required_capacity >= self.gbuffer_instance_capacity {
            self.grow_gbuffer_instance_buffer(required_capacity);
        }

        self.gbuffer_instance_count = std::cmp::max(required_capacity, self.gbuffer_instance_count);

        let instance_size = size_of::<GBufferInstanceInput>() as u64;

        self.queue
            .write_buffer_with(
                &self.gbuffer_instance_buffer,
                instance_size * start_pos,
                std::num::NonZero::new(instance_size * instances.len() as u64)
                    .ok_or(anyhow::anyhow!("instance must not be zero size"))?,
            )
            .ok_or(anyhow::anyhow!("failed to write buffer"))?
            .copy_from_slice(bytemuck::cast_slice(instances));

        Ok(())
    }

    fn update_sprites(&mut self, ecs_world: &hecs::World) -> anyhow::Result<()> {
        let instances: Vec<GBufferInstanceInput> = ecs_world
            .query::<(Option<&Transform>, &SpriteId)>()
            .iter()
            .map(|(transform, sprite_id)| GBufferInstanceInput {
                position: transform.unwrap_or(&Transform::IDENTITY).position,
                rotation: transform.unwrap_or(&Transform::IDENTITY).rotation,
                size: glam::UVec2::from(self.sprite_atlas.get_size(sprite_id).unwrap_or((0, 0)))
                    .as_vec2(),
                texture_offset: self
                    .sprite_atlas
                    .get_offset(sprite_id)
                    .unwrap_or((0, 0))
                    .into(),
            })
            .collect();

        self.write_gbuffer_instances(0, &instances)?;

        Ok(())
    }

    fn allocate_light_workgroups(weights: &[f32], total_weight: f32, rand: f32) -> Vec<usize> {
        let mut cumulative_norm_weight = 0.0;
        let mut previous = 0;

        let mut allocations = Vec::with_capacity(weights.len());
        
        for &weight in weights {
            cumulative_norm_weight += weight / total_weight;

            let boundary = (
                cumulative_norm_weight * Self::LIGHT_WORKGROUPS as f32 + rand
            ).floor() as usize;

            allocations.push(boundary - previous);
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
        self.update_lights(ecs_world)?;
        Ok(())
    }

    fn random_f32(&mut self) -> f32 {
        self.random_seed ^= self.random_seed >> 16;
        self.random_seed  = self.random_seed.wrapping_mul(0x7feb352d);
        self.random_seed ^= self.random_seed >> 15;
        self.random_seed  = self.random_seed.wrapping_mul(0x846ca68b);
        self.random_seed ^= self.random_seed >> 16;

        (self.random_seed >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}
