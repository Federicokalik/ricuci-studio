// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machine design: what an embroidery machine file holds (ADR 0011).
//!
//! `ricuci-formats` reads every machine format into a [`MachineDesign`] and
//! writes one back. From P5 the document uses it for the stitch block of an
//! imported file.
//!
//! Units and axes:
//! - coordinates are absolute, in 0.1 mm, with y pointing down (the
//!   convention of pyembroidery and of the TypeScript converter);
//! - they are `f64` because some formats are finer than 0.1 mm (VP3 stores
//!   0.01 mm, PCS 1/6 mm). Writers quantize.

/// One machine command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    /// Needle down at the position.
    Stitch,
    /// Move without stitching.
    Jump,
    /// Cut the thread.
    Trim,
    /// Change to the next thread.
    ColorChange,
    /// Stop the machine, same thread.
    Stop,
    /// End of the design. Readers drop the final `End`.
    End,
}

/// One record of the stitch list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Record {
    /// Absolute x, in 0.1 mm.
    pub x: f64,
    /// Absolute y, in 0.1 mm, pointing down.
    pub y: f64,
    /// What the machine does at this position.
    pub command: Command,
}

impl Record {
    /// A record at `(x, y)`.
    #[must_use]
    pub const fn new(x: f64, y: f64, command: Command) -> Self {
        Self { x, y, command }
    }
}

/// One thread of the design. The n-th colour block uses the n-th thread.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Thread {
    /// Colour as `0xRRGGBB`.
    pub rgb: u32,
    /// Catalogue code of the thread, as the file stores it.
    pub catalog: Option<String>,
    /// Colour name.
    pub description: Option<String>,
    /// Thread brand.
    pub brand: Option<String>,
    /// Name of the colour chart.
    pub chart: Option<String>,
}

impl Thread {
    /// A thread with only a colour.
    #[must_use]
    pub const fn rgb(rgb: u32) -> Self {
        Self {
            rgb,
            catalog: None,
            description: None,
            brand: None,
            chart: None,
        }
    }
}

/// Embroidery hoop declared by a file or chosen for writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hoop {
    /// Width, in 0.1 mm.
    pub width: u32,
    /// Height, in 0.1 mm.
    pub height: u32,
    /// Name, for example `130x180`.
    pub name: Option<String>,
}

/// Texts that some formats store with the design.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DesignInfo {
    /// Design name.
    pub name: Option<String>,
    /// Category.
    pub category: Option<String>,
    /// Author.
    pub author: Option<String>,
    /// Keywords.
    pub keywords: Option<String>,
    /// Comments.
    pub comments: Option<String>,
}

/// Bounding box of the records, in 0.1 mm.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Extents {
    /// Smallest x.
    pub min_x: f64,
    /// Smallest y.
    pub min_y: f64,
    /// Largest x.
    pub max_x: f64,
    /// Largest y.
    pub max_y: f64,
}

impl Extents {
    /// Width, in 0.1 mm.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.max_x - self.min_x
    }

    /// Height, in 0.1 mm.
    #[must_use]
    pub fn height(&self) -> f64 {
        self.max_y - self.min_y
    }
}

/// The content of a machine file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MachineDesign {
    /// Stitch list, in sewing order.
    pub records: Vec<Record>,
    /// Threads, in the order of the colour blocks.
    pub threads: Vec<Thread>,
    /// Hoop, when the format declares one.
    pub hoop: Option<Hoop>,
    /// Texts stored with the design.
    pub info: DesignInfo,
}

impl MachineDesign {
    /// Bounding box of every record except `End`; all zero when there is none.
    #[must_use]
    pub fn extents(&self) -> Extents {
        let mut points = self
            .records
            .iter()
            .filter(|r| r.command != Command::End)
            .map(|r| (r.x, r.y));
        let Some((x, y)) = points.next() else {
            return Extents::default();
        };
        let mut e = Extents {
            min_x: x,
            min_y: y,
            max_x: x,
            max_y: y,
        };
        for (x, y) in points {
            // Same comparisons as the converter: a NaN never widens the box.
            if x < e.min_x {
                e.min_x = x;
            }
            if x > e.max_x {
                e.max_x = x;
            }
            if y < e.min_y {
                e.min_y = y;
            }
            if y > e.max_y {
                e.max_y = y;
            }
        }
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extents_skip_end_and_default_to_zero() {
        let empty = MachineDesign::default();
        assert_eq!(empty.extents(), Extents::default());

        let design = MachineDesign {
            records: vec![
                Record::new(10.0, -5.0, Command::Jump),
                Record::new(-3.5, 7.0, Command::Stitch),
                Record::new(100.0, 100.0, Command::End),
            ],
            ..MachineDesign::default()
        };
        let e = design.extents();
        assert_eq!(
            (e.min_x, e.min_y, e.max_x, e.max_y),
            (-3.5, -5.0, 10.0, 7.0)
        );
        assert_eq!((e.width(), e.height()), (13.5, 12.0));
    }
}
