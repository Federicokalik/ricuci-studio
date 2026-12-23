// SPDX-License-Identifier: AGPL-3.0-or-later

//! Computation behind the Send page: machine files, compatibility and the
//! optional work sheet PDF. Everything here is cached by [`ComputedKey`].

use ricuci_doc::check::Issue;
use ricuci_doc::split::{self, SplitError, SplitOptions};
use ricuci_doc::stats::{self, DesignStats, Rates, ThreadUse};
use ricuci_doc::{
    Command, Document, FALLBACK_PALETTE, MachineDesign, MachineOutput, ObjectBody, StitchCache,
    TransformOp, Vec2,
};
use ricuci_formats::compat::{CheckKind, Compatibility, Verdict, compatibility};
use ricuci_formats::hoops::fits_hoop;
use ricuci_formats::machines::{MachinePreset, preset};
use ricuci_formats::{Format, Hoop, TrimMode, WriteOptions};
use ricuci_print::{PartSection, ThreadRow, WorkSheetInput, WorkSheetLabels, to_pdf, work_sheet};

use crate::app::RicuciApp;
use crate::files;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::machines::{MachineProfile, OwnedHoop};
use crate::panels::widgets;
use crate::send::{self, OutFile, SendError};

/// The fields of the machine that change the prepared files. The preferred
/// destination is left out on purpose: choosing a folder must not rebuild
/// the files or the work sheet.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MachineKey {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) preset: String,
    pub(super) format: Format,
    pub(super) hoops: Vec<OwnedHoop>,
    pub(super) speed: f64,
}

impl MachineKey {
    pub(super) fn of(machine: &MachineProfile) -> Self {
        Self {
            id: machine.id,
            name: machine.name.clone(),
            preset: machine.preset.clone(),
            format: machine.format,
            hoops: machine.hoops.clone(),
            speed: machine.stitches_per_minute,
        }
    }
}

/// What makes the prepared files valid.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ComputedKey {
    pub(super) generation: u64,
    pub(super) document_name: String,
    pub(super) machine: Option<MachineKey>,
    pub(super) format: Format,
    pub(super) hoop: Option<OwnedHoop>,
    pub(super) split: Option<SplitOptions>,
    pub(super) add_sheet: bool,
}

impl ComputedKey {
    pub(super) fn new(
        app: &RicuciApp,
        machine: Option<&MachineProfile>,
        hoop: Option<&OwnedHoop>,
        add_sheet: bool,
    ) -> Self {
        let format = machine.map_or(Format::Pes, |m| m.format);
        Self {
            generation: app.editor().generation(),
            document_name: app.document_name().to_owned(),
            machine: machine.map(MachineKey::of),
            format,
            hoop: hoop.cloned(),
            split: app.split.clone(),
            add_sheet,
        }
    }
}

/// One machine file ready to be sent, with what the page shows about it.
#[derive(Clone, Debug)]
pub(super) struct FileEntry {
    pub(super) file: OutFile,
    pub(super) width_mm: f64,
    pub(super) height_mm: f64,
    pub(super) stitches: usize,
    pub(super) compat: Compatibility,
}

impl FileEntry {
    /// The file has no blocking check.
    pub(super) fn can_send(&self) -> bool {
        self.compat.can_send()
    }

    /// The hoop check does not fit the design as it is (not even turned).
    pub(super) fn hoop_blocked(&self) -> bool {
        self.compat.checks.iter().any(|check| {
            matches!(check.kind, CheckKind::Hoop { .. }) && check.verdict == Verdict::Blocked
        })
    }
}

/// One optional work sheet file.
#[derive(Clone, Debug)]
pub(super) struct SheetEntry {
    pub(super) file: OutFile,
}

/// Everything the page borrows while drawing.
#[derive(Clone, Debug)]
pub(super) struct Computed {
    pub(super) key: ComputedKey,
    pub(super) files: Vec<FileEntry>,
    pub(super) sheet: Option<SheetEntry>,
    /// Why the prepared work sheet could not be made.
    pub(super) sheet_error: Option<String>,
    /// Why the design could not be divided into parts.
    pub(super) division_error: Option<String>,
    /// The design has no stitch records at all.
    pub(super) empty: bool,
    /// At least one object is a stitch block (cannot be scaled).
    pub(super) has_blocks: bool,
    /// A file's hoop check is blocked and the whole design could be shrunk
    /// to fit the selected hoop.
    pub(super) fit_percent: Option<u32>,
    /// Some file's hoop check is blocked.
    pub(super) hoop_blocked: bool,
    /// The sewing check findings of the document.
    pub(super) issues: Vec<Issue>,
}

impl Computed {
    /// Files to hand to the sender, in order (the sheet last).
    pub(super) fn out_files(&self) -> Vec<OutFile> {
        self.files
            .iter()
            .map(|entry| entry.file.clone())
            .chain(self.sheet.iter().map(|sheet| sheet.file.clone()))
            .collect()
    }

    /// Every file has no blocking compatibility check and the list is not
    /// empty.
    pub(super) fn files_can_send(&self) -> bool {
        !self.files.is_empty() && self.files.iter().all(FileEntry::can_send)
    }

    /// Worst verdict among the machine files.
    pub(super) fn verdict(&self) -> Verdict {
        if self.files.is_empty() {
            Verdict::Blocked
        } else {
            self.files
                .iter()
                .map(|entry| entry.compat.verdict())
                .max()
                .unwrap_or(Verdict::Ok)
        }
    }
}

/// Converts an owned hoop in mm into the machine hoop in 0.1 mm.
pub(super) fn owned_to_hoop(hoop: &OwnedHoop) -> Hoop {
    let width = tenths(hoop.width_mm);
    let height = tenths(hoop.height_mm);
    let name = hoop.name.trim();
    Hoop {
        width,
        height,
        name: (!name.is_empty()).then(|| name.to_owned()),
    }
}

fn tenths(mm: f64) -> u32 {
    let value = (mm * 10.0).round();
    if value.is_finite() && value >= 0.0 {
        value.min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

/// The box the hoop for writing must hold, 0.1 mm: the design, or with a
/// division the hoop it was divided for (every part fits it, turned parts
/// included), so the automatic choice takes that hoop and not «none fits».
pub(super) fn sending_extents(app: &RicuciApp) -> ricuci_doc::Extents {
    match &app.split {
        Some(options) => {
            let [width, height] = options.hoop_mm;
            ricuci_doc::Extents {
                min_x: -width * 5.0,
                max_x: width * 5.0,
                min_y: -height * 5.0,
                max_y: height * 5.0,
            }
        }
        None => app.editor().output().design.extents(),
    }
}

/// The hoop used for writing: the chosen one, or the smallest owned hoop in
/// which the design fits (turned included), otherwise the largest owned one.
/// The bool is `true` when the automatic choice found a hoop that fits.
pub(super) fn resolve_hoop(
    machine: &MachineProfile,
    chosen: Option<usize>,
    extents: &ricuci_doc::Extents,
) -> Option<(usize, OwnedHoop, bool)> {
    if let Some(index) = chosen
        && let Some(hoop) = machine.hoops.get(index)
    {
        return Some((index, hoop.clone(), true));
    }
    if machine.hoops.is_empty() {
        return None;
    }
    let fits = |hoop: &OwnedHoop| {
        let as_is = owned_to_hoop(hoop);
        let turned = Hoop {
            width: as_is.height,
            height: as_is.width,
            name: None,
        };
        fits_hoop(extents, &as_is) || fits_hoop(extents, &turned)
    };
    let order = |hoop: &OwnedHoop| {
        (
            hoop.width_mm * hoop.height_mm,
            hoop.width_mm.min(hoop.height_mm),
            hoop.width_mm.max(hoop.height_mm),
        )
    };
    let best = machine
        .hoops
        .iter()
        .enumerate()
        .filter(|(_, hoop)| fits(hoop))
        .min_by(|(ia, a), (ib, b)| {
            let (ka, kb) = (order(a), order(b));
            ka.0.total_cmp(&kb.0)
                .then(ka.1.total_cmp(&kb.1))
                .then(ka.2.total_cmp(&kb.2))
                .then(ia.cmp(ib))
        });
    if let Some((index, hoop)) = best {
        return Some((index, hoop.clone(), true));
    }
    let largest = machine.hoops.iter().enumerate().max_by(|(ia, a), (ib, b)| {
        let (ka, kb) = (order(a), order(b));
        ka.0.total_cmp(&kb.0)
            .then(ka.1.total_cmp(&kb.1))
            .then(ka.2.total_cmp(&kb.2))
            .then(ib.cmp(ia))
    });
    largest.map(|(index, hoop)| (index, hoop.clone(), false))
}

/// Builds the files and compatibility of `key`.
pub(super) fn compute(app: &RicuciApp, key: &ComputedKey) -> Computed {
    let doc = app.editor().document();
    let output = app.editor().output();
    let mut issues = app.editor().issues().to_vec();
    let has_blocks = doc
        .objects
        .iter()
        .any(|object| matches!(object.body, ObjectBody::StitchBlock { .. }));
    let empty = output.design.records.is_empty();
    let machine = app.machines.current();

    let Some(machine) = machine else {
        return Computed {
            key: key.clone(),
            files: Vec::new(),
            sheet: None,
            sheet_error: None,
            division_error: None,
            empty,
            has_blocks,
            fit_percent: None,
            hoop_blocked: false,
            issues,
        };
    };
    let Some(hoop) = key.hoop.as_ref() else {
        return Computed {
            key: key.clone(),
            files: Vec::new(),
            sheet: None,
            sheet_error: None,
            division_error: None,
            empty,
            has_blocks,
            fit_percent: None,
            hoop_blocked: false,
            issues,
        };
    };
    let hoop_value = owned_to_hoop(hoop);
    let format = key.format;
    let date = files::now_stamp();
    let document_name = key.document_name.clone();

    let mut cache = StitchCache::new();
    let mut entries: Vec<FileEntry> = Vec::new();
    let mut part_designs: Vec<MachineDesign> = Vec::new();
    // What the work sheet says for each part: computed with the same plan,
    // so the division runs once.
    let mut part_instructions: Vec<String> = Vec::new();
    let mut division_error: Option<String> = None;

    if empty {
        // No machine file can be written.
    } else if let Some(options) = &key.split {
        match split::split(doc, &mut cache, options) {
            Ok(plan) if plan.parts.len() > 1 => {
                // Every part fits its hoop: the whole design outside the
                // hoop is not a problem of what is sent.
                issues.retain(|issue| {
                    !matches!(issue.detail, ricuci_doc::check::Detail::OutsideHoop { .. })
                });
                for (index, part) in plan.parts.iter().enumerate() {
                    let part_output = part.document.to_machine(&mut cache);
                    let number = index + 1;
                    let part_name = part_file_name(&document_name, format, number);
                    let entry = build_entry(
                        &part_output,
                        &document_name,
                        Some(&part_name),
                        format,
                        Some(&hoop_value),
                        &date,
                    );
                    entries.push(entry);
                    part_designs.push(part_output.design);
                    part_instructions.push(part_instruction(index, &plan.parts));
                }
            }
            Ok(_) => {
                let entry = build_entry(
                    output,
                    &document_name,
                    None,
                    format,
                    Some(&hoop_value),
                    &date,
                );
                entries.push(entry);
            }
            Err(error) => {
                division_error = Some(split_error_text(&error));
            }
        }
    } else {
        let entry = build_entry(
            output,
            &document_name,
            None,
            format,
            Some(&hoop_value),
            &date,
        );
        entries.push(entry);
    }

    let hoop_blocked = entries.iter().any(FileEntry::hoop_blocked);
    let fit_percent = if hoop_blocked {
        entries
            .iter()
            .filter(|entry| entry.hoop_blocked())
            .filter_map(|entry| entry.compat.fit_percent)
            .min()
    } else {
        None
    };

    let mut sheet = None;
    let mut sheet_error = None;
    if key.add_sheet && !empty && division_error.is_none() {
        match build_sheet(
            &document_name,
            output,
            &entries,
            &part_designs,
            &part_instructions,
            machine,
            hoop,
            doc,
        ) {
            Ok(sheet_entry) => sheet = Some(sheet_entry),
            Err(error) => {
                log::error!("work sheet failed: {error}");
                sheet_error = Some(tr("send.sheet_error").to_owned());
            }
        }
    }

    Computed {
        key: key.clone(),
        files: entries,
        sheet,
        sheet_error,
        division_error,
        empty,
        has_blocks,
        fit_percent,
        hoop_blocked,
        issues,
    }
}

fn build_entry(
    output: &MachineOutput,
    design_name: &str,
    file_name: Option<&str>,
    format: Format,
    hoop: Option<&Hoop>,
    date: &str,
) -> FileEntry {
    let options = WriteOptions {
        label: Some(design_name.to_owned()),
        date: Some(date.to_owned()),
        hoop: hoop.cloned(),
        trims: TrimMode::default(),
    };
    let compat = compatibility(&output.design, format, hoop, &options);
    match send::machine_file(output, design_name, date, format, hoop) {
        Ok(mut file) => {
            if let Some(name) = file_name {
                file.name = name.to_owned();
            }
            let stats = stats::stats(&output.design, &ThreadUse::default());
            FileEntry {
                file,
                width_mm: stats.size_mm[0],
                height_mm: stats.size_mm[1],
                stitches: stats.stitches,
                compat,
            }
        }
        Err(_) => FileEntry {
            file: OutFile {
                name: file_name.map_or_else(
                    || files::proposed_file_name(design_name, format),
                    str::to_owned,
                ),
                bytes: Vec::new(),
            },
            width_mm: 0.0,
            height_mm: 0.0,
            stitches: stats::stats(&output.design, &ThreadUse::default()).stitches,
            compat,
        },
    }
}

/// Longest file name the send accepts, bytes.
const MAX_SEND_NAME_BYTES: usize = 200;

/// File name of part `number` of a divided design: the cleaned whole-design
/// stem, then the suffix and extension. The stem is shortened on a character
/// boundary when needed, so the suffix can never be truncated away and two
/// parts can never end up with the same name.
fn part_file_name(document_name: &str, format: Format, number: usize) -> String {
    let base = files::proposed_file_name(document_name, format);
    let extension = format!(".{}", format.extension());
    let stem = base.strip_suffix(&extension).unwrap_or(&base);
    let suffix = tr_args(
        "send.part_file_name",
        &[("name", ""), ("n", &number.to_string())],
    );
    let tail = format!("{suffix}{extension}");
    let budget = MAX_SEND_NAME_BYTES.saturating_sub(tail.len());
    let stem = truncate_utf8(stem, budget);
    format!("{stem}{tail}")
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn split_error_text(error: &SplitError) -> String {
    match error {
        SplitError::Empty => tr("send.split_empty").to_owned(),
        SplitError::TooManyParts => tr("send.split_too_many").to_owned(),
        SplitError::TooLarge => tr("send.split_too_large").to_owned(),
        SplitError::InvalidOptions(_) => tr("send.split_invalid").to_owned(),
        _ => tr("send.split_failed").to_owned(),
    }
}

fn sheet_labels() -> WorkSheetLabels {
    WorkSheetLabels {
        head: tr("send.sheet_head").to_owned(),
        number: tr("send.sheet_number").to_owned(),
        thread: tr("send.sheet_thread").to_owned(),
        code: tr("send.sheet_code").to_owned(),
        stitches: tr("send.sheet_stitches").to_owned(),
        meters: tr("send.sheet_meters").to_owned(),
        notes: tr("send.sheet_notes").to_owned(),
        part: tr("send.sheet_part").to_owned(),
        page: tr("send.sheet_page").to_owned(),
    }
}

fn sheet_file_name(document_name: &str) -> String {
    let native = files::proposed_native_name(document_name);
    let stem = native.strip_suffix(".ric").unwrap_or(&native);
    tr_args("send.sheet_file_name", &[("name", stem)])
}

fn fabric_label(fabric: Option<ricuci_doc::Fabric>) -> Option<&'static str> {
    fabric.map(|fabric| match fabric {
        ricuci_doc::Fabric::Cotton => tr("fabric.cotton"),
        ricuci_doc::Fabric::Linen => tr("fabric.linen"),
        ricuci_doc::Fabric::Denim => tr("fabric.denim"),
        ricuci_doc::Fabric::Fleece => tr("fabric.fleece"),
        ricuci_doc::Fabric::Felt => tr("fabric.felt"),
        ricuci_doc::Fabric::Terry => tr("fabric.terry"),
    })
}

fn block_colors(design: &MachineDesign) -> Vec<u32> {
    if design.threads.is_empty() {
        FALLBACK_PALETTE.to_vec()
    } else {
        design
            .threads
            .iter()
            .map(|thread| thread.rgb & 0x00FF_FFFF)
            .collect()
    }
}

fn thread_rows(design: &MachineDesign, stats: &DesignStats) -> Vec<ThreadRow> {
    stats
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let thread = block.thread.as_ref().or_else(|| design.threads.get(index));
            let rgb = thread.map_or_else(
                || FALLBACK_PALETTE[index % FALLBACK_PALETTE.len()],
                |thread| thread.rgb & 0x00FF_FFFF,
            );
            let name = widgets::thread_display_name(thread);
            ThreadRow {
                rgb,
                name,
                code: String::new(),
                stitches: block.stitches,
                meters: block.top_thread_m,
            }
        })
        .collect()
}

fn part_instruction(index: usize, parts: &[split::Part]) -> String {
    let Some(part) = parts.get(index) else {
        return String::new();
    };
    if index == 0 {
        return crate::pages::multi_hoop::with_turn_note(tr("send.sheet_part_first"), part.turned);
    }
    let moves = move_phrase(part.move_from_previous_mm.x, part.move_from_previous_mm.y);
    tr_args("send.sheet_part_move", &[("moves", &moves)])
}

fn move_phrase(dx: f64, dy: f64) -> String {
    let mut clauses: Vec<String> = Vec::new();
    if dx.abs() > 1e-6 {
        let dir = if dx > 0.0 {
            tr("multi_hoop.dir_right")
        } else {
            tr("multi_hoop.dir_left")
        };
        clauses.push(tr_args(
            "multi_hoop.move_one",
            &[("n", &format::length(dx.abs())), ("dir", dir)],
        ));
    }
    if dy.abs() > 1e-6 {
        let dir = if dy > 0.0 {
            tr("multi_hoop.dir_up")
        } else {
            tr("multi_hoop.dir_down")
        };
        clauses.push(tr_args(
            "multi_hoop.move_one",
            &[("n", &format::length(dy.abs())), ("dir", dir)],
        ));
    }
    match (clauses.first(), clauses.get(1)) {
        (Some(first), Some(second)) => tr_args(
            "multi_hoop.move_and",
            &[("first", first), ("second", second)],
        ),
        (Some(only), None) => only.clone(),
        _ => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_sheet(
    document_name: &str,
    output: &MachineOutput,
    entries: &[FileEntry],
    part_designs: &[MachineDesign],
    part_instructions: &[String],
    machine: &MachineProfile,
    hoop: &OwnedHoop,
    doc: &Document,
) -> Result<SheetEntry, ricuci_print::PrintError> {
    let design = &output.design;
    let thread_use = ThreadUse::default();
    let stats = stats::stats(design, &thread_use);
    let rates = Rates {
        stitches_per_minute: machine.stitches_per_minute,
        ..Rates::default()
    };
    let seconds = ricuci_doc::stats::sew_time_s(&stats, &rates);
    let minutes = format::number(seconds / 60.0, 1);
    let brand = preset(&machine.preset).map_or("", |preset| preset.brand);
    let machine_name = tr_args(
        "send.sheet_value_machine",
        &[("brand", brand), ("name", &machine.name)],
    );
    let size_value = tr_args(
        "send.sheet_value_size",
        &[
            ("width", &format::length(stats.size_mm[0])),
            ("height", &format::length(stats.size_mm[1])),
        ],
    );
    let hoop_value = hoop_size_text(hoop.width_mm, hoop.height_mm);
    let time_value = tr_args("send.sheet_value_time", &[("minutes", &minutes)]);

    let mut specs = vec![
        (tr("send.sheet_spec_size").to_owned(), size_value),
        (
            tr("send.sheet_spec_stitches").to_owned(),
            format::count(stats.stitches),
        ),
        (tr("send.sheet_spec_time").to_owned(), time_value),
        (tr("send.sheet_spec_machine").to_owned(), machine_name),
        (tr("send.sheet_spec_hoop").to_owned(), hoop_value),
    ];
    if let Some(fabric) = fabric_label(doc.production.fabric) {
        specs.push((tr("send.sheet_spec_fabric").to_owned(), fabric.to_owned()));
    }
    for (label, value) in [
        (
            tr("send.sheet_spec_stabilizer"),
            doc.production.stabilizer.trim(),
        ),
        (tr("send.sheet_spec_needle"), doc.production.needle.trim()),
        (tr("send.sheet_spec_bobbin"), doc.production.bobbin.trim()),
    ] {
        if !value.is_empty() {
            specs.push((label.to_owned(), value.to_owned()));
        }
    }

    let first_file = entries
        .first()
        .map_or_else(String::new, |entry| entry.file.name.clone());
    let subtitle = tr_args("send.sheet_subtitle", &[("file", &first_file)]);
    let parts: Vec<PartSection> = if part_designs.len() > 1 {
        part_designs
            .iter()
            .zip(part_instructions)
            .map(|(design, instruction)| PartSection {
                block_colors: block_colors(design),
                design: design.clone(),
                instruction: instruction.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };

    let input = WorkSheetInput {
        paper: ricuci_print::Paper::A4,
        labels: sheet_labels(),
        name: document_name.to_owned(),
        subtitle,
        design: design.clone(),
        block_colors: block_colors(design),
        specs,
        threads: thread_rows(design, &stats),
        notes: doc.production.notes.clone(),
        parts,
    };
    let sheet = work_sheet(&input)?;
    let bytes = to_pdf(&sheet, &fonts::sheet_fonts())?;
    Ok(SheetEntry {
        file: OutFile {
            name: sheet_file_name(document_name),
            bytes,
        },
    })
}

/// The size in millimetres as «130 × 180 mm».
pub(super) fn hoop_size_text(width: f64, height: f64) -> String {
    tr_args(
        "send.hoop_size",
        &[
            ("width", &format::length(width)),
            ("height", &format::length(height)),
        ],
    )
}

/// Applies the shrink action to the whole design around the centre of its
/// stitches, as one undo step.
pub(super) fn shrink_design(
    app: &mut RicuciApp,
    percent: u32,
) -> Result<(), ricuci_doc::CommandError> {
    let output = app.editor().output();
    let extents = output.design.extents();
    let center = Vec2::new(
        f64::midpoint(extents.min_x, extents.max_x) / 10.0,
        -f64::midpoint(extents.min_y, extents.max_y) / 10.0,
    );
    let factor = f64::from(percent) / 100.0;
    let ids: Vec<ricuci_doc::ObjectId> = app
        .editor()
        .document()
        .objects
        .iter()
        .map(|object| object.id)
        .collect();
    let command = Command::Transform {
        ids,
        op: TransformOp::Scale {
            center,
            sx: factor,
            sy: factor,
        },
    };
    app.editor_mut().execute(command)?;
    app.editor_mut().refresh();
    Ok(())
}

/// Builds the hint for the maximum owned hoop of `machine`.
pub(super) fn largest_hoop(machine: &MachineProfile) -> Option<&OwnedHoop> {
    machine.hoops.iter().max_by(|a, b| {
        (a.width_mm * a.height_mm)
            .total_cmp(&(b.width_mm * b.height_mm))
            .then(a.width_mm.total_cmp(&b.width_mm))
    })
}

/// Brand preset of `machine`, when the store has it.
pub(super) fn machine_preset(machine: &MachineProfile) -> Option<&'static MachinePreset> {
    preset(&machine.preset)
}

/// Human-readable text of a send error.
pub(super) fn send_error_text(error: &SendError) -> String {
    match error {
        SendError::Exists(_) => tr("send.exists_title").to_owned(),
        SendError::Missing => tr("send.error_missing").to_owned(),
        SendError::NoSpace { needed, free } => tr_args(
            "send.error_no_space",
            &[
                ("needed", &format::number(*needed as f64 / 1_048_576.0, 1)),
                ("free", &format::number(*free as f64 / 1_048_576.0, 1)),
            ],
        ),
        SendError::BadName(name) => tr_args("send.error_bad_name", &[("name", name)]),
        SendError::Write(name) if name.is_empty() => tr("send.error_write_generic").to_owned(),
        SendError::Write(name) => tr_args("send.error_write", &[("name", name)]),
        SendError::Verify(name) => tr_args("send.error_verify", &[("name", name)]),
        SendError::Unsupported => tr("send.error_unsupported").to_owned(),
    }
}

/// Text of a writer warning code.
pub(super) fn warning_text(code: ricuci_formats::WarningCode) -> &'static str {
    use ricuci_formats::WarningCode;
    match code {
        WarningCode::Delta63Shifted => tr("warning.delta_63_shifted"),
        WarningCode::Metadata0x83Zeroed => tr("warning.metadata_0x83_zeroed"),
        WarningCode::FillerThread => tr("warning.filler_thread"),
        WarningCode::ColorQuantized => tr("warning.color_quantized"),
        WarningCode::HoopFitExceeded => tr("warning.hoop_fit_exceeded"),
        WarningCode::HoopUnsupported => tr("warning.hoop_unsupported"),
        WarningCode::TrimDropped => tr("warning.trim_dropped"),
        _ => tr("warning.other"),
    }
}

/// Text of a writer error.
pub(super) fn write_error_text(error: &ricuci_formats::WriteError) -> &'static str {
    use ricuci_formats::{UnsupportedReason, WriteError};
    match error {
        WriteError::NotWritable(_) => tr("error.not_writable"),
        WriteError::Unsupported(reason) => match reason {
            UnsupportedReason::Empty => tr("error.unsupported_empty"),
            UnsupportedReason::MultiColor => tr("error.unsupported_multi_color"),
            UnsupportedReason::Trim => tr("error.unsupported_trim"),
            UnsupportedReason::Jump => tr("error.unsupported_jump"),
            UnsupportedReason::Stop => tr("error.unsupported_stop"),
            UnsupportedReason::DeltaRange => tr("error.unsupported_delta_range"),
            UnsupportedReason::TooManyRecords => tr("error.unsupported_too_many_records"),
            UnsupportedReason::TooLarge => tr("error.unsupported_too_large"),
            _ => tr("error.other"),
        },
        WriteError::InvalidOption { .. } => tr("error.invalid_option"),
        WriteError::NonFinite => tr("error.non_finite"),
        _ => tr("error.other"),
    }
}

/// `bytes` as a short size with Italian decimal comma.
pub(super) fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value < KB {
        tr_args("send.size_b", &[("n", &bytes.to_string())])
    } else if value < MB {
        tr_args("send.size_kb", &[("n", &format::number(value / KB, 1))])
    } else if value < GB {
        tr_args("send.size_mb", &[("n", &format::number(value / MB, 1))])
    } else {
        tr_args("send.size_gb", &[("n", &format::number(value / GB, 1))])
    }
}
