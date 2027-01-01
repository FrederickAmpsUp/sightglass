// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{uniforms::uniforms, gbuffer_sample::sample_gbuffer, cubic::textureSampleBicubic, materials::{MATERIAL_NONE, MATERIAL_REFLECTOR, MATERIAL_ABSORBER, MATERIAL_REFRACTOR, MATERIAL_DIFFUER, MATERIAL_SENSOR}};

@group(1) @binding(3)
var gb_glow: texture_2d<f32>;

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

const GLOW_SIZE = 3;
const GLOW_STRENGTH = 5.0;

fn dot2(v: vec2<f32>) -> f32 {
    return dot(v,v);
}

fn sample_glow(wpos: vec2<f32>) -> vec4<f32> {
    let tpos = vec2<f32>(wpos.x, 1024.0 - wpos.y);
    let pxl = vec2<i32>(tpos);

    const bound = (GLOW_SIZE - 1) / 2;

    var color = vec4<f32>(0.0);
    var weight = 0.0;

    for (var i = -bound; i <= bound; i++) {
        for (var j = -bound; j <= bound; j++) {
            let dst2 = dot2(vec2<f32>(f32(i), f32(j)));
            let gauss = exp(-dst2 / GLOW_SIZE);
            let samp = textureLoad(gb_glow, pxl + vec2<i32>(i, j), 0);

            color += samp * gauss;
            weight += gauss;
        }
    }

    if (weight > 0.0) {
        return GLOW_STRENGTH * color / weight;
    } else {
        return vec4<f32>(0.0);
    }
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

    if (gbuffer_sample.gb_type == MATERIAL_ABSORBER) {
        light_map_sample = vec4<f32>(0.0); // allow glow but not direct light (helps w/ ghosting)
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

    let glow = sample_glow(in.world_position);
    if (gbuffer_sample.gb_type == 0u) {
        col += glow.rgb;
    }

    if (gbuffer_sample.gb_type > 0u) {
        col *= gbuffer_sample.gb_albd.rgb * 0.75;
    }

    if (gbuffer_sample.gb_albd.w > (1.0/256.0) && gbuffer_sample.gb_type == MATERIAL_SENSOR) {
        let sensor_id = u32(floor(gbuffer_sample.gb_albd.w*255.0));
        let purity = dot(normalize(gbuffer_sample.gb_albd.rgb), normalize(sensors[sensor_id].rgb));
        col = gbuffer_sample.gb_albd.rgb*(sensors[sensor_id].rgb+0.25);
    }

    //col = gbuffer_sample.gb_albd.rgb;

    col = max(col, vec3<f32>(0.0)); // remove negatives

    col *= uniforms.brightness;

    col = col / (col + 0.5); // Reinhard tone mapping

    out.frame_buf = vec4<f32>(col, 1.0);
    out.frame_buf = pow(out.frame_buf, vec4<f32>(1.0 / 2.2, 1.0 / 2.2, 1.0 / 2.2, 1.0));
    return out;
}
