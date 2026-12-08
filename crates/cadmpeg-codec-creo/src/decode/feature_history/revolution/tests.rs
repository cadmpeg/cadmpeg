// SPDX-License-Identifier: Apache-2.0

use super::super::revolution::transfer_resolved_revolution_surfaces;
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
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(40),
            owner_feature_id: Some(40),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: Some(crate::feature::definitions::test_support::with_points(
            crate::feature::definitions::FeatureVariableTable {
                rows_end: 0,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                offset: 0,
            },
            vec![
                crate::feature::definitions::FeatureSectionPoint {
                    point_id: 1,
                    u: Some(0.0),
                    v: Some(-1.0),
                },
                crate::feature::definitions::FeatureSectionPoint {
                    point_id: 2,
                    u: Some(0.0),
                    v: Some(1.0),
                },
            ],
        )),
        segments: Some(crate::feature::definitions::FeatureSegmentTable {
            declared_count: 1,
            has_elided_prototype: false,
            entity_ref: None,
            rows: (vec![crate::feature::definitions::FeatureSegment {
                kind: crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
                directions: [None; 3],
                center_id: None,
                arc_orientation: None,
                vertical_horizontal: None,
                radius_ref: None,
                radius2_ref: None,
                external_id: 99,
                body: Vec::new(),
                offset: 0,
            }])
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
            offset: 0,
        }),
        trim_entities: None,
        trim_vertices: None,
        order_table: Some(crate::feature::definitions::FeatureOrderTable {
            declared_count: 1,
            has_prototype: false,
            entity_ref: None,
            rows: vec![crate::feature::definitions::FeatureOrderRow {
                external_id: 7,
                internal_id: 1,
                bitmask: 0,
                offset: 0,
            }],
            offset: 0,
        }),
        section_3d: Some(crate::feature::definitions::FeatureSection3d {
            sketch_plane_entity_id: None,
            sketch_plane_flip: None,
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(Vec::new()),
            reference_plane_datum_geometry_id: None,
            orientation: crate::feature::definitions::FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 0,
        }),
        dimensions: None,
        relations: None,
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
        offset: 0,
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
    scan.features.section_transforms.push(
        crate::placement::FeatureSectionTransform::new(
            40,
            Some(40),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("valid section frame"),
    );
    scan.features
        .operations
        .push(crate::feature::operations::FeatureOperation {
            feature_id: 40,
            kind: crate::feature::operations::OperationKind::Revolve,
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::Resolved(
                crate::feature::operations::FeatureRecipe::ProtrudeRevolve,
            ),
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        });
    scan.features
        .revolution_extents
        .push(crate::feature::rows::FeatureRevolutionExtent {
            feature_id: 40,
            offset: 0,
        });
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
            vec![crate::feature::entity::FeatureEntityTableEntry {
                entity_id: 20,
                payload: crate::feature::entity::entry_payload(200, Some(7), None, None),
                prefixed: false,
                offset: 0,
                end_offset: 0,
            }],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([20]),
    );

    scan
}
