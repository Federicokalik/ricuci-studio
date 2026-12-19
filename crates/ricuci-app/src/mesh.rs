// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stitch mesh for the GPU (ADR 0012).
//!
//! A machine design becomes one [`SegmentInstance`] per segment. The vertex
//! shader turns each instance into a rectangle on screen, so the CPU builds the
//! mesh once per design and never touches it while the view moves.
//!
//! - **Units.** This is the only place where the preview converts machine
//!   records (0.1 mm, y down) into model millimetres (y up): `x / 10` and
//!   `−y / 10` (ADR 0006). The origin of the records is the centre of the hoop.
//! - **Segments.** A stitch segment joins two consecutive `Stitch` records. A
//!   jump segment ends at a `Jump` record and starts at the record before it.
//!   After `Trim`, `ColorChange`, `Stop` and `End` there is no segment: the next
//!   `Stitch` is only a needle point.
//! - **Colours.** Each `ColorChange` moves to the next thread; `Stop` does not.
//!   A block without a thread takes [`FALLBACK_PALETTE`].
//! - **Order.** Instances follow the sewing order, so a later stitch covers an
//!   earlier one, as on the fabric.
//! - **Objects** (P5, ADR 0015). [`build_from`] also gives, for each object of
//!   the document, the range of its instances ([`InstanceSpan`]), and marks the
//!   instances of vector shapes: the Contorni view skips them and draws the
//!   real outline instead.
//!
//! Byte layout of an instance ([`SegmentInstance::BYTES`], little-endian):
//!
//! | Offset | Field | Type | wgpu vertex format |
//! |---|---|---|---|
//! | 0 | `a` | 2 × f32, mm | `Float32x2` |
//! | 8 | `b` | 2 × f32, mm | `Float32x2` |
//! | 16 | `rgba` | 4 × u8 | `Unorm8x4` |
//! | 20 | `kind` | u32 | `Uint32` |
//!
//! `kind`: bit 0 is the [`SegmentKind`] (0 stitch, 1 jump); bit 1 is set for
//! the instances of a vector shape ([`SegmentInstance::vector`]).

use ricuci_doc::machine::{Command, MachineDesign, Record};
use ricuci_doc::{Document, MachineOutput, ObjectBody, ObjectId};

pub use ricuci_doc::FALLBACK_PALETTE;

/// What a segment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SegmentKind {
    /// Thread between two needle points.
    Stitch,
    /// Move of the frame without stitching.
    Jump,
}

impl SegmentKind {
    /// The value the shader receives.
    #[must_use]
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Stitch => 0,
            Self::Jump => 1,
        }
    }
}

/// One segment of the mesh, in model millimetres (y up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentInstance {
    /// Start of the segment.
    pub a: [f32; 2],
    /// End of the segment, where the needle goes down for a stitch.
    pub b: [f32; 2],
    /// Colour of the thread, alpha 255.
    pub rgba: [u8; 4],
    /// Stitch or jump.
    pub kind: SegmentKind,
    /// The segment belongs to a vector shape, not to a stitch block.
    pub vector: bool,
}

impl SegmentInstance {
    /// Size of one instance in the GPU buffer.
    pub const BYTES: usize = 24;

    /// Appends the instance to `out` in the layout of the module documentation.
    pub fn write_to(&self, out: &mut Vec<u8>) {
        for v in [self.a[0], self.a[1], self.b[0], self.b[1]] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.rgba);
        let kind = self.kind.as_u32() | if self.vector { 2 } else { 0 };
        out.extend_from_slice(&kind.to_le_bytes());
    }
}

/// The instances of one thread, in sewing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorBlock {
    /// Colour of the thread, `0xRRGGBB`.
    pub rgb: u32,
    /// Index of the first instance of the block.
    pub first: usize,
    /// Number of instances of the block.
    pub count: usize,
}

/// The instances of one object of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceSpan {
    /// The object.
    pub id: ObjectId,
    /// Index of its first instance.
    pub first: usize,
    /// Number of its instances.
    pub count: usize,
}

/// Figures of a design, for the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DesignStats {
    /// `Stitch` records: the needle points.
    pub stitches: usize,
    /// `Jump` records.
    pub jumps: usize,
    /// `Trim` records.
    pub trims: usize,
    /// Colour blocks with at least one stitch.
    pub colors: usize,
    /// Width of the records, in millimetres.
    pub width_mm: f64,
    /// Height of the records, in millimetres.
    pub height_mm: f64,
}

/// The mesh of a design.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StitchMesh {
    /// Segments in sewing order.
    pub instances: Vec<SegmentInstance>,
    /// Colour blocks with at least one stitch, in sewing order.
    pub blocks: Vec<ColorBlock>,
    /// `[min_x, min_y, max_x, max_y]` of the records in model millimetres,
    /// `None` for a design without records.
    pub bounds_mm: Option<[f32; 4]>,
    /// Figures of the design.
    pub stats: DesignStats,
    /// The instances of each object, in sewing order; empty for a mesh built
    /// from a machine design alone ([`build`]).
    pub spans: Vec<InstanceSpan>,
}

impl StitchMesh {
    /// The instances as the bytes of the GPU buffer.
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        to_bytes(&self.instances)
    }
}

/// `instances` in the layout of the module documentation.
#[must_use]
pub fn to_bytes(instances: &[SegmentInstance]) -> Vec<u8> {
    let mut out = Vec::with_capacity(instances.len() * SegmentInstance::BYTES);
    for instance in instances {
        instance.write_to(&mut out);
    }
    out
}

/// A machine record in model millimetres, y up.
#[must_use]
pub fn to_mm(record: &Record) -> [f64; 2] {
    [record.x / 10.0, -record.y / 10.0]
}

fn to_f32(p: [f64; 2]) -> [f32; 2] {
    [p[0] as f32, p[1] as f32]
}

fn rgba(rgb: u32) -> [u8; 4] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]
}

/// Builds the mesh of `design` with the rules of the module documentation.
#[must_use]
pub fn build(design: &MachineDesign) -> StitchMesh {
    build_indexed(design).0
}

/// Builds the mesh of the export of `doc`: the mesh of `output.design`, with
/// the instances of each object ([`StitchMesh::spans`]) and the vector shapes
/// marked.
#[must_use]
pub fn build_from(output: &MachineOutput, doc: &Document) -> StitchMesh {
    let (mut mesh, before) = build_indexed(&output.design);
    // One pass over the objects instead of a search per span.
    let shapes: std::collections::HashSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| matches!(o.body, ObjectBody::Shape { .. }))
        .map(|o| o.id)
        .collect();
    for span in &output.spans {
        let (Some(&first), Some(&end)) =
            (before.get(span.records.start), before.get(span.records.end))
        else {
            continue;
        };
        let count = end.saturating_sub(first);
        let vector = shapes.contains(&span.id);
        if vector {
            for instance in mesh.instances.iter_mut().skip(first).take(count) {
                instance.vector = true;
            }
        }
        mesh.spans.push(InstanceSpan {
            id: span.id,
            first,
            count,
        });
    }
    mesh
}

/// The mesh, and for each record index the number of instances before it
/// (one more entry than records).
fn build_indexed(design: &MachineDesign) -> (StitchMesh, Vec<usize>) {
    let mut mesh = StitchMesh::default();
    let mut before = Vec::with_capacity(design.records.len() + 1);
    let mut block = 0usize;
    let block_rgb = |block: usize| {
        design.threads.get(block).map_or_else(
            || FALLBACK_PALETTE[block % FALLBACK_PALETTE.len()],
            |t| t.rgb & 0xFF_FF_FF,
        )
    };
    // Index of the current block in `mesh.blocks`, once it has a stitch.
    let mut open: Option<usize> = None;
    let mut bounds: Option<[f64; 4]> = None;

    for (i, record) in design.records.iter().enumerate() {
        before.push(mesh.instances.len());
        let here = to_mm(record);
        if record.command != Command::End {
            let b = bounds.get_or_insert([here[0], here[1], here[0], here[1]]);
            b[0] = b[0].min(here[0]);
            b[1] = b[1].min(here[1]);
            b[2] = b[2].max(here[0]);
            b[3] = b[3].max(here[1]);
        }
        let previous = i.checked_sub(1).and_then(|p| design.records.get(p));
        match record.command {
            Command::Stitch => {
                mesh.stats.stitches += 1;
                if open.is_none() {
                    mesh.blocks.push(ColorBlock {
                        rgb: block_rgb(block),
                        first: mesh.instances.len(),
                        count: 0,
                    });
                    open = Some(mesh.blocks.len() - 1);
                }
                if let Some(prev) = previous.filter(|p| p.command == Command::Stitch) {
                    push(
                        &mut mesh,
                        open,
                        to_mm(prev),
                        here,
                        block_rgb(block),
                        SegmentKind::Stitch,
                    );
                }
            }
            Command::Jump => {
                mesh.stats.jumps += 1;
                if let Some(prev) = previous {
                    push(
                        &mut mesh,
                        open,
                        to_mm(prev),
                        here,
                        block_rgb(block),
                        SegmentKind::Jump,
                    );
                }
            }
            Command::Trim => mesh.stats.trims += 1,
            Command::ColorChange => {
                block += 1;
                open = None;
            }
            Command::Stop | Command::End => {}
        }
    }

    mesh.stats.colors = mesh.blocks.len();
    if let Some(b) = bounds {
        mesh.stats.width_mm = b[2] - b[0];
        mesh.stats.height_mm = b[3] - b[1];
        mesh.bounds_mm = Some([b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32]);
    }
    before.push(mesh.instances.len());
    (mesh, before)
}

/// Appends one segment and counts it in the open block, if any. A jump before
/// the first stitch of a block belongs to no block.
fn push(
    mesh: &mut StitchMesh,
    open: Option<usize>,
    a: [f64; 2],
    b: [f64; 2],
    rgb: u32,
    kind: SegmentKind,
) {
    mesh.instances.push(SegmentInstance {
        a: to_f32(a),
        b: to_f32(b),
        rgba: rgba(rgb),
        kind,
        vector: false,
    });
    if let Some(block) = open.and_then(|i| mesh.blocks.get_mut(i)) {
        block.count += 1;
    }
}

/// FNV-1a over `bytes`: the hash of the determinism tests.
#[must_use]
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::machine::Thread;

    fn design(records: &[(f64, f64, Command)], threads: &[u32]) -> MachineDesign {
        MachineDesign {
            records: records
                .iter()
                .map(|&(x, y, c)| Record::new(x, y, c))
                .collect(),
            threads: threads.iter().map(|&rgb| Thread::rgb(rgb)).collect(),
            ..MachineDesign::default()
        }
    }

    #[test]
    fn records_become_millimetres_with_y_up() {
        let mesh = build(&design(
            &[(0.0, 0.0, Command::Stitch), (125.0, -40.0, Command::Stitch)],
            &[0x11_22_33],
        ));
        assert_eq!(mesh.instances.len(), 1);
        assert_eq!(mesh.instances[0].a, [0.0, 0.0]);
        assert_eq!(mesh.instances[0].b, [12.5, 4.0]);
        assert_eq!(mesh.instances[0].rgba, [0x11, 0x22, 0x33, 255]);
        assert_eq!(mesh.bounds_mm, Some([0.0, 0.0, 12.5, 4.0]));
        assert_eq!(mesh.stats.width_mm, 12.5);
        assert_eq!(mesh.stats.height_mm, 4.0);
    }

    #[test]
    fn trims_and_colour_changes_break_the_thread() {
        use Command::*;
        let mesh = build(&design(
            &[
                (0.0, 0.0, Stitch),
                (10.0, 0.0, Stitch),
                (10.0, 0.0, Trim),
                (50.0, 0.0, Jump),
                (50.0, 0.0, Stitch),
                (60.0, 0.0, Stitch),
                (60.0, 0.0, ColorChange),
                (70.0, 0.0, Stitch),
                (80.0, 0.0, Stitch),
                (80.0, 0.0, Stop),
                (90.0, 0.0, Stitch),
                (100.0, 0.0, Stitch),
                (100.0, 0.0, End),
            ],
            &[0xAA_00_00, 0x00_BB_00],
        ));
        let kinds: Vec<_> = mesh.instances.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                SegmentKind::Stitch, // 0 → 10
                SegmentKind::Jump,   // 10 → 50
                SegmentKind::Stitch, // 50 → 60
                SegmentKind::Stitch, // 70 → 80 (no segment from the change)
                SegmentKind::Stitch, // 90 → 100 (no segment across the stop)
            ]
        );
        assert_eq!(mesh.instances[3].a, [7.0, 0.0]);
        assert_eq!(mesh.instances[4].a, [9.0, 0.0]);
        assert_eq!(mesh.instances[0].rgba, [0xAA, 0, 0, 255]);
        // The stop keeps the thread: same colour after it.
        assert_eq!(mesh.instances[4].rgba, [0, 0xBB, 0, 255]);
        assert_eq!(
            mesh.blocks,
            [
                ColorBlock {
                    rgb: 0xAA_00_00,
                    first: 0,
                    count: 3
                },
                ColorBlock {
                    rgb: 0x00_BB_00,
                    first: 3,
                    count: 2
                },
            ]
        );
        assert_eq!(mesh.stats.stitches, 8);
        assert_eq!(mesh.stats.jumps, 1);
        assert_eq!(mesh.stats.trims, 1);
        assert_eq!(mesh.stats.colors, 2);
    }

    #[test]
    fn missing_threads_take_the_fallback_palette() {
        use Command::*;
        let mesh = build(&design(
            &[
                (0.0, 0.0, Stitch),
                (1.0, 0.0, Stitch),
                (1.0, 0.0, ColorChange),
                (2.0, 0.0, Stitch),
                (3.0, 0.0, Stitch),
            ],
            &[],
        ));
        assert_eq!(mesh.blocks[0].rgb, FALLBACK_PALETTE[0]);
        assert_eq!(mesh.blocks[1].rgb, FALLBACK_PALETTE[1]);
    }

    #[test]
    fn an_empty_design_has_an_empty_mesh() {
        let mesh = build(&MachineDesign::default());
        assert!(mesh.instances.is_empty());
        assert_eq!(mesh.bounds_mm, None);
        assert_eq!(mesh.stats, DesignStats::default());
    }

    #[test]
    fn the_buffer_layout_is_fixed() {
        let instance = SegmentInstance {
            a: [1.0, -2.0],
            b: [0.5, 0.0],
            rgba: [1, 2, 3, 255],
            kind: SegmentKind::Jump,
            vector: false,
        };
        let bytes = to_bytes(&[instance]);
        assert_eq!(bytes.len(), SegmentInstance::BYTES);
        assert_eq!(&bytes[0..4], &1.0f32.to_le_bytes());
        assert_eq!(&bytes[4..8], &(-2.0f32).to_le_bytes());
        assert_eq!(&bytes[8..12], &0.5f32.to_le_bytes());
        assert_eq!(&bytes[16..20], &[1, 2, 3, 255]);
        assert_eq!(&bytes[20..24], &1u32.to_le_bytes());
        let vector = to_bytes(&[SegmentInstance {
            vector: true,
            ..instance
        }]);
        assert_eq!(&vector[20..24], &3u32.to_le_bytes());
    }

    #[test]
    fn objects_get_their_instances_and_shapes_are_marked() {
        use ricuci_doc::{BlockKind, BlockPoint, Object, StitchCache, Vec2};
        let block = |id: u64, xs: &[f64]| Object {
            id: ObjectId(id),
            name: String::new(),
            thread: None,
            body: ObjectBody::StitchBlock {
                points: xs
                    .iter()
                    .map(|&x| BlockPoint {
                        pos: Vec2::new(x, 0.0),
                        kind: BlockKind::Stitch,
                    })
                    .collect(),
                color_change_at: None,
            },
        };
        let mut doc = Document::new();
        doc.objects = vec![block(0, &[0.0, 1.0, 2.0]), block(1, &[3.0, 4.0])];
        let output = doc.to_machine(&mut StitchCache::new());
        let mesh = build_from(&output, &doc);
        assert_eq!(
            mesh.spans,
            [
                InstanceSpan {
                    id: ObjectId(0),
                    first: 0,
                    count: 2
                },
                InstanceSpan {
                    id: ObjectId(1),
                    first: 2,
                    count: 1
                },
            ]
        );
        assert!(mesh.instances.iter().all(|i| !i.vector));
    }

    #[test]
    fn the_mesh_of_the_synthetic_design_is_deterministic() {
        let mesh = build(&crate::bench_design::synthetic(50_000));
        assert_eq!(mesh.stats.stitches, 50_000);
        assert_eq!(mesh.stats.colors, 8);
        assert_eq!(
            fnv1a(&mesh.bytes()),
            MESH_HASH_50K,
            "update only on purpose"
        );
    }

    /// Hash of the mesh of `synthetic(50_000)`.
    const MESH_HASH_50K: u64 = 0x1dd3_8c47_61e1_ae79;
}
