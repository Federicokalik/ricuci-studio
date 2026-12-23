// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a worker keeps between its jobs never changes a result, and the jobs
//! give what the core gives.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use ricuci_doc::check::{self, Detail};
use ricuci_doc::{
    BuiltinFont, Document, FillParams, Font, FontLibrary, FontRef, Node, NodeKind, Object,
    ObjectBody, ObjectId, Placement, SatinFillParams, Shape, StitchCache, StitchKind, StitchSpec,
    TextLayout, TextObject, TextSpec, TextStitch, Vec2,
};
use ricuci_jobs::{
    Cancel, Context, Job, JobError, JobFonts, JobOutput, KnownFonts, decode_job, decode_output,
    encode_job, encode_job_for, encode_output, run, run_in,
};

fn square(id: u64, at: Vec2, kind: StitchKind) -> Object {
    let nodes = [(0.0, 0.0), (20.1, 0.3), (20.7, 19.9), (0.1, 20.3)]
        .map(|(x, y)| Node::new(at + Vec2::new(x, y), NodeKind::Corner))
        .to_vec();
    Object {
        id: ObjectId(id),
        name: format!("forma {id}"),
        thread: None,
        body: ObjectBody::shape(
            Shape {
                nodes,
                closed: true,
            },
            StitchSpec::default_for(kind),
        ),
    }
}

fn text(id: u64, text: &str, font: FontRef, stitch: TextStitch) -> Object {
    Object {
        id: ObjectId(id),
        name: "testo".into(),
        thread: None,
        body: ObjectBody::Text(TextObject {
            spec: TextSpec {
                text: text.into(),
                font,
                height_mm: 14.3,
                spacing_mm: 0.1,
                kerning: true,
                layout: TextLayout::Line { curvature: 0.17 },
                tie_letters: true,
            },
            stitch,
            placement: Placement {
                origin: Vec2::new(-20.0, 5.0),
                angle_deg: 7.3,
            },
        }),
    }
}

fn document(objects: Vec<Object>) -> Arc<Document> {
    let mut document = Document::new();
    document.next_id = objects.iter().map(|o| o.id.0 + 1).max().unwrap_or(1);
    document.objects = objects;
    Arc::new(document)
}

/// Fills one over the other, a text of a built-in font, one of a font that
/// is not there: a few findings, some with a fix.
fn busy() -> Arc<Document> {
    let fills = (0..4).map(|i| {
        let at = Vec2::new(0.7 * i as f64, 0.3 * i as f64);
        square(i + 1, at, StitchKind::Fill)
    });
    let satin = TextStitch::Satin(SatinFillParams::default());
    let builtin = FontRef::Builtin(BuiltinFont::Pacifico);
    document(
        fills
            .chain([
                text(9, "Riga", builtin, satin),
                text(10, "Manca", local(&font()), satin),
            ])
            .collect(),
    )
}

/// A font the document must bring: a built-in file under another name.
fn font() -> Font {
    Font::from_bytes(Arc::from(BuiltinFont::Caveat.bytes())).unwrap()
}

fn local(font: &Font) -> FontRef {
    FontRef::Local {
        family: font.info().family.clone(),
        digest: font.digest(),
    }
}

fn with_font() -> FontLibrary {
    let mut library = FontLibrary::new();
    library.add(font());
    library
}

fn check_job(document: &Arc<Document>, library: &FontLibrary) -> Job {
    Job::Check {
        document: Arc::clone(document),
        fonts: JobFonts::of(document, library),
    }
}

fn direct(document: &Document, library: &FontLibrary) -> JobOutput {
    let mut cache = StitchCache::with_fonts(library.clone());
    let output = document.to_machine(&mut cache);
    JobOutput::Checked(check::check(document, &output, &mut cache))
}

fn missing_fonts(output: &JobOutput) -> usize {
    let JobOutput::Checked(issues) = output else {
        panic!("{output:?}");
    };
    let missing = |d: &Detail| matches!(d, Detail::MissingFont { .. });
    issues.iter().filter(|i| missing(&i.detail)).count()
}

#[test]
fn the_check_gives_what_the_core_gives() {
    let document = busy();
    for library in [FontLibrary::new(), with_font()] {
        let expected = direct(&document, &library);
        let job = check_job(&document, &library);
        assert_eq!(run(&job, &Cancel::new()), expected);
        let JobOutput::Checked(issues) = &expected else {
            panic!("{expected:?}");
        };
        assert!(issues.iter().any(|issue| issue.fix.is_some()));

        // Through the bytes, as in the browser.
        let sent = decode_job(&encode_job(&job)).unwrap();
        assert_eq!(sent, job);
        let output = run(&sent, &Cancel::new());
        assert_eq!(decode_output(&encode_output(&output)).unwrap(), expected);
    }
}

#[test]
fn what_the_context_keeps_does_not_change_a_result() {
    let document = busy();
    let mut moved = Document::clone(&document);
    moved.objects.remove(1);
    let moved = Arc::new(moved);
    let mut context = Context::new();
    let cancel = Cancel::new();
    // The font comes, stays in the context, and goes again.
    for (document, library, missing) in [
        (&document, FontLibrary::new(), 1),
        (&document, with_font(), 0),
        (&moved, with_font(), 0),
        (&moved, FontLibrary::new(), 1),
        (&document, FontLibrary::new(), 1),
    ] {
        let output = run_in(&check_job(document, &library), &mut context, &cancel);
        assert_eq!(output, direct(document, &library));
        assert_eq!(missing_fonts(&output), missing);
    }
}

#[test]
fn a_font_travels_once() {
    let document = busy();
    let job = check_job(&document, &with_font());
    let mut known = KnownFonts::new();
    let mut context = Context::new();
    let first = encode_job_for(&job, &mut known).unwrap();
    assert_eq!(first, encode_job(&job));
    assert!(known.contains(&font().digest()));
    let second = encode_job_for(&job, &mut known).unwrap();
    assert!(second.len() + font().bytes().len() <= first.len());

    // A worker that did not get the first message says so.
    assert_eq!(decode_job(&second), Err(JobError::UnknownFont));
    assert_eq!(context.decode_job(&second), Err(JobError::UnknownFont));
    assert_eq!(context.decode_job(&first).unwrap(), job);
    assert_eq!(context.decode_job(&second).unwrap(), job);
}

#[test]
fn the_preview_of_a_text_survives_the_bytes() {
    let fill = TextStitch::Fill(FillParams::default());
    let document = document(vec![
        text(1, "Ricuci", local(&font()), fill),
        square(2, Vec2::new(-30.0, -30.0), StitchKind::Running),
    ]);
    let job = |library: &FontLibrary| Job::Lettering {
        document: Arc::clone(&document),
        fonts: JobFonts::of(&document, library),
    };
    let output = run(&job(&with_font()), &Cancel::new());
    let JobOutput::Lettering(preview) = &output else {
        panic!("{output:?}");
    };
    let mut cache = StitchCache::with_fonts(with_font());
    let machine = document.to_machine(&mut cache);
    let count = machine
        .design
        .records
        .iter()
        .filter(|r| r.command == ricuci_doc::machine::Command::Stitch)
        .count();
    assert_eq!(preview.stitches, count);
    let ids = [ObjectId(1), ObjectId(2)];
    assert_eq!(preview.bounds, document.bounds_of_with(&cache, &ids));
    assert!(preview.lines.iter().all(|line| line.len() >= 2));
    assert_eq!(decode_output(&encode_output(&output)).unwrap(), output);

    // Without its font the text has no stitches; the square stays.
    let JobOutput::Lettering(less) = run(&job(&FontLibrary::new()), &Cancel::new()) else {
        panic!("no preview");
    };
    assert!(less.stitches < preview.stitches);
}

#[test]
fn a_document_beyond_the_limits_does_not_travel() {
    let mut objects = vec![square(1, Vec2::ZERO, StitchKind::Running)];
    if let ObjectBody::Shape { shape, .. } = &mut objects[0].body {
        shape.nodes[0].pos.x = f64::NAN;
    }
    let job = check_job(&document(objects), &FontLibrary::new());
    assert_eq!(
        encode_job_for(&job, &mut KnownFonts::new()),
        Err(JobError::TooLarge)
    );
    assert_eq!(decode_job(&encode_job(&job)), Err(JobError::Malformed));
}

#[test]
fn damaged_bytes_never_panic() {
    let small = document(vec![
        square(1, Vec2::ZERO, StitchKind::Fill),
        square(2, Vec2::new(0.5, 0.5), StitchKind::Fill),
        square(3, Vec2::new(1.0, 1.0), StitchKind::Fill),
    ]);
    let job = check_job(&small, &FontLibrary::new());
    let bytes = encode_job(&job);
    let output = encode_output(&run(&job, &Cancel::new()));
    assert!(output.len() > 100, "{} bytes", output.len());
    for end in 0..bytes.len() {
        assert!(decode_job(&bytes[..end]).is_err());
    }
    for end in 0..output.len() {
        assert!(decode_output(&output[..end]).is_err());
    }
    for (at, value) in (0..output.len()).flat_map(|at| [0, 1, 0x7F, 0xFF].map(|v| (at, v))) {
        let mut damaged = output.clone();
        damaged[at] = value;
        let _ = decode_output(&damaged);
    }
    for at in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x15;
        let _ = decode_job(&damaged);
    }
    let mut longer = output;
    longer.push(0);
    assert!(decode_output(&longer).is_err());
}
