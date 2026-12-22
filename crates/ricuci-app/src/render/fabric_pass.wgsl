// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The fabric pass of the Realistica view (ADR 0023, point 5): the hoop field
// filled with the chosen procedural fabric, with the field grid above it.
//
// WebGL2-safe: one uniform buffer of six vec4 values, a full-screen triangle,
// no storage buffer and no compute. The uniforms are the Rust
// `FabricUniforms` in `render/fabric.rs`:
//   viewport: (width_pt, height_pt, feather_pt, 0)
//   camera:   (center_x_mm, center_y_mm, points_per_mm, 0)
//   field:    (hoop_w_mm, hoop_h_mm, fabric_id, grid_gain)
//   mean:     (r, g, b, a) mean fabric colour, sRGB normalised
//   line:     fine grid colour, sRGB normalised
//   line2:    coarse grid colour, sRGB normalised
//
// The shared weave functions live in `fabric.wgsl` and are prepended to this
// source when the shader module is built.

struct FabricUniforms {
    viewport: vec4<f32>,
    camera: vec4<f32>,
    field: vec4<f32>,
    mean: vec4<f32>,
    line: vec4<f32>,
    line2: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: FabricUniforms;

struct FabricOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle covering the whole callback rectangle; `uv` is in [0, 1] across
// the viewport, origin top-left, y down.
@vertex
fn vs_fabric(@builtin(vertex_index) vi: u32) -> FabricOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let p = positions[vi];
    var out: FabricOut;
    out.clip = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

fn gamma_to_linear_component(c: f32) -> f32 {
    return select(c / 12.92, pow((c + 0.055) / 1.055, 2.4), c > 0.04045);
}

fn gamma_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        gamma_to_linear_component(rgb.x),
        gamma_to_linear_component(rgb.y),
        gamma_to_linear_component(rgb.z)
    );
}

fn fabric_shade(in: FabricOut) -> vec4<f32> {
    let vp = max(u.viewport.xy, vec2<f32>(1e-6, 1e-6));
    let local_pt = in.uv * vp;
    let scale = max(u.camera.z, 1e-5);
    let model = vec2<f32>(
        u.camera.x + (local_pt.x - 0.5 * vp.x) / scale,
        u.camera.y - (local_pt.y - 0.5 * vp.y) / scale
    );
    let half_hoop = 0.5 * u.field.xy;
    if abs(model.x) > half_hoop.x || abs(model.y) > half_hoop.y {
        discard;
    }
    let feather_pt = max(u.viewport.z, 0.25);
    var rgb = fabric_weave(u.field.z, model, scale, feather_pt, u.mean.rgb);
    let fine_visible = select(0.0, 1.0, 2.5 * scale >= 6.0);
    let gx = fabric_grid_axis(model.x, scale, fine_visible, feather_pt);
    let gy = fabric_grid_axis(model.y, scale, fine_visible, feather_pt);
    let fine_cov = max(gx.x, gy.x);
    let coarse_cov = max(gx.y, gy.y);
    let gain = u.field.w;
    rgb = mix(rgb, u.line.rgb, clamp(u.line.a * gain * fine_cov, 0.0, 1.0));
    rgb = mix(rgb, u.line2.rgb, clamp(u.line2.a * gain * coarse_cov, 0.0, 1.0));
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

@fragment
fn fs_fabric_gamma_framebuffer(in: FabricOut) -> @location(0) vec4<f32> {
    return fabric_shade(in);
}

@fragment
fn fs_fabric_linear_framebuffer(in: FabricOut) -> @location(0) vec4<f32> {
    let c = fabric_shade(in);
    return vec4<f32>(gamma_to_linear(c.rgb), c.a);
}
