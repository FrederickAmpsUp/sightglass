// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

@group(0) @binding(0) var mip0: texture_2d<f32>;
@group(0) @binding(1) var mip1: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var mip2: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var mip3: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var mip4: texture_storage_2d<rgba16float, write>;

var<workgroup> tile: array<array<vec4<f32>, 8>, 8>;

@compute
@workgroup_size(8, 8, 1)
fn cs_main(
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(workgroup_id) wid: vec3<u32>) {
    const o = vec2<u32>(0, 1);
   
        // consistency
    if (lid.x < 8u && lid.y < 8u) {
        let base = wid.xy * 16u + lid.xy * 2u;
        let c = (
            textureLoad(mip0, base + o.xx, 0) +
            textureLoad(mip0, base + o.xy, 0) +
            textureLoad(mip0, base + o.yx, 0) +
            textureLoad(mip0, base + o.yy, 0)
        ) * 0.25;

        let dst = wid.xy * 8u + lid.xy;
        textureStore(mip1, dst, c);
        tile[lid.y][lid.x] = c;
    }
    workgroupBarrier();

    if (lid.x < 4u && lid.y < 4u) {
        let base = lid.xy * 2u;
        let c = (
            tile[base.y+0][base.x+0] +
            tile[base.y+0][base.x+1] +
            tile[base.y+1][base.x+0] +
            tile[base.y+1][base.x+1]
        ) * 0.25;

        let dst = wid.xy * 4u + lid.xy;
        textureStore(mip2, dst, c);
        tile[lid.y][lid.x] = c;
    }
    workgroupBarrier();

    if (lid.x < 2u && lid.y < 2u) {
        let base = lid.xy * 2u;
        let c = (
            tile[base.y+0][base.x+0] +
            tile[base.y+0][base.x+1] +
            tile[base.y+1][base.x+0] +
            tile[base.y+1][base.x+1]
        ) * 0.25;

        let dst = wid.xy * 2u + lid.xy;
        textureStore(mip3, dst, c);
        tile[lid.y][lid.x] = c;
    }
    workgroupBarrier();

    if (lid.x < 1u && lid.y < 1u) {
        let base = lid.xy * 2u;
        let c = (
            tile[base.y+0][base.x+0] +
            tile[base.y+0][base.x+1] +
            tile[base.y+1][base.x+0] +
            tile[base.y+1][base.x+1]
        ) * 0.25;

        let dst = wid.xy * 1u + lid.xy;
        textureStore(mip4, dst, c);
        tile[lid.y][lid.x] = c;
    }
}
