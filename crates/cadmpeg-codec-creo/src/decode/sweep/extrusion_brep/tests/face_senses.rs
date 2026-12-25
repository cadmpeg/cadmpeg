// SPDX-License-Identifier: Apache-2.0
//! The faces of an extruded solid look out of its material.

use super::*;
use crate::decode::section::SectionUse;
use cadmpeg_test_support::ids::mint;

/// The span of [`admitted_extrusion_fixture`] along the section normal.
const HEIGHT: f64 = 2.0;

/// The volume of the extrusion of `profiles`, each a run of curves with the
/// curves that it runs backwards marked.
fn extruded_volume(profiles: &[Vec<(SectionGeometry, bool)>]) -> f64 {
    let (mut scan, mut ir, _) = admitted_extrusion_fixture();
    let sketch_id = mint::<SketchId>("creo:model:sketch#7");
    let mut table = vec![table_entry(31, 204, None), table_entry(32, 203, None)];
    let mut surfaces = vec![31, 32];
    let mut entities = Vec::new();
    let mut runs = Vec::new();
    for profile in profiles {
        let mut run = Vec::new();
        for (geometry, reversed) in profile {
            let index = u32::try_from(entities.len()).expect("fixture index");
            let (source, surface) = (11 + index, 33 + index);
            table.push(table_entry(surface, 200, Some(source)));
            surfaces.push(surface);
            if surface > 36 {
                let row = surface_row(
                    surface,
                    crate::surface::SurfaceKind::Plane,
                    7,
                    usize::try_from(surface).expect("fixture index"),
                );
                scan.surfaces.rows.push(row);
            }
            let id = SketchEntityId::mint(format!("creo:featdefs:sketch_entity#7:{source}"))
                .expect("sketch entity identity");
            entities.push(entity(&id, geometry.clone()));
            run.push(SectionUse {
                entity: id,
                reversed: *reversed,
            });
        }
        runs.push(run);
    }
    scan.features.entity_tables =
        vec![feature_entity_table(7, 29, table).with_surface_ids(surfaces)];
    let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
    let count = crate::decode::with_service_context(|ctx| {
        super::super::transfer_resolved_extrusion_breps(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut diagnostics,
            &mut carriers(section(&sketch_id, entities, runs)),
        )
    })
    .expect("admitted transfer");
    assert_eq!(count, 1, "{:?}", diagnostics.rejected_extrusion_bodies);
    ir.finalize();
    crate::test_support::face_sense_volume(&ir)
}

/// The closed run of lines through `corners`.
fn outline(corners: &[[f64; 2]]) -> Vec<(SectionGeometry, bool)> {
    (0..corners.len())
        .map(|index| {
            let [start, end] = [corners[index], corners[(index + 1) % corners.len()]]
                .map(|[u, v]| Point2::new(u, v));
            (SectionGeometry::line(start, end).expect("line"), false)
        })
        .collect()
}

/// `profile` run the other way round.
fn backwards(mut profile: Vec<(SectionGeometry, bool)>) -> Vec<(SectionGeometry, bool)> {
    profile.reverse();
    for (_, reversed) in &mut profile {
        *reversed = !*reversed;
    }
    profile
}

/// The square of side 4 less the quarter disk of radius 1 about its corner
/// `(4, 4)`, counterclockwise.
fn bitten_square() -> Vec<(SectionGeometry, bool)> {
    let mut profile = outline(&[[3.0, 4.0], [0.0, 4.0], [0.0, 0.0], [4.0, 0.0], [4.0, 3.0]]);
    let bite = SectionGeometry::arc(
        Point2::new(4.0, 4.0),
        cadmpeg_ir::scalar::Length::new(1.0).expect("radius"),
        cadmpeg_ir::scalar::Angle::new(std::f64::consts::PI).expect("start angle"),
        cadmpeg_ir::scalar::Angle::new(1.5 * std::f64::consts::PI).expect("end angle"),
    )
    .expect("arc");
    profile[4] = (bite, true);
    profile
}

#[track_caller]
fn assert_volume(profiles: &[Vec<(SectionGeometry, bool)>], area: f64) {
    let volume = extruded_volume(profiles);
    assert!((volume - area * HEIGHT).abs() < 1.0e-9, "{volume}");
}

#[test]
fn the_walls_of_a_hole_look_into_the_hole() {
    let outer = outline(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
    let hole = outline(&[[1.0, 1.0], [1.0, 2.0], [2.0, 2.0], [2.0, 1.0]]);
    assert_volume(&[outer.clone(), hole.clone()], 15.0);
    assert_volume(&[backwards(outer), backwards(hole)], 15.0);
}

#[test]
fn the_face_over_a_concave_arc_looks_at_its_axis() {
    let area = 16.0 - std::f64::consts::FRAC_PI_4;
    assert_volume(&[bitten_square()], area);
    assert_volume(&[backwards(bitten_square())], area);
}
