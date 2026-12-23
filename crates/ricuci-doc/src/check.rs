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
//! - Bounded work (P6 security review): at most [`MAX_ISSUES_PER_RULE`]
//!   issues per rule. The rules that compare covers take the pairs of
//!   touching boxes; only the objects of such a pair get a cover. An object
//!   whose cover fails (limits of the geometry) is left out of the rules that
//!   read covers.
//! - **Budget** (second round of the review): one budget of
//!   [`CHECK_WORK_UNITS`] for the covers, the layers, the order and the
//!   twins, in this order; the same document charges the same units,
//!   whatever the cache holds ([`crate::stitching`]). A rule whose budget
//!   runs out stops there, and the check ends with one [`Rule::Unfinished`]
//!   issue that names the rules that stopped.
//! - The covers, the bounding boxes and the tests of two covers come from
//!   the [`StitchCache`] of the export: a second check of the same document
//!   computes none.
//! - Rules and thresholds (our values, to be checked with S1):
//!
//! | Rule | When | Severity | Correction |
//! |---|---|---|---|
//! | [`Rule::Layers`] | two fills overlap, or three layers of fill or satin, on more than [`LAYER_MIN_AREA_MM2`] beyond the overlap | warning; error with three layers | knockouts in the fills under |
//! | [`Rule::WideSatin`] | satin wider than [`SATIN_SPLIT_MM`] without `split_mm` | warning | `split_mm` = [`SATIN_SPLIT_MM`] |
//! | [`Rule::JumpWithoutTrim`] | consecutive jumps longer than [`JUMP_WARN_MM`] in all, with no trim; one issue per object, with the number of runs | warning | a trim before every run |
//! | [`Rule::ColorChanges`] | an order with fewer colour changes exists that keeps every pair of overlapping objects | warning | that order |
//! | [`Rule::OutsideHoop`] | a record outside the hoop | error | the design moved to the centre, if it fits |
//! | [`Rule::SeparateTwins`] | fills with the same thread and parameters that touch, with no overlapping object sewn between them | information | merge |
//! | [`Rule::NotStitched`] | the engine refused an object, also for the document budget; a missing font has its own rule | error | none |
//! | [`Rule::SmallText`] | a text lower than the minimum height of its font | warning | that height |
//! | [`Rule::MissingFont`] | the font of a text is not in the library of the cache | error | none |
//! | [`Rule::MissingGlyphs`] | the font has no glyph for some characters of a text: they are skipped | warning | none |
//! | [`Rule::Unfinished`] | the budget of the check ran out | information | none |
//!
//! - [`fix_all`]: at most [`MAX_FIX_PASSES`] passes, on one budget of
//!   [`CHECK_WORK_UNITS`] for its checks and exports. A pass applies the
//!   corrections of one check that still apply, then checks again. The
//!   knockouts of a layers correction are added to those the fill has then;
//!   a correction that replaces what an earlier one of the same pass
//!   changed (records of a block, a merge) waits for the next pass. It has
//!   the built-in fonts only; [`fix_all_with`] takes the others too. A text
//!   whose font is missing there keeps the sewing order and the twins as
//!   they are ([`crate::order`]).

use std::collections::HashMap;
use std::sync::Arc;

use ricuci_geom::{GRID_MM, Vec2};
use ricuci_stitch::{FillParams, StitchError};

use crate::command::Command;
use crate::document::Document;
use crate::export::MachineOutput;
use crate::fonts::FontLibrary;
use crate::object::{
    Bounds, FontRef, Object, ObjectBody, ObjectId, StitchSpec, TextSpec, TextStitch,
};
use crate::order::{BoxPairs, Geometry, Spent, common_box};
use crate::stitching::{Budget, Cover, StitchCache};
use crate::text::MISSING_FONT;
use crate::transform::TransformOp;

/// Units of boolean work of one check, about 0.7 s in a release build
/// (module contract).
pub const CHECK_WORK_UNITS: u64 = 200_000_000;

/// Most passes of [`fix_all`].
pub const MAX_FIX_PASSES: usize = 3;

/// Smallest overlap area that counts as an extra layer, mm².
pub const LAYER_MIN_AREA_MM2: f64 = 4.0;

/// Widest satin without a split, mm; also the split length of the fix.
pub const SATIN_SPLIT_MM: f64 = 7.0;

/// Longest run of jumps without a trim, mm.
pub const JUMP_WARN_MM: f64 = 7.0;

/// Most issues of one rule.
pub const MAX_ISSUES_PER_RULE: usize = 100;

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
    /// A text lower than the minimum height of its font (ADR 0019,
    /// point 5): a warning, with «Porta a N mm».
    SmallText,
    /// A text whose font is not available (a library or local font not in
    /// the [`crate::FontLibrary`]): no stitches.
    MissingFont,
    /// Characters of a text that its font does not have: they are skipped.
    MissingGlyphs,
    /// The check stopped some rules: the design needs too much work.
    Unfinished,
}

impl Rule {
    /// Every rule, in the order of the issues.
    pub const ALL: [Self; 11] = [
        Self::Layers,
        Self::WideSatin,
        Self::JumpWithoutTrim,
        Self::ColorChanges,
        Self::OutsideHoop,
        Self::SeparateTwins,
        Self::NotStitched,
        Self::SmallText,
        Self::MissingFont,
        Self::MissingGlyphs,
        Self::Unfinished,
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
        /// Length of the first run of jumps, mm.
        length_mm: f64,
        /// Runs of jumps without a trim in the object.
        count: usize,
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
    /// [`Rule::SmallText`].
    SmallText {
        /// Capital height of the text, mm.
        height_mm: f64,
        /// Minimum height of its font, mm.
        min_mm: f64,
    },
    /// [`Rule::MissingFont`].
    MissingFont {
        /// Family name of the missing font.
        family: String,
    },
    /// [`Rule::MissingGlyphs`].
    MissingGlyphs {
        /// The characters, in order, without repetitions.
        chars: Vec<char>,
    },
    /// [`Rule::Unfinished`].
    Unfinished {
        /// The rules that stopped, in the order of [`Rule::ALL`].
        rules: Vec<Rule>,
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
            Self::SmallText { .. } => Rule::SmallText,
            Self::MissingFont { .. } => Rule::MissingFont,
            Self::MissingGlyphs { .. } => Rule::MissingGlyphs,
            Self::Unfinished { .. } => Rule::Unfinished,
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
    /// The check has a limit of work: simpler shapes need less.
    TooMuchWork,
    /// The block would have more than [`crate::MAX_BLOCK_POINTS`] records
    /// with the trims.
    TooManyPoints,
    /// The font must be downloaded again or chosen anew: the app offers it,
    /// the check cannot (no network in the core, ADR 0021).
    FontMissing,
    /// The font has no glyph for these characters: another font, or other
    /// characters.
    GlyphsMissing,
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

/// The issues of `doc`, whose machine design is `output`; `cache` is the
/// one of the export, with the covers and boxes of the objects (see the
/// module contract).
#[must_use]
pub fn check(doc: &Document, output: &MachineOutput, cache: &mut StitchCache) -> Vec<Issue> {
    check_within(doc, output, cache, CHECK_WORK_UNITS)
}

/// As [`check`], with `units` of boolean work instead of
/// [`CHECK_WORK_UNITS`].
#[must_use]
pub fn check_within(
    doc: &Document,
    output: &MachineOutput,
    cache: &mut StitchCache,
    units: u64,
) -> Vec<Issue> {
    check_in(doc, output, cache, &mut Budget::new(units))
}

/// As [`check`], charging `budget`.
fn check_in(
    doc: &Document,
    output: &MachineOutput,
    cache: &mut StitchCache,
    budget: &mut Budget,
) -> Vec<Issue> {
    let (bounds, pairs) = BoxPairs::of_document(doc, cache);
    let mut issues = Vec::new();
    let mut unfinished = Vec::new();
    {
        let mut geo = Geometry::new(doc, cache, budget);
        if layers(&mut geo, &pairs, &mut issues).is_err() {
            unfinished.push(Rule::Layers);
        }
        if color_changes_rule(&mut geo, &pairs, &mut issues).is_err() {
            unfinished.push(Rule::ColorChanges);
        }
        if separate_twins(&mut geo, &pairs, &mut issues).is_err() {
            unfinished.push(Rule::SeparateTwins);
        }
    }
    wide_satin(doc, &mut issues);
    jump_without_trim(doc, output, &mut issues);
    outside_hoop(doc, output, &mut issues);
    not_stitched(doc, output, &mut issues);
    texts(doc, cache, &bounds, &mut issues);
    if !unfinished.is_empty() {
        issues.push(Issue {
            detail: Detail::Unfinished { rules: unfinished },
            severity: Severity::Info,
            objects: Vec::new(),
            at: bounds
                .iter()
                .flatten()
                .copied()
                .reduce(Bounds::union)
                .map_or(Vec2::ZERO, |b| b.center()),
            fix: None,
            no_fix: Some(NoFix::TooMuchWork),
        });
    }
    let positions: HashMap<ObjectId, usize> = doc
        .objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id, i))
        .collect();
    let position = |id: ObjectId| positions.get(&id).copied().unwrap_or(usize::MAX);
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
/// the other, as one [`Command::Batch`]; `None` when none applies (see the
/// module contract).
#[must_use]
pub fn fix_all(doc: &Document, issues: &[Issue]) -> Option<Command> {
    fix_all_in(doc, issues, StitchCache::new())
}

/// As [`fix_all`], with the downloaded and local fonts of `fonts` for the
/// texts of the checks after the first.
#[must_use]
pub fn fix_all_with(doc: &Document, issues: &[Issue], fonts: &FontLibrary) -> Option<Command> {
    fix_all_in(doc, issues, StitchCache::with_fonts(fonts.clone()))
}

/// [`fix_all`] on a new `cache`, which holds the fonts.
fn fix_all_in(doc: &Document, issues: &[Issue], mut cache: StitchCache) -> Option<Command> {
    let mut scratch = doc.clone();
    let mut applied = Vec::new();
    let mut budget = Budget::new(CHECK_WORK_UNITS);
    let mut reorder = false;
    let mut current: Vec<Issue> = Vec::new();
    for pass in 0..MAX_FIX_PASSES {
        let list = if pass == 0 { issues } else { &current };
        let mut pass_state = Pass::default();
        let mut changed = false;
        for issue in list {
            let Some(fix) = &issue.fix else {
                continue;
            };
            if let Command::Reorder { .. } = fix {
                reorder = true;
                continue;
            }
            if let Some(command) = pass_state.admit(&scratch, issue.rule(), fix)
                && command.apply(&mut scratch).is_ok()
            {
                pass_state.record(&command);
                applied.push(command);
                changed = true;
            }
        }
        if !changed || pass + 1 == MAX_FIX_PASSES || budget.left() == 0 {
            break;
        }
        let output = scratch.to_machine_within(&mut cache, &mut budget);
        current = check_in(&scratch, &output, &mut cache, &mut budget);
    }
    if reorder {
        let pairs = BoxPairs::of_document(&scratch, &mut cache).1;
        let order = crate::order::order_of(
            &mut Geometry::new(&scratch, &mut cache, &mut budget),
            &pairs,
        );
        let now: Vec<_> = scratch.objects.iter().map(|o| o.id).collect();
        if let Ok(order) = order
            && crate::order::color_changes(&scratch, &order)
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

/// What the corrections of one pass of [`fix_all`] changed.
#[derive(Default)]
struct Pass {
    /// Objects whose geometry, records, knockouts or existence changed.
    touched: std::collections::HashSet<ObjectId>,
    /// The knockouts of the fills as the issues of the pass saw them.
    knockouts: HashMap<ObjectId, Vec<ObjectId>>,
}

impl Pass {
    /// The command to apply for the correction `fix` of a `rule` issue, or
    /// `None` when it waits for the next pass.
    fn admit(&mut self, scratch: &Document, rule: Rule, fix: &Command) -> Option<Command> {
        match (rule, fix) {
            // Knockouts to add: on top of the knockouts of now.
            (Rule::Layers, Command::Batch(commands)) => {
                let mut rebased = Vec::with_capacity(commands.len());
                for command in commands {
                    let Command::SetKnockouts { id, knockouts } = command else {
                        return None;
                    };
                    let Some(ObjectBody::Shape { knockouts: now, .. }) =
                        scratch.object(*id).map(|o| &o.body)
                    else {
                        return None;
                    };
                    let seen = self.knockouts.entry(*id).or_insert_with(|| now.clone());
                    let mut next = now.clone();
                    for k in knockouts {
                        if !seen.contains(k) && !next.contains(k) {
                            next.push(*k);
                        }
                    }
                    if next != *now {
                        rebased.push(Command::SetKnockouts {
                            id: *id,
                            knockouts: next,
                        });
                    }
                }
                (!rebased.is_empty()).then_some(Command::Batch(rebased))
            }
            // Changes on top of what is there: a move, a stitch type.
            (_, Command::Transform { .. } | Command::SetStitch { .. }) => Some(fix.clone()),
            (_, Command::SetSettings { settings }) => {
                (*settings != scratch.settings).then(|| fix.clone())
            }
            // Replacements: only on objects that this pass did not change.
            _ => {
                let mut written = Vec::new();
                written_ids(fix, &mut written);
                written
                    .iter()
                    .all(|id| !self.touched.contains(id))
                    .then(|| fix.clone())
            }
        }
    }

    /// Notes what `command`, applied, changed.
    fn record(&mut self, command: &Command) {
        let mut written = Vec::new();
        written_ids(command, &mut written);
        self.touched.extend(written);
    }
}

/// The objects a correction changes.
fn written_ids(command: &Command, out: &mut Vec<ObjectId>) {
    match command {
        Command::Batch(commands) => {
            for command in commands {
                written_ids(command, out);
            }
        }
        Command::Transform { ids, .. }
        | Command::SetStitch { ids, .. }
        | Command::RemoveObjects { ids }
        | Command::SetThread { ids, .. } => out.extend(ids),
        Command::SetNodes { id, .. }
        | Command::SetContours { id, .. }
        | Command::SetKnockouts { id, .. }
        | Command::SetBlockPoints { id, .. }
        | Command::SetText { id, .. }
        | Command::Rename { id, .. } => out.push(*id),
        Command::AddObjects { objects, .. } | Command::ReplaceObjects { objects } => {
            out.extend(objects.iter().map(|o| o.id));
        }
        Command::Reorder { order } => out.extend(order),
        Command::SetHoop { .. }
        | Command::SetSettings { .. }
        | Command::SetProduction { .. }
        | Command::SetNextId(_) => {}
        // A restored version rewrites every object.
        Command::Restore { document } => out.extend(document.objects.iter().map(|o| o.id)),
    }
}

/// Where the marker of `object` goes: the middle of its box; for a text, the
/// middle of its baseline, which needs no font.
fn center_of(object: &Object) -> Vec2 {
    match &object.body {
        ObjectBody::Text(text) => text.placement.origin,
        _ => object.bounds().map_or(Vec2::ZERO, |b| b.center()),
    }
}

fn wide_satin(doc: &Document, issues: &mut Vec<Issue>) {
    let wide = doc.objects.iter().filter_map(|object| match &object.body {
        ObjectBody::Shape {
            stitch: StitchSpec::Satin(p),
            ..
        } if p.width > SATIN_SPLIT_MM && p.split_mm.is_none() => Some((object, p)),
        _ => None,
    });
    for (object, p) in wide.take(MAX_ISSUES_PER_RULE) {
        issues.push(Issue {
            detail: Detail::WideSatin { width_mm: p.width },
            severity: Severity::Warning,
            objects: vec![object.id],
            at: center_of(object),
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
    let refused = output.skipped.iter().filter(|s| s.error != MISSING_FONT);
    for skipped in refused.take(MAX_ISSUES_PER_RULE) {
        issues.push(Issue {
            detail: Detail::NotStitched {
                error: skipped.error.clone(),
            },
            severity: Severity::Error,
            objects: vec![skipped.id],
            at: doc.object(skipped.id).map_or(Vec2::ZERO, center_of),
            fix: None,
            no_fix: Some(NoFix::EngineRefused),
        });
    }
}

/// The rules of the texts: minimum height, missing font, missing characters
/// (ADR 0019, points 5, 6 and 10). `bounds` are the boxes of the objects.
fn texts(
    doc: &Document,
    cache: &mut StitchCache,
    bounds: &[Option<Bounds>],
    issues: &mut Vec<Issue>,
) {
    let (mut small, mut no_font, mut no_glyphs) = (0, 0, 0);
    for (object, bounds) in doc.objects.iter().zip(bounds) {
        let ObjectBody::Text(text) = &object.body else {
            continue;
        };
        let mut report = |count: &mut usize, detail, severity, fix, no_fix| {
            if *count < MAX_ISSUES_PER_RULE {
                *count += 1;
                issues.push(Issue {
                    detail,
                    severity,
                    objects: vec![object.id],
                    at: bounds.map_or_else(|| center_of(object), |b| b.center()),
                    fix,
                    no_fix,
                });
            }
        };
        let Some(font) = cache.fonts().get(&text.spec.font) else {
            let family = match &text.spec.font {
                FontRef::Builtin(font) => font.info().family,
                FontRef::Library { family, .. } | FontRef::Local { family, .. } => family.clone(),
            };
            report(
                &mut no_font,
                Detail::MissingFont { family },
                Severity::Error,
                None,
                Some(NoFix::FontMissing),
            );
            continue;
        };
        let min_mm = font.info().min_height_mm;
        let height_mm = text.spec.height_mm;
        if height_mm < min_mm {
            // A font too thin for any height a text can have: no correction.
            let fits = min_mm <= crate::validate::MAX_TEXT_HEIGHT_MM;
            let fix = fits.then(|| Command::SetText {
                id: object.id,
                spec: TextSpec {
                    height_mm: min_mm,
                    ..text.spec.clone()
                },
                stitch: text.stitch,
            });
            report(
                &mut small,
                Detail::SmallText { height_mm, min_mm },
                Severity::Warning,
                fix,
                (!fits).then_some(NoFix::EngineRefused),
            );
        }
        if let Some(Ok(outline)) = cache.outline(object)
            && !outline.missing.is_empty()
        {
            report(
                &mut no_glyphs,
                Detail::MissingGlyphs {
                    chars: outline.missing.clone(),
                },
                Severity::Warning,
                None,
                Some(NoFix::GlyphsMissing),
            );
        }
    }
}

/// Area of a disc of radius `radius` that is surely inside a boolean result
/// computed on the grid.
fn sure_area(radius: f64) -> f64 {
    let r = (radius - 2.0 * GRID_MM).max(0.0);
    std::f64::consts::PI * r * r
}

/// A lower fill under an upper object, with its cover and their
/// intersection once it is computed.
struct Under {
    index: usize,
    base: Arc<Cover>,
    common: Option<Arc<Cover>>,
}

/// The lower object `lower` is a fill that does not knock `upper` out.
fn fill_under(doc: &Document, lower: usize, upper: usize) -> bool {
    matches!(
        &doc.objects[lower].body,
        ObjectBody::Shape {
            stitch: StitchSpec::Fill(_),
            knockouts,
            ..
        } if !knockouts.contains(&doc.objects[upper].id)
    )
}

fn layers(geo: &mut Geometry<'_>, pairs: &BoxPairs, issues: &mut Vec<Issue>) -> Result<(), Spent> {
    let doc = geo.doc;
    let mut lowers: Vec<Vec<usize>> = vec![Vec::new(); doc.objects.len()];
    for &(lower, upper) in &pairs.pairs {
        if fill_under(doc, lower, upper) {
            lowers[upper].push(lower);
        }
    }
    let mut emitted = 0;
    for (u, under) in lowers.iter().enumerate() {
        if emitted >= MAX_ISSUES_PER_RULE {
            return Ok(());
        }
        if under.is_empty() {
            continue;
        }
        let Ok(Some(top)) = geo.cover(u)? else {
            continue;
        };
        if let Some(issue) = layer_issue(geo, u, &top, under)? {
            emitted += 1;
            issues.push(issue);
        }
    }
    Ok(())
}

/// The issue of the layers under the object `u` of cover `top`, if any;
/// `lowers` are the fills under it that do not knock it out.
fn layer_issue(
    geo: &mut Geometry<'_>,
    u: usize,
    top: &Arc<Cover>,
    lowers: &[usize],
) -> Result<Option<Issue>, Spent> {
    let doc = geo.doc;
    let upper = &doc.objects[u];
    let mut overlaps: Vec<Under> = Vec::new();
    for &l in lowers {
        let Ok(Some(base)) = geo.cover(l)? else {
            continue;
        };
        // The overlap is at most the common box.
        let Some((lo, hi)) = common_box(&[&base, top]) else {
            continue;
        };
        if (hi.x - lo.x) * (hi.y - lo.y) <= LAYER_MIN_AREA_MM2 {
            continue;
        }
        // A disc of more than the minimum in both: surely an overlap.
        if geo
            .common_disc(&[&base, top])?
            .is_some_and(|r| sure_area(r) > LAYER_MIN_AREA_MM2)
        {
            overlaps.push(Under {
                index: l,
                base,
                common: None,
            });
            continue;
        }
        if let Ok(common) = geo.intersection(&base, top)?
            && common.area.area() > LAYER_MIN_AREA_MM2
        {
            overlaps.push(Under {
                index: l,
                base,
                common: Some(common),
            });
        }
    }
    let is_fill = match &upper.body {
        ObjectBody::Shape { stitch, .. } => matches!(stitch, StitchSpec::Fill(_)),
        ObjectBody::Text(text) => matches!(text.stitch, TextStitch::Fill(_)),
        ObjectBody::StitchBlock { .. } => false,
    };
    if overlaps.is_empty() || (!is_fill && overlaps.len() == 1) {
        return Ok(None);
    }
    let mut triple = false;
    'pairs: for a in 0..overlaps.len() {
        for b in a + 1..overlaps.len() {
            let lower = &doc.objects[overlaps[a].index];
            let other = doc.objects[overlaps[b].index].id;
            if matches!(&lower.body, ObjectBody::Shape { knockouts, .. } if knockouts.contains(&other))
            {
                continue;
            }
            if three_layers(geo, top, &mut overlaps, a, b)? {
                triple = true;
                break 'pairs;
            }
        }
    }
    if !is_fill && !triple {
        return Ok(None);
    }
    let Some(first) = common_of(geo, top, &mut overlaps[0])? else {
        return Ok(None);
    };
    let (area_mm2, at) = (
        first.area.area(),
        first.bounds.map_or(Vec2::ZERO, |(a, b)| (a + b) * 0.5),
    );
    let mut ids = vec![upper.id];
    let mut commands = Vec::new();
    for under in &overlaps {
        let lower = &doc.objects[under.index];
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
    Ok(Some(Issue {
        detail: Detail::Layers {
            layers: if triple { 3 } else { 2 },
            area_mm2,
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
    }))
}

/// The intersection of a lower fill with `top`, computed once; `None` when
/// the geometry fails.
fn common_of(
    geo: &mut Geometry<'_>,
    top: &Arc<Cover>,
    under: &mut Under,
) -> Result<Option<Arc<Cover>>, Spent> {
    if under.common.is_none()
        && let Ok(common) = geo.intersection(&under.base, top)?
    {
        under.common = Some(common);
    }
    Ok(under.common.clone())
}

/// The lower fills `a` and `b` of `overlaps` and `top` overlap, all three.
fn three_layers(
    geo: &mut Geometry<'_>,
    top: &Arc<Cover>,
    overlaps: &mut [Under],
    a: usize,
    b: usize,
) -> Result<bool, Spent> {
    let (first, second) = (Arc::clone(&overlaps[a].base), Arc::clone(&overlaps[b].base));
    if common_box(&[&first, &second, top]).is_none() {
        return Ok(false);
    }
    if geo.common_disc(&[&first, &second, top])?.is_some() {
        return Ok(true);
    }
    let Some(one) = common_of(geo, top, &mut overlaps[a])? else {
        return Ok(false);
    };
    let Some(two) = common_of(geo, top, &mut overlaps[b])? else {
        return Ok(false);
    };
    Ok(geo.overlap(&one, &two)?.unwrap_or(false))
}

fn color_changes_rule(
    geo: &mut Geometry<'_>,
    pairs: &BoxPairs,
    issues: &mut Vec<Issue>,
) -> Result<(), Spent> {
    let doc = geo.doc;
    let now_order: Vec<_> = doc.objects.iter().map(|o| o.id).collect();
    let order = crate::order::order_of(geo, pairs)?;
    if order == now_order {
        return Ok(());
    }
    let now = crate::order::color_changes(doc, &now_order);
    let best = crate::order::color_changes(doc, &order);
    if best < now {
        let objects: Vec<_> = now_order
            .iter()
            .zip(&order)
            .filter_map(|(a, b)| (a != b).then_some(*a))
            .collect();
        let at = objects
            .first()
            .and_then(|id| doc.object(*id))
            .map_or(Vec2::ZERO, center_of);
        issues.push(Issue {
            detail: Detail::ColorChanges { now, best },
            severity: Severity::Warning,
            objects,
            at,
            fix: Some(Command::Reorder { order }),
            no_fix: None,
        });
    }
    Ok(())
}

/// The jumps without a trim of one object.
struct Jumps {
    id: ObjectId,
    /// Where the first run starts, mm.
    at: Vec2,
    /// Length of the first run, mm.
    length_mm: f64,
    /// Every run: its first record within the object, and where the trim
    /// goes (the last stitch before it), mm.
    runs: Vec<(usize, Vec2)>,
}

fn jump_without_trim(doc: &Document, output: &MachineOutput, issues: &mut Vec<Issue>) {
    use crate::machine::Command as MachineCommand;
    use crate::object::{BlockKind, BlockPoint};
    let model = |x: f64, y: f64| Vec2::new(x / 10.0, -y / 10.0);
    let records = &output.design.records;
    let mut found: Vec<Jumps> = Vec::new();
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
        let at = model(before.x, before.y);
        let trim_at = last_stitched.map_or(at, |r| model(r.x, r.y));
        if found.last().is_none_or(|jumps| jumps.id != span.id) {
            if found.len() == MAX_ISSUES_PER_RULE {
                break;
            }
            found.push(Jumps {
                id: span.id,
                at,
                length_mm: length,
                runs: Vec::new(),
            });
        }
        if let Some(jumps) = found.last_mut() {
            jumps.runs.push((start - span.records.start, trim_at));
        }
    }
    let objects: HashMap<ObjectId, &Object> = doc.objects.iter().map(|o| (o.id, o)).collect();
    // The trims count against the records of every block of the document.
    let block_points = doc.block_point_count();
    for jumps in found {
        let Some(object) = objects.get(&jumps.id) else {
            continue;
        };
        let fix = match &object.body {
            ObjectBody::StitchBlock { .. }
                if block_points.saturating_add(jumps.runs.len()) > crate::MAX_BLOCK_POINTS =>
            {
                None
            }
            ObjectBody::StitchBlock { points, .. } => {
                // A trim before every run, in one step.
                let mut fixed = Vec::with_capacity(points.len().saturating_add(jumps.runs.len()));
                let mut runs = jumps.runs.iter().peekable();
                for (index, point) in points.iter().enumerate() {
                    while let Some((_, pos)) = runs.next_if(|(offset, _)| *offset == index) {
                        fixed.push(BlockPoint {
                            pos: *pos,
                            kind: BlockKind::Trim,
                        });
                    }
                    fixed.push(*point);
                }
                Some(Command::SetBlockPoints {
                    id: jumps.id,
                    points: fixed,
                })
            }
            // The trims between the letters are off: on, and with the
            // default distance when the one of the document is longer.
            ObjectBody::Text(text) if !text.spec.tie_letters => {
                let tie = Command::SetText {
                    id: jumps.id,
                    spec: TextSpec {
                        tie_letters: true,
                        ..text.spec.clone()
                    },
                    stitch: text.stitch,
                };
                let default = crate::document::DocSettings::default().trim_jump_mm;
                if doc.settings.trim_jump_mm > default {
                    let mut settings = doc.settings;
                    settings.trim_jump_mm = default;
                    Some(Command::Batch(vec![tie, Command::SetSettings { settings }]))
                } else {
                    Some(tie)
                }
            }
            ObjectBody::Shape { .. } | ObjectBody::Text(_)
                if doc.settings.trim_jump_mm
                    > crate::document::DocSettings::default().trim_jump_mm =>
            {
                let mut settings = doc.settings;
                settings.trim_jump_mm = crate::document::DocSettings::default().trim_jump_mm;
                Some(Command::SetSettings { settings })
            }
            ObjectBody::Shape { .. } | ObjectBody::Text(_) => None,
        };
        let too_many = fix.is_none() && matches!(object.body, ObjectBody::StitchBlock { .. });
        issues.push(Issue {
            detail: Detail::JumpWithoutTrim {
                length_mm: jumps.length_mm,
                count: jumps.runs.len(),
            },
            severity: Severity::Warning,
            objects: vec![jumps.id],
            at: jumps.at,
            fix,
            no_fix: too_many.then_some(NoFix::TooManyPoints),
        });
    }
}

/// The same fill parameters, bit for bit (as the stitches see them).
fn same_fill(a: &FillParams, b: &FillParams) -> bool {
    let bits = |p: &FillParams| {
        let FillParams {
            density,
            angle_deg,
            pitch,
            frequency,
            pull_comp,
            underlay,
            underlay_spacing,
            underlay_inset,
        } = *p;
        (
            [
                density,
                angle_deg,
                pitch,
                frequency,
                pull_comp,
                underlay_spacing,
                underlay_inset,
            ]
            .map(f64::to_bits),
            underlay,
        )
    };
    bits(a) == bits(b)
}

fn separate_twins(
    geo: &mut Geometry<'_>,
    pairs: &BoxPairs,
    issues: &mut Vec<Issue>,
) -> Result<(), Spent> {
    // A merge must not jump over an overlapping object: every pair is needed.
    if !pairs.complete {
        return Ok(());
    }
    let doc = geo.doc;
    let n = doc.objects.len();
    let neighbours = pairs.neighbours(n);
    let mut used = vec![false; n];
    let mut emitted = 0;
    for i in 0..n {
        if emitted >= MAX_ISSUES_PER_RULE {
            return Ok(());
        }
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
        // Twins come after it, among the objects whose boxes touch its own.
        if doc.objects[i].thread.is_none()
            || !neighbours[i]
                .iter()
                .any(|&j| j > i && twin_candidate(doc, i, j, params))
            || !matches!(geo.cover(i)?, Ok(Some(_)))
        {
            continue;
        }
        let group = twins_of(geo, &neighbours, i, params, &mut used)?;
        if group.len() > 1 {
            let ids: Vec<ObjectId> = group.iter().map(|&index| doc.objects[index].id).collect();
            emitted += 1;
            issues.push(Issue {
                detail: Detail::SeparateTwins { objects: ids.len() },
                severity: Severity::Info,
                at: center_of(&doc.objects[group[0]]),
                fix: crate::auto::merge_command(doc, &ids).ok(),
                objects: ids,
                no_fix: None,
            });
        }
    }
    Ok(())
}

/// The object `j` is a fill with the parameters `params` and the thread of
/// the object `i`.
fn twin_candidate(doc: &Document, i: usize, j: usize, params: &FillParams) -> bool {
    matches!(
        &doc.objects[j].body,
        ObjectBody::Shape {
            stitch: StitchSpec::Fill(other),
            ..
        } if same_fill(params, other)
    ) && doc.objects[i].thread == doc.objects[j].thread
}

/// The group of the fill `i`: the fills after it with the same thread and
/// parameters that touch a member, with no overlapping object sewn between
/// them; in sewing order.
fn twins_of(
    geo: &mut Geometry<'_>,
    neighbours: &[Vec<usize>],
    i: usize,
    params: &FillParams,
    used: &mut [bool],
) -> Result<Vec<usize>, Spent> {
    let doc = geo.doc;
    let mut group = vec![i];
    used[i] = true;
    let mut cursor = 0;
    while cursor < group.len() {
        let member = group[cursor];
        cursor += 1;
        let Ok(Some(a)) = geo.cover(member)? else {
            continue;
        };
        for &j in &neighbours[member] {
            if j <= i || used[j] {
                continue;
            }
            if !twin_candidate(doc, i, j, params) {
                continue;
            }
            let Ok(Some(b)) = geo.cover(j)? else { continue };
            if !matches!(geo.touches(&a, &b)?, Ok(true)) {
                continue;
            }
            let (lo, hi) = (member.min(j), member.max(j));
            let mut blocked = false;
            for &k in neighbours[member].iter().chain(&neighbours[j]) {
                if k <= lo || k >= hi {
                    continue;
                }
                blocked = match geo.cover(k)? {
                    // An error of the geometry blocks, as no cover does.
                    Ok(Some(c)) => {
                        geo.overlap(&c, &a)?.unwrap_or(true) || geo.overlap(&c, &b)?.unwrap_or(true)
                    }
                    _ => true,
                };
                if blocked {
                    break;
                }
            }
            if !blocked {
                used[j] = true;
                group.push(j);
            }
        }
    }
    group.sort_unstable();
    Ok(group)
}

#[cfg(test)]
mod tests {
    //! The rules against their first, quadratic version (before the P6
    //! security review), on random documents.

    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::machine::Thread;
    use crate::object::{Node, NodeKind, Shape};
    use ricuci_stitch::{RunningParams, SatinParams};

    fn boxes_overlap(a: Option<Bounds>, b: Option<Bounds>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => {
                a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
            }
            _ => false,
        }
    }

    fn old_center(doc: &Document, id: ObjectId) -> Vec2 {
        doc.object(id).map_or(Vec2::ZERO, center_of)
    }

    fn reference_layers(doc: &Document, issues: &mut Vec<Issue>) {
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
                if knockouts.contains(&upper.id) || !boxes_overlap(bounds[l], bounds[u]) {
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

    fn reference_twins(doc: &Document, issues: &mut Vec<Issue>) {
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
                    if used[j] || !boxes_overlap(bounds[member], bounds[j]) {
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
                        if !boxes_overlap(bounds[k], bounds[member])
                            && !boxes_overlap(bounds[k], bounds[j])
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
                    at: old_center(doc, group[0]),
                    fix: crate::auto::merge_command(doc, &group).ok(),
                    objects: group,
                    no_fix: None,
                });
            }
        }
    }

    /// The order of the P6 before the review: predecessor lists, a full scan
    /// per step.
    fn reference_order(doc: &Document) -> Vec<ObjectId> {
        let n = doc.objects.len();
        let bounds: Vec<_> = doc.objects.iter().map(Object::bounds).collect();
        let covers: Vec<_> = doc.objects.iter().map(Object::coverage).collect();
        let mut predecessors = vec![Vec::new(); n];
        for upper in 0..n {
            for lower in 0..upper {
                if !boxes_overlap(bounds[lower], bounds[upper]) {
                    continue;
                }
                let overlap = match (&covers[lower], &covers[upper]) {
                    (Ok(Some(a)), Ok(Some(b))) => {
                        a.intersection(b).is_ok_and(|area| area.area() > 0.0)
                    }
                    (Ok(_), Ok(_)) => true,
                    _ => false,
                };
                if overlap {
                    predecessors[upper].push(lower);
                }
            }
        }
        let mut placed = vec![false; n];
        let mut result = Vec::with_capacity(n);
        let mut current = 0;
        while result.len() < n {
            let available = |i: usize, placed: &[bool]| {
                !placed[i] && predecessors[i].iter().all(|&p| placed[p])
            };
            let same = (0..n).find(|&i| {
                available(i, &placed)
                    && matches!((&doc.objects[current].thread, &doc.objects[i].thread), (Some(a), Some(b)) if a == b)
            });
            let Some(i) = same.or_else(|| (0..n).find(|&i| available(i, &placed))) else {
                break;
            };
            placed[i] = true;
            result.push(doc.objects[i].id);
            current = i;
        }
        result
    }

    /// A deterministic generator (xorshift64).
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }

        fn mm(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.below(1000) as f64 / 1000.0
        }
    }

    fn corner(x: f64, y: f64) -> Node {
        Node::new(Vec2::new(x, y), NodeKind::Corner)
    }

    /// Up to 27 objects on 50 × 50 mm: rectangles and triangles filled,
    /// satin and running lines, a few knockouts, three colours and no
    /// thread.
    fn random_doc(random: &mut Random) -> Document {
        let count = 2 + random.below(26);
        let mut doc = Document::new();
        for id in 0..count {
            let (x, y) = (random.mm(0.0, 40.0), random.mm(0.0, 40.0));
            let (w, h) = (random.mm(2.0, 15.0), random.mm(2.0, 15.0));
            let fill = StitchSpec::Fill(if random.below(4) == 0 {
                FillParams {
                    density: 3.0,
                    ..FillParams::default()
                }
            } else {
                FillParams::default()
            });
            let line = Shape {
                nodes: vec![corner(x, y), corner(x + w, y + h)],
                closed: false,
            };
            let mut body = match random.below(10) {
                0..=4 => {
                    ObjectBody::shape(Shape::rect(Vec2::new(x, y), Vec2::new(x + w, y + h)), fill)
                }
                5 | 6 => ObjectBody::shape(
                    Shape {
                        nodes: vec![corner(x, y), corner(x + w, y), corner(x, y + h)],
                        closed: true,
                    },
                    fill,
                ),
                7 => ObjectBody::shape(
                    line,
                    StitchSpec::Satin(SatinParams {
                        width: random.mm(1.0, 6.0),
                        ..SatinParams::default()
                    }),
                ),
                8 => ObjectBody::shape(line, StitchSpec::Running(RunningParams::default())),
                _ => ObjectBody::shape(Shape::rect(Vec2::new(x, y), Vec2::new(x + w, y + h)), fill),
            };
            if let ObjectBody::Shape {
                stitch: StitchSpec::Fill(_),
                knockouts,
                ..
            } = &mut body
                && random.below(5) == 0
            {
                let other = random.below(count);
                if other != id {
                    knockouts.push(ObjectId(other));
                }
            }
            doc.objects.push(Object {
                id: ObjectId(id),
                name: String::new(),
                thread: (random.below(8) != 0).then(|| Thread::rgb(1 + random.below(3) as u32)),
                body,
            });
        }
        doc.next_id = count;
        doc
    }

    /// A star fill of `nodes` corner nodes, radii `outer` and `inner` in turn.
    fn star(id: u64, center: Vec2, outer: f64, inner: f64, nodes: u32) -> Object {
        let nodes = (0..nodes)
            .map(|i| {
                let (sin, cos) = ricuci_geom::sin_cos_deg(360.0 * f64::from(i) / f64::from(nodes));
                let r = if i % 2 == 0 { outer } else { inner };
                corner(center.x + cos * r, center.y + sin * r)
            })
            .collect();
        Object {
            id: ObjectId(id),
            name: String::new(),
            thread: Some(Thread::rgb(9)),
            body: ObjectBody::shape(
                Shape {
                    nodes,
                    closed: true,
                },
                StitchSpec::Fill(FillParams::default()),
            ),
        }
    }

    /// Three fills with three star knockouts each, a fill over the first
    /// without a knockout, and a star that both of the first two fills
    /// knock out (its tasks are charged once per export).
    fn budget_doc() -> Document {
        let mut doc = Document::new();
        for f in 0..3u64 {
            let x = f as f64 * 40.0;
            doc.objects.push(Object {
                id: ObjectId(f),
                name: String::new(),
                thread: Some(Thread::rgb(f as u32 + 1)),
                body: ObjectBody::Shape {
                    shape: Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 30.0, 30.0)),
                    stitch: StitchSpec::Fill(FillParams::default()),
                    contours: Vec::new(),
                    knockouts: (0..3)
                        .map(|k| ObjectId(10 + 3 * f + k))
                        .chain((f < 2).then_some(ObjectId(19)))
                        .collect(),
                },
            });
        }
        doc.objects.push(Object {
            id: ObjectId(3),
            name: String::new(),
            thread: Some(Thread::rgb(7)),
            body: ObjectBody::shape(
                Shape::rect(Vec2::new(20.0, 20.0), Vec2::new(50.0, 50.0)),
                StitchSpec::Fill(FillParams::default()),
            ),
        });
        for f in 0..3u64 {
            for k in 0..3u64 {
                let center = Vec2::new(f as f64 * 40.0 + 6.0 + k as f64 * 9.0, 8.0);
                doc.objects.push(star(10 + 3 * f + k, center, 4.0, 1.5, 61));
            }
        }
        doc.objects
            .push(star(19, Vec2::new(35.0, 22.0), 7.0, 3.0, 61));
        doc.next_id = 20;
        doc
    }

    /// Units that `run` spends on `doc` with a budget without end.
    fn cost(run: impl FnOnce(&mut Budget)) -> u64 {
        let all = u64::MAX / 4;
        let mut budget = Budget::new(all);
        run(&mut budget);
        all - budget.left()
    }

    /// Same document, same records and issues, whatever the cache holds:
    /// the budgets run out in the middle of the export and of the check.
    #[test]
    fn budgets_depend_on_the_document_only() {
        let original = budget_doc();
        let export = cost(|b| {
            original.to_machine_within(&mut StitchCache::new(), b);
        });
        let output = original.to_machine(&mut StitchCache::new());
        let checking = cost(|b| {
            check_in(&original, &output, &mut StitchCache::new(), b);
        });
        let (export_units, check_units) = (export / 2, checking / 2);
        let run = |doc: &Document, cache: &mut StitchCache| {
            let output = doc.to_machine_within(cache, &mut Budget::new(export_units));
            cache.retain(doc);
            let issues = check_in(doc, &output, cache, &mut Budget::new(check_units));
            (output, issues)
        };
        let cold = run(&original, &mut StitchCache::new());
        let skipped: Vec<_> = cold.0.skipped.iter().map(|s| s.id).collect();
        assert!(
            !skipped.is_empty() && !skipped.contains(&ObjectId(0)),
            "{skipped:?}"
        );
        assert!(cold.1.iter().any(|i| i.rule() == Rule::Unfinished));
        let mut doc = original.clone();
        let mut cache = StitchCache::new();
        assert_eq!(run(&doc, &mut cache), cold);
        let mut history = crate::History::new();
        for (id, by) in [(11, 1.0), (3, -0.5), (17, 300.0), (0, 2.0), (17, 1.0)] {
            history
                .execute(
                    &mut doc,
                    Command::Transform {
                        ids: vec![ObjectId(id)],
                        op: TransformOp::Translate(Vec2::new(by, 0.0)),
                    },
                )
                .unwrap();
            let warm = run(&doc, &mut cache);
            assert_eq!(
                warm,
                run(&doc, &mut StitchCache::new()),
                "after moving {id}"
            );
        }
        while history.undo(&mut doc).unwrap().is_some() {
            let warm = run(&doc, &mut cache);
            assert_eq!(warm, run(&doc, &mut StitchCache::new()), "after an undo");
        }
        assert_eq!(doc, original);
        assert_eq!(run(&doc, &mut cache), cold);
    }

    #[test]
    fn rules_match_their_first_version() {
        let mut random = Random(0x5eed_1234_abcd);
        // The cases are not empty: issues of both rules, orders that change.
        let (mut layers, mut twins, mut reordered) = (0, 0, 0);
        for round in 0..200 {
            let doc = random_doc(&mut random);
            let mut cache = StitchCache::new();
            let output = doc.to_machine(&mut cache);
            let found = check(&doc, &output, &mut cache);
            let position =
                |id: Option<&ObjectId>| id.and_then(|id| doc.index_of(*id)).unwrap_or(usize::MAX);
            for (rule, reference) in [
                (
                    Rule::Layers,
                    reference_layers as fn(&Document, &mut Vec<Issue>),
                ),
                (Rule::SeparateTwins, reference_twins),
            ] {
                let mut expected = Vec::new();
                reference(&doc, &mut expected);
                expected
                    .sort_by_key(|i| (std::cmp::Reverse(i.severity), position(i.objects.first())));
                let actual: Vec<_> = found.iter().filter(|i| i.rule() == rule).cloned().collect();
                match rule {
                    Rule::Layers => layers += actual.len(),
                    _ => twins += actual.len(),
                }
                assert_eq!(actual, expected, "round {round}, {rule:?}: {doc:?}");
            }
            let order = crate::order::optimal_order(&doc);
            assert_eq!(order, reference_order(&doc), "round {round}: {doc:?}");
            if order.iter().ne(doc.objects.iter().map(|o| &o.id)) {
                reordered += 1;
            }
        }
        eprintln!("layers {layers}, twins {twins}, reordered {reordered}");
        assert!(layers > 100 && twins > 20 && reordered > 20);
    }
}
