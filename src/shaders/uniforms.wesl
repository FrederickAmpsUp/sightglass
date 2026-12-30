// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

struct Uniforms {
    time: f32,
    brightness: f32,
    _pad0: f32,
    light_segment_workgroups: u32,

    viewport_center: vec2<f32>,
    viewport_size: vec2<f32>,
}

@group(0) @binding(0)
var<uniform> uniforms: Uniforms;
