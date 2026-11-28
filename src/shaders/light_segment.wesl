// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{raymarch::march, uniforms::uniforms, gbuffer_sample::{sample_gbuffer, GBufferSample}};
import package::materials::{
    MATERIAL_NONE, MATERIAL_REFLECTOR, MATERIAL_RESERVED,
    MATERIAL_REFRACTOR, MATERIAL_DIFFUSER, REFRACTOR_IOR, get_ior,
    is_transparent
};
import package::lygia::generative::random::random::random;

struct DrawIndirectArgs {
    vertex_count: atomic<u32>,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
}

struct SegmentVertex {
    x: f32,
    y: f32, // if these are in a vec2 the struct aligns to 16 bytes and everything explodes
    color: u32, // rgba8unorm packed
}

@group(2) @binding(0)
var<storage, read_write> indirect_args: DrawIndirectArgs;
@group(2) @binding(1)
var<storage, read_write> vertices: array<SegmentVertex>;

const MAX_SEGMENTS_PER_THREAD = 10u;

var<private> local_vertices: array<SegmentVertex, 2*MAX_SEGMENTS_PER_THREAD>;
var<private> local_vertex_count = 0u;

fn push_vertex(position: vec2<f32>, color: vec4<f32>) {
    let vert = SegmentVertex(position.x, position.y, pack4x8unorm(color));

    if (local_vertex_count < 2*MAX_SEGMENTS_PER_THREAD) {
      local_vertices[local_vertex_count] = vert;
      local_vertex_count++;
    }
}

@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let index = gid.x;

    let total_invocations = (f32(uniforms.light_segment_workgroups) * 64.0);

    let theta = 6.28318 * f32(index) / total_invocations
        + (random(f32(index) + uniforms.time) * 2.0 - 1.0) * (3.14159 / total_invocations);

    var rd = normalize(vec2<f32>(cos(theta), sin(theta)));

    var ray_pos = vec2<f32>(512.0, 512.0/* + sin(uniforms.time) * 16.0*/);

    //var rd = vec2<f32>(-1.0, 0.0);
    //var ray_pos = vec2<f32>(512.0, 512.0+2.0*random(f32(index)+uniforms.time));

        // this is for spectral dispersion (later)
    let channel = (index + u32(random(uniforms.time) * 512.0)) % 3;
    let color_mag = 64.0 / total_invocations;
    var color = vec4<f32>(color_mag * f32(channel == 0), color_mag * f32(channel == 1), color_mag * f32(channel == 2), 1.0/3.0) * 3.0;
    //var color = vec4<f32>(color_mag, color_mag, color_mag, 1.0);

    var mat_type = sample_gbuffer(ray_pos).gb_type;
    var ior = get_ior(mat_type, channel);

    var norm: vec2<f32>;
    var albd: vec3<f32>;
    var gbuffer_sample: GBufferSample;

    // as many ray steps as we can afford (early terminated on ray miss)
    while (local_vertex_count < 2*MAX_SEGMENTS_PER_THREAD) {
        push_vertex(ray_pos, color);
        if (!march(&ray_pos, rd, mat_type, &norm, &albd, &gbuffer_sample)) { 
            push_vertex(ray_pos, color);
            break;
        }
        push_vertex(ray_pos, color);
        
        color *= vec4<f32>(albd, 1.0);

        let new_mat_type = gbuffer_sample.gb_type;
        let new_ior = get_ior(new_mat_type, channel);

        norm *= -sign(dot(rd, norm));

        if (is_transparent(mat_type) && is_transparent(new_mat_type)) {
            let refracted = refract(rd, norm, ior / new_ior);
            if (dot(refracted, refracted) < 0.5) { // total internal reflection
                rd = reflect(rd, norm);
                //ray_pos += rd; // move out of the refractor
            } else { // border transition
                rd = refracted;
                mat_type = new_mat_type;
                ior = new_ior;
            }
        } else {
            // we are hitting a solid object

            switch new_mat_type {
                case MATERIAL_REFLECTOR: {
                    break;
                    // TODO
                }
                case MATERIAL_RESERVED : {
                    // TODO
                }
                case MATERIAL_DIFFUSER : {
                    // TODO
                }

                default: {}
            }
            if (new_mat_type == MATERIAL_DIFFUSER) { break; }

            mat_type = new_mat_type;
            ior = new_ior;
        }
    }

    let base_idx = atomicAdd(&indirect_args.vertex_count, local_vertex_count);

    for (var i = 0u; i < local_vertex_count; i++) {
        vertices[base_idx + i] = local_vertices[i];
    }
}
