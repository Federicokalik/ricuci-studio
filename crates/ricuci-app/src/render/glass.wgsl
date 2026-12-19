// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The blurred glass backdrop of the floating panels (ADR 0015, point 2).
//
// WebGL2-safe: one uniform buffer of eight vec4 values, one render target
// texture (Rgba8Unorm, filterable), one sampler; no storage buffer and no
// compute. The same uniform struct carries the parameters of the three stages:
// - background: the stage, the hoop field and its grid (every 2.5 mm in `line`,
//   every 10 mm in `line2`, as the canvas draws them);
// - blur: a separable Gaussian in two passes (horizontal and vertical);
// - display: the part of the blurred texture under a floating panel, masked to
//   its rounded corners, written into the main target.
//
// The uniforms are the Rust `GlassUniforms` in `render/glass.rs`:
//   a, b, c, d, e, f, g, h: eight vec4<f32> values.

struct GlassUniforms {
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
    e: vec4<f32>,
    f: vec4<f32>,
    g: vec4<f32>,
    h: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: GlassUniforms;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var tex_sampler: sampler;

struct FullscreenOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle covering the whole viewport. `uv` is in [0, 1] across the
// viewport, origin top-left, y down.
@vertex
fn vs_fullscreen(@builtin(vertex_index) vi: u32) -> FullscreenOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let p = positions[vi];
    var out: FullscreenOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

// Coverage of the grid on one axis, as `(fine, coarse)`.
fn grid_axis(coord_mm: f32, scale: f32, fine_visible: bool, feather_pt: f32) -> vec2<f32> {
    let step_mm: f32 = 2.5;
    let index = i32(round(coord_mm / step_mm));
    let dist_pt = abs(coord_mm - f32(index) * step_mm) * scale;
    let half_w: f32 = 0.5;
    let cov = 1.0 - smoothstep(
        half_w - 0.5 * feather_pt,
        half_w + 0.5 * feather_pt,
        dist_pt
    );
    if (index % 4) == 0 {
        return vec2<f32>(0.0, cov);
    }
    if fine_visible {
        return vec2<f32>(cov, 0.0);
    }
    return vec2<f32>(0.0, 0.0);
}

// The canvas background: stage, hoop field and grid, with the canvas camera.
@fragment
fn fs_background(in: FullscreenOut) -> @location(0) vec4<f32> {
    // a: (screen_w_pt, screen_h_pt, canvas_min_x_pt, canvas_min_y_pt)
    // b: (canvas_w_pt, canvas_h_pt, camera_center_x_mm, camera_center_y_mm)
    // c: (points_per_mm, hoop_w_mm, hoop_h_mm, feather_pt_half_res)
    // d: stage, e: field, f: fine line, g: coarse line (sRGB normalised).
    let screen_pt = in.uv * u.a.xy;
    let canvas_min = u.a.zw;
    let canvas_size = u.b.xy;
    let local = screen_pt - canvas_min;
    let cam = u.b.zw;
    let scale = max(u.c.x, 1e-5);
    let half_hoop = 0.5 * u.c.yz;
    let feather = max(u.c.w, 0.25);

    let in_canvas = local.x >= 0.0 && local.y >= 0.0
        && local.x <= canvas_size.x && local.y <= canvas_size.y;
    let model = vec2<f32>(
        cam.x + (local.x - 0.5 * canvas_size.x) / scale,
        cam.y - (local.y - 0.5 * canvas_size.y) / scale
    );
    let in_field = in_canvas
        && abs(model.x) <= half_hoop.x
        && abs(model.y) <= half_hoop.y;

    var color = u.d.rgb;
    if in_field {
        var base = u.e.rgb;
        let fine_visible = 2.5 * scale >= 6.0;
        let gx = grid_axis(model.x, scale, fine_visible, feather);
        let gy = grid_axis(model.y, scale, fine_visible, feather);
        let fine_cov = max(gx.x, gy.x);
        let coarse_cov = max(gx.y, gy.y);
        base = mix(base, u.f.rgb, u.f.a * fine_cov);
        base = mix(base, u.g.rgb, u.g.a * coarse_cov);
        color = base;
    }
    return vec4<f32>(color, 1.0);
}

// One separable Gaussian pass: center weight in `b.x`, pairs at distance
// 1..6 in `b.yzw` and `c.xyz` (the kernel has radius 6 at half resolution).
fn blur_sample(uv: vec2<f32>, dir: vec2<f32>) -> vec4<f32> {
    var acc = textureSample(tex, tex_sampler, uv) * u.b.x;
    acc += (textureSample(tex, tex_sampler, uv + dir * 1.0)
        + textureSample(tex, tex_sampler, uv - dir * 1.0)) * u.b.y;
    acc += (textureSample(tex, tex_sampler, uv + dir * 2.0)
        + textureSample(tex, tex_sampler, uv - dir * 2.0)) * u.b.z;
    acc += (textureSample(tex, tex_sampler, uv + dir * 3.0)
        + textureSample(tex, tex_sampler, uv - dir * 3.0)) * u.b.w;
    acc += (textureSample(tex, tex_sampler, uv + dir * 4.0)
        + textureSample(tex, tex_sampler, uv - dir * 4.0)) * u.c.x;
    acc += (textureSample(tex, tex_sampler, uv + dir * 5.0)
        + textureSample(tex, tex_sampler, uv - dir * 5.0)) * u.c.y;
    acc += (textureSample(tex, tex_sampler, uv + dir * 6.0)
        + textureSample(tex, tex_sampler, uv - dir * 6.0)) * u.c.z;
    return acc;
}

@fragment
fn fs_blur_h(in: FullscreenOut) -> @location(0) vec4<f32> {
    return blur_sample(in.uv, vec2<f32>(u.a.x, 0.0));
}

@fragment
fn fs_blur_v(in: FullscreenOut) -> @location(0) vec4<f32> {
    return blur_sample(in.uv, vec2<f32>(0.0, u.a.w));
}

// The blurred canvas under one panel, with its rounded corners.
fn display_color(in: FullscreenOut) -> vec4<f32> {
    // a: (rect_min_x_pt, rect_min_y_pt, rect_w_pt, rect_h_pt)
    // b: (tex_scale_x, tex_scale_y, feather_pt, 0)
    // c: corner radii (nw, ne, sw, se), points.
    let rect = u.a;
    let size = rect.zw;
    let local = in.uv * size;
    let screen_pt = rect.xy + local;
    let tex_uv = screen_pt * u.b.xy;
    let col = textureSample(tex, tex_sampler, tex_uv);

    let center = 0.5 * size;
    var radius = u.c.x;
    if local.y < center.y {
        if local.x < center.x {
            radius = u.c.x;
        } else {
            radius = u.c.y;
        }
    } else {
        if local.x < center.x {
            radius = u.c.z;
        } else {
            radius = u.c.w;
        }
    }
    let q = abs(local - center) - (center - vec2<f32>(radius, radius));
    let d = length(max(q, vec2<f32>(0.0)))
        + min(max(q.x, q.y), 0.0)
        - radius;
    let feather = max(u.b.z, 0.25);
    let coverage = 1.0 - smoothstep(-feather, feather, d);
    return vec4<f32>(col.rgb, col.a * coverage);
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

@fragment
fn fs_display_gamma_framebuffer(in: FullscreenOut) -> @location(0) vec4<f32> {
    return display_color(in);
}

@fragment
fn fs_display_linear_framebuffer(in: FullscreenOut) -> @location(0) vec4<f32> {
    let c = display_color(in);
    return vec4<f32>(gamma_to_linear(c.rgb), c.a);
}
