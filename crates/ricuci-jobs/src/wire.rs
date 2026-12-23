// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bytes of jobs and outputs (ADR 0029, point 1).
//!
//! # Format
//!
//! - Four letters (`RCJB` for a job, `RCJO` for an output), the version
//!   ([`ENCODING_VERSION`], `u32`), then the value. Nothing after it.
//! - Little endian. A `usize` is a `u64`; an `f64` is its bits; a `bool` is 0
//!   or 1; a `char` is a `u32`; a list and a text start with their length
//!   (`u32`); an `Option` starts with 0 or 1; an enum starts with its tag
//!   (`u8`); a struct is its fields in order, without names.
//! - A document is its `.ric` file (ADR 0014), with its length before it.
//! - A font is its digest, its description, and its bytes when the worker
//!   does not have them.
//!
//! The two sides are always built together, but the browser can keep an old
//! worker in its cache: any change of a type here needs a new version.
//!
//! # Reading
//!
//! The bytes are untrusted: a length is checked against what is left before
//! anything is allocated, the depth of nested lists is limited, a document
//! passes the limits of ADR 0013, a font those of `ricuci-text`. No panic.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use ricuci_doc::native::{self, SaveMeta};
use ricuci_doc::{Bounds, Document, Font, FontDigest, Vec2};
use ricuci_text::{Category, FontInfo};

use crate::{Job, JobError, JobFonts, JobOutput, LetteringPreview};

/// Version of the encoding of jobs and outputs.
pub const ENCODING_VERSION: u32 = 1;

/// Largest message, bytes.
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024 * 1024;

const JOB: [u8; 4] = *b"RCJB";
const OUTPUT: [u8; 4] = *b"RCJO";

/// Deepest nesting of lists.
const MAX_DEPTH: u32 = 32;

/// The fonts a worker has already received.
pub type KnownFonts = BTreeSet<FontDigest>;

/// Collects the bytes of a value.
pub(crate) struct Writer<'a> {
    bytes: Vec<u8>,
    known: &'a KnownFonts,
    /// A value that cannot travel.
    failed: Option<JobError>,
}

impl Writer<'_> {
    pub(crate) fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// Remembers that the value cannot travel.
    pub(crate) fn fail(&mut self, error: JobError) {
        self.failed.get_or_insert(error);
    }

    fn len(&mut self, len: usize) {
        match u32::try_from(len) {
            Ok(len) => len.put(self),
            Err(_) => self.fail(JobError::TooLarge),
        }
    }
}

/// Reads values back.
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
    fonts: &'a BTreeMap<FontDigest, Font>,
    depth: u32,
}

impl<'a> Reader<'a> {
    pub(crate) fn raw(&mut self, len: usize) -> Result<&'a [u8], JobError> {
        let (bytes, rest) = self.rest.split_at_checked(len).ok_or(JobError::Malformed)?;
        self.rest = rest;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], JobError> {
        let (bytes, rest) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or(JobError::Malformed)?;
        self.rest = rest;
        Ok(*bytes)
    }

    /// A length: every item takes at least a byte.
    fn len(&mut self) -> Result<usize, JobError> {
        let len = usize::try_from(u32::get(self)?).map_err(|_| JobError::TooLarge)?;
        if len > self.rest.len() {
            return Err(JobError::Malformed);
        }
        Ok(len)
    }
}

/// A value that travels.
pub(crate) trait Wire: Sized {
    fn put(&self, out: &mut Writer<'_>);
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError>;

    /// The items of a list, after its length.
    fn put_all(items: &[Self], out: &mut Writer<'_>) {
        for item in items {
            item.put(out);
        }
    }

    /// The `len` items of a list.
    fn get_all(len: usize, input: &mut Reader<'_>) -> Result<Vec<Self>, JobError> {
        // The length is untrusted: the list grows with what is really there.
        let mut items = Vec::with_capacity(len.min(1024));
        for _ in 0..len {
            items.push(Self::get(input)?);
        }
        Ok(items)
    }
}

/// [`Wire`] for a struct: its fields in order. A field added to the type does
/// not compile until it is here.
macro_rules! wire_struct {
    ($ty:ty { $($field:ident),* $(,)? }) => {
        impl $crate::wire::Wire for $ty {
            fn put(&self, out: &mut $crate::wire::Writer<'_>) {
                let Self { $($field),* } = self;
                $($crate::wire::Wire::put($field, out);)*
            }
            fn get(
                input: &mut $crate::wire::Reader<'_>,
            ) -> Result<Self, $crate::JobError> {
                $(let $field = $crate::wire::Wire::get(input)?;)*
                Ok(Self { $($field),* })
            }
        }
    };
}

/// [`Wire`] for an enum: a tag, then the fields. With `open`, for the enums
/// other crates may extend, a variant not listed here does not travel.
macro_rules! wire_enum {
    (open $ty:ty { $($tag:literal => $variant:ident
        $(($($item:ident),*))? $({$($field:ident),*})? ),* $(,)? }) => {
        impl $crate::wire::Wire for $ty {
            fn put(&self, out: &mut $crate::wire::Writer<'_>) {
                match self {
                    $(Self::$variant $(($($item),*))? $({$($field),*})? => {
                        out.raw(&[$tag]);
                        $($($crate::wire::Wire::put($item, out);)*)?
                        $($($crate::wire::Wire::put($field, out);)*)?
                    })*
                    _ => out.fail($crate::JobError::Malformed),
                }
            }
            $crate::wire::wire_enum!(@get { $($tag => $variant
                $(($($item),*))? $({$($field),*})? ),* });
        }
    };
    ($ty:ty { $($tag:literal => $variant:ident
        $(($($item:ident),*))? $({$($field:ident),*})? ),* $(,)? }) => {
        impl $crate::wire::Wire for $ty {
            fn put(&self, out: &mut $crate::wire::Writer<'_>) {
                match self {
                    $(Self::$variant $(($($item),*))? $({$($field),*})? => {
                        out.raw(&[$tag]);
                        $($($crate::wire::Wire::put($item, out);)*)?
                        $($($crate::wire::Wire::put($field, out);)*)?
                    })*
                }
            }
            $crate::wire::wire_enum!(@get { $($tag => $variant
                $(($($item),*))? $({$($field),*})? ),* });
        }
    };
    (@get { $($tag:literal => $variant:ident
        $(($($item:ident),*))? $({$($field:ident),*})? ),* }) => {
        fn get(
            input: &mut $crate::wire::Reader<'_>,
        ) -> Result<Self, $crate::JobError> {
            match <u8 as $crate::wire::Wire>::get(input)? {
                $($tag => {
                    $($(let $item = $crate::wire::Wire::get(input)?;)*)?
                    $($(let $field = $crate::wire::Wire::get(input)?;)*)?
                    Ok(Self::$variant $(($($item),*))? $({$($field),*})?)
                })*
                _ => Err($crate::JobError::Malformed),
            }
        }
    };
}

pub(crate) use {wire_enum, wire_struct};

impl Wire for u8 {
    fn put(&self, out: &mut Writer<'_>) {
        out.raw(&[*self]);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        let [byte] = input.array()?;
        Ok(byte)
    }
    fn put_all(items: &[Self], out: &mut Writer<'_>) {
        out.raw(items);
    }
    fn get_all(len: usize, input: &mut Reader<'_>) -> Result<Vec<Self>, JobError> {
        Ok(input.raw(len)?.to_vec())
    }
}

impl Wire for u32 {
    fn put(&self, out: &mut Writer<'_>) {
        out.raw(&self.to_le_bytes());
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        Ok(Self::from_le_bytes(input.array()?))
    }
}

impl Wire for u64 {
    fn put(&self, out: &mut Writer<'_>) {
        out.raw(&self.to_le_bytes());
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        Ok(Self::from_le_bytes(input.array()?))
    }
}

impl Wire for usize {
    fn put(&self, out: &mut Writer<'_>) {
        (*self as u64).put(out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        Self::try_from(u64::get(input)?).map_err(|_| JobError::Malformed)
    }
}

impl Wire for f64 {
    fn put(&self, out: &mut Writer<'_>) {
        self.to_bits().put(out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        Ok(Self::from_bits(u64::get(input)?))
    }
}

impl Wire for bool {
    fn put(&self, out: &mut Writer<'_>) {
        out.raw(&[u8::from(*self)]);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        match u8::get(input)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(JobError::Malformed),
        }
    }
}

impl Wire for char {
    fn put(&self, out: &mut Writer<'_>) {
        u32::from(*self).put(out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        Self::from_u32(u32::get(input)?).ok_or(JobError::Malformed)
    }
}

impl Wire for String {
    fn put(&self, out: &mut Writer<'_>) {
        out.len(self.len());
        out.raw(self.as_bytes());
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        let len = input.len()?;
        std::str::from_utf8(input.raw(len)?)
            .map(str::to_owned)
            .map_err(|_| JobError::Malformed)
    }
}

/// Longest name of [`names`], bytes.
const MAX_NAME_BYTES: usize = 64;
/// Most names of [`names`].
const MAX_NAMES: usize = 256;

/// The names the errors of the core crates hold as `&'static str`: a name
/// read from the bytes is kept for ever, once, within the limits above.
fn name(text: &str) -> Result<&'static str, JobError> {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(text) {
        return Ok(known);
    }
    if text.len() > MAX_NAME_BYTES || names.len() >= MAX_NAMES {
        return Err(JobError::TooLarge);
    }
    let kept: &'static str = Box::leak(text.to_owned().into_boxed_str());
    names.insert(kept);
    Ok(kept)
}

impl Wire for &'static str {
    fn put(&self, out: &mut Writer<'_>) {
        out.len(self.len());
        out.raw(self.as_bytes());
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        let len = input.len()?;
        let text = std::str::from_utf8(input.raw(len)?).map_err(|_| JobError::Malformed)?;
        name(text)
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Writer<'_>) {
        out.len(self.len());
        T::put_all(self, out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        let len = input.len()?;
        if input.depth >= MAX_DEPTH {
            return Err(JobError::TooLarge);
        }
        input.depth += 1;
        let items = T::get_all(len, input)?;
        input.depth -= 1;
        Ok(items)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Writer<'_>) {
        self.is_some().put(out);
        if let Some(value) = self {
            value.put(out);
        }
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        bool::get(input)?.then(|| T::get(input)).transpose()
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, out: &mut Writer<'_>) {
        self.0.put(out);
        self.1.put(out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        Ok((A::get(input)?, B::get(input)?))
    }
}

impl Wire for Document {
    fn put(&self, out: &mut Writer<'_>) {
        // No clock here, and the worker does not read these fields.
        let meta = SaveMeta {
            saved_at: String::new(),
            app: String::new(),
        };
        match native::save(self, &meta) {
            Ok(bytes) => bytes.put(out),
            Err(_) => out.fail(JobError::TooLarge),
        }
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        let len = input.len()?;
        native::load(input.raw(len)?).map_err(|_| JobError::Malformed)
    }
}

impl<T: Wire> Wire for Arc<T> {
    fn put(&self, out: &mut Writer<'_>) {
        T::put(self, out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        T::get(input).map(Self::new)
    }
}

impl<T: Wire> Wire for Box<T> {
    fn put(&self, out: &mut Writer<'_>) {
        T::put(self, out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        T::get(input).map(Self::new)
    }
}

impl Wire for FontDigest {
    fn put(&self, out: &mut Writer<'_>) {
        out.raw(&self.0);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        input.array().map(Self)
    }
}

wire_enum!(Category {
    0 => Sans,
    1 => Serif,
    2 => Handwriting,
    3 => Display,
    4 => Monospace,
});
wire_struct!(FontInfo {
    family,
    category,
    min_height_mm,
    max_height_mm,
});

impl Wire for Font {
    fn put(&self, out: &mut Writer<'_>) {
        let digest = self.digest();
        digest.put(out);
        self.info().put(out);
        let known = out.known.contains(&digest);
        known.put(out);
        if !known {
            out.len(self.bytes().len());
            out.raw(self.bytes());
        }
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        let digest = FontDigest::get(input)?;
        let info = FontInfo::get(input)?;
        let font = if bool::get(input)? {
            let font = input.fonts.get(&digest).ok_or(JobError::UnknownFont)?;
            font.clone()
        } else {
            let len = input.len()?;
            Self::from_bytes(Arc::from(input.raw(len)?)).map_err(|_| JobError::Malformed)?
        };
        if font.digest() != digest {
            return Err(JobError::Malformed);
        }
        Ok(font.with_info(info))
    }
}

impl Wire for JobFonts {
    fn put(&self, out: &mut Writer<'_>) {
        self.0.put(out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        let fonts: Vec<Font> = Wire::get(input)?;
        // The order is part of the contract of the type.
        if fonts.windows(2).all(|w| w[0].digest() < w[1].digest()) {
            Ok(Self(fonts))
        } else {
            Err(JobError::Malformed)
        }
    }
}

wire_struct!(Vec2 { x, y });
wire_struct!(Bounds { min, max });
wire_struct!(LetteringPreview {
    lines,
    bounds,
    stitches,
});

wire_enum!(Job {
    0 => Check { document, fonts },
    1 => Lettering { document, fonts },
    2 => Convert { bytes, name, targets, options },
});
wire_enum!(JobError {
    0 => Malformed,
    1 => TooLarge,
    2 => UnknownFont,
    3 => Crashed,
});
wire_enum!(JobOutput {
    0 => Cancelled,
    1 => Failed(error),
    2 => Checked(issues),
    3 => Lettering(preview),
    4 => Converted(report),
});

fn encode<T: Wire>(kind: [u8; 4], value: &T, known: &KnownFonts) -> Result<Vec<u8>, JobError> {
    let mut out = Writer {
        bytes: Vec::new(),
        known,
        failed: None,
    };
    out.raw(&kind);
    ENCODING_VERSION.put(&mut out);
    value.put(&mut out);
    match out.failed {
        Some(error) => Err(error),
        None if out.bytes.len() > MAX_MESSAGE_BYTES => Err(JobError::TooLarge),
        None => Ok(out.bytes),
    }
}

fn decode<T: Wire>(
    kind: [u8; 4],
    bytes: &[u8],
    fonts: &BTreeMap<FontDigest, Font>,
) -> Result<T, JobError> {
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(JobError::TooLarge);
    }
    let mut input = Reader {
        rest: bytes,
        fonts,
        depth: 0,
    };
    if input.array()? != kind || u32::get(&mut input)? != ENCODING_VERSION {
        return Err(JobError::Malformed);
    }
    let value = T::get(&mut input)?;
    if input.rest.is_empty() {
        Ok(value)
    } else {
        Err(JobError::Malformed)
    }
}

/// The bytes of `job` for a browser worker that has the fonts of `known`;
/// adds the fonts of the job to `known`.
///
/// # Errors
///
/// [`JobError::TooLarge`] for a document that has no `.ric` file (beyond its
/// limits) and for a message over [`MAX_MESSAGE_BYTES`]: the job can only run
/// here. `known` is then as before.
pub fn encode_job_for(job: &Job, known: &mut KnownFonts) -> Result<Vec<u8>, JobError> {
    let bytes = encode(JOB, job, known)?;
    if let Job::Check { fonts, .. } | Job::Lettering { fonts, .. } = job {
        known.extend(fonts.0.iter().map(Font::digest));
    }
    Ok(bytes)
}

/// The bytes of `job`, with all its fonts; empty, which no reader accepts,
/// for a job that cannot travel ([`encode_job_for`]).
#[must_use]
pub fn encode_job(job: &Job) -> Vec<u8> {
    encode_job_for(job, &mut KnownFonts::new()).unwrap_or_default()
}

/// The job in `bytes`.
///
/// # Errors
///
/// [`JobError`] for bytes that are not a job of this version, or that name a
/// font without its bytes.
pub fn decode_job(bytes: &[u8]) -> Result<Job, JobError> {
    decode_job_with(bytes, &BTreeMap::new())
}

/// As [`decode_job`], with the fonts received before.
pub(crate) fn decode_job_with(
    bytes: &[u8],
    fonts: &BTreeMap<FontDigest, Font>,
) -> Result<Job, JobError> {
    decode(JOB, bytes, fonts)
}

/// The bytes of `output` for the way back from the browser worker; an output
/// that cannot travel becomes a [`JobOutput::Failed`].
#[must_use]
pub fn encode_output(output: &JobOutput) -> Vec<u8> {
    let none = KnownFonts::new();
    encode(OUTPUT, output, &none)
        .or_else(|error| encode(OUTPUT, &JobOutput::Failed(error), &none))
        .unwrap_or_default()
}

/// The output in `bytes`.
///
/// # Errors
///
/// [`JobError`] for bytes that are not an output of this version.
pub fn decode_output(bytes: &[u8]) -> Result<JobOutput, JobError> {
    decode(OUTPUT, bytes, &BTreeMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::check::{Detail, Issue, Severity};
    use ricuci_doc::{Command, StitchError};

    fn issue(detail: Detail, fix: Option<Command>) -> Issue {
        Issue {
            detail,
            severity: Severity::Warning,
            objects: Vec::new(),
            at: Vec2::new(-0.0, 1.0e-300),
            fix,
            no_fix: None,
        }
    }

    #[test]
    fn the_names_of_the_errors_come_back() {
        let error = StitchError::InvalidParameter { name: "density" };
        let output = JobOutput::Checked(vec![issue(Detail::NotStitched { error }, None)]);
        assert_eq!(decode_output(&encode_output(&output)), Ok(output));
        assert_eq!(
            name("density").map(str::as_ptr),
            name("density").map(str::as_ptr)
        );
        assert_eq!(name(&"x".repeat(65)), Err(JobError::TooLarge));
    }

    #[test]
    fn deep_lists_are_refused() {
        let nested = |depth: usize| {
            let batch = (0..depth).fold(Command::SetNextId(7), |c, _| Command::Batch(vec![c]));
            JobOutput::Checked(vec![issue(
                Detail::ColorChanges { now: 3, best: 2 },
                Some(batch),
            )])
        };
        assert_eq!(decode_output(&encode_output(&nested(8))), Ok(nested(8)));
        assert_eq!(
            decode_output(&encode_output(&nested(40))),
            Err(JobError::TooLarge)
        );
    }

    #[test]
    fn a_long_length_allocates_nothing() {
        let mut bytes = OUTPUT.to_vec();
        bytes.extend(ENCODING_VERSION.to_le_bytes());
        bytes.push(2);
        bytes.extend(u32::MAX.to_le_bytes());
        assert_eq!(decode_output(&bytes), Err(JobError::Malformed));
    }

    #[test]
    fn another_version_is_refused() {
        let mut bytes = encode_output(&JobOutput::Cancelled);
        bytes[4] ^= 1;
        assert_eq!(decode_output(&bytes), Err(JobError::Malformed));
    }

    #[test]
    fn floats_keep_their_bits() {
        let line = vec![
            Vec2::new(-0.0, f64::MIN_POSITIVE),
            Vec2::new(0.1 + 0.2, 1.0 / 3.0),
        ];
        let output = JobOutput::Lettering(LetteringPreview {
            lines: vec![line.clone()],
            bounds: None,
            stitches: 2,
        });
        let Ok(JobOutput::Lettering(back)) = decode_output(&encode_output(&output)) else {
            panic!("no preview");
        };
        for (a, b) in back.lines[0].iter().zip(&line) {
            assert_eq!(
                (a.x.to_bits(), a.y.to_bits()),
                (b.x.to_bits(), b.y.to_bits())
            );
        }
    }
}
