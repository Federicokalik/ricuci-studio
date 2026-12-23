// SPDX-License-Identifier: AGPL-3.0-or-later

//! The procedural fabric under the stitches of the Realistica view (ADR 0023,
//! point 5).
//!
//! The fabric pass is a full-screen triangle drawn before the stitch instances
//! in the same callback. The fragment shader (`fabric.wgsl` and
//! `fabric_pass.wgsl`) paints the hoop field only, in model millimetres, so
//! the weave stays at its true size at every zoom and fades to the mean
//! colour when a pixel is larger than a thread. The field grid is drawn by the
//! same pass above the fabric, softer than on the plain field.
//!
//! Colours and patterns are ours, no image and no variable seed: the noise is
//! a hash of integer coordinates.

use eframe::egui::Color32;
use ricuci_doc::Fabric;

/// Bytes of the fabric uniform block: six aligned `vec4` values.
pub const FABRIC_UNIFORM_BYTES: usize = 96;
/// Vertices of the full-screen triangle of the fabric pass.
pub const FABRIC_VERTICES: u32 = 3;
/// Strength of the grid over the fabric, relative to the plain field.
pub const FABRIC_GRID_GAIN: f32 = 0.62;

/// The six aligned `vec4` values of the fabric pass, matching the WGSL
/// struct in `fabric_pass.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FabricUniforms {
    /// `x`, `y`: size of the callback rectangle in points; `z`: one physical
    /// pixel in points; `w`: unused.
    pub viewport: [f32; 4],
    /// `x`, `y`: camera centre in model millimetres; `z`: points per
    /// millimetre; `w`: unused.
    pub camera: [f32; 4],
    /// `x`, `y`: hoop field width and height in millimetres; `z`: fabric id
    /// (`1..=6`, `0` for none); `w`: grid gain over the fabric.
    pub field: [f32; 4],
    /// Mean colour of the fabric, sRGB normalised, and its alpha.
    pub mean: [f32; 4],
    /// Fine grid colour, sRGB normalised.
    pub line: [f32; 4],
    /// Coarse grid colour, sRGB normalised.
    pub line2: [f32; 4],
}

impl FabricUniforms {
    /// Little-endian bytes in the order of the WGSL struct.
    #[must_use]
    pub fn to_bytes(self) -> [u8; FABRIC_UNIFORM_BYTES] {
        let words = [
            self.viewport,
            self.camera,
            self.field,
            self.mean,
            self.line,
            self.line2,
        ];
        let mut out = [0u8; FABRIC_UNIFORM_BYTES];
        for (chunk, word) in out
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(words.into_iter().flatten())
        {
            *chunk = word.to_le_bytes();
        }
        out
    }
}

/// Stable numeric id of the fabric in the shader: `1..=6`, `0` is no fabric.
#[must_use]
pub fn fabric_id(fabric: Fabric) -> u32 {
    match fabric {
        Fabric::Cotton => 1,
        Fabric::Linen => 2,
        Fabric::Denim => 3,
        Fabric::Fleece => 4,
        Fabric::Felt => 5,
        Fabric::Terry => 6,
    }
}

/// Mean colour of the fabric in sRGB, normalised to `0..=1`.
#[must_use]
pub fn fabric_color(fabric: Fabric) -> [f32; 3] {
    let bytes: [u8; 3] = match fabric {
        // Warm white of plain cotton.
        Fabric::Cotton => [0xF2, 0xEE, 0xE5],
        // Natural flax.
        Fabric::Linen => [0xC9, 0xB9, 0x99],
        // Indigo blue of the denim face.
        Fabric::Denim => [0x3B, 0x5A, 0x86],
        // Black sweatshirt fleece.
        Fabric::Fleece => [0x22, 0x22, 0x20],
        // Soft warm grey felt.
        Fabric::Felt => [0x9A, 0x92, 0x86],
        // Off-white terry towel.
        Fabric::Terry => [0xEF, 0xEA, 0xE0],
    };
    [
        f32::from(bytes[0]) / 255.0,
        f32::from(bytes[1]) / 255.0,
        f32::from(bytes[2]) / 255.0,
    ]
}

/// Normalised sRGB colour with its alpha, as the shaders expect it.
fn srgb_normalized(color: Color32) -> [f32; 4] {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        f32::from(a) / 255.0,
    ]
}

/// The uniforms of the fabric pass for one frame and one fabric. Pure
/// function: the same inputs always give the same bytes.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn fabric_uniforms(
    fabric: Fabric,
    viewport_pt: [f32; 2],
    camera_center_mm: [f32; 2],
    points_per_mm: f32,
    feather_pt: f32,
    hoop_mm: [f32; 2],
    line: Color32,
    line2: Color32,
) -> FabricUniforms {
    let mean = fabric_color(fabric);
    FabricUniforms {
        viewport: [viewport_pt[0], viewport_pt[1], feather_pt, 0.0],
        camera: [camera_center_mm[0], camera_center_mm[1], points_per_mm, 0.0],
        field: [
            hoop_mm[0],
            hoop_mm[1],
            fabric_id(fabric) as f32,
            FABRIC_GRID_GAIN,
        ],
        mean: [mean[0], mean[1], mean[2], 1.0],
        line: srgb_normalized(line),
        line2: srgb_normalized(line2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fabric_has_a_distinct_id_and_mean_colour() {
        let mut ids = Vec::new();
        let mut colours = Vec::new();
        for fabric in Fabric::ALL {
            let id = fabric_id(fabric);
            assert!((1..=6).contains(&id));
            assert!(!ids.contains(&id));
            ids.push(id);
            let colour = fabric_color(fabric);
            assert!(colour.iter().all(|&c| (0.0..=1.0).contains(&c)));
            assert!(!colours.contains(&colour));
            colours.push(colour);
        }
    }

    #[test]
    fn the_uniform_bytes_match_the_wgsl_layout() {
        let uniforms = FabricUniforms {
            viewport: [1.0, 2.0, 3.0, 4.0],
            camera: [5.0, 6.0, 7.0, 8.0],
            field: [9.0, 10.0, 11.0, 12.0],
            mean: [13.0, 14.0, 15.0, 16.0],
            line: [17.0, 18.0, 19.0, 20.0],
            line2: [21.0, 22.0, 23.0, 24.0],
        };
        let bytes = uniforms.to_bytes();
        assert_eq!(bytes.len(), FABRIC_UNIFORM_BYTES);
        assert_eq!(&bytes[0..4], &1.0f32.to_le_bytes());
        assert_eq!(&bytes[36..40], &10.0f32.to_le_bytes());
        assert_eq!(&bytes[92..96], &24.0f32.to_le_bytes());
    }

    #[test]
    fn the_uniforms_are_deterministic_and_carry_the_fabric() {
        let line = Color32::from_rgba_unmultiplied(23, 21, 15, 26);
        let line2 = Color32::from_rgba_unmultiplied(23, 21, 15, 51);
        for fabric in Fabric::ALL {
            let a = fabric_uniforms(
                fabric,
                [800.0, 600.0],
                [12.0, -4.0],
                5.0,
                0.25,
                [100.0, 130.0],
                line,
                line2,
            );
            let b = fabric_uniforms(
                fabric,
                [800.0, 600.0],
                [12.0, -4.0],
                5.0,
                0.25,
                [100.0, 130.0],
                line,
                line2,
            );
            assert_eq!(a, b);
            assert_eq!(a.field[0], 100.0);
            assert_eq!(a.field[1], 130.0);
            assert_eq!(a.field[2], fabric_id(fabric) as f32);
            assert_eq!(a.field[3], FABRIC_GRID_GAIN);
            let mean = fabric_color(fabric);
            assert_eq!(&a.mean[..3], &mean);
            assert_eq!(a.mean[3], 1.0);
        }
    }
}
