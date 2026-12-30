// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{uniforms::uniforms, gbuffer_sample::sample_gbuffer, cubic::textureSampleBicubic, materials::MATERIAL_SENSOR};

@group(2) @binding(0)
var light_map_sampler: sampler;
@group(2) @binding(1)
var light_map: texture_2d<f32>;

@group(3) @binding(0)
var<storage, read_write> sensors: array<vec4<f32>>;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec2<f32>
}

struct FragmentOutput {
    @location(0) frame_buf: vec4<f32>,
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
    out.world_position = normpos * (uniforms.viewport_size / 2.0) + uniforms.viewport_center;

    return out;
}

const BLOCKY_LIGHT = true; 

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;

    let gbuffer_sample = sample_gbuffer(in.world_position);

    var light_map_sample = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    var light_map_sample_weight = 0.0;

    var i: u32;
    if (BLOCKY_LIGHT) {
        // nearest sample the lowest LOD for detail
        light_map_sample += textureLoad(light_map, vec2<u32>(u32(in.world_position.x), u32(in.world_position.y)), 0);
        light_map_sample_weight += 1.0;
    
        i = 1u;
    } else {
        i = 0u;
    }

    for (; i < 8u; i++) {
        let weight = 1.0 / f32(i + 1u);
        light_map_sample += 
            textureSampleBicubic(light_map, light_map_sampler,
            vec2<f32>(in.world_position.x / 1024.0, in.world_position.y / 1024.0), i) * weight;
        light_map_sample_weight += weight;
    }
    light_map_sample /= light_map_sample_weight;

    var col = vec3<f32>(0.0);
    col = light_map_sample.rgb;

    if (gbuffer_sample.gb_type > 0u) {
        col *= gbuffer_sample.gb_albd.rgb * 0.75;
    }

    if (gbuffer_sample.gb_albd.w > (1.0/256.0) && gbuffer_sample.gb_type == MATERIAL_SENSOR) {
        let sensor_id = u32(floor(gbuffer_sample.gb_albd.w*255.0));
        let purity = dot(normalize(gbuffer_sample.gb_albd.rgb), normalize(sensors[sensor_id].rgb));
        col = gbuffer_sample.gb_albd.rgb*sensors[sensor_id].rgb;
    }

    //col = gbuffer_sample.gb_albd.rgb;

    col = max(col, vec3<f32>(0.0)); // remove negatives

    col *= uniforms.brightness;

    col = col / (col + 0.5); // Reinhard tone mapping

    out.frame_buf = vec4<f32>(col, 1.0);
    out.frame_buf = pow(out.frame_buf, vec4<f32>(1.0 / 2.2, 1.0 / 2.2, 1.0 / 2.2, 1.0));
    return out;
}
