// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{uniforms::uniforms, materials::MATERIAL_ABSORBER};

struct VertexInput {
    @builtin(vertex_index) vertex_index: u32,

    @location(0) glow: vec4<f32>,
    @location(1) position: vec2<f32>,
    @location(2) rotation: f32,
    @location(3) width: f32,
    @location(4) openness: f32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,

    @location(1) @interpolate(flat) openness: f32,
    @location(2) u: f32,
    @location(3) @interpolate(flat) norm: vec2<f32>,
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
    out.openness = in.openness;
    out.u = f32(in.vertex_index % 2);
    out.norm = vec2<f32>(right.y, -right.x);
    out.glow = in.glow;

    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;

    let is_open = abs(in.u - 0.5) - in.openness / 2.0 < 0.0;
    if (is_open) {
        discard;
    }

    out.gb_type = MATERIAL_ABSORBER;
    out.gb_albd = vec4<f32>(0.0);
    out.gb_norm = vec4<f32>(in.norm, 0.0, 0.0);
    out.gb_glow = in.glow;

    return out;
}
