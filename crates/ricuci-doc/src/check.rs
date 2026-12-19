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
    layers(doc, &mut issues);
    wide_satin(doc, &mut issues);
    jump_without_trim(doc, output, &mut issues);
    color_changes_rule(doc, &mut issues);
    separate_twins(doc, &mut issues);
    outside_hoop(doc, output, &mut issues);
    not_stitched(doc, output, &mut issues);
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
    let reorder = issues
        .iter()
        .any(|i| matches!(i.fix, Some(Command::Reorder { .. })));
    let mut cache = crate::stitching::StitchCache::new();
    for issue in issues
        .iter()
        .filter(|i| i.fix.is_some() && i.rule() != Rule::ColorChanges)
    {
        let output = scratch.to_machine(&mut cache);
        let current = check(&scratch, &output);
        let fix = current
            .iter()
            .find(|candidate| {
                candidate.rule() == issue.rule()
                    && candidate.objects.first() == issue.objects.first()
            })
            .and_then(|candidate| candidate.fix.as_ref());
        if let Some(fix) = fix
            && fix.apply(&mut scratch).is_ok()
        {
            applied.push(fix.clone());
        }
    }
    if reorder {
        let order = crate::order::optimal_order(&scratch);
        let now: Vec<_> = scratch.objects.iter().map(|o| o.id).collect();
        if crate::order::color_changes(&scratch, &order)
            < crate::order::color_changes(&scratch, &now)
        {
            let command = Command::Reorder { order };
            if command.apply(&mut scratch).is_ok() {
                applied.push(command);
            }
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

fn layers(doc: &Document, issues: &mut Vec<Issue>) {
    let covers: Vec<_> = doc
        .objects
        .iter()
        .map(|o| o.coverage().ok().flatten())
        .collect();
    let bounds: Vec<_> = doc.objects.iter().map(|o| o.bounds()).collect();
    for (u, upper) in doc.objects.iter().enumerate() {
        let Some(top) = &covers[u] else { continue };
        let mut overlaps = Vec::new();
        for (l, lower) in doc.objects[..u].iter().enumerate() {
            let ObjectBody::Shape {
                stitch: StitchSpec::Fill(_),
                knockouts,
                ..
            } = &lower.body
            else {
                continue;
            };
            if knockouts.contains(&upper.id) || !crate::order::boxes_overlap(bounds[l], bounds[u]) {
                continue;
            }
            let Some(base) = &covers[l] else { continue };
            if let Ok(intersection) = base.intersection(top)
                && intersection.area() > LAYER_MIN_AREA_MM2
            {
                overlaps.push((l, intersection));
            }
        }
        let is_fill = matches!(
            upper.body,
            ObjectBody::Shape {
                stitch: StitchSpec::Fill(_),
                ..
            }
        );
        if overlaps.is_empty() || (!is_fill && overlaps.len() == 1) {
            continue;
        }
        let mut triple = false;
        for a in 0..overlaps.len() {
            for b in a + 1..overlaps.len() {
                let lower = &doc.objects[overlaps[a].0];
                let other = doc.objects[overlaps[b].0].id;
                if matches!(&lower.body, ObjectBody::Shape { knockouts, .. } if knockouts.contains(&other))
                {
                    continue;
                }
                if overlaps[a]
                    .1
                    .intersection(&overlaps[b].1)
                    .is_ok_and(|area| area.area() > 0.0)
                {
                    triple = true;
                }
            }
        }
        if !is_fill && !triple {
            continue;
        }
        let mut ids = vec![upper.id];
        let mut commands = Vec::new();
        for (index, _) in &overlaps {
            let lower = &doc.objects[*index];
            if let ObjectBody::Shape { knockouts, .. } = &lower.body {
                let mut next = knockouts.clone();
                next.push(upper.id);
                commands.push(Command::SetKnockouts {
                    id: lower.id,
                    knockouts: next,
                });
                ids.push(lower.id);
            }
        }
        let area = &overlaps[0].1;
        let at = area.bounds().map_or(Vec2::ZERO, |(a, b)| (a + b) * 0.5);
        issues.push(Issue {
            detail: Detail::Layers {
                layers: if triple { 3 } else { 2 },
                area_mm2: area.area(),
            },
            severity: if triple {
                Severity::Error
            } else {
                Severity::Warning
            },
            objects: ids,
            at,
            fix: Some(Command::Batch(commands)),
            no_fix: None,
        });
    }
}

fn color_changes_rule(doc: &Document, issues: &mut Vec<Issue>) {
    let now_order: Vec<_> = doc.objects.iter().map(|o| o.id).collect();
    let order = crate::order::optimal_order(doc);
    let now = crate::order::color_changes(doc, &now_order);
    let best = crate::order::color_changes(doc, &order);
    if best < now {
        let objects: Vec<_> = now_order
            .iter()
            .zip(&order)
            .filter_map(|(a, b)| (a != b).then_some(*a))
            .collect();
        let at = objects.first().map_or(Vec2::ZERO, |id| center_of(doc, *id));
        issues.push(Issue {
            detail: Detail::ColorChanges { now, best },
            severity: Severity::Warning,
            objects,
            at,
            fix: Some(Command::Reorder { order }),
            no_fix: None,
        });
    }
}

fn jump_without_trim(doc: &Document, output: &MachineOutput, issues: &mut Vec<Issue>) {
    use crate::machine::Command as MachineCommand;
    use crate::object::{BlockKind, BlockPoint};
    let records = &output.design.records;
    let mut i = 0;
    let mut span_index = 0;
    let mut last_stitched = None;
    while i < records.len() {
        if records[i].command != MachineCommand::Jump {
            if records[i].command == MachineCommand::Stitch {
                last_stitched = Some(records[i]);
            }
            i += 1;
            continue;
        }
        let start = i;
        while i < records.len() && records[i].command == MachineCommand::Jump {
            i += 1;
        }
        if start == 0
            || matches!(
                records[start - 1].command,
                MachineCommand::Trim | MachineCommand::ColorChange
            )
        {
            continue;
        }
        let before = records[start - 1];
        let end = records[i - 1];
        let dx = end.x - before.x;
        let dy = end.y - before.y;
        let length = (dx * dx + dy * dy).sqrt() / 10.0;
        if length <= JUMP_WARN_MM {
            continue;
        }
        while span_index < output.spans.len() && output.spans[span_index].records.end <= start {
            span_index += 1;
        }
        let Some(span) = output
            .spans
            .get(span_index)
            .filter(|s| s.records.contains(&start))
        else {
            continue;
        };
        let Some(object) = doc.object(span.id) else {
            continue;
        };
        let at = Vec2::new(before.x / 10.0, -before.y / 10.0);
        let fix = match &object.body {
            ObjectBody::StitchBlock { points, .. } => {
                let mut points = points.clone();
                let trim_at = last_stitched.map_or(at, |r| Vec2::new(r.x / 10.0, -r.y / 10.0));
                let offset = start - span.records.start;
                if offset <= points.len() {
                    points.insert(
                        offset,
                        BlockPoint {
                            pos: trim_at,
                            kind: BlockKind::Trim,
                        },
                    );
                    Some(Command::SetBlockPoints {
                        id: span.id,
                        points,
                    })
                } else {
                    None
                }
            }
            ObjectBody::Shape { .. }
                if doc.settings.trim_jump_mm
                    > crate::document::DocSettings::default().trim_jump_mm =>
            {
                let mut settings = doc.settings;
                settings.trim_jump_mm = crate::document::DocSettings::default().trim_jump_mm;
                Some(Command::SetSettings { settings })
            }
            _ => None,
        };
        issues.push(Issue {
            detail: Detail::JumpWithoutTrim { length_mm: length },
            severity: Severity::Warning,
            objects: vec![span.id],
            at,
            fix,
            no_fix: None,
        });
    }
}

fn separate_twins(doc: &Document, issues: &mut Vec<Issue>) {
    let bounds: Vec<_> = doc.objects.iter().map(|o| o.bounds()).collect();
    let covers: Vec<_> = doc
        .objects
        .iter()
        .map(|o| o.coverage().ok().flatten())
        .collect();
    let mut used = vec![false; doc.objects.len()];
    for i in 0..doc.objects.len() {
        if used[i] {
            continue;
        }
        let ObjectBody::Shape {
            stitch: StitchSpec::Fill(params),
            ..
        } = &doc.objects[i].body
        else {
            continue;
        };
        if doc.objects[i].thread.is_none() {
            continue;
        }
        if covers[i].is_none() {
            continue;
        }
        let mut group_indices = vec![i];
        used[i] = true;
        let mut cursor = 0;
        while cursor < group_indices.len() {
            let member = group_indices[cursor];
            cursor += 1;
            let Some(a) = &covers[member] else { continue };
            for j in i + 1..doc.objects.len() {
                if used[j] || !crate::order::boxes_overlap(bounds[member], bounds[j]) {
                    continue;
                }
                let ObjectBody::Shape {
                    stitch: StitchSpec::Fill(other),
                    ..
                } = &doc.objects[j].body
                else {
                    continue;
                };
                if params != other
                    || format!("{params:?}") != format!("{other:?}")
                    || doc.objects[i].thread != doc.objects[j].thread
                {
                    continue;
                }
                let Some(b) = &covers[j] else { continue };
                if !a.touches_or_overlaps(b).unwrap_or(false) {
                    continue;
                }
                let (lo, hi) = if member < j { (member, j) } else { (j, member) };
                let blocked = (lo + 1..hi).any(|k| {
                    if !crate::order::boxes_overlap(bounds[k], bounds[member])
                        && !crate::order::boxes_overlap(bounds[k], bounds[j])
                    {
                        return false;
                    }
                    match &covers[k] {
                        Some(c) => {
                            c.intersection(a).is_ok_and(|x| x.area() > 0.0)
                                || c.intersection(b).is_ok_and(|x| x.area() > 0.0)
                        }
                        None => true,
                    }
                });
                if !blocked {
                    used[j] = true;
                    group_indices.push(j);
                }
            }
        }
        group_indices.sort_unstable();
        let group: Vec<_> = group_indices
            .iter()
            .map(|&index| doc.objects[index].id)
            .collect();
        if group.len() > 1 {
            issues.push(Issue {
                detail: Detail::SeparateTwins {
                    objects: group.len(),
                },
                severity: Severity::Info,
                at: center_of(doc, group[0]),
                fix: crate::auto::merge_command(doc, &group).ok(),
                objects: group,
                no_fix: None,
            });
        }
    }
}
