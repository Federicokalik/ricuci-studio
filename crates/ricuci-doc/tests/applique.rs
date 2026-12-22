// SPDX-License-Identifier: AGPL-3.0-or-later

//! The appliqué in the document (ADR 0020): a letter with a hole, the cover
//! with the border, the cut contours only, the `.ric` file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::{
    AppliqueParams, CommandError, Contour, ContourRole, Document, Object, ObjectBody, ObjectId,
    Shape, StitchCache, StitchSpec, Vec2, native,
};
use ricuci_stitch::Kind;

fn ring(contour_role: ContourRole) -> Object {
    Object {
        id: ObjectId(1),
        name: "Appliqué 1".into(),
        thread: None,
        body: ObjectBody::Shape {
            shape: Shape::ellipse(Vec2::ZERO, 20.0, 20.0),
            stitch: StitchSpec::Applique(AppliqueParams::default()),
            contours: vec![Contour {
                shape: Shape::ellipse(Vec2::ZERO, 8.0, 8.0),
                role: contour_role,
            }],
            knockouts: Vec::new(),
        },
    }
}

fn doc_of(object: Object) -> Document {
    let mut doc = Document::new();
    doc.objects.push(object);
    doc.next_id = 2;
    doc
}

#[test]
fn a_ring_is_sewn_on_both_contours_with_two_stops() {
    let doc = doc_of(ring(ContourRole::Cut));
    let mut cache = StitchCache::new();
    let points = cache.stitches(&doc, &doc.objects[0]).unwrap();
    assert_eq!(points.iter().filter(|p| p.kind == Kind::Stop).count(), 2);
    let radii: Vec<f64> = points.iter().map(|p| p.to_mm().length()).collect();
    assert!(radii.iter().any(|r| (r - 20.0).abs() < 1.6));
    assert!(radii.iter().any(|r| (r - 8.0).abs() < 1.6));
}

#[test]
fn an_applique_takes_only_cut_contours() {
    assert_eq!(
        ricuci_doc::validate::object(&ring(ContourRole::Add)),
        Err(CommandError::StitchNotAllowed(ObjectId(1)))
    );
    assert_eq!(
        ricuci_doc::validate::object(&ring(ContourRole::Cut)),
        Ok(())
    );
}

#[test]
fn the_cover_includes_half_the_border() {
    let cover = ring(ContourRole::Cut).coverage().unwrap().unwrap();
    // Ring between radii 8 and 20, widened by 1.5 mm on both sides of each
    // ring: between 6.5 and 21.5.
    let expected = std::f64::consts::PI * (21.5 * 21.5 - 6.5 * 6.5);
    assert!(
        (cover.area() - expected).abs() / expected < 0.01,
        "{}",
        cover.area()
    );
}

#[test]
fn an_applique_survives_the_ric_file() {
    let mut object = ring(ContourRole::Cut);
    if let ObjectBody::Shape { stitch, .. } = &mut object.body {
        *stitch = StitchSpec::Applique(AppliqueParams {
            method: ricuci_doc::AppliqueMethod::PreCut,
            border: ricuci_doc::AppliqueBorder::Blanket,
            border_width: 2.5,
            density: 5.0,
            auto_stops: false,
        });
    }
    let doc = doc_of(object);
    let meta = native::SaveMeta {
        saved_at: "2026-12-22T00:00:00Z".into(),
        app: "test".into(),
    };
    let bytes = native::save(&doc, &meta).unwrap();
    assert_eq!(native::load(&bytes).unwrap(), doc);
    assert_eq!(
        native::save(&native::load(&bytes).unwrap(), &meta).unwrap(),
        bytes
    );
}
