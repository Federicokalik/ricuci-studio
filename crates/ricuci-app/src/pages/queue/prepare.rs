// SPDX-License-Identifier: AGPL-3.0-or-later

//! The frozen design of the selected job, ready for «Sagoma» and «Invia», and
//! what stops them.
//!
//! - Reading the copy, checking its SHA-256, parsing it and computing its
//!   stitches never happen in the frame of the click: on the desktop a thread
//!   does it, one at a time; the browser has no threads and does it in the
//!   frame after the job is shown.
//! - The result stays until the job, its copy or the fonts it needs change.
//! - The stitches must be as many as the summary counted when the job was
//!   added: a missing or different font would sew another design.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use ricuci_doc::stats::{ThreadUse, stats};
use ricuci_doc::{
    Document, Extents, FontLibrary, FontRef, Hoop, MachineOutput, ObjectBody, StitchCache,
};
use ricuci_formats::compat::compatibility;
use ricuci_formats::hoops::fits_hoop;
use ricuci_formats::{TrimMode, WriteOptions};

use crate::app::RicuciApp;
use crate::i18n::{tr, tr_args};
use crate::machines::{MachineProfile, OwnedHoop};
use crate::queue::{CopySource, Job};

/// A frozen design with its stitches.
#[derive(Debug)]
pub(super) struct Prepared {
    pub(super) document: Document,
    pub(super) output: MachineOutput,
    stitches: usize,
    /// The fonts of its texts, and how many of them were there.
    fonts: Vec<FontRef>,
    present: usize,
}

fn present(fonts: &[FontRef], library: &FontLibrary) -> usize {
    fonts.iter().filter(|f| library.get(f).is_some()).count()
}

impl Prepared {
    fn new(source: &CopySource, library: &FontLibrary) -> Option<Self> {
        let document = source.document()?;
        let mut fonts: Vec<FontRef> = Vec::new();
        for object in &document.objects {
            if let ObjectBody::Text(text) = &object.body
                && !fonts.contains(&text.spec.font)
            {
                fonts.push(text.spec.font.clone());
            }
        }
        let output = document.to_machine(&mut StitchCache::with_fonts(library.clone()));
        Some(Self {
            stitches: stats(&output.design, &ThreadUse::default()).stitches,
            present: present(&fonts, library),
            document,
            output,
            fonts,
        })
    }

    /// The design gives the stitches the job was added with.
    pub(super) fn is_faithful(&self, job: &Job) -> bool {
        self.present == self.fonts.len() && self.stitches == job.summary.stitches
    }
}

/// The copy of the selected job.
#[derive(Clone, Debug)]
pub(super) enum JobCopy {
    /// Not ready yet.
    Waiting,
    /// Missing, changed or unreadable.
    Missing,
    /// Ready.
    Ready(Arc<Prepared>),
}

/// `None` while it runs, then the design or the lack of it.
type Slot = Arc<Mutex<Option<Option<Arc<Prepared>>>>>;

fn put(slot: &Slot, answer: Option<Arc<Prepared>>) {
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
}

/// The job and the bytes a result is for: id, SHA-256, copy revision.
type Key = (u64, Option<String>, u64);

#[derive(Clone, Debug)]
struct Running {
    key: Key,
    slot: Slot,
    /// What is left to do in a later frame, where there are no threads.
    later: Option<(u64, Arc<(CopySource, FontLibrary)>)>,
}

/// Prepares the selected job and keeps the result.
#[derive(Clone, Debug, Default)]
pub(super) struct Preparation {
    done: Option<(Key, Option<Arc<Prepared>>)>,
    running: Option<Running>,
    check: Option<Check>,
}

/// The last check of a design on a machine.
#[derive(Clone, Debug)]
struct Check {
    prepared: Arc<Prepared>,
    machine: MachineProfile,
    design: String,
    result: Result<Hoop, Block>,
}

impl Preparation {
    /// The copy of `job`; starts its preparation when it is due.
    pub(super) fn update(
        &mut self,
        ctx: &egui::Context,
        app: &mut RicuciApp,
        job: &Job,
    ) -> JobCopy {
        let key = (job.id, job.copy_sha256.clone(), app.queue.copy_revision());
        self.collect(ctx);
        if let Some((done, answer)) = &self.done
            && (done.0, &done.1) == (key.0, &key.1)
        {
            match answer {
                // A copy that was missing may be there after a change.
                None if done.2 == key.2 => return JobCopy::Missing,
                None => {}
                Some(prepared) => {
                    if prepared.present < prepared.fonts.len() {
                        // The fonts the user has already, from the cache.
                        app.fonts_online.load_user_fonts(&mut app.editor);
                    }
                    if present(&prepared.fonts, app.editor().fonts()) == prepared.present {
                        return JobCopy::Ready(Arc::clone(prepared));
                    }
                }
            }
        }
        if !app.queue.has_copy(job.id) {
            return JobCopy::Missing;
        }
        if self.running.is_none()
            && let Some(source) = app.queue.copy_source(job.id)
        {
            self.start(ctx, key, source, app.editor().fonts().clone());
        }
        JobCopy::Waiting
    }

    /// The copy was found changed: forgets what came from it.
    pub(super) fn forget(&mut self, job: &Job, copy_revision: u64) {
        self.done = Some(((job.id, job.copy_sha256.clone(), copy_revision), None));
        self.check = None;
    }

    fn start(&mut self, ctx: &egui::Context, key: Key, source: CopySource, fonts: FontLibrary) {
        let slot = Slot::default();
        #[cfg(not(target_arch = "wasm32"))]
        let later = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            /// Answers when it is dropped, even if the work stops half way or
            /// the thread does not start: nothing waits for ever.
            struct Answer {
                slot: Slot,
                ready: Option<Arc<Prepared>>,
                ctx: egui::Context,
            }
            impl Drop for Answer {
                fn drop(&mut self) {
                    put(&self.slot, self.ready.take());
                    self.ctx.request_repaint();
                }
            }
            let answer = Answer {
                slot: Arc::clone(&slot),
                ready: None,
                ctx: ctx.clone(),
            };
            let _ = std::thread::Builder::new()
                .name("ricuci-queue".to_owned())
                .spawn(move || {
                    let mut answer = answer;
                    answer.ready = Prepared::new(&source, &fonts).map(Arc::new);
                });
        }
        #[cfg(target_arch = "wasm32")]
        let later = {
            ctx.request_repaint();
            Some((ctx.cumulative_frame_nr(), Arc::new((source, fonts))))
        };
        self.running = Some(Running { key, slot, later });
    }

    fn collect(&mut self, ctx: &egui::Context) {
        let Some(running) = &self.running else {
            return;
        };
        if let Some((frame, work)) = &running.later
            && ctx.cumulative_frame_nr() > *frame
        {
            put(&running.slot, Prepared::new(&work.0, &work.1).map(Arc::new));
        }
        let answer = running
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(answer) = answer {
            self.done = Some((running.key.clone(), answer));
            self.running = None;
        }
    }

    /// The hoop `job` is written for on `machine`, or what stops it. The
    /// trial write runs once per design and machine.
    pub(super) fn check(
        &mut self,
        prepared: &Arc<Prepared>,
        job: &Job,
        machine: &MachineProfile,
    ) -> Result<Hoop, Block> {
        if !prepared.is_faithful(job) {
            return Err(Block::Stitches);
        }
        if let Some(check) = &self.check
            && Arc::ptr_eq(&check.prepared, prepared)
            && check.machine == *machine
            && check.design == job.design
        {
            return check.result.clone();
        }
        let result = check(prepared, job, machine);
        self.check = Some(Check {
            prepared: Arc::clone(prepared),
            machine: machine.clone(),
            design: job.design.clone(),
            result: result.clone(),
        });
        result
    }
}

/// Why a job cannot go to its machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Block {
    /// The stitches are not the ones of the summary.
    Stitches,
    /// The design has no records.
    Empty,
    /// The design has no stitches.
    NoStitches,
    /// The machine has no hoops.
    NoHoops,
    /// No hoop of the machine holds the design.
    Hoop,
    /// A blocking compatibility check.
    Compat,
}

impl Block {
    pub(super) fn text(self, machine: &MachineProfile) -> String {
        match self {
            Self::Stitches => tr("queue.reason_stitches").to_owned(),
            Self::Empty => tr("send.reason_empty").to_owned(),
            Self::NoStitches => tr("send.reason_no_stitches").to_owned(),
            Self::NoHoops => tr("send.reason_no_hoops").to_owned(),
            Self::Hoop => tr_args("queue.machine_warning", &[("machine", &machine.name)]),
            Self::Compat => tr("send.reason_compat").to_owned(),
        }
    }
}

fn check(prepared: &Prepared, job: &Job, machine: &MachineProfile) -> Result<Hoop, Block> {
    let design = &prepared.output.design;
    if design.records.is_empty() {
        return Err(Block::Empty);
    }
    if prepared.stitches == 0 {
        return Err(Block::NoStitches);
    }
    if machine.hoops.is_empty() {
        return Err(Block::NoHoops);
    }
    let hoop = smallest_hoop(&machine.hoops, &design.extents()).ok_or(Block::Hoop)?;
    let options = WriteOptions {
        label: Some(job.design.clone()),
        date: Some(crate::files::now_stamp()),
        hoop: Some(hoop.clone()),
        trims: TrimMode::default(),
    };
    if compatibility(design, machine.format, Some(&hoop), &options).can_send() {
        Ok(hoop)
    } else {
        Err(Block::Compat)
    }
}

/// The smallest owned hoop the design fits, turned included, in the order of
/// the Send page; `None` when it fits none.
fn smallest_hoop(hoops: &[OwnedHoop], extents: &Extents) -> Option<Hoop> {
    let sides = |h: &OwnedHoop| {
        (
            h.width_mm * h.height_mm,
            h.width_mm.min(h.height_mm),
            h.width_mm.max(h.height_mm),
        )
    };
    hoops
        .iter()
        .map(|owned| (sides(owned), machine_hoop(owned)))
        .filter(|(_, hoop)| {
            let turned = Hoop {
                width: hoop.height,
                height: hoop.width,
                name: None,
            };
            fits_hoop(extents, hoop) || fits_hoop(extents, &turned)
        })
        .min_by(|(a, _), (b, _)| {
            a.0.total_cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.total_cmp(&b.2))
        })
        .map(|(_, hoop)| hoop)
}

/// An owned hoop in 0.1 mm.
fn machine_hoop(hoop: &OwnedHoop) -> Hoop {
    let tenths = |mm: f64| (mm * 10.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
    let name = hoop.name.trim();
    Hoop {
        width: tenths(hoop.width_mm),
        height: tenths(hoop.height_mm),
        name: (!name.is_empty()).then(|| name.to_owned()),
    }
}
