// SPDX-License-Identifier: AGPL-3.0-or-later

//! P5 DoD: the native file goes save → open without losses (ADR 0014).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::native::{self, MAX_FILE_BYTES, NativeError, SaveMeta};
use ricuci_doc::{
    BlockKind, BlockPoint, Contour, ContourRole, DocSettings, Document, FillParams, HoopSize, Node,
    NodeKind, Object, ObjectBody, ObjectId, SatinParams, Shape, StitchSpec, Thread, Vec2,
};

fn meta() -> SaveMeta {
    SaveMeta {
        saved_at: "2026-12-19T10:30:00Z".into(),
        app: "0.1.0".into(),
    }
}

/// A document that uses every field of the model, with awkward `f64`s.
fn sample() -> Document {
    let mut doc = Document::new();
    doc.hoop = HoopSize {
        width_mm: 130.0,
        height_mm: 180.0,
        name: Some("130x180".into()),
        declared: true,
    };
    doc.info.name = Some("Rosa canina".into());
    doc.info.author = Some("Laboratorio «è»".into());
    doc.settings.trim_jump_mm = 2.5;
    doc.objects = vec![
        Object {
            id: ObjectId(0),
            name: "Riempimento 1".into(),
            thread: Some(Thread {
                rgb: 0x00D8_738D,
                catalog: Some("1011".into()),
                description: Some("Rosa antico".into()),
                brand: None,
                chart: None,
            }),
            body: ObjectBody::Shape {
                shape: Shape {
                    nodes: vec![
                        Node::new(Vec2::new(-0.0, 0.1 + 0.2), NodeKind::Corner),
                        Node::new(Vec2::new(f64::MIN_POSITIVE / 2.0, 20.0), NodeKind::Auto),
                        Node::new(
                            Vec2::new(30.000_000_000_000_004, 1e-300),
                            NodeKind::Curve {
                                handle_in: Vec2::new(-1.0 / 3.0, 2.0 / 3.0),
                                handle_out: Vec2::new(1.0 / 3.0, -2.0 / 3.0),
                            },
                        ),
                    ],
                    closed: true,
                },
                stitch: StitchSpec::Fill(FillParams {
                    angle_deg: 75.0,
                    pull_comp: 0.2,
                    ..FillParams::default()
                }),
                contours: Vec::new(),
                knockouts: Vec::new(),
            },
        },
        Object {
            id: ObjectId(7),
            name: "Colonna 2".into(),
            thread: Some(Thread::rgb(0x0055_7F49)),
            body: ObjectBody::Shape {
                shape: Shape {
                    nodes: vec![
                        Node::new(Vec2::new(0.0, 0.0), NodeKind::Auto),
                        Node::new(Vec2::new(10.0, 5.0), NodeKind::Auto),
                    ],
                    closed: false,
                },
                stitch: StitchSpec::Satin(SatinParams {
                    width: 3.5,
                    half_stitch: false,
                    ..SatinParams::default()
                }),
                contours: Vec::new(),
                knockouts: Vec::new(),
            },
        },
        Object {
            id: ObjectId(8),
            name: "Blocco 1".into(),
            thread: None,
            body: ObjectBody::StitchBlock {
                points: vec![
                    BlockPoint {
                        pos: Vec2::new(1.23, -4.56),
                        kind: BlockKind::Jump,
                    },
                    BlockPoint {
                        pos: Vec2::new(1.3, -4.5),
                        kind: BlockKind::Stitch,
                    },
                    BlockPoint {
                        pos: Vec2::new(1.3, -4.5),
                        kind: BlockKind::Trim,
                    },
                    BlockPoint {
                        pos: Vec2::new(1.3, -4.5),
                        kind: BlockKind::Stop,
                    },
                ],
                color_change_at: Some(Vec2::new(0.5, 0.25)),
            },
        },
    ];
    doc.next_id = 9;
    doc
}

/// Every `f64` of the nodes, by bits: `PartialEq` says `-0.0 == 0.0`.
fn node_bits(doc: &Document) -> Vec<u64> {
    doc.objects
        .iter()
        .filter_map(|o| match &o.body {
            ObjectBody::Shape { shape, .. } => Some(shape.nodes.clone()),
            ObjectBody::StitchBlock { .. } | ObjectBody::Text(_) => None,
        })
        .flatten()
        .flat_map(|n| [n.pos.x.to_bits(), n.pos.y.to_bits()])
        .collect()
}

#[test]
fn save_then_open_gives_the_same_document() {
    let doc = sample();
    let bytes = native::save(&doc, &meta()).unwrap();
    let back = native::load(&bytes).unwrap();
    assert_eq!(back, doc);
    assert_eq!(node_bits(&back), node_bits(&doc));
    // Saving again gives the same bytes.
    assert_eq!(native::save(&back, &meta()).unwrap(), bytes);
    assert!(bytes.ends_with(b"\n"));
    assert!(std::str::from_utf8(&bytes).is_ok());
}

#[test]
fn the_envelope_is_checked() {
    let bytes = native::save(&sample(), &meta()).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with("{\"format\":\"ricuci\",\"version\":1,"));

    let other = text.replacen("\"ricuci\"", "\"altro\"", 1);
    assert_eq!(native::load(other.as_bytes()), Err(NativeError::NotRicuci));
    let newer = text.replacen("\"version\":1", "\"version\":2", 1);
    assert_eq!(
        native::load(newer.as_bytes()),
        Err(NativeError::UnsupportedVersion(2))
    );
    // Unknown fields of a later minor version are ignored.
    let extra = text.replacen("{\"format\"", "{\"futuro\":[1,2],\"format\"", 1);
    assert_eq!(native::load(extra.as_bytes()).unwrap(), sample());
    assert!(matches!(
        native::load(b"{\"format\":\"ricuci\""),
        Err(NativeError::Malformed(_))
    ));
}

#[test]
fn untrusted_files_never_panic() {
    let bytes = native::save(&sample(), &meta()).unwrap();
    for end in 0..bytes.len() {
        let _ = native::load(&bytes[..end]);
    }
    // Deterministic mutations: every 7th byte in turn, set to a few values.
    for (i, value) in (0..bytes.len())
        .step_by(7)
        .zip([b'9', b'-', b'"', b'e', 0xFF].iter().cycle())
    {
        let mut mutated = bytes.clone();
        mutated[i] = *value;
        let _ = native::load(&mutated);
    }
    let huge = vec![b' '; MAX_FILE_BYTES + 1];
    assert_eq!(native::load(&huge), Err(NativeError::TooLarge));
}

#[test]
fn limits_and_ranges_are_enforced() {
    let text = String::from_utf8(native::save(&sample(), &meta()).unwrap()).unwrap();
    // A coordinate far beyond the engine range.
    let far = text.replacen("20.0", "1e9", 1);
    assert!(matches!(
        native::load(far.as_bytes()),
        Err(NativeError::Invalid(_))
    ));
    // Two objects with the same id.
    let twice = text.replacen("\"id\":7", "\"id\":0", 1);
    assert!(matches!(
        native::load(twice.as_bytes()),
        Err(NativeError::Invalid(_))
    ));
}

#[test]
fn empty_and_null_envelopes_are_rejected() {
    assert_eq!(native::load(b"{}"), Err(NativeError::NotRicuci));
    assert!(matches!(
        native::load(br#"{"format":"ricuci","version":1,"saved_at":"","app":"","document":null}"#),
        Err(NativeError::Malformed(_))
    ));
}

#[test]
fn all_stitch_variants_round_trip() {
    let mut doc = sample();
    let mut running = doc.objects[1].clone();
    running.id = ObjectId(9);
    if let ObjectBody::Shape { stitch, .. } = &mut running.body {
        *stitch = StitchSpec::Running(ricuci_doc::RunningParams::default());
    }
    doc.objects.push(running);
    doc.next_id = 10;
    assert_eq!(
        native::load(&native::save(&doc, &meta()).unwrap()).unwrap(),
        doc
    );
}

/// P6 (ADR 0017): contours, knockouts, settings and the satin split go save →
/// open without losses; a file of the P5 opens with the automatic holes and
/// merges off and the default overlap.
#[test]
fn p6_fields_round_trip_and_p5_files_still_open() {
    let mut doc = sample();
    let fill = doc
        .objects
        .iter()
        .position(|o| {
            matches!(
                o.body,
                ObjectBody::Shape {
                    stitch: StitchSpec::Fill(_),
                    ..
                }
            )
        })
        .unwrap();
    let other = doc.objects[(fill + 1) % doc.objects.len()].id;
    if let ObjectBody::Shape {
        contours,
        knockouts,
        ..
    } = &mut doc.objects[fill].body
    {
        contours.push(Contour {
            shape: Shape::ellipse(Vec2::new(1.25, -0.1), 0.3, 0.7),
            role: ContourRole::Cut,
        });
        contours.push(Contour {
            shape: Shape::star(Vec2::new(4.0, 4.0), 2.0, 2.0, 5, 0.4),
            role: ContourRole::Add,
        });
        knockouts.push(other);
    }
    for object in &mut doc.objects {
        if let ObjectBody::Shape {
            stitch: StitchSpec::Satin(p),
            ..
        } = &mut object.body
        {
            p.split_mm = Some(7.25);
        }
    }
    doc.settings = DocSettings {
        overlap_mm: 0.55,
        auto_holes: false,
        auto_merge: true,
        ..DocSettings::default()
    };
    let bytes = native::save(&doc, &meta()).unwrap();
    let back = native::load(&bytes).unwrap();
    assert_eq!(back, doc);
    assert_eq!(native::save(&back, &meta()).unwrap(), bytes);

    // The same file as the P5 wrote it: no P6 fields.
    let mut plain = sample();
    plain.settings = DocSettings::default();
    let text = String::from_utf8(native::save(&plain, &meta()).unwrap()).unwrap();
    let p5 = text.replace(
        r#","overlap_mm":0.4,"auto_holes":true,"auto_merge":true"#,
        "",
    );
    assert_ne!(p5, text, "the P6 settings are in the file");
    assert!(!p5.contains("contours") && !p5.contains("split_mm"));
    let opened = native::load(p5.as_bytes()).unwrap();
    assert_eq!(opened.settings, DocSettings::imported());
    assert_eq!(opened.objects, plain.objects);
}

#[test]
fn the_document_id_is_kept_and_a_bad_one_is_dropped() {
    let mut doc = sample();
    let plain = native::save(&doc, &meta()).unwrap();
    assert!(
        !String::from_utf8_lossy(&plain).contains("\"id\":\""),
        "no id, no field"
    );
    doc.id = Some(ricuci_doc::document_id([0xAB; 16]));
    let bytes = native::save(&doc, &meta()).unwrap();
    assert_eq!(native::load(&bytes).unwrap().id, doc.id);
    let bad = String::from_utf8(bytes)
        .unwrap()
        .replace(&"ab".repeat(16), "../../etc/passwd");
    assert_eq!(native::load(bad.as_bytes()).unwrap().id, None);
}
