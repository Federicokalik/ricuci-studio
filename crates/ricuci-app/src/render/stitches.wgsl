// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Stitches of the open design (ADR 0012).
//
// WebGL2-safe: one uniform buffer of four vec4 values, a vertex buffer stepped
// per instance, no storage buffer and no compute. Each instance is 12
// vertices:
// - Punti and Contorni: 0..6 the segment rectangle, 6..12 the dot at `b` for
//   the needle points of the Punti view (collapsed off screen when no dot is
//   wanted);
// - Realistica: 0..6 the soft shadow of the thread, 6..12 the thread. The
//   shadow comes first, so it falls on the earlier stitches and on the
//   fabric, never on its own thread.
//
// The thread of the Realistica view (ADR 0012, point 4): a cylinder 0.40 mm
// wide with a highlight, the twist of its plies as faint diagonal bands, and
// ends that narrow and darken where the needle takes it into the fabric.
//
// The uniforms are the Rust `Uniforms` in `render/mod.rs`, in this order:
//   viewport: (width_pt, height_pt, pixel_pt, 0)
//   camera:   (center_x_mm, center_y_mm, points_per_mm, 0)
//   mode:     (view_mode, playhead, 0, 0)
//   ink2:     (r, g, b, a) sRGB normalised
//
// `playhead` is the first instance drawn faded (the Trama playhead, ADR 0015
// point 7); `u32::MAX` draws every instance sewn. In the Contorni view the
// instances of vector shapes (bit 1 of `kind`) are skipped: the canvas draws
// their true outline (ADR 0015 point 10).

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
    @location(6) @interpolate(flat) fade: f32,
};

// Stitches after the Trama playhead are drawn faded, as in the mockup
// (`op: 0.13`).
const FADED_ALPHA: f32 = 0.13;

fn safe_dir(delta: vec2<f32>) -> vec2<f32> {
    let len = length(delta);
    if len > 1e-6 {
        return delta / len;
    }
    return vec2<f32>(1.0, 0.0);
}

// Thread width in millimetres (ADR 0012).
const THREAD_MM: f32 = 0.40;
// Shadow: offset towards the bottom right (light from the top left) and
// blur, in millimetres; strength of the darkest point.
const SHADOW_OFFSET_MM: f32 = 0.07;
const SHADOW_BLUR_MM: f32 = 0.14;
const SHADOW_ALPHA: f32 = 0.32;
// Length over which the thread narrows into the fabric at each end, in mm.
const END_MM: f32 = 0.30;
// Twist of the plies: one band every TWIST_MM along the thread.
const TWIST_MM: f32 = 0.45;
const TAU: f32 = 6.2831853;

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
    @builtin(instance_index) instance_index: u32,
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
        half_w = 0.5 * max(THREAD_MM * scale, px);
    }

    var out: VertexOutput;
    out.color = color;
    out.seg_a = a_pt;
    out.seg_b = b_pt;
    // Bit 0: jump. Bit 1: the segment of a vector shape (mesh.rs).
    let jump = kind & 1u;
    out.kind = jump;
    out.fade = select(1.0, FADED_ALPHA, instance_index >= u.mode.y);

    var visible = true;
    if jump == 1u && mode != 1u {
        // Jumps are hidden in the Realistica and Contorni views.
        visible = false;
    }
    if mode == 2u && (kind & 2u) != 0u {
        // The Contorni view skips the instances of vector shapes: the canvas
        // draws their true outline (ADR 0015, point 10).
        visible = false;
    }
    let dot_active = mode == 1u && jump == 0u && len > 4.0;

    var pos = a_pt;
    if mode == 0u {
        // Realistica: 0..6 the shadow, 6..12 the thread.
        let c = quad_corner(vi);
        var cap = half_w + margin;
        var origin = a_pt;
        if vi < 6u {
            out.part = 2u;
            let shift = vec2<f32>(SHADOW_OFFSET_MM, SHADOW_OFFSET_MM) * scale;
            origin = a_pt + shift;
            out.seg_a = a_pt + shift;
            out.seg_b = b_pt + shift;
            cap = half_w + SHADOW_BLUR_MM * scale + margin;
        } else {
            out.part = 0u;
        }
        let along = mix(-cap, len + cap, 0.5 * (c.x + 1.0));
        let across = c.y * cap;
        pos = origin + dir * along + nrm * across;
    } else if vi < 6u {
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

    if in.part == 2u {
        // Soft shadow of a Realistica thread.
        if mode != 0u || in.kind != 0u {
            return vec4<f32>(0.0);
        }
        let scale = u.camera.z;
        let half_w = 0.5 * max(THREAD_MM * scale, feather);
        let blur = max(SHADOW_BLUR_MM * scale, feather);
        let d = in.seg_b - in.seg_a;
        let l = length(d);
        let dir_s = safe_dir(d);
        let rel_s = in.pos_pt - in.seg_a;
        let along_s = clamp(dot(rel_s, dir_s), 0.0, l);
        let dist_s = length(rel_s - dir_s * along_s);
        let cov = 1.0 - smoothstep(half_w - blur, half_w + blur, dist_s);
        return vec4<f32>(0.0, 0.0, 0.0, SHADOW_ALPHA * cov);
    }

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
        // Realistica: a capsule of 0.40 mm (at least 1 px) that narrows and
        // darkens where it enters the fabric, with cylindrical shading across
        // the thread, a highlight towards the light and the twist of the plies.
        if in.kind != 0u {
            return vec4<f32>(0.0);
        }
        let scale = max(u.camera.z, 1e-5);
        let full_w = 0.5 * max(THREAD_MM * scale, feather);
        // Distance from the nearer needle point, in millimetres.
        let end_mm = min(clamped, len - clamped) / scale;
        let into = smoothstep(0.0, END_MM, end_mm);
        let half_w = full_w * mix(0.62, 1.0, into);
        let cov = 1.0 - smoothstep(
            half_w - 0.5 * feather,
            half_w + 0.5 * feather,
            dist
        );
        let t = clamp(perp / max(half_w, 1e-5), -1.0, 1.0);
        let n = sqrt(max(0.0, 1.0 - t * t));
        let body = 0.66 + 0.34 * n;
        let h = (t + 0.35) / 0.22;
        let spec = 0.16 * exp(-h * h) * into;
        // The twist: diagonal bands, faded out when the thread is too thin on
        // screen to show them without shimmering.
        let along_mm = clamped / scale;
        let band = 0.5 + 0.5 * cos(TAU * (along_mm / TWIST_MM + 0.55 * t));
        let twist = 0.10 * smoothstep(3.0, 8.0, 2.0 * full_w);
        let shade_k = body * (1.0 - twist + twist * band) * mix(0.62, 1.0, into);
        let rgb = clamp(
            in.color.rgb * shade_k + vec3<f32>(spec),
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
    let c = shade(in);
    return vec4<f32>(c.rgb, c.a * in.fade);
}

@fragment
fn fs_main_linear_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    let c = shade(in);
    return vec4<f32>(gamma_to_linear(c.rgb), c.a * in.fade);
}
