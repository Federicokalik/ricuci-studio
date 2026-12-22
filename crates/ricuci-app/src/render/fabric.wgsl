// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Procedural fabrics under the stitches of the Realistica view (ADR 0023,
// point 5). Shared by the fabric pass and the glass backdrop.
//
// Pure and deterministic: coordinates are model millimetres, colours sRGB
// normalised; the noise is an integer hash, with no seed and no clock.
// WebGL2-safe: no storage buffer, no compute.

const FABRIC_TAU: f32 = 6.2831853;
const FABRIC_PI: f32 = 3.1415927;

// Deterministic hash of an unsigned integer, in [0, 1).
fn fabric_hash_u32(n: u32) -> f32 {
    var x = n;
    x = x ^ (x >> 16u);
    x = x * 2146121005u;
    x = x ^ (x >> 15u);
    x = x * 2221713035u;
    x = x ^ (x >> 16u);
    return f32(x >> 8u) / 16777216.0;
}

// Hash of an integer cell of the model.
fn fabric_hash2(ix: i32, iy: i32) -> f32 {
    let a = bitcast<u32>(ix);
    let b = bitcast<u32>(iy);
    return fabric_hash_u32(a * 374761393u + b * 668265263u + 1013904223u);
}

// Smooth value noise on a unit grid, in [0, 1].
fn fabric_noise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = fabric_hash2(i.x, i.y);
    let b = fabric_hash2(i.x + 1, i.y);
    let c = fabric_hash2(i.x, i.y + 1);
    let d = fabric_hash2(i.x + 1, i.y + 1);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// One yarn section across `f` in [0, 1]: bright in the middle, dark at the
// gaps between threads.
fn fabric_yarn(f: f32) -> f32 {
    return sin(FABRIC_PI * clamp(f, 0.0, 1.0));
}

// Colour of the fabric at `p` (model mm). `mean` is the mean colour of the
// fabric; `points_per_mm` and `feather_pt` give the pixel footprint in mm so
// the weave fades to the mean colour when it is too fine to see.
fn fabric_weave(
    fabric_id: f32,
    p: vec2<f32>,
    points_per_mm: f32,
    feather_pt: f32,
    mean: vec3<f32>,
) -> vec3<f32> {
    let id = i32(round(fabric_id));
    let scale = max(points_per_mm, 1e-5);
    let px_mm = max(feather_pt / scale, 1e-4);

    if id == 1 {
        // Cotton: fine white plain weave, 0.32 mm pitch.
        let pitch = 0.32;
        let fade = 1.0 - smoothstep(pitch * 0.28, pitch * 1.0, px_mm);
        if fade <= 0.001 {
            return mean;
        }
        let q = p / pitch;
        let ci = vec2<i32>(floor(q));
        let f = fract(q);
        let warp = ((ci.x + ci.y) & 1) == 0;
        let across = select(f.x, f.y, warp);
        let along = select(f.y, f.x, warp);
        let tid = select(ci.y, ci.x, warp);
        let prof = fabric_yarn(across);
        let variation = fabric_hash2(tid, select(17, 29, warp));
        let slub = fabric_noise(vec2<f32>(along * 2.0 + f32(tid) * 3.7, f32(tid) * 1.3)) - 0.5;
        let shade = 0.80 + 0.24 * prof + 0.05 * (variation - 0.5) + 0.06 * slub;
        var col = mean * shade;
        col *= select(0.97, 1.02, warp);
        return mix(mean, clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), fade);
    }

    if id == 2 {
        // Linen: irregular plain weave, thicker threads (0.62 mm), with
        // flammé slubs brighter along the yarn.
        let pitch = 0.62;
        let fade = 1.0 - smoothstep(pitch * 0.25, pitch * 0.95, px_mm);
        if fade <= 0.001 {
            return mean;
        }
        let warp_p = vec2<f32>(
            fabric_noise(p * 0.85),
            fabric_noise(p * 0.85 + vec2<f32>(17.3, 9.1))
        ) - 0.5;
        let q = (p + warp_p * 0.45) / pitch;
        let ci = vec2<i32>(floor(q));
        let f = fract(q);
        let warp = ((ci.x + ci.y) & 1) == 0;
        let tid = select(ci.y, ci.x, warp);
        let variation = fabric_hash2(tid, 5);
        let across = select(f.x, f.y, warp);
        let along = select(f.y, f.x, warp);
        let thick = mix(0.55, 0.95, variation);
        let prof = 1.0 - smoothstep(thick * 0.55, thick, abs(across - 0.5) * 2.0);
        let flamme = fabric_noise(vec2<f32>(along * 1.3 + f32(tid) * 9.1, f32(tid) * 1.7));
        let streak = smoothstep(0.62, 0.92, flamme);
        let shade = 0.74 + 0.26 * prof + 0.12 * streak * prof + 0.07 * (variation - 0.5);
        var col = mean * shade;
        col *= select(0.96, 1.03, warp);
        return mix(mean, clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), fade);
    }

    if id == 3 {
        // Denim: 3/1 twill at 45 degrees, indigo warp with white weft flashes.
        let pitch = 0.70;
        let fade = 1.0 - smoothstep(pitch * 0.28, pitch * 0.95, px_mm);
        if fade <= 0.001 {
            return mean;
        }
        let q = p / pitch;
        let ci = vec2<i32>(floor(q));
        let f = fract(q);
        let warp = ((ci.x + ci.y) & 3) != 0;
        let across = select(f.x, f.y, warp);
        let tid = select(ci.y, ci.x, warp);
        let variation = fabric_hash2(tid, 3);
        let prof = fabric_yarn(across);
        let diag = 0.5 + 0.5 * cos(FABRIC_TAU * (p.x + p.y) / (pitch * 4.0));
        let warp_shade = (0.78 + 0.26 * prof + 0.06 * (variation - 0.5)) * (0.94 + 0.10 * diag);
        let warp_col = mean * warp_shade;
        let weft_base = mix(mean, vec3<f32>(0.86, 0.89, 0.93), 0.55);
        let weft_col = weft_base * (0.82 + 0.20 * prof);
        let col = select(weft_col, warp_col, warp);
        return mix(mean, clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), fade);
    }

    if id == 4 {
        // Fleece: dark fine knit, 0.42 mm wales and 0.30 mm courses, with
        // soft fuzz on top.
        let pitch = 0.36;
        let fade = 1.0 - smoothstep(pitch * 0.30, pitch * 1.1, px_mm);
        if fade <= 0.001 {
            return mean;
        }
        let wale_x = p.x / 0.42;
        let fx = fract(wale_x);
        let cx = abs(fx - 0.5) * 2.0;
        let fy = fract(p.y / 0.30 + 0.35 * cos(FABRIC_PI * fx));
        let loopv = abs(fy - 0.5) * 2.0;
        let bump = (1.0 - cx) * (1.0 - 0.55 * loopv);
        let fuzz = 0.55 * fabric_noise(p * 3.2)
            + 0.45 * fabric_noise(p * 8.5 + vec2<f32>(4.0, 11.0));
        let shade = 0.55 + 0.70 * bump + 0.45 * fuzz;
        let col = mean * shade + mean * 0.25 * fuzz;
        return mix(mean, clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), fade);
    }

    if id == 5 {
        // Felt: not woven, soft mottling of fibres.
        let fade = 1.0 - smoothstep(0.35, 1.5, px_mm);
        if fade <= 0.001 {
            return mean;
        }
        let n1 = fabric_noise(p * 1.7);
        let n2 = fabric_noise(p * 5.1 + vec2<f32>(13.7, 5.3));
        let n3 = fabric_noise(p * 0.65 + vec2<f32>(3.1, 17.9));
        let mott = (n1 - 0.5) * 0.22 + (n2 - 0.5) * 0.18 + (n3 - 0.5) * 0.16;
        let col = mean * (1.0 + mott) + vec3<f32>(mott * 0.04);
        return mix(mean, clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), fade);
    }

    if id == 6 {
        // Terry: rings of loops, 1.15 mm pitch, brighter on the loop and
        // darker in the hole at its centre.
        let pitch = 1.15;
        let fade = 1.0 - smoothstep(pitch * 0.30, pitch * 0.95, px_mm);
        if fade <= 0.001 {
            return mean;
        }
        let q = p / pitch;
        let ci = vec2<i32>(floor(q));
        let f = fract(q) - 0.5;
        let jx = (fabric_hash2(ci.x, ci.y) - 0.5) * 0.28;
        let jy = (fabric_hash2(ci.x + 71, ci.y - 37) - 0.5) * 0.28;
        let rel = f - vec2<f32>(jx, jy);
        let r = length(rel);
        let loop_r = 0.24 + 0.08 * fabric_hash2(ci.x - 13, ci.y + 29);
        let d = r - loop_r;
        let band = exp(-(d * d) / 0.006);
        let hole = 1.0 - smoothstep(0.0, loop_r * 0.85, r);
        let light = 0.5 + 0.5 * dot(rel / max(r, 1e-4), vec2<f32>(-0.6, 0.8));
        let shade = 0.72 + 0.34 * band + 0.10 * band * light - 0.22 * hole;
        let col = mean * shade;
        return mix(mean, clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), fade);
    }

    return mean;
}

// Coverage of one grid axis as `(fine, coarse)`, as the canvas and the glass
// backdrop draw it: a line every 2.5 mm, coarse every fourth.
fn fabric_grid_axis(
    coord_mm: f32,
    points_per_mm: f32,
    fine_visible: f32,
    feather_pt: f32,
) -> vec2<f32> {
    let step_mm: f32 = 2.5;
    let index = i32(round(coord_mm / step_mm));
    let dist_pt = abs(coord_mm - f32(index) * step_mm) * points_per_mm;
    let half_w: f32 = 0.5;
    let cov = 1.0 - smoothstep(
        half_w - 0.5 * feather_pt,
        half_w + 0.5 * feather_pt,
        dist_pt
    );
    if (index & 3) == 0 {
        return vec2<f32>(0.0, cov);
    }
    return vec2<f32>(cov * fine_visible, 0.0);
}
