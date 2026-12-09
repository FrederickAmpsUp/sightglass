// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::uniforms::uniforms;

@group(1) @binding(0)
var gb_type: texture_2d<u32>;
@group(1) @binding(1)
var gb_albd: texture_2d<f32>;
@group(1) @binding(2)
var gb_norm: texture_2d<f32>;

struct GBufferSample {
    gb_type: u32,
    gb_albd: vec4<f32>,
    gb_norm: vec2<f32>
}

const INTERPOLATE_NORMS = true;

fn sample_gbuffer(wpos: vec2<f32>) -> GBufferSample {
    let tpos = vec2<f32>(wpos.x, 1024.0 - wpos.y);
    let pxl = vec2<i32>(tpos);

    let s_type = textureLoad(gb_type, pxl, 0).r;
    let s_albd = textureLoad(gb_albd, pxl, 0);

    var s_norm: vec2<f32>;
    if (INTERPOLATE_NORMS) {
        let pxl = vec2<i32>(tpos-0.5);
        var norm_sum = vec2<f32>(0.0);

        let e = vec2<i32>(0, 1);

        let offsets = array<vec2<i32>, 4>(
            e.xx, e.yx, e.xy, e.yy
        );

        let fr = fract(tpos-0.5);
        let weights = array<f32, 4>(
            (1.0 - fr.x) * (1.0 - fr.y),
            fr.x * (1.0 - fr.y),
            (1.0 - fr.x) * fr.y,
            fr.x * fr.y,
        );

        for (var i = 0; i < 4; i++) {
            let this_type = textureLoad(gb_type, pxl + offsets[i], 0).r;
            norm_sum += (textureLoad(gb_norm, pxl + offsets[i], 0).xy * 2.0 - 1.0) * weights[i] * f32(this_type == s_type);
        }

        s_norm = normalize(norm_sum);
    } else {
        s_norm = textureLoad(gb_norm, pxl, 0).xy * 2.0 - 1.0;
    }

    s_norm = vec2<f32>(s_norm.x, -s_norm.y);

    return GBufferSample(s_type, s_albd, s_norm);
}
