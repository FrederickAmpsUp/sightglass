// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{uniforms::uniforms, materials::MATERIAL_SENSOR};

struct VertexInput {
    @builtin(vertex_index) vertex_index: u32,

    @location(0) tint: vec4<f32>,
    @location(1) glow: vec4<f32>,
    @location(2) position: vec2<f32>,
    @location(3) rotation: f32,
    @location(4) width: f32,
    @location(5) sensor_id: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,

    @location(1) @interpolate(flat) sensor_id: u32,
    @location(2) @interpolate(flat) norm: vec2<f32>,
    @location(3) @interpolate(flat) tint: vec3<f32>,
    @location(4) @interpolate(flat) glow: vec4<f32>,
}

struct FragmentOutput {
    @location(0) gb_type: u32,
    @location(1) gb_albd: vec4<f32>,
    @location(2) gb_norm: vec4<f32>,
    @location(3) gb_glow: vec4<f32>,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    let x = f32(in.vertex_index) - 0.5;

    let right = vec2<f32>(cos(in.rotation), sin(in.rotation));
    let local_pos = x * right * in.width;

    let world_pos = local_pos + in.position;

    out.clip_position = vec4<f32>((world_pos / 1024.0) * 2.0 - 1.0, 0.0, 1.0);
    out.sensor_id = in.sensor_id;
    out.norm = vec2<f32>(right.y, -right.x);
    out.tint = in.tint.rgb;
    out.glow = in.glow;

    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;

    out.gb_type = MATERIAL_SENSOR;
    out.gb_albd = vec4<f32>(vec3<f32>(in.tint.rgb), f32(in.sensor_id)/255.0);
    out.gb_norm = vec4<f32>(in.norm, 0.0, 1.0);
    out.gb_glow = in.glow;

    return out;
}
