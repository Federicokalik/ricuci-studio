// SPDX-License-Identifier: AGPL-3.0-or-later

//! Import of SVG files (ADR 0030).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::svg::{MAX_SVG_BYTES, SvgError, SvgOptions, SvgWarning, import};
use ricuci_doc::{ObjectBody, StitchSpec};

const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 100 50">
  <rect x="0" y="0" width="40" height="50" fill="#E5482D"/>
  <path d="M60 0 H100 V50 H60 Z M70 10 V40 H90 V10 Z" fill="#121210" fill-rule="evenodd"/>
  <line x1="0" y1="25" x2="100" y2="25" stroke="#0000FF" stroke-width="0.3"/>
  <line x1="0" y1="45" x2="100" y2="45" stroke="#00FF00" stroke-width="3"/>
  <text x="10" y="10">Ciao</text>
  <image href="logo.png" width="10" height="10"/>
</svg>"##;

#[test]
fn shapes_strokes_and_units_become_objects() {
    let result = import(LOGO.as_bytes(), &SvgOptions::default()).unwrap();
    assert!(
        (result.size_mm.0 - 100.0).abs() < 0.01,
        "{:?}",
        result.size_mm
    );
    assert!(
        (result.size_mm.1 - 50.0).abs() < 0.01,
        "{:?}",
        result.size_mm
    );
    let stitches: Vec<_> = result
        .objects
        .iter()
        .map(|o| match &o.body {
            ObjectBody::Shape {
                stitch, contours, ..
            } => (*stitch, contours.len()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(stitches.len(), 4, "{stitches:?}");
    assert!(matches!(stitches[0].0, StitchSpec::Fill(_)));
    assert!(matches!(stitches[1].0, StitchSpec::Fill(_)));
    assert_eq!(stitches[1].1, 1, "the hole of the second shape");
    assert!(
        matches!(stitches[2].0, StitchSpec::Running(_)),
        "thin stroke"
    );
    assert!(matches!(stitches[3].0, StitchSpec::Satin(_)), "wide stroke");
    assert_eq!(result.objects[0].thread.as_ref().unwrap().rgb, 0x00E5_482D);
    let ids: Vec<_> = result.objects.iter().map(|o| o.id.0).collect();
    assert_eq!(ids, vec![1, 2, 3, 4]);
    assert!(result.warnings.contains(&SvgWarning::TextSkipped(1)));
    assert!(result.warnings.contains(&SvgWarning::ImageSkipped(1)));
    assert_eq!(
        import(LOGO.as_bytes(), &SvgOptions::default()).unwrap(),
        result,
        "deterministic"
    );
}

#[test]
fn colours_go_to_the_nearest_thread_of_the_palette() {
    let options = SvgOptions {
        palette: vec![0x00FF_0000, 0x0000_0000],
        ..SvgOptions::default()
    };
    let result = import(LOGO.as_bytes(), &options).unwrap();
    assert_eq!(result.objects[0].thread.as_ref().unwrap().rgb, 0x00FF_0000);
    assert_eq!(result.objects[1].thread.as_ref().unwrap().rgb, 0x0000_0000);
}

#[test]
fn hostile_files_are_refused_without_panic() {
    assert_eq!(
        import(&vec![b' '; MAX_SVG_BYTES + 1], &SvgOptions::default()),
        Err(SvgError::TooLarge)
    );
    assert!(matches!(
        import(b"<svg", &SvgOptions::default()),
        Err(SvgError::Parse(_))
    ));
    let entities = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;"><!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;">]><svg xmlns="http://www.w3.org/2000/svg"><text>&c;</text></svg>"#;
    assert!(import(entities.as_bytes(), &SvgOptions::default()).is_err());
    let deep = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg">{}<rect width="1" height="1"/>{}</svg>"#,
        "<g>".repeat(5000),
        "</g>".repeat(5000)
    );
    let _ = import(deep.as_bytes(), &SvgOptions::default());
    let external = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="file:///etc/passwd#x"/><image href="https://example.com/a.png" width="1" height="1"/></svg>"#;
    assert_eq!(
        import(external.as_bytes(), &SvgOptions::default()),
        Err(SvgError::Empty)
    );
}

#[test]
fn viewbox_units_transforms_use_and_css() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="2in" height="2.54cm" viewBox="0 0 200 100"><style>.red {fill:#f00}</style><defs><rect id="box" width="100" height="100"/></defs><g transform="translate(100 0)"><g><use href="#box" class="red"/></g></g></svg>"##;
    let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    assert!(
        (result.size_mm.0 - 25.4).abs() < 0.001,
        "{:?}",
        result.size_mm
    );
    assert!(
        (result.size_mm.1 - 25.4).abs() < 0.001,
        "{:?}",
        result.size_mm
    );
    assert_eq!(result.objects[0].thread.as_ref().unwrap().rgb, 0xff0000);
}

#[test]
fn curves_and_nonzero_islands_are_preserved() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M0 0 H100 V100 H0 Z M20 20 V80 H80 V20 Z M30 30 H70 V70 H30 Z"/><path fill="none" stroke="black" d="M0 0 Q30 80 50 20 A20 20 0 0 1 80 40"/></svg>"#;
    let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    match &result.objects[0].body {
        ObjectBody::Shape { contours, .. } => {
            assert_eq!(contours.len(), 1);
            assert_eq!(contours[0].role, ricuci_doc::ContourRole::Cut);
        }
        _ => panic!("expected fill"),
    }
    match &result.objects[1].body {
        ObjectBody::Shape {
            stitch: StitchSpec::Fill(_),
            contours,
            ..
        } => assert!(contours.is_empty()),
        _ => panic!("expected island fill"),
    }
    let center = ricuci_geom::Vec2::new(0.0, 0.0);
    assert!(
        !result.objects[0]
            .coverage()
            .unwrap()
            .unwrap()
            .contains(center)
    );
    assert!(
        result.objects[1]
            .coverage()
            .unwrap()
            .unwrap()
            .contains(center)
    );
    match &result.objects[2].body {
        ObjectBody::Shape { shape, .. } => assert!(
            shape
                .nodes
                .iter()
                .any(|n| matches!(n.kind, ricuci_doc::NodeKind::Curve { .. }))
        ),
        _ => panic!("expected line"),
    }
}

#[test]
fn many_small_elements() {
    let mut svg =
        String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">"#);
    for i in 0..5000 {
        svg.push_str(&format!(
            r#"<rect x="{}" y="{}" width="1" height="1"/>"#,
            i % 100,
            i / 100
        ));
    }
    svg.push_str("</svg>");
    let start = std::time::Instant::now();
    let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    eprintln!("5000 elements: {:?}", start.elapsed());
    assert_eq!(result.objects.len(), 5000);
}

#[test]
fn nested_use_expansion_is_bounded() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><rect id="a" width="1" height="1"/><g id="b"><use href="#a"/><use href="#a"/></g></defs><use href="#b"/></svg>"##;
    assert_eq!(
        import(svg.as_bytes(), &SvgOptions::default())
            .unwrap()
            .objects
            .len(),
        2
    );
    let mut bomb = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><defs><rect id="a0" width="1" height="1"/>"#,
    );
    for i in 1..20 {
        bomb.push_str(&format!(
            r##"<g id="a{i}"><use href="#a{}"/><use href="#a{}"/></g>"##,
            i - 1,
            i - 1
        ));
    }
    bomb.push_str(r##"</defs><use href="#a19"/></svg>"##);
    assert_eq!(
        import(bomb.as_bytes(), &SvgOptions::default()),
        Err(SvgError::TooMuchWork)
    );
}
