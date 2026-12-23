// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface and renderer tests of the fabric under the stitches (P8 slice F,
//! ADR 0023, point 5).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use eframe::egui;
use eframe::egui::{Color32, Pos2, Rect, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::camera::Camera;
use ricuci_app::i18n::tr;
use ricuci_app::mesh::StitchMesh;
use ricuci_app::render::{
    FABRIC_GRID_GAIN, FABRIC_UNIFORM_BYTES, FabricLayer, FrameOptions, StitchCallback,
    fabric_color, fabric_id, fabric_uniforms,
};
use ricuci_app::view::ViewMode;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{Command, CommandKind, Fabric, Production};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 1300.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

#[test]
fn the_fabric_menu_changes_production_and_undo_restores_it() {
    let mut harness = harness();
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.document().production.fabric, None);
    let production = Production {
        fabric: None,
        stabilizer: "Strappo medio".to_owned(),
        needle: "75/11".to_owned(),
        bobbin: "Bianca 60 wt".to_owned(),
        notes: "Nota per la ricamatrice".to_owned(),
    };
    editor
        .execute(Command::SetProduction { production })
        .unwrap();
    harness.run();

    harness.get_by_label(tr("fabric.label")).click();
    harness.run();
    harness.get_by_label(tr("fabric.denim")).click();
    harness.run();
    let editor = harness.state().editor();
    assert_eq!(editor.document().production.fabric, Some(Fabric::Denim));
    assert_eq!(editor.document().production.stabilizer, "Strappo medio");
    assert_eq!(editor.document().production.needle, "75/11");
    assert_eq!(editor.document().production.bobbin, "Bianca 60 wt");
    assert_eq!(
        editor.document().production.notes,
        "Nota per la ricamatrice"
    );
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Production));
    assert_eq!(editor.undo(), Some(CommandKind::Production));
    assert_eq!(harness.state().editor().document().production.fabric, None);
    assert_eq!(
        harness.state().editor().document().production.stabilizer,
        "Strappo medio"
    );
    harness.run();

    // «Nessuno» is a choice too, and the six fabrics are in the menu.
    harness.get_by_label(tr("fabric.label")).click();
    harness.run();
    for fabric in Fabric::ALL {
        let label = match fabric {
            Fabric::Cotton => tr("fabric.cotton"),
            Fabric::Linen => tr("fabric.linen"),
            Fabric::Denim => tr("fabric.denim"),
            Fabric::Fleece => tr("fabric.fleece"),
            Fabric::Felt => tr("fabric.felt"),
            Fabric::Terry => tr("fabric.terry"),
        };
        harness.get_by_label(label);
    }
    harness.get_by_label(tr("fabric.cotton")).click();
    harness.run();
    assert_eq!(
        harness.state().editor().document().production.fabric,
        Some(Fabric::Cotton)
    );
    harness.get_by_label(tr("fabric.label")).click();
    harness.run();
    harness.get_by_label(tr("fabric.none")).click();
    harness.run();
    assert_eq!(harness.state().editor().document().production.fabric, None);
}

#[test]
fn every_fabric_has_its_own_pass_uniforms() {
    let line = Color32::from_rgba_unmultiplied(23, 21, 15, 26);
    let line2 = Color32::from_rgba_unmultiplied(23, 21, 15, 51);
    let mut ids = Vec::new();
    let mut means = Vec::new();
    for fabric in Fabric::ALL {
        let uniforms = fabric_uniforms(
            fabric,
            [800.0, 600.0],
            [12.5, -3.0],
            5.0,
            0.25,
            [100.0, 130.0],
            line,
            line2,
        );
        assert_eq!(uniforms.viewport, [800.0, 600.0, 0.25, 0.0]);
        assert_eq!(uniforms.camera, [12.5, -3.0, 5.0, 0.0]);
        assert_eq!(uniforms.field[0], 100.0);
        assert_eq!(uniforms.field[1], 130.0);
        assert_eq!(uniforms.field[2], fabric_id(fabric) as f32);
        assert_eq!(uniforms.field[3], FABRIC_GRID_GAIN);
        let mean = fabric_color(fabric);
        assert_eq!(&uniforms.mean[..3], &mean);
        assert_eq!(uniforms.mean[3], 1.0);
        assert_eq!(uniforms.line[3], 26.0 / 255.0);
        assert_eq!(uniforms.line2[3], 51.0 / 255.0);
        assert_eq!(uniforms.to_bytes().len(), FABRIC_UNIFORM_BYTES);
        assert!(
            uniforms.field[2] >= 1.0 && uniforms.field[2] <= 6.0,
            "fabric id {}",
            uniforms.field[2]
        );
        assert!(!ids.contains(&(uniforms.field[2] as u32)));
        ids.push(uniforms.field[2] as u32);
        assert!(!means.contains(&mean));
        means.push(mean);
        let again = fabric_uniforms(
            fabric,
            [800.0, 600.0],
            [12.5, -3.0],
            5.0,
            0.25,
            [100.0, 130.0],
            line,
            line2,
        );
        assert_eq!(uniforms.to_bytes(), again.to_bytes());
    }
}

#[test]
fn without_a_fabric_the_callback_and_its_uniform_are_unchanged() {
    let mesh = Arc::new(StitchMesh::default());
    let camera = Camera::new();
    let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
    let layer = FabricLayer {
        fabric: Fabric::Felt,
        hoop_mm: [100.0, 100.0],
        line: Color32::TRANSPARENT,
        line2: Color32::TRANSPARENT,
    };
    let options = FrameOptions {
        fabric: Some(layer),
        ..FrameOptions::default()
    };
    for view in ViewMode::ALL {
        let plain = StitchCallback::new(
            1,
            Arc::clone(&mesh),
            view,
            &camera,
            viewport,
            1.0,
            Color32::TRANSPARENT,
            &FrameOptions::default(),
        );
        assert!(plain.fabric_uniforms().is_none());
        let with_fabric = StitchCallback::new(
            1,
            Arc::clone(&mesh),
            view,
            &camera,
            viewport,
            1.0,
            Color32::TRANSPARENT,
            &options,
        );
        assert_eq!(
            with_fabric.fabric_uniforms().is_some(),
            view == ViewMode::Realistic
        );
        assert_eq!(with_fabric.instance_count(), plain.instance_count());
        assert_eq!(with_fabric.uniform_bytes(), plain.uniform_bytes());
    }
}
