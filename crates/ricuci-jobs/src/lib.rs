// SPDX-License-Identifier: AGPL-3.0-or-later

//! Jobs that run off the interface thread (ADR 0029).
//!
//! Content (W0 contract; slice J completes the job kinds and the encoding):
//! - [`Job`]: one piece of work, built by the app from owned data;
//! - [`JobOutput`]: its result;
//! - [`run`]: the single entry point, called by a desktop thread, by the
//!   browser worker (`ricuci-worker`) or, as a fallback, by the interface
//!   thread; [`Cancel`] stops it early through the work budget (ADR 0018);
//! - [`encode_job`], [`decode_job`], [`encode_output`], [`decode_output`]: the
//!   bytes that cross to and from the browser worker, in our own versioned
//!   format.
//!
//! Rules (ADR 0004, ADR 0029):
//! - no UI, no platform I/O, no clock; compiles for `wasm32-unknown-unknown`;
//! - the computation is the one of the core crates: no second logic;
//! - deterministic: the same job gives the same output, to the byte, wherever
//!   it runs;
//! - decoding treats the bytes as untrusted: limits, no panic.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Version of the encoding of jobs and outputs.
pub const ENCODING_VERSION: u32 = 1;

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

/// One piece of work.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Job {
    /// Stitch the document (`.ric` bytes, ADR 0014) and run the stitch check.
    Check {
        /// The document.
        document: Vec<u8>,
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
    /// The report of a [`Job::Convert`].
    Converted(ricuci_formats::batch::FileReport),
}

/// Why a job or its bytes failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JobError {
    /// The bytes are not a job or an output of this version.
    Malformed,
    /// The input is beyond the limits.
    TooLarge,
    /// Placeholder of the P9 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str("malformed job bytes"),
            Self::TooLarge => f.write_str("the job input is too large"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for JobError {}

/// Run `job`; stop early when `cancel` is set.
#[must_use]
pub fn run(job: &Job, cancel: &Cancel) -> JobOutput {
    if cancel.is_cancelled() {
        return JobOutput::Cancelled;
    }
    match job {
        Job::Convert {
            bytes,
            name,
            targets,
            options,
        } => JobOutput::Converted(ricuci_formats::batch::convert(
            bytes, name, targets, options,
        )),
        // W0 skeleton (slice J).
        Job::Check { .. } => JobOutput::Failed(JobError::NotImplemented),
    }
}

/// The bytes of `job` for the browser worker.
#[must_use]
pub fn encode_job(job: &Job) -> Vec<u8> {
    // W0 skeleton (slice J).
    let _ = job;
    Vec::new()
}

/// The job in `bytes`.
///
/// # Errors
///
/// [`JobError`] for bytes that are not a job of this version.
pub fn decode_job(bytes: &[u8]) -> Result<Job, JobError> {
    // W0 skeleton (slice J).
    let _ = bytes;
    Err(JobError::NotImplemented)
}

/// The bytes of `output` for the way back from the browser worker.
#[must_use]
pub fn encode_output(output: &JobOutput) -> Vec<u8> {
    // W0 skeleton (slice J).
    let _ = output;
    Vec::new()
}

/// The output in `bytes`.
///
/// # Errors
///
/// [`JobError`] for bytes that are not an output of this version.
pub fn decode_output(bytes: &[u8]) -> Result<JobOutput, JobError> {
    // W0 skeleton (slice J).
    let _ = bytes;
    Err(JobError::NotImplemented)
}
