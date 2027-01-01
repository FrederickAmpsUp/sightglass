// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

import package::{raymarch::march, uniforms::uniforms, gbuffer_sample::{sample_gbuffer, GBufferSample}, rotate::rotate2d};
import package::materials::{
    MATERIAL_NONE, MATERIAL_REFLECTOR, MATERIAL_ABSORBER,
    MATERIAL_REFRACTOR, MATERIAL_DIFFUSER, MATERIAL_SENSOR,
    REFRACTOR_IOR, get_ior,
    is_transparent
};

import package::random::{random1,random_in_unit_circle};

struct DrawIndirectArgs {
    vertex_count: atomic<u32>,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
}

struct SegmentVertex {
    position: vec2<f32>,
    color_rg: vec2<f32>,
    color_ba: vec2<f32>,
}

struct Light {
    kind_size: u32,
    rotation: f32,
    position: vec2<f32>,
    color: vec4<f32>
}

struct WorkgroupArgs {
    light_id: u32,
}

struct LightBuffer {
    lights: array<Light, 32>,
    wg_args: array<WorkgroupArgs>
}

@group(2) @binding(0)
var<storage, read_write> indirect_args: DrawIndirectArgs;
@group(2) @binding(1)
var<storage, read_write> vertices: array<SegmentVertex>;
@group(2) @binding(2)
var<storage, read> light_buffer: LightBuffer;

@group(3) @binding(0)
var<storage, read_write> sensors: array<array<atomic<u32>, 4>>;

const MAX_SEGMENTS_PER_THREAD = 10u;

var<private> local_vertices: array<SegmentVertex, 2*MAX_SEGMENTS_PER_THREAD>;
var<private> local_vertex_count = 0u;

fn add_sensor(id: u32, color: vec4<f32>) {
    for (var i = 0; i < 4; i++) {
        var old_bits = atomicLoad(&sensors[id][i]);

        loop {
            let new_float = bitcast<f32>(old_bits) + color[i];
            let new_bits = bitcast<u32>(new_float);

            let res = atomicCompareExchangeWeak(&sensors[id][i], old_bits, new_bits);

            if (res.exchanged) {
                break;
            }
            old_bits = res.old_value;
        }
    }
}

fn push_vertex(position: vec2<f32>, color: vec4<f32>) {
    let vert = SegmentVertex(position, color.rg, color.ba);

    if (local_vertex_count < 2*MAX_SEGMENTS_PER_THREAD) {
      local_vertices[local_vertex_count] = vert;
      local_vertex_count++;
    }
}

fn unpack_u16x2(packed: u32) -> vec2<u32> {
    return vec2<u32>(
        packed & 0xFFFFu,
        (packed >> 16u) & 0xFFFFu
    );
}

@compute @workgroup_size(64)
fn cs_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(global_invocation_id) gid: vec3<u32>
) {
    let index = gid.x;

    let u_total_invocations = uniforms.light_segment_workgroups * 64;
    let total_invocations = f32(u_total_invocations);

    var seed = index + u32(uniforms.time * 512.0) * u_total_invocations;

    var light = light_buffer.lights[light_buffer.wg_args[wid.x].light_id];
    let light_kind_size = unpack_u16x2(light.kind_size);
    let light_kind = light_kind_size.x;
    let light_size = light_kind_size.y;

    light.position = floor(light.position) + 0.5;

    var ray_pos: vec2<f32>;
    var rd: vec2<f32>;

    var intensity = light.color.a;

    if (light_kind == 0) {
        // area light
        let width = f32(light_size);

        let right = vec2<f32>(cos(light.rotation), sin(light.rotation));

        let x = random1(&seed) - 0.5;

        ray_pos = light.position + width * right * x;
        rd = vec2<f32>(-right.y, right.x);

        intensity *= width;
    } else if (light_kind == 1) {
        // spot light
        let x = random1(&seed) - 0.5;

        let theta_width = f32(light_size) * (6.28318 / 65536.0);
        let theta_base = light.rotation;

        let theta = theta_base + x * theta_width;

        ray_pos = light.position;
        rd = vec2<f32>(-sin(theta), cos(theta));

        intensity *= theta_width;
    } else {
        return;
    }

    var color = vec4<f32>(light.color.rgb * intensity, 1.0);

    let channel = (index + u32(random1(&seed) * 512.0)) % 3;
    var col_channel = vec3<f32>(f32(channel == 0), f32(channel == 1), f32(channel == 2));
    var picked_channel = false;

    var mat_type = 0u;//sample_gbuffer(ray_pos).gb_type;
    var ior = get_ior(mat_type, channel);

    var norm: vec2<f32>;
    var albd: vec4<f32>;
    var gbuffer_sample: GBufferSample;
    var next_pos: vec2<f32>;

    // as many ray steps as we can afford (early terminated on ray miss)
    while (local_vertex_count < 2*MAX_SEGMENTS_PER_THREAD) {
        push_vertex(ray_pos, color);
        if (!march(&ray_pos, rd, mat_type, &norm, &albd, &gbuffer_sample, &next_pos)) { 
            push_vertex(ray_pos, color);
            break;
        }

        if (gbuffer_sample.gb_type == MATERIAL_DIFFUSER) {
            push_vertex(next_pos, color);
        } else {
            push_vertex(ray_pos, color);
        }
       
        if (gbuffer_sample.gb_albd.w > 0.0) {
            let id = u32(floor(gbuffer_sample.gb_albd.w*255.0));
            add_sensor(id, color);
        }
        color *= vec4<f32>(albd.rgb, 1.0);

        let new_mat_type = gbuffer_sample.gb_type;
        let new_ior = get_ior(new_mat_type, channel);

        // make rd and norm point in the same direction
        norm *= -sign(dot(rd, norm));

        if (is_transparent(mat_type) && is_transparent(new_mat_type)) {
            if (!picked_channel) {
                color *= vec4<f32>(col_channel, 1.0/3.0)*3.0; // we have to pick a channel at this point for dispersion to work
                picked_channel = true;
            }
            let refracted = refract(rd, norm, ior / new_ior);
            if (dot(refracted, refracted) < 0.5) { // total internal reflection
                rd = reflect(rd, norm);
            } else { // border transition
                rd = refracted;
                mat_type = new_mat_type;
                ior = new_ior;
            }
        } else {
            // we are hitting a solid object

            switch new_mat_type {
                case MATERIAL_REFLECTOR: {
                    rd = reflect(rd, norm);
                }
                case MATERIAL_DIFFUSER : {
                    rd = normalize(random_in_unit_circle(&seed) + norm);
                    rd *= sign(dot(rd, norm));
                }

                default: {}
            }

            if (new_mat_type == MATERIAL_ABSORBER || new_mat_type == MATERIAL_SENSOR) {
                break;
            }

            //mat_type = new_mat_type;
            //ior = new_ior;
        }
    }

    let base_idx = atomicAdd(&indirect_args.vertex_count, local_vertex_count);

    for (var i = 0u; i < local_vertex_count; i++) {
        vertices[base_idx + i] = local_vertices[i];
    }
}
