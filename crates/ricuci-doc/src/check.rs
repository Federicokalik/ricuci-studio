// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sewing check (ADR 0017, point 7): rules that look at the document and
//! at its machine design, each with a correction as a [`Command`].
//!
//! # Contract
//!
//! - [`check`] is a pure function of the document and of its
//!   [`MachineOutput`]: same input, same issues, in the same order.
//! - Order of the issues: errors first, then warnings, then information;
//!   within a severity, by [`Rule::ALL`]; within a rule, by the sewing order
//!   of the first object.
//! - A correction is one step of Undo. An issue without a correction says
//!   why ([`NoFix`]).
//! - Rules and thresholds (our values, to be checked with S1):
//!
//! | Rule | When | Severity | Correction |
//! |---|---|---|---|
//! | [`Rule::Layers`] | two fills overlap, or three layers of fill or satin, on more than [`LAYER_MIN_AREA_MM2`] beyond the overlap | warning; error with three layers | knockouts in the fills under |
//! | [`Rule::WideSatin`] | satin wider than [`SATIN_SPLIT_MM`] without `split_mm` | warning | `split_mm` = [`SATIN_SPLIT_MM`] |
//! | [`Rule::JumpWithoutTrim`] | consecutive jumps longer than [`JUMP_WARN_MM`] in all, with no trim | warning | a trim before the jumps |
//! | [`Rule::ColorChanges`] | an order with fewer colour changes exists that keeps every pair of overlapping objects | warning | that order |
//! | [`Rule::OutsideHoop`] | a record outside the hoop | error | the design moved to the centre, if it fits |
//! | [`Rule::SeparateTwins`] | fills with the same thread and parameters that touch, with no overlapping object sewn between them | information | merge |
//! | [`Rule::NotStitched`] | the engine refused an object, also for the document budget | error | none |

use ricuci_geom::Vec2;
use ricuci_stitch::StitchError;

use crate::command::Command;
use crate::document::Document;
use crate::export::MachineOutput;
use crate::object::{ObjectBody, ObjectId, StitchSpec};
use crate::transform::TransformOp;

/// Smallest overlap area that counts as an extra layer, mm².
pub const LAYER_MIN_AREA_MM2: f64 = 4.0;

/// Widest satin without a split, mm; also the split length of the fix.
pub const SATIN_SPLIT_MM: f64 = 7.0;

/// Longest run of jumps without a trim, mm.
pub const JUMP_WARN_MM: f64 = 7.0;

/// The rules of the check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rule {
    /// Too many layers of thread on the same spot (density).
    Layers,
    /// Satin stitches too long.
    WideSatin,
    /// Long jumps left on the front of the fabric.
    JumpWithoutTrim,
    /// Colour changes that a different order avoids.
    ColorChanges,
    /// Stitches outside the hoop.
    OutsideHoop,
    /// Equal fills sewn apart.
    SeparateTwins,
    /// Objects without stitches.
    NotStitched,
}

impl Rule {
    /// Every rule, in the order of the issues.
    pub const ALL: [Self; 7] = [
        Self::Layers,
        Self::WideSatin,
        Self::JumpWithoutTrim,
        Self::ColorChanges,
        Self::OutsideHoop,
        Self::SeparateTwins,
        Self::NotStitched,
    ];
}

/// How serious an issue is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// The design gets better if fixed.
    Info,
    /// The result may look bad.
    Warning,
    /// The design will not sew well, or not at all.
    Error,
}

/// The numbers of an issue, for its text.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    /// [`Rule::Layers`].
    Layers {
        /// Most layers on the spot.
        layers: u32,
        /// Overlap area, mm².
        area_mm2: f64,
    },
    /// [`Rule::WideSatin`].
    WideSatin {
        /// Column width, mm.
        width_mm: f64,
    },
    /// [`Rule::JumpWithoutTrim`].
    JumpWithoutTrim {
        /// Length of the jumps, mm.
        length_mm: f64,
    },
    /// [`Rule::ColorChanges`].
    ColorChanges {
        /// Colour changes now.
        now: usize,
        /// Colour changes with the best order.
        best: usize,
    },
    /// [`Rule::OutsideHoop`].
    OutsideHoop {
        /// How far the farthest record is outside, mm.
        by_mm: f64,
    },
    /// [`Rule::SeparateTwins`].
    SeparateTwins {
        /// Objects that would become one.
        objects: usize,
    },
    /// [`Rule::NotStitched`].
    NotStitched {
        /// Why the engine refused the object.
        error: StitchError,
    },
}

impl Detail {
    /// The rule of the detail.
    #[must_use]
    pub const fn rule(&self) -> Rule {
        match self {
            Self::Layers { .. } => Rule::Layers,
            Self::WideSatin { .. } => Rule::WideSatin,
            Self::JumpWithoutTrim { .. } => Rule::JumpWithoutTrim,
            Self::ColorChanges { .. } => Rule::ColorChanges,
            Self::OutsideHoop { .. } => Rule::OutsideHoop,
            Self::SeparateTwins { .. } => Rule::SeparateTwins,
            Self::NotStitched { .. } => Rule::NotStitched,
        }
    }
}

/// Why an issue has no correction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoFix {
    /// The design is larger than the hoop: a larger hoop is needed.
    DesignTooLarge,
    /// The engine refused the object: its shape or parameters must change.
    EngineRefused,
}

/// One finding of the check.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// The rule and its numbers.
    pub detail: Detail,
    /// How serious it is.
    pub severity: Severity,
    /// The objects involved, in sewing order; the first is the one to select.
    pub objects: Vec<ObjectId>,
    /// Where to put the marker on the hoop, mm, y up.
    pub at: Vec2,
    /// The correction, one step of Undo.
    pub fix: Option<Command>,
    /// Why there is no correction.
    pub no_fix: Option<NoFix>,
}

impl Issue {
    /// The rule of the issue.
    #[must_use]
    pub const fn rule(&self) -> Rule {
        self.detail.rule()
    }
}

/// The issues of `doc`, whose machine design is `output` (see the module
/// contract).
#[must_use]
pub fn check(doc: &Document, output: &MachineOutput) -> Vec<Issue> {
    let mut issues = Vec::new();
    wide_satin(doc, &mut issues);
    outside_hoop(doc, output, &mut issues);
    not_stitched(doc, output, &mut issues);
    // Slice K of the P6: Layers, JumpWithoutTrim, ColorChanges,
    // SeparateTwins.
    let position = |id: ObjectId| doc.index_of(id).unwrap_or(usize::MAX);
    issues.sort_by_key(|i| {
        (
            std::cmp::Reverse(i.severity),
            i.rule(),
            i.objects.first().map_or(usize::MAX, |id| position(*id)),
        )
    });
    issues
}

/// «Correggi tutto»: the corrections of `issues` that still apply one after
/// the other, as one [`Command::Batch`]; `None` when none applies.
#[must_use]
pub fn fix_all(doc: &Document, issues: &[Issue]) -> Option<Command> {
    let mut scratch = doc.clone();
    let mut applied = Vec::new();
    for fix in issues.iter().filter_map(|i| i.fix.as_ref()) {
        if fix.apply(&mut scratch).is_ok() {
            applied.push(fix.clone());
        }
    }
    (!applied.is_empty()).then_some(Command::Batch(applied))
}

fn center_of(doc: &Document, id: ObjectId) -> Vec2 {
    doc.object(id)
        .and_then(crate::object::Object::bounds)
        .map_or(Vec2::ZERO, |b| b.center())
}

fn wide_satin(doc: &Document, issues: &mut Vec<Issue>) {
    for object in &doc.objects {
        if let ObjectBody::Shape {
            stitch: StitchSpec::Satin(p),
            ..
        } = &object.body
            && p.width > SATIN_SPLIT_MM
            && p.split_mm.is_none()
        {
            issues.push(Issue {
                detail: Detail::WideSatin { width_mm: p.width },
                severity: Severity::Warning,
                objects: vec![object.id],
                at: center_of(doc, object.id),
                fix: Some(Command::SetStitch {
                    ids: vec![object.id],
                    stitch: StitchSpec::Satin(ricuci_stitch::SatinParams {
                        split_mm: Some(SATIN_SPLIT_MM),
                        ..*p
                    }),
                }),
                no_fix: None,
            });
        }
    }
}

fn outside_hoop(doc: &Document, output: &MachineOutput, issues: &mut Vec<Issue>) {
    let records = &output.design.records;
    let Some(first) = records.first() else {
        return;
    };
    let (half_w, half_h) = (doc.hoop.width_mm / 2.0, doc.hoop.height_mm / 2.0);
    let model = |x: f64, y: f64| Vec2::new(x / 10.0, -y / 10.0);
    let (mut lo, mut hi) = (model(first.x, first.y), model(first.x, first.y));
    let mut worst: Option<(f64, Vec2, usize)> = None;
    for (index, r) in records.iter().enumerate() {
        let p = model(r.x, r.y);
        lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
        let by = (p.x.abs() - half_w).max(p.y.abs() - half_h);
        if by > 0.0 && worst.is_none_or(|(w, _, _)| by > w) {
            worst = Some((by, p, index));
        }
    }
    let Some((by_mm, at, index)) = worst else {
        return;
    };
    let object = output
        .spans
        .iter()
        .find(|s| s.records.contains(&index))
        .map(|s| s.id);
    let fits = hi.x - lo.x <= doc.hoop.width_mm && hi.y - lo.y <= doc.hoop.height_mm;
    let center = Vec2::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
    issues.push(Issue {
        detail: Detail::OutsideHoop { by_mm },
        severity: Severity::Error,
        objects: object.into_iter().collect(),
        at,
        fix: fits.then(|| Command::Transform {
            ids: doc.objects.iter().map(|o| o.id).collect(),
            op: TransformOp::Translate(-center),
        }),
        no_fix: (!fits).then_some(NoFix::DesignTooLarge),
    });
}

fn not_stitched(doc: &Document, output: &MachineOutput, issues: &mut Vec<Issue>) {
    for skipped in &output.skipped {
        issues.push(Issue {
            detail: Detail::NotStitched {
                error: skipped.error.clone(),
            },
            severity: Severity::Error,
            objects: vec![skipped.id],
            at: center_of(doc, skipped.id),
            fix: None,
            no_fix: Some(NoFix::EngineRefused),
        });
    }
}
