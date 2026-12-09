// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

fn pcg(v_in: u32) -> u32 {
    let state = v_in * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn random1(seed: ptr<function, u32>) -> f32 {
    *seed = pcg(*seed);
    return f32(*seed) / 4294967296.0;
}

fn random21(seed: ptr<function, u32>) -> vec2f {
    let x = pcg(*seed);
    *seed = pcg(x);
    return vec2f(f32(x), f32(*seed)) * (1.0 / 4294967296.0);
}

fn random_in_unit_circle(seed: ptr<function, u32>) -> vec2f {
    var r = vec2f(0.0);
    for (var i = 0u; i < 8u; i++) {
        r = random21(seed) * 2.0 - 1.0;
        if (dot(r, r) <= 1.0) {
            return r;
        }
    }
    return r;
}

