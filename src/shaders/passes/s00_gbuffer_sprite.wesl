// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{uniforms::uniforms, rotate::rotate2d};

struct VertexInput {
    @builtin(vertex_index) vertex_index: u32,

    @location(0) tint: vec4<f32>,
    @location(1) glow: vec4<f32>,
    @location(2) size: vec2<f32>,
    @location(3) position: vec2<f32>,
    @location(4) rotation: f32,
    @location(5) texture_offset: vec2<u32>,
    @location(6) sensor_id: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,

    @location(1) @interpolate(flat) size: vec2<f32>,
    @location(2) @interpolate(flat) texture_offset: vec2<u32>,
    @location(3) @interpolate(flat) rotation: f32,
    @location(4) @interpolate(flat) sensor_id: u32,
    @location(5) @interpolate(flat) tint: vec3<f32>,
    @location(6) @interpolate(flat) glow: vec4<f32>,
}

struct FragmentOutput {
    @location(0) gb_type: u32,
    @location(1) gb_albd: vec4<f32>,
    @location(2) gb_norm: vec4<f32>,
    @location(3) gb_glow: vec4<f32>,
}

@group(1) @binding(0) var sprite_type: texture_2d<u32>;
@group(1) @binding(1) var sprite_albd: texture_2d<f32>;
@group(1) @binding(2) var sprite_norm: texture_2d<f32>;

struct SpriteSample {
    s_type: u32,
    s_albd: vec4<f32>,
    s_norm: vec4<f32>,
}

fn sample_sprite(vo: VertexOutput) -> SpriteSample {
    let tpos = vec2<f32>((vo.uv * vo.size)) + vec2<f32>(vo.texture_offset) - 0.5;
    let pxl = vec2<i32>(tpos);
    let fr = fract(tpos);

    let e = vec2<i32>(0, 1);

    let offsets = array<vec2<i32>, 4>(
        e.xx, e.yx, e.xy, e.yy
    );

    let weights = array<f32, 4>(
        (1.0 - fr.x) * (1.0 - fr.y),
        fr.x * (1.0 - fr.y),
        (1.0 - fr.x) * fr.y,
        fr.x * fr.y,
    );

    var any_type = 0u;
    var any_albd = vec4<f32>(0.0);
    var any_norm = vec4<f32>(0.0);

    var total_dist = 0.0;
    var total_weight = 0.0;

    for (var i = 0; i < 4; i++) {
        if (any(vec2<i32>(vo.uv * vo.size) + offsets[i] >= vec2<i32>(vo.size))) {
            continue;
        }
        let this_type = textureLoad(sprite_type, pxl + offsets[i], 0).r;
        let this_norm = textureLoad(sprite_norm, pxl + offsets[i], 0);
        let this_dist = this_norm.b;
        if (any_type == 0u && this_type > 0u) {
            any_type = this_type;
            any_albd = textureLoad(sprite_albd, pxl + offsets[i], 0);
            any_norm = this_norm;
        }
        // if no sdf defined just use the first sample
        if (this_dist < 0.01) { break; }
        total_dist += this_dist * weights[i];
        total_weight += weights[i];
    }
    if (total_weight > 0.0) {
        total_dist /= total_weight;
    }

    var out: SpriteSample;

    let is_filled = (total_dist > 0.51) || (total_dist < 0.01);

    out.s_type = any_type * u32(is_filled);
    out.s_albd = any_albd;
    out.s_norm = any_norm;

    return out;
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    let norm_pos = array<vec2<f32>, 4>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0)
    )[in.vertex_index];

    let world_pos = rotate2d(in.rotation) * (norm_pos * in.size / 2.0) + in.position;

    out.clip_position = vec4<f32>((world_pos / 1024.0) * 2.0 - 1.0, 0.0, 1.0);
    out.uv = norm_pos * 0.5 + 0.5;

    out.size = in.size;
    out.texture_offset = in.texture_offset;
    out.rotation = in.rotation;
    out.sensor_id = in.sensor_id;
    out.tint = in.tint.rgb;
    out.glow = in.glow;

    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;

    let sprite = sample_sprite(in);

    if (sprite.s_type == 0) {
        discard;
    }

    out.gb_type = sprite.s_type;
    out.gb_albd = vec4<f32>(sprite.s_albd.rgb * in.tint.rgb, f32(in.sensor_id)/255.0);
    // rotate the normals
    out.gb_norm = vec4<f32>(normalize(rotate2d(-in.rotation) * (sprite.s_norm.xy * 2.0 - 1.0)) * 0.5 + 0.5, sprite.s_norm.z, 0.0);
    out.gb_glow = in.glow;

    return out;
}
