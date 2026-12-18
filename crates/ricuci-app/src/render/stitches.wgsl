// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Stitches of the open design (ADR 0012).
//
// WebGL2-safe: one uniform buffer of four vec4 values, a vertex buffer stepped
// per instance, no storage buffer and no compute. Each instance is 12
// vertices: 0..6 the segment rectangle, 6..12 the dot at `b` for the needle
// points of the Punti view (collapsed off screen when no dot is wanted).
//
// The uniforms are the Rust `Uniforms` in `render/mod.rs`, in this order:
//   viewport: (width_pt, height_pt, pixel_pt, 0)
//   camera:   (center_x_mm, center_y_mm, points_per_mm, 0)
//   mode:     (view_mode, 0, 0, 0)
//   ink2:     (r, g, b, a) sRGB normalised

struct Uniforms {
    viewport: vec4<f32>,
    camera: vec4<f32>,
    mode: vec4<u32>,
    ink2: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VertexOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) pos_pt: vec2<f32>,
    @location(2) seg_a: vec2<f32>,
    @location(3) seg_b: vec2<f32>,
    @location(4) @interpolate(flat) kind: u32,
    @location(5) @interpolate(flat) part: u32,
};

fn safe_dir(delta: vec2<f32>) -> vec2<f32> {
    let len = length(delta);
    if len > 1e-6 {
        return delta / len;
    }
    return vec2<f32>(1.0, 0.0);
}

// The six corners of a quad in [-1, 1]^2, as two triangles.
fn quad_corner(k: u32) -> vec2<f32> {
    let i = k % 6u;
    let x: f32 = select(-1.0, 1.0, i == 1u || i == 2u || i == 4u);
    let y: f32 = select(-1.0, 1.0, i == 2u || i == 4u || i == 5u);
    return vec2<f32>(x, y);
}

// Callback-local points (origin top-left, y down) to NDC of the callback rect.
fn to_clip(p: vec2<f32>) -> vec4<f32> {
    let vp = max(u.viewport.xy, vec2<f32>(1e-6, 1e-6));
    let ndc = vec2<f32>(
        p.x / vp.x * 2.0 - 1.0,
        1.0 - p.y / vp.y * 2.0
    );
    return vec4<f32>(ndc, 0.0, 1.0);
}

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    @location(0) a: vec2<f32>,
    @location(1) b: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) kind: u32,
) -> VertexOutput {
    let mode = u.mode.x;
    let scale = u.camera.z;
    let px = u.viewport.z;
    let center = 0.5 * u.viewport.xy;

    // The camera of `camera.rs`: centre of the rectangle, y up in model mm,
    // y down on screen.
    let a_pt = center + vec2<f32>(a.x - u.camera.x, u.camera.y - a.y) * scale;
    let b_pt = center + vec2<f32>(b.x - u.camera.x, u.camera.y - b.y) * scale;
    let delta = b_pt - a_pt;
    let len = length(delta);
    let dir = safe_dir(delta);
    let nrm = vec2<f32>(-dir.y, dir.x);
    let margin = 0.5 * px;

    var half_w = 0.5;
    if mode == 0u {
        half_w = 0.5 * max(0.40 * scale, px);
    }

    var out: VertexOutput;
    out.color = color;
    out.seg_a = a_pt;
    out.seg_b = b_pt;
    out.kind = kind;

    var visible = true;
    if kind == 1u && mode != 1u {
        // Jumps are hidden in the Realistica and Contorni views.
        visible = false;
    }
    let dot_active = mode == 1u && kind == 0u && len > 4.0;

    var pos = a_pt;
    if vi < 6u {
        out.part = 0u;
        let c = quad_corner(vi);
        let cap = half_w + margin;
        let along = mix(-cap, len + cap, 0.5 * (c.x + 1.0));
        let across = c.y * cap;
        pos = a_pt + dir * along + nrm * across;
    } else {
        out.part = 1u;
        let c = quad_corner(vi);
        let radius = 1.5 + margin;
        pos = b_pt + c * radius;
        if !dot_active {
            visible = false;
        }
    }

    out.pos_pt = pos;
    if visible {
        out.clip = to_clip(pos);
    } else {
        out.clip = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    }
    return out;
}

fn shade(in: VertexOutput) -> vec4<f32> {
    let mode = u.mode.x;
    let feather = u.viewport.z;

    if in.part == 1u {
        if mode != 1u || in.kind != 0u {
            return vec4<f32>(0.0);
        }
        let dist = length(in.pos_pt - in.seg_b);
        let radius = 1.5;
        let cov = 1.0 - smoothstep(
            radius - 0.5 * feather,
            radius + 0.5 * feather,
            dist
        );
        return vec4<f32>(in.color.rgb, in.color.a * cov);
    }

    let delta = in.seg_b - in.seg_a;
    let len = length(delta);
    let dir = safe_dir(delta);
    let nrm = vec2<f32>(-dir.y, dir.x);
    let rel = in.pos_pt - in.seg_a;
    let along = dot(rel, dir);
    let perp = dot(rel, nrm);
    let clamped = clamp(along, 0.0, len);
    let dist = length(vec2<f32>(along - clamped, perp));

    if mode == 0u {
        // Realistica: capsule of 0.40 mm (at least 1 px), cylindrical shading
        // across the thread and a light specular reflection towards one side.
        if in.kind != 0u {
            return vec4<f32>(0.0);
        }
        let half_w = 0.5 * max(0.40 * u.camera.z, feather);
        let cov = 1.0 - smoothstep(
            half_w - 0.5 * feather,
            half_w + 0.5 * feather,
            dist
        );
        let t = clamp(perp / max(half_w, 1e-5), -1.0, 1.0);
        let n = sqrt(max(0.0, 1.0 - t * t));
        let body = 0.70 + 0.30 * n;
        let h = (t + 0.35) / 0.22;
        let spec = 0.16 * exp(-h * h);
        let rgb = clamp(
            in.color.rgb * body + vec3<f32>(spec),
            vec3<f32>(0.0),
            vec3<f32>(1.0)
        );
        return vec4<f32>(rgb, in.color.a * cov);
    }

    // Punti (1) and Contorni (2): a line of 1 logical point.
    let half_w = 0.5;
    var cov = 1.0 - smoothstep(
        half_w - 0.5 * feather,
        half_w + 0.5 * feather,
        dist
    );
    var rgb = in.color.rgb;
    var alpha = in.color.a;

    if mode == 2u {
        if in.kind != 0u {
            return vec4<f32>(0.0);
        }
        alpha = alpha * 0.7;
    } else {
        if in.kind == 1u {
            rgb = u.ink2.rgb;
            alpha = u.ink2.a;
            // Dashed jumps: 4 points on, 3 points off.
            let phase = along - 7.0 * floor(along / 7.0);
            let dash = smoothstep(0.0, feather, phase)
                * (1.0 - smoothstep(4.0 - feather, 4.0, phase));
            cov = cov * dash;
        }
    }

    return vec4<f32>(rgb, alpha * cov);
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
fn fs_main_gamma_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    return shade(in);
}

@fragment
fn fs_main_linear_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let c = shade(in);
    return vec4<f32>(gamma_to_linear(c.rgb), c.a);
}
