// SPDX-License-Identifier: AGPL-3.0-or-later

//! Jobs that run off the interface thread (ADR 0029).
//!
//! Content:
//! - [`Job`]: one piece of work, built by the app from owned data;
//! - [`JobOutput`]: its result;
//! - [`Context`]: what a worker keeps between its jobs (the stitches already
//!   made, the fonts received). It saves time and never changes a result;
//! - [`run_in`]: the single entry point, called by a desktop thread, by the
//!   browser worker (`ricuci-worker`) or, as a fallback, by the interface
//!   thread; [`run`] is the same with a new context;
//! - [`encode_job`], [`decode_job`], [`encode_output`], [`decode_output`]: the
//!   bytes that cross to and from the browser worker, in our own versioned
//!   format. On the desktop nothing is encoded.
//!
//! Rules (ADR 0004, ADR 0029):
//! - no UI, no platform I/O, no clock; compiles for `wasm32-unknown-unknown`;
//! - the computation is the one of the core crates: no second logic;
//! - deterministic: the same job gives the same output, to the byte, wherever
//!   it runs and whatever its context did before;
//! - decoding treats the bytes as untrusted: limits, no panic.
//!
//! [`Cancel`] is read between the stages of a job (stitches, then check). A
//! stage that started ends within the work budgets of ADR 0018.
//!
//! # Fonts
//!
//! A job names the fonts its document uses ([`JobFonts`]), and its result
//! reads those only. On the way to the browser worker a font travels once:
//! [`encode_job_for`] leaves out the bytes of the fonts the worker has, and
//! [`Context::decode_job`] finds them again by their digest.

mod batch;
mod lettering;
mod model;
mod wire;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ricuci_doc::check::{self, Issue};
use ricuci_doc::{Document, Font, FontDigest, FontLibrary, FontRef, ObjectBody, StitchCache};

pub use lettering::LetteringPreview;
pub use wire::{
    ENCODING_VERSION, KnownFonts, MAX_MESSAGE_BYTES, decode_job, decode_output, encode_job,
    encode_job_for, encode_output,
};

/// A flag that stops a running job.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A flag not set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the job to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// The job was asked to stop.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// The downloaded and local fonts a document uses, sorted by digest, each
/// once. The built-in fonts are always there and are not listed; a font the
/// app does not have is not listed either, and its texts have no stitches.
#[derive(Debug, Clone, Default)]
pub struct JobFonts(Vec<Font>);

impl JobFonts {
    /// The fonts of `library` that the texts of `document` use.
    #[must_use]
    pub fn of(document: &Document, library: &FontLibrary) -> Self {
        let mut fonts = BTreeMap::new();
        for reference in font_refs(document) {
            if !matches!(reference, FontRef::Builtin(_))
                && let Some(font) = library.get(reference)
            {
                fonts.entry(font.digest()).or_insert_with(|| font.clone());
            }
        }
        Self(fonts.into_values().collect())
    }

    fn get(&self, digest: FontDigest) -> Option<&Font> {
        self.0.iter().find(|font| font.digest() == digest)
    }
}

impl PartialEq for JobFonts {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| same_font(a, b))
    }
}

/// The same file with the same description.
fn same_font(a: &Font, b: &Font) -> bool {
    a.digest() == b.digest() && a.info() == b.info()
}

/// The fonts of the texts of `document`.
fn font_refs(document: &Document) -> impl Iterator<Item = &FontRef> {
    document
        .objects
        .iter()
        .filter_map(|object| match &object.body {
            ObjectBody::Text(text) => Some(&text.spec.font),
            _ => None,
        })
}

/// One piece of work.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Job {
    /// Stitch the document and run the sewing check (ADR 0017).
    Check {
        /// The document.
        document: Arc<Document>,
        /// Its fonts.
        fonts: JobFonts,
    },
    /// Stitch the temporary document of the Lettering page and give what the
    /// page draws.
    Lettering {
        /// The text and its frame.
        document: Arc<Document>,
        /// Its fonts.
        fonts: JobFonts,
    },
    /// Convert one file (ADR 0027).
    Convert {
        /// File content.
        bytes: Vec<u8>,
        /// File name.
        name: String,
        /// Where it goes.
        targets: Vec<ricuci_formats::batch::Target>,
        /// What may change.
        options: ricuci_formats::batch::Options,
    },
}

/// The result of a [`Job`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum JobOutput {
    /// The job stopped on [`Cancel`].
    Cancelled,
    /// The job failed.
    Failed(JobError),
    /// The findings of a [`Job::Check`].
    Checked(Vec<Issue>),
    /// The preview of a [`Job::Lettering`].
    Lettering(LetteringPreview),
    /// The report of a [`Job::Convert`].
    Converted(ricuci_formats::batch::FileReport),
}

/// Why a job or its bytes failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JobError {
    /// The bytes are not a job or an output of this version.
    Malformed,
    /// The input is beyond the limits.
    TooLarge,
    /// The job names a font without its bytes, and the worker does not have
    /// it.
    UnknownFont,
    /// The job stopped half way: a defect of ours.
    Crashed,
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str("malformed job bytes"),
            Self::TooLarge => f.write_str("the job input is too large"),
            Self::UnknownFont => f.write_str("the job names a font the worker does not have"),
            Self::Crashed => f.write_str("the job stopped half way"),
        }
    }
}

impl std::error::Error for JobError {}

/// What a worker keeps between its jobs.
#[derive(Debug, Default)]
pub struct Context {
    /// The built-in fonts, read once.
    builtin: Option<FontLibrary>,
    /// Stitches and covers of the last document checked.
    check: Option<StitchCache>,
    /// Fonts received in the bytes of a job.
    received: BTreeMap<FontDigest, Font>,
}

impl Context {
    /// An empty context.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The job in `bytes`, written by [`encode_job_for`]: keeps the fonts it
    /// brings and finds the ones it only names.
    ///
    /// # Errors
    ///
    /// As [`decode_job`], for the fonts not received before too.
    pub fn decode_job(&mut self, bytes: &[u8]) -> Result<Job, JobError> {
        let job = wire::decode_job_with(bytes, &self.received)?;
        if let Job::Check { fonts, .. } | Job::Lettering { fonts, .. } = &job {
            for font in &fonts.0 {
                self.received
                    .entry(font.digest())
                    .or_insert_with(|| font.clone());
            }
        }
        Ok(job)
    }

    /// A new cache with the built-in fonts and `fonts`.
    fn new_cache(&mut self, fonts: &JobFonts) -> StitchCache {
        let mut library = self.builtin.get_or_insert_with(FontLibrary::new).clone();
        for font in &fonts.0 {
            library.add(font.clone());
        }
        StitchCache::with_fonts(library)
    }

    /// The cache of the check, whose texts see `fonts` and nothing else.
    fn check_cache(&mut self, document: &Document, fonts: &JobFonts) -> &mut StitchCache {
        let mut cache = match self.check.take() {
            Some(cache) => cache,
            None => self.new_cache(fonts),
        };
        for font in &fonts.0 {
            // Keeps the font of the same file it may have.
            cache.add_font(font.clone());
        }
        let agrees = font_refs(document).all(|reference| match reference {
            FontRef::Builtin(_) => true,
            FontRef::Library { digest, .. } | FontRef::Local { digest, .. } => {
                match (cache.fonts().get(reference), fonts.get(*digest)) {
                    (Some(a), Some(b)) => same_font(a, b),
                    (None, None) => true,
                    _ => false,
                }
            }
        });
        if !agrees {
            cache = self.new_cache(fonts);
        }
        self.check.insert(cache)
    }
}

/// Run `job` with a new context; stop early when `cancel` is set.
#[must_use]
pub fn run(job: &Job, cancel: &Cancel) -> JobOutput {
    run_in(job, &mut Context::new(), cancel)
}

/// Run `job` with what `context` keeps; stop early when `cancel` is set.
#[must_use]
pub fn run_in(job: &Job, context: &mut Context, cancel: &Cancel) -> JobOutput {
    if cancel.is_cancelled() {
        return JobOutput::Cancelled;
    }
    let output = match job {
        Job::Check { document, fonts } => {
            let cache = context.check_cache(document, fonts);
            let output = document.to_machine(cache);
            cache.retain(document);
            if cancel.is_cancelled() {
                return JobOutput::Cancelled;
            }
            JobOutput::Checked(check::check(document, &output, cache))
        }
        Job::Lettering { document, fonts } => {
            let mut cache = context.new_cache(fonts);
            let output = document.to_machine(&mut cache);
            if cancel.is_cancelled() {
                return JobOutput::Cancelled;
            }
            JobOutput::Lettering(LetteringPreview::of(document, &output, &cache))
        }
        Job::Convert {
            bytes,
            name,
            targets,
            options,
        } => JobOutput::Converted(ricuci_formats::batch::convert(
            bytes, name, targets, options,
        )),
    };
    if cancel.is_cancelled() {
        JobOutput::Cancelled
    } else {
        output
    }
}
