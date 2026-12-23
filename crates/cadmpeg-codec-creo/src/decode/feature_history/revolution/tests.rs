// SPDX-License-Identifier: Apache-2.0

use super::super::revolution::transfer_resolved_revolution_surfaces;
use crate::test_support::table_entry;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::AnnotationBuilder;

#[test]
fn revolution_knot_range_reports_empty_knots_as_malformed() {
    use cadmpeg_core::CodecError;
    let error =
        super::directrix_parameter_range(17, &[]).expect_err("empty knot list is malformed");
    assert!(matches!(error, CodecError::Malformed(message)
        if message == "FeatDefs saved spline at offset 17 has no knots"));
    assert_eq!(
        super::directrix_parameter_range(17, &[0.0, 1.0])
            .expect("resolve the directrix parameter range"),
        [0.0, 1.0]
    );
}

#[test]
fn revolved_saved_spline_loss_records_message() {
    let mut losses = Vec::new();
    super::push_revolution_surface_loss(&mut losses, "saved spline refused");
    assert_eq!(losses[0].message, "saved spline refused");
}

#[test]
fn unresolved_section_placement_reports_revolution_geometry_loss() {
    let mut scan = saved_spline_revolution_scan();
    scan.features.section_transforms.clear();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_resolved_revolution_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("valid source object identity");
    assert_eq!(transferred, 0);
    assert!(losses.iter().any(|note| note.message.contains("Feature 40")
        && note.message.contains("section placement")
        && note.message.contains("model-space profile is unresolved")));
}

#[test]
fn revolution_generating_ids_insert_segment_id() {
    let mut ids = std::collections::BTreeSet::new();
    super::insert_generating_segment_id(&mut ids, 9);
    assert_eq!(ids, std::collections::BTreeSet::from([9]));
}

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
    Curve {
        parameter_range: None,
        id: CurveId::mint("creo:featdefs:saved_spline_curve#40:1".to_string())
            .expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, 1.0)],
                None,
                false,
            )
            .expect("valid saved-spline curve"),
        )),
        source_object: None,
    }
}

fn transfer_with_curve_count(curve_count: usize) -> (usize, CadIr) {
    transfer_with_curve_count_and_scale(curve_count, None)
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

#[test]
fn saved_spline_revolution_rejects_duplicate_model_curve_ids() {
    let (transferred, ir) = transfer_with_curve_count(1);
    assert_eq!(transferred, 1);
    assert_eq!(ir.geometry.surfaces.len(), 1);
    assert_eq!(ir.geometry.procedural_surfaces.len(), 1);

    let (transferred, ir) = transfer_with_curve_count(2);
    assert_eq!(transferred, 0);
    assert!(ir.geometry.surfaces.is_empty());
    assert!(ir.geometry.procedural_surfaces.is_empty());
}

fn saved_spline_revolution_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.definitions.push(saved_spline_definition());
    crate::test_support::push_revolve_of_section_40(&mut scan);
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 20,
        kind: crate::surface::SurfaceKind::Spline,
        feature_id: 40,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            40,
            29,
            vec![table_entry(20, 200, Some(7))],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([20]),
    );

    scan
}
