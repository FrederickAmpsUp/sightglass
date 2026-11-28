// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{uniforms::uniforms, gbuffer_sample::sample_gbuffer};

@group(2) @binding(0)
var light_map_sampler: sampler;
@group(2) @binding(1)
var light_map: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) texcoord: vec2<f32>
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;

    let normpos = array<vec2<f32>, 4>(
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0, -1.0),
    )[vertex_index];

    out.clip_position = vec4<f32>(normpos, 0.0, 1.0);
    out.texcoord = normpos * 0.5 + 0.5;

    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
        // blending is done in hardware
    return textureSample(light_map, light_map_sampler, in.texcoord);
}


