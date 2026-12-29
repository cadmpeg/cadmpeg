// SPDX-License-Identifier: Apache-2.0

use super::super::revolution::transfer_resolved_revolution_surfaces;
use crate::test_support::feature_entity_table;
use crate::test_support::surface_row;
use crate::test_support::table_entry;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::AnnotationBuilder;

fn saved_spline_definition() -> crate::feature::definitions::FeatureDefinition {
    crate::feature::definitions::FeatureDefinition {
        saved_section: Some(crate::feature::definitions::FeatureSavedSection {
            entities: vec![crate::feature::definitions::FeatureSavedEntity::Spline(
                crate::feature::definitions::FeatureSavedSpline {
                    entity_id: Some(1),
                    declared_point_count: Some(2),
                    interpolation_points: vec![[2.0, 0.0, 0.0], [2.0, 0.0, 1.0]],
                    interpolation_points_body: Vec::new(),
                    endpoint_tangents: Some(crate::feature::definitions::DecodedField {
                        value: [[0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
                        body: Vec::new(),
                    }),
                    parameters: Some(crate::feature::definitions::DecodedField {
                        value: vec![0.0, 1.0],
                        body: Vec::new(),
                    }),
                    offset: 0,
                },
            )],
            offset: 0,
        }),
        ..crate::test_support::axis_line_section_definition()
    }
}

fn saved_spline_curve() -> Curve {
    Curve::new(
        CurveId::mint("creo:featdefs:saved_spline_curve#40:1".to_string())
            .expect("identity grammar"),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, 1.0)],
                None,
                false,
            )
            .expect("valid saved-spline curve"),
        )),
    )
}

fn transfer_with_curve_count_and_scale(
    curve_count: usize,
    length_scale_mm: Option<cadmpeg_ir::scalar::PositiveReal>,
) -> (usize, CadIr) {
    let scan = saved_spline_revolution_scan();

    let mut ir = CadIr::empty();
    let mut source_carriers =
        crate::decode::source_carriers::SourceUnitCarriers::new(length_scale_mm);
    for curve in (0..curve_count).map(|_| saved_spline_curve()) {
        if length_scale_mm.is_some() {
            crate::decode::with_service_context(|ctx| {
                source_carriers.admit_curve(ctx, &mut ir, curve)
            })
            .expect("saved spline admission");
        } else {
            ir.geometry.curves.push(curve);
        }
    }
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_resolved_revolution_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut source_carriers,
        )
    })
    .expect("valid source object identity");
    (transferred, ir)
}

#[test]
fn saved_spline_revolution_uses_source_directrix_after_mm_admission() {
    let scale = cadmpeg_ir::scalar::PositiveReal::new(25.4).expect("inch scale");
    let (transferred, ir) = transfer_with_curve_count_and_scale(1, Some(scale));
    assert_eq!(transferred, 1);
    let Some(SolvedCurveGeometry::Nurbs(directrix)) = ir.geometry.curves[0].geometry.solved()
    else {
        panic!("saved directrix changed family");
    };
    assert_eq!(
        directrix.control_points()[0].get(),
        Point3::new(50.8, 0.0, 0.0)
    );
    let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface)) =
        ir.geometry.surfaces[0].geometry.solved()
    else {
        panic!("revolved surface changed family");
    };
    assert_eq!(surface.poles()[0].get(), Point3::new(50.8, 0.0, 0.0));
}

fn saved_spline_revolution_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.definitions.push(saved_spline_definition());
    crate::test_support::push_revolve_of_section_40(&mut scan);
    scan.surfaces
        .rows
        .push(surface_row(20, crate::surface::SurfaceKind::Spline, 40, 0));
    scan.features.entity_tables.push(
        feature_entity_table(40, 29, vec![table_entry(20, 200, Some(7))]).with_surface_ids([20]),
    );

    scan
}

#[test]
fn duplicate_saved_internal_id_refuses_revolution_surface_join() {
    let mut scan = saved_spline_revolution_scan();
    scan.features.definitions[0]
        .saved_section
        .as_mut()
        .expect("saved section")
        .entities
        .push(crate::feature::definitions::FeatureSavedEntity::Line(
            crate::feature::definitions::FeatureSavedLine {
                entity_id: 1,
                references: Vec::new(),
                attributes: Vec::new(),
                endpoints: [
                    [Some(2.0), Some(0.0), Some(0.0)],
                    [Some(4.0), Some(0.0), Some(0.0)],
                ],
                body: Vec::new(),
                offset: 10,
            },
        ));
    let mut ir = CadIr::empty();
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_resolved_revolution_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut source_carriers,
        )
    })
    .expect("valid source object identity");
    assert_eq!(transferred, 0);
    assert!(ir.geometry.surfaces.is_empty());
}
