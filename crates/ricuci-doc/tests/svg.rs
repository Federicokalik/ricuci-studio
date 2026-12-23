// SPDX-License-Identifier: AGPL-3.0-or-later

//! Import of SVG files (ADR 0030).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::svg::{
    MAX_ELEMENTS, MAX_SVG_BYTES, SvgError, SvgImport, SvgOptions, SvgWarning, import,
};
use ricuci_doc::{ObjectBody, StitchSpec};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
    assert_eq!(
        import(deep.as_bytes(), &SvgOptions::default()),
        Err(SvgError::TooMuchWork)
    );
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

fn covered(result: &ricuci_doc::svg::SvgImport, point: ricuci_geom::Vec2) -> bool {
    result.objects.iter().any(|o| {
        o.coverage()
            .unwrap()
            .is_some_and(|area| area.contains(point))
    })
}

#[test]
fn two_cubics_and_two_arcs_make_closed_curves() {
    for path in [
        "M10 50 C10 -5 90 -5 90 50 C90 105 10 105 10 50 Z",
        "M10 50 A40 40 0 1 0 90 50 A40 40 0 1 0 10 50 Z",
        "M50 50 C0 0 100 0 50 50 Z",
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="{path}"/></svg>"#
        );
        let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
        assert_eq!(result.objects.len(), 1);
        let ObjectBody::Shape { shape, .. } = &result.objects[0].body else {
            panic!("expected shape")
        };
        assert!(shape.nodes.len() >= 3);
        assert!(
            shape
                .nodes
                .iter()
                .all(|n| matches!(n.kind, ricuci_doc::NodeKind::Curve { .. }))
        );
        assert!(result.objects[0].coverage().unwrap().unwrap().area() > 0.0);
    }
}

#[test]
fn self_intersecting_star_respects_fill_rule() {
    for (rule, center_filled) in [("evenodd", false), ("nonzero", true)] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path fill-rule="{rule}" d="M50 0 L79 91 L2 35 L98 35 L21 91 Z"/></svg>"#
        );
        let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
        assert_eq!(
            covered(&result, ricuci_geom::Vec2::ZERO),
            center_filled,
            "{rule}"
        );
        assert!(result.objects.iter().all(|o| {
            match &o.body {
                ObjectBody::Shape { shape, .. } => shape
                    .nodes
                    .iter()
                    .all(|n| matches!(n.kind, ricuci_doc::NodeKind::Corner)),
                _ => false,
            }
        }));
    }
}

#[test]
fn overlapping_subpaths_respect_fill_rule() {
    for (rule, overlap_filled) in [("evenodd", false), ("nonzero", true)] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path fill-rule="{rule}" d="M10 10 H60 V90 H10 Z M40 10 H90 V90 H40 Z"/></svg>"#
        );
        let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
        assert_eq!(
            covered(&result, ricuci_geom::Vec2::ZERO),
            overlap_filled,
            "{rule}"
        );
        assert!(covered(&result, ricuci_geom::Vec2::new(-30.0, 0.0)));
        assert!(covered(&result, ricuci_geom::Vec2::new(30.0, 0.0)));
    }
}

#[test]
fn figure_eight_keeps_both_lobes() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M10 10 L90 90 L10 90 L90 10 Z"/></svg>"#;
    let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    assert!(covered(&result, ricuci_geom::Vec2::new(0.0, 25.0)));
    assert!(covered(&result, ricuci_geom::Vec2::new(0.0, -25.0)));
}

#[test]
fn ordinary_curves_are_not_flattened() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M10 10 C20 0 30 0 40 10 C50 20 50 30 40 40 C30 50 20 50 10 40 C0 30 0 20 10 10 Z"/></svg>"#;
    let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    let ObjectBody::Shape { shape, .. } = &result.objects[0].body else {
        panic!("expected shape")
    };
    assert_eq!(shape.nodes.len(), 4);
    assert!(
        shape
            .nodes
            .iter()
            .all(|n| matches!(n.kind, ricuci_doc::NodeKind::Curve { .. }))
    );
}

#[test]
fn invalid_node_count_uses_bounded_polygon_fallback() {
    let mut path = String::from("M0 0");
    for i in 1..=5001 {
        path.push_str(&format!(" L{} 0", f64::from(i) / 100.0));
    }
    path.push_str(" V30 H0 Z");
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="{path}"/></svg>"#
    );
    let result = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    assert!(covered(&result, ricuci_geom::Vec2::ZERO));
    assert!(
        result
            .objects
            .iter()
            .all(|o| ricuci_doc::validate::object(o).is_ok())
    );
}

// Hostile files of the security review of P9 (G1, G2, M1, m1). The peak of
// memory is counted for each thread, so the other tests do not add to it; the
// heavy tests run one at a time to keep the times honest.

/// The system allocator, counting the bytes in use on each thread.
struct Counting;

thread_local! {
    static IN_USE: Cell<isize> = const { Cell::new(0) };
    static PEAK: Cell<isize> = const { Cell::new(0) };
}

fn changed(bytes: isize) {
    // Ignored while the thread is being destroyed.
    let _ = IN_USE.try_with(|in_use| {
        in_use.set(in_use.get() + bytes);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(in_use.get())));
    });
}

#[allow(unsafe_code)]
// SAFETY: every method forwards to `System` with the arguments it received,
// so the contract of `GlobalAlloc` holds as it does for `System`; the
// counters are thread-local cells that never allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds the contract of `alloc` for `layout`.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            changed(layout.size() as isize);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: `pointer` was allocated by `System` with `layout`.
        unsafe { System.dealloc(pointer, layout) };
        changed(-(layout.size() as isize));
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: `pointer` was allocated by `System` with `layout`, and the
        // caller upholds the contract of `realloc` for `new_size`.
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            changed(new_size as isize - layout.size() as isize);
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

static TIMED: Mutex<()> = Mutex::new(());

const HEAD: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">"#;

/// Imports `svg` on a thread with 1 MB of stack, as the interface of Windows,
/// within 1 s and 200 MB.
fn bounded(name: &str, svg: String, options: SvgOptions) -> Result<SvgImport, SvgError> {
    let _guard = TIMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (result, time, peak) = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(move || {
            let before = IN_USE.get();
            PEAK.set(before);
            let start = Instant::now();
            let result = import(svg.as_bytes(), &options);
            (result, start.elapsed(), PEAK.get() - before)
        })
        .unwrap()
        .join()
        .unwrap();
    let outcome = match &result {
        Ok(import) => format!("{} objects", import.objects.len()),
        Err(error) => format!("{error:?}"),
    };
    eprintln!("{name}: {time:?}, peak {} KB, {outcome}", peak / 1024);
    assert!(time < Duration::from_secs(1), "{name}: {time:?}");
    assert!(peak < 200 * 1024 * 1024, "{name}: {peak} bytes");
    result
}

fn colour(import: &SvgImport, index: usize) -> u32 {
    import.objects[index].thread.as_ref().unwrap().rgb
}

const SMALL: &str = r#"<rect width="5" height="5"/>"#;

#[test]
fn markers_are_not_expanded() {
    let vertices: String = (0..10_000).map(|i| format!(" L{} {}", i, i % 7)).collect();
    let content = SMALL.repeat(1000);
    for (name, rule, attribute) in [
        ("marker, attribute", "", r##"marker-mid="url(#m)""##),
        ("marker, style", "", r##"style="marker:url(#m)""##),
        ("marker, css", "path{marker/**/:url(#m)}", ""),
        ("marker, entity", "", r##"style="m&#97;rker-mid:url(#m)""##),
    ] {
        let svg = format!(
            r#"{HEAD}<style>{rule}</style><marker id="m">{content}</marker><path fill="none" stroke="red" {attribute} d="M0 0{vertices}"/><rect width="9" height="9"/></svg>"#
        );
        let import = bounded(name, svg, SvgOptions::default()).unwrap();
        assert!(import.objects.len() <= 2, "{name}");
        assert!(
            import.warnings.contains(&SvgWarning::MarkersSkipped(1)),
            "{name}: {:?}",
            import.warnings
        );
    }
}

#[test]
fn a_shared_pattern_is_converted_once() {
    let content = r##"<path fill="#123456" d="M0 0h1v1z"/>"##.repeat(2000);
    let shapes: String = (0..5000)
        .map(|i| {
            format!(
                r##"<rect x="{}" y="{}" width="1" height="1" fill="url(#p)"/>"##,
                i % 100,
                i / 100
            )
        })
        .collect();
    let svg =
        format!(r#"{HEAD}<pattern id="p" width="1" height="1">{content}</pattern>{shapes}</svg>"#);
    let import = bounded("pattern x 5000", svg, SvgOptions::default()).unwrap();
    assert_eq!(import.objects.len(), 5000);
    assert_eq!(colour(&import, 0), 0x0012_3456);
    assert_eq!(import.warnings, vec![SvgWarning::PaintSimplified(5000)]);
}

#[test]
fn reference_chains_do_not_use_the_stack() {
    let chain = |count: usize, element: &dyn Fn(usize) -> String, user: &str| {
        let body: String = (0..count).map(element).collect();
        format!("{HEAD}{body}{user}</svg>")
    };
    let markers = chain(
        300,
        &|i| {
            format!(
                r##"<marker id="m{i}"><path d="M0 0h5v5z" marker-start="url(#m{})"/></marker>"##,
                i + 1
            )
        },
        r##"<path d="M0 0h50v50z" marker-start="url(#m0)"/>"##,
    );
    let patterns = chain(
        500,
        &|i| {
            format!(
                r##"<pattern id="p{i}" width="1" height="1"><rect width="5" height="5" fill="url(#p{})"/></pattern>"##,
                i + 1
            )
        },
        r##"<rect width="50" height="50" fill="url(#p0)"/>"##,
    );
    let clips = chain(
        1000,
        &|i| {
            format!(
                r##"<clipPath id="c{i}" clip-path="url(#c{})">{SMALL}</clipPath>"##,
                i + 1
            )
        },
        r##"<rect width="50" height="50" clip-path="url(#c0)"/>"##,
    );
    for (name, svg) in [
        ("300 markers", markers),
        ("500 patterns", patterns),
        ("1000 clip paths", clips),
    ] {
        let import = bounded(name, svg, SvgOptions::default()).unwrap();
        assert_eq!(import.objects.len(), 1, "{name}");
    }
    for (element, name) in [
        ("linearGradient", "gradients by href"),
        ("pattern", "patterns by href"),
    ] {
        let svg = chain(
            2000,
            &|i| format!(r##"<{element} id="g{i}" href="#g{}"/>"##, i + 1),
            r##"<rect width="50" height="50" fill="url(#g0)"/>"##,
        );
        assert_eq!(
            bounded(name, svg, SvgOptions::default()),
            Err(SvgError::TooMuchWork)
        );
    }
}

#[test]
fn use_expansion_cannot_hide_its_target() {
    for (name, reference) in [
        ("use, two hrefs", r##"xlink:href="#empty" href="#"##),
        ("use, spaces", r##"href=" #"##),
    ] {
        let mut svg = format!(r#"{HEAD}<defs><g id="empty"/><g id="a0">{SMALL}</g>"#);
        for i in 1..=5 {
            let uses = format!(r#"<use {reference}a{}"/>"#, i - 1).repeat(10);
            svg.push_str(&format!(r#"<g id="a{i}">{uses}</g>"#));
        }
        svg.push_str(&format!(r#"</defs><use {reference}a5"/></svg>"#));
        assert_eq!(
            bounded(name, svg, SvgOptions::default()),
            Err(SvgError::TooMuchWork)
        );
    }
    // The bytes copied count too, not only the elements.
    let path: String = "h1v1".repeat(100_000);
    let svg = format!(
        r##"{HEAD}<defs><path id="a" d="M0 0{path}"/></defs>{}</svg>"##,
        r##"<use href="#a"/>"##.repeat(5000)
    );
    assert_eq!(
        bounded("use of a long path", svg, SvgOptions::default()),
        Err(SvgError::TooMuchWork)
    );
}

#[test]
fn threads_are_matched_once_for_each_colour() {
    let shapes: String = (0..25_000)
        .map(|i| {
            format!(
                r##"<rect x="{}" y="{}" width="1" height="1" fill="#{:06x}"/>"##,
                i % 100,
                i / 100,
                (i % 20) * 0x0A_0B0C
            )
        })
        .collect();
    let options = SvgOptions {
        palette: (0..2000).map(|i| i * 8191 % 0x0100_0000).collect(),
        ..SvgOptions::default()
    };
    let svg = format!("{HEAD}{shapes}</svg>");
    let start = Instant::now();
    let import = import(svg.as_bytes(), &options).unwrap();
    eprintln!("25000 shapes, 2000 threads: {:?}", start.elapsed());
    assert_eq!(import.objects.len(), MAX_ELEMENTS);
    for index in 0..20 {
        let wanted = index as u32 * 0x0A_0B0C;
        let (nearest, _) = ricuci_threads::nearest(wanted, &options.palette).unwrap();
        assert_eq!(colour(&import, index), options.palette[nearest]);
        assert_eq!(colour(&import, index + 20), options.palette[nearest]);
    }
}

#[test]
fn patterns_keep_the_colour_of_the_cascade() {
    let svg = format!(
        r##"{HEAD}<style>.k rect{{fill:#010203}} #d rect{{fill:#040506}}</style>
        <linearGradient id="g"><stop offset="0" stop-color="#070809"/><stop offset=".5"/><stop offset="1"/></linearGradient>
        <g fill="#0a0b0c"><pattern id="a" width="1" height="1">{SMALL}</pattern></g>
        <pattern id="b" class="k" width="1" height="1">{SMALL}</pattern>
        <pattern id="c" href="#b" patternUnits="userSpaceOnUse"/>
        <pattern id="d" width="1" height="1"><g>{SMALL}</g></pattern>
        <pattern id="e" width="1" height="1"><rect width="5" height="5" fill="url(#a)"/><rect width="5" height="5" fill="url(#g)"/></pattern>
        <pattern id="none">{SMALL}</pattern>
        {}</svg>"##,
        ["a", "b", "c", "d", "e", "none"]
            .iter()
            .map(|id| format!(r##"<rect width="9" height="9" fill="url(#{id}) #0d0e0f"/>"##))
            .collect::<String>()
    );
    let import = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    let colours: Vec<_> = (0..import.objects.len())
        .map(|i| colour(&import, i))
        .collect();
    assert_eq!(
        colours,
        [
            0x000A_0B0C,
            0x0001_0203,
            0x0001_0203,
            0x0004_0506,
            0x0007_0809,
            0x000D_0E0F
        ]
    );
    assert_eq!(import.warnings, vec![SvgWarning::PaintSimplified(5)]);
}

#[test]
fn lost_markers_are_reported() {
    let import = |body: &str| {
        let svg = format!("{HEAD}{body}{SMALL}</svg>");
        import(svg.as_bytes(), &SvgOptions::default())
            .unwrap()
            .warnings
    };
    let marker =
        r##"<marker id="m"><path d="M0 0h1v1z" marker-end="url(#m)" class="arrow"/></marker>"##;
    // One element for each way to ask for a marker; `none` asks for nothing.
    let arrows = r##"<style>/* arrows */ g > .arrow.big, #x:hover { marker-end : url(#m) } .off{marker:none}</style>
        <line x2="9" stroke="red" marker-end="url(#m)" marker-start="url(#m)"/>
        <line x2="9" stroke="red" style="marker:url(#m)"/>
        <g><line x2="9" stroke="red" class="big arrow"/><line x2="9" stroke="red" class="arrow"/></g>
        <line x2="9" stroke="red" class="off" marker-end="none"/>"##;
    assert_eq!(
        import(&format!("{marker}{arrows}")),
        vec![SvgWarning::MarkersSkipped(3)]
    );
    assert_eq!(import(arrows), vec![], "no marker to lose");
}

#[test]
fn style_sheets_are_bounded() {
    let shapes = SMALL.repeat(5000);
    let nested = format!("{}{SMALL}{}", "<g>".repeat(50), "</g>".repeat(50));
    let rules = |count: usize| -> String { (0..count).map(|i| format!(".c{i}{{x:y}}")).collect() };
    for (name, css, body) in [
        ("20000 rules, 5000 elements", rules(20_000), &shapes),
        ("1100 rules, 5000 elements", rules(1100), &shapes),
        (
            "20000 selectors in a rule",
            format!("{}b{{fill:red}}", "a,".repeat(20_000)),
            &shapes,
        ),
        (
            "20000 declarations",
            format!("rect{{{}}}", "fill:red;".repeat(20_000)),
            &shapes,
        ),
        ("long sheet", " ".repeat(256 * 1024 + 1), &shapes),
        (
            "nested descendants",
            format!("x {}rect{{fill:red}}", "g ".repeat(20)),
            &nested,
        ),
    ] {
        let svg = format!("{HEAD}<style>{css}</style>{body}</svg>");
        assert_eq!(
            bounded(name, svg, SvgOptions::default()),
            Err(SvgError::TooMuchWork),
            "{name}"
        );
    }
    let svg = format!(
        "{HEAD}<style>{} svg rect{{fill:#010203}}</style>{shapes}</svg>",
        rules(900)
    );
    let import = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
    assert_eq!(colour(&import, 4999), 0x0001_0203);
}

#[test]
fn a_shape_with_more_nodes_than_an_object_is_simplified() {
    use std::fmt::Write as _;
    let n = 6000;
    let mut points = String::new();
    for i in 0..n {
        let (s, c) = ricuci_geom::sin_cos_deg(360.0 * f64::from(i) / f64::from(n));
        let (s12, _) = ricuci_geom::sin_cos_deg(12.0 * 360.0 * f64::from(i) / f64::from(n));
        let r = 40.0 + 6.0 * s12;
        let _ = write!(points, "{:.3},{:.3} ", 60.0 + r * c, 60.0 + r * s);
    }
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120mm" height="120mm" viewBox="0 0 120 120"><polygon points="{points}" fill="#e5482d"/></svg>"##
    );
    let imported = ricuci_doc::svg::import(svg.as_bytes(), &ricuci_doc::svg::SvgOptions::default())
        .expect("the shape imports");
    assert_eq!(imported.objects.len(), 1);
    assert!(
        imported
            .warnings
            .contains(&ricuci_doc::svg::SvgWarning::ShapeSimplified(1))
    );
    let ricuci_doc::ObjectBody::Shape { shape, .. } = &imported.objects[0].body else {
        panic!("a shape");
    };
    assert!(shape.nodes.len() <= ricuci_doc::MAX_OBJECT_NODES);
    // The curve is oversampled: within 0.05 mm far fewer nodes are enough.
    assert!(shape.nodes.len() >= 100, "{}", shape.nodes.len());
    let (w, h) = imported.size_mm;
    assert!((w - 92.0).abs() < 1.0 && (h - 92.0).abs() < 1.5, "{w} {h}");
}
