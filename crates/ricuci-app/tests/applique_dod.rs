// SPDX-License-Identifier: AGPL-3.0-or-later

//! P7 DoD (ADR 0020): an appliqué gives its stops in the expected order:
//! placement, stop, tack-down, stop, border when the fabric is trimmed in
//! the hoop; placement, stop, tack-down, border for a piece already cut.
//! With the automatic stops off, each stop is a colour change to the same
//! thread. A PES file keeps the order when read back.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::machine::Command as Machine;
use ricuci_doc::{
    AppliqueBorder, AppliqueMethod, AppliqueParams, Document, MachineDesign, Object, ObjectBody,
    Shape, StitchCache, StitchSpec, Thread, Vec2,
};
use ricuci_formats::{Format, TrimMode, WriteOptions};

fn applique(method: AppliqueMethod, auto_stops: bool) -> Document {
    let mut doc = Document::new();
    let id = doc.new_ids(1)[0];
    doc.objects.push(Object {
        id,
        name: "Appliqué 1".into(),
        thread: Some(Thread::rgb(0x008E_2235)),
        body: ObjectBody::shape(
            Shape::heart(Vec2::ZERO, 25.0, 22.5),
            StitchSpec::Applique(AppliqueParams {
                method,
                border: AppliqueBorder::Satin,
                auto_stops,
                ..AppliqueParams::default()
            }),
        ),
    });
    doc.next_id = id.0 + 1;
    doc
}

/// The machine commands other than stitches, in order, with the number of
/// stitches before each.
fn breaks(design: &MachineDesign) -> Vec<(Machine, usize)> {
    let mut out = Vec::new();
    let mut stitches = 0;
    for r in &design.records {
        match r.command {
            Machine::Stitch => stitches += 1,
            Machine::Stop | Machine::ColorChange => out.push((r.command, stitches)),
            _ => {}
        }
    }
    out
}

#[test]
#[ignore = "P7 A"]
fn trimmed_in_the_hoop_stops_twice_in_order() {
    let output = applique(AppliqueMethod::TrimInHoop, true).to_machine(&mut StitchCache::new());
    assert!(output.skipped.is_empty(), "{:?}", output.skipped);
    let stops = breaks(&output.design);
    assert_eq!(stops.len(), 2, "{stops:?}");
    assert!(stops.iter().all(|(c, _)| *c == Machine::Stop));
    // Placement before the first stop, tack-down between, border after.
    assert!(stops[0].1 > 0 && stops[1].1 > stops[0].1);
}

#[test]
#[ignore = "P7 A"]
fn a_precut_piece_stops_once() {
    let output = applique(AppliqueMethod::PreCut, true).to_machine(&mut StitchCache::new());
    let stops = breaks(&output.design);
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].0, Machine::Stop);
}

#[test]
#[ignore = "P7 A"]
fn without_automatic_stops_each_stop_is_a_colour_change_to_the_same_thread() {
    let output = applique(AppliqueMethod::TrimInHoop, false).to_machine(&mut StitchCache::new());
    let stops = breaks(&output.design);
    assert_eq!(stops.len(), 2, "{stops:?}");
    assert!(stops.iter().all(|(c, _)| *c == Machine::ColorChange));
    assert!(output.design.threads.windows(2).all(|w| w[0] == w[1]));
}

#[test]
#[ignore = "P7 A"]
fn a_pes_file_keeps_the_stops_in_order() {
    let output = applique(AppliqueMethod::TrimInHoop, true).to_machine(&mut StitchCache::new());
    let written = ricuci_formats::write(
        Format::Pes,
        &output.design,
        &WriteOptions {
            label: Some("DoD".into()),
            date: None,
            hoop: None,
            trims: TrimMode::default(),
        },
    )
    .unwrap();
    let read = ricuci_formats::read(Format::Pes, &written.bytes).unwrap();
    let positions = |d: &MachineDesign| breaks(d).iter().map(|(_, n)| *n).collect::<Vec<_>>();
    assert_eq!(positions(&read), positions(&output.design));
}
