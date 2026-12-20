// SPDX-License-Identifier: Apache-2.0

use super::{
    push_saved_spline_loss, transfer_saved_spline_curves, unique_feature_surface_row,
    JoinedLaneRecords,
};
use crate::decode::tests::surface_row;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::AnnotationBuilder;

#[test]
fn saved_spline_loss_joins_lane_records() {
    let records = ["first".to_owned(), "second".to_owned()];
    let mut losses = Vec::new();
    push_saved_spline_loss(
        &mut losses,
        format_args!(
            "Saved section spline at offset 7 cannot form a NURBS curve: {}",
            JoinedLaneRecords(&records)
        ),
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].message,
        "Saved section spline at offset 7 cannot form a NURBS curve: first; second"
    );
}

#[test]
fn revolved_nurbs_surface_sweeps_the_directrix_through_nine_columns() {
    use crate::decode::operation::RevolutionAxis;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};

    let directrix = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, 1.0)],
        None,
        false,
    )
    .expect("valid directrix");
    let axis = RevolutionAxis {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite origin"),
        direction: NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("axis direction"),
    };
    let surface = super::revolved_nurbs_surface(
        &directrix,
        &axis,
        &"revolved NURBS fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("valid revolution surface");
    assert_eq!((surface.u_count(), surface.v_count()), (2, 9));
    assert_eq!(surface.u_knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn generated_surface_binding_requires_one_matching_row() {
    let row = surface_row(31, 7, crate::surface::SurfaceKind::Plane);
    assert!(unique_feature_surface_row(
        std::slice::from_ref(&row),
        31,
        7,
        crate::surface::SurfaceKind::Plane,
    ));
    assert!(!unique_feature_surface_row(
        std::slice::from_ref(&row),
        31,
        8,
        crate::surface::SurfaceKind::Plane,
    ));
    assert!(!unique_feature_surface_row(
        std::slice::from_ref(&row),
        31,
        7,
        crate::surface::SurfaceKind::Cylinder,
    ));
    assert!(!unique_feature_surface_row(
        &[row.clone(), row],
        31,
        7,
        crate::surface::SurfaceKind::Plane,
    ));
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
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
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
                        value: Vec::new(),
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

#[test]
fn extrusion_solved_segment_ids_collect_the_solved_ids() {
    let mut definition = saved_spline_definition();
    definition.trim_entities = Some(crate::feature::definitions::FeatureTrimEntityTable {
        declared_count: None,
        entity_ref: None,
        entry_ref: None,
        buckets: Vec::new(),
        rows: vec![crate::feature::definitions::FeatureTrimEntity {
            external_id: 7,
            mode: None,
            vertices: [1, 2],
            kind: crate::feature::definitions::TrimEntityKind::Line,
            offset: 0,
        }],
        solved_external_ids: vec![7],
        offset: 0,
    });
    let ids = super::extrusion_solved_segment_ids(&definition);
    assert_eq!(ids, std::collections::BTreeSet::from([7]));
}

#[test]
fn malformed_saved_spline_reports_transfer_loss() {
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
        .expect("section frame"),
    );
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    assert_eq!(
        crate::decode::with_service_context(|ctx| transfer_saved_spline_curves(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        ))
        .expect("transfer"),
        0
    );
    assert!(ir.geometry.curves.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::SectionSplineUnresolved.kind()
    );
}

#[test]
fn numerical_followup_revolution_refuses_skew_line_specialization() {
    use crate::decode::operation::RevolutionAxis;
    use crate::decode::section::SectionGeometry;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};
    for radius in [2e-10, 2.] {
        let axis = RevolutionAxis {
            origin: FinitePoint3::new(Point3::new(0., 0., 0.))
                .expect("valid finite regression fixture"),
            direction: NonzeroVector3::new(Vector3::new(0., 0., 1.))
                .expect("valid finite regression fixture"),
        };
        let transform = crate::placement::FeatureSectionTransform::new(
            1,
            Some(1),
            [radius, 0., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            0,
        )
        .expect("valid finite regression fixture");
        let line = SectionGeometry::line(Point2::new(0., 0.), Point2::new(radius, radius))
            .expect("valid finite regression fixture");
        assert!(super::revolved_section_surface(&transform, &line, &axis).is_none());
        let generator = SectionGeometry::line(Point2::new(0., 0.), Point2::new(0., radius))
            .expect("valid finite regression fixture");
        assert!(super::revolved_section_surface(&transform, &generator, &axis).is_some());
    }
}

#[test]
fn saved_spline_extrusion_transfers_one_surface() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut definition = saved_spline_definition();
    let Some(crate::feature::definitions::FeatureSavedEntity::Spline(spline)) = definition
        .saved_section
        .as_mut()
        .expect("saved section")
        .entities
        .first_mut()
    else {
        panic!("saved spline");
    };
    spline.parameters.as_mut().expect("parameters").value = vec![0.0, 1.0];
    definition.order_table = Some(crate::feature::definitions::FeatureOrderTable {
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
    });
    scan.features.definitions.push(definition);
    scan.features.section_transforms.push(
        crate::placement::FeatureSectionTransform::new(
            40,
            Some(40),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("section transform"),
    );
    scan.features.rows.push(crate::feature::rows::FeatureRow {
        feature_id: 40,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("row body"),
        body_offset: 0,
        offset: 0,
    });
    scan.surfaces.rows.push(surface_row(
        20,
        40,
        crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
    ));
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
    for (id, z) in [(21, -1.0), (22, 1.0)] {
        scan.surfaces
            .rows
            .push(surface_row(id, 40, crate::surface::SurfaceKind::Plane));
        scan.planes.outlines.push(crate::surface::OutlinePlane {
            surface_id: id,
            origin: [0.0, 0.0, z],
            normal: cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                0.0, 0.0, 1.0,
            ))
            .expect("normal"),
            u_axis: cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                1.0, 0.0, 0.0,
            ))
            .expect("axis"),
            offset: 0,
        });
    }
    let count = crate::decode::with_service_context(|ctx| {
        super::transfer_feature_extrusion_surfaces(
            ctx,
            &scan,
            &mut CadIr::empty(),
            &mut AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("extrusion surface transfer");
    assert_eq!(count, 1);
}

#[test]
fn sweep_carriers_require_complete_envelopes_and_ordered_arcs() {
    use cadmpeg_ir::geometry::{
        analytic::{CylinderSurface, TorusSurface},
        SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    let circle_geometry = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        Point3::new(0., 0., 0.),
        Vector3::new(0., 0., 1.),
        Vector3::new(1., 0., 0.),
        3.,
    )
    .expect("circle");
    let circle = cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle_geometry),
    );
    let samples = [[3., 0., 0.], [0., 3., 0.], [-3., 0., 0.], [0., -3., 0.]];
    for endpoints in [[samples[0], samples[3]], [samples[3], samples[0]]] {
        let (_, range) =
            super::orient_sampled_circle(&circle, &samples, endpoints).expect("ordered major arc");
        assert!((range[1] - 3. * std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    }
    let mut out_of_order = samples;
    out_of_order.swap(1, 2);
    assert!(
        super::orient_sampled_circle(&circle, &out_of_order, [samples[0], samples[3]]).is_none()
    );
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
            3.,
        )
        .expect("cylinder"),
    ));
    let body = [
        0x18, 0xe4, 0x11, 0x2f, 0x10, 0x00, 0x48, 0x08, 0x00, 0x18, 0xe4, 0x2f, 0x08, 0x00, 0xe4,
        0x2f, 0x10, 0x00,
    ];
    crate::decode::with_service_context(|ctx| {
        assert!(super::envelope_matches(ctx, &body, &cylinder)?);
        assert!(super::circle_on_surface(&circle_geometry, &cylinder));
        let charts = vec![
            cadmpeg_ir::geometry::Surface {
                id: cadmpeg_ir::ids::SurfaceId::mint("creo:visibgeom:surface#7").expect("surface"),
                geometry: cylinder.clone(),
                source_object: None,
            },
            cadmpeg_ir::geometry::Surface {
                id: cadmpeg_ir::ids::SurfaceId::mint("creo:visibgeom:surface#8").expect("surface"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0., 0., 0.),
                        Vector3::new(0., 0., 1.),
                        Vector3::new(1., 0., 0.),
                    )
                    .expect("plane"),
                )),
                source_object: None,
            },
        ];
        let path = crate::curve::TwoChartPcurveSamples {
            curve_id: 9,
            faces: [7, 8],
            offset: 13,
            samples: vec![
                [[0., 0.], [3., 0.]],
                [[std::f64::consts::FRAC_PI_2, 0.], [0., 3.]],
                [[std::f64::consts::PI, 0.], [-3., 0.]],
            ],
        };
        let cylinder_carrier = crate::decode::analytic::carriers::surface_carrier(&cylinder)
            .expect("analytic cylinder");
        let endpoints = [[3., 0., 0.], [-3., 0., 0.]];
        let mut incident = [vec![cylinder_carrier], vec![cylinder_carrier]];
        assert!(super::endpoints_on_incident_carriers(endpoints, &incident));
        incident[0].push(crate::decode::analytic::equations::CarrierEquation::Plane(
            crate::decode::analytic::equations::PlaneEquation {
                origin: [1., 0., 0.],
                normal: [1., 0., 0.],
            },
        ));
        assert!(!super::endpoints_on_incident_carriers(endpoints, &incident));
        let source = crate::decode::source_carriers::SourceUnitCarriers::default();
        let unresolved = std::collections::BTreeSet::new();
        assert!(super::admit_angular_chart_pair(
            ctx,
            &path,
            &charts,
            &source,
            &unresolved,
            None
        )?);
        let empty = crate::container::scan_bytes_ok(crate::test_support::build_prt("angular", &[]));
        let mut binding_losses = Vec::new();
        assert!(!super::admit_angular_constraints(
            ctx,
            &empty,
            &path,
            &charts,
            &source,
            Some(&mut binding_losses)
        )?);
        assert_eq!(binding_losses.len(), 1);
        assert_eq!(
            binding_losses[0].code,
            crate::loss::CreoLossCode::AngularPcurvePairUnresolved.kind()
        );
        assert!(binding_losses[0].message.contains("Curve 9 at byte 13"));
        assert!(binding_losses[0].message.contains("endpoint binding"));
        let mut pair_losses = Vec::new();
        assert!(!super::admit_angular_chart_pair(
            ctx,
            &path,
            &charts[..1],
            &source,
            &unresolved,
            Some(&mut pair_losses)
        )?);
        assert_eq!(pair_losses.len(), 1);
        assert_eq!(
            pair_losses[0].code,
            crate::loss::CreoLossCode::AngularPcurvePairUnresolved.kind()
        );
        assert!(pair_losses[0].message.contains("Curve 9 at byte 13"));
        assert!(!super::admit_angular_chart_pair(
            ctx,
            &path,
            &charts,
            &source,
            &std::collections::BTreeSet::from([8]),
            None
        )?);
        let mut invalid = body;
        invalid[8] = 0x10;
        let mut losses = Vec::new();
        assert!(!super::sweep_envelope_replay_matches(
            ctx,
            &invalid,
            &cylinder,
            17,
            29,
            &mut losses
        )?);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::CreoLossCode::SweepEnvelopeReplayUnresolved.kind()
        );
        assert!(losses[0].message.contains("Surface 17 at byte 29"));
        let torus = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                7.,
                3.,
            )
            .expect("torus"),
        ));
        let meridian = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(7., 0., 0.),
            Vector3::new(0., 1., 0.),
            Vector3::new(1., 0., 0.),
            3.,
        )
        .expect("meridian");
        assert!(super::circle_on_surface(&meridian, &torus));
        assert!(!super::circle_on_surface(&circle_geometry, &torus));
        let torus_body = [
            0x18, 0xe4, 0x11, 0x12, 0x48, 0x24, 0, 0x18, 0xe4, 0x2f, 0x24, 0, 0xe4, 0x2f, 0x08, 0,
        ];
        assert!(super::envelope_matches(ctx, &torus_body, &torus)?);
        Ok::<_, cadmpeg_core::CodecError>(())
    })
    .expect("finite envelope evaluation");
}
#[test]
fn hole_circle_intervals_require_owned_paired_samples() {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt("circle", &[]));
    scan.features.rows.push(crate::feature::rows::FeatureRow {
        feature_id: 3,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Hole),
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("feature row"),
        body_offset: 0,
        offset: 0,
    });
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 9,
            type_byte: 0,
            feature_id: 3,
            directions: [1, 0xf6],
            faces: [7, 8].map(std::num::NonZeroU32::new),
            next_edges: [9, 9],
            offset: 11,
        });
    scan.planes
        .datum_cylinders
        .push(crate::datum::DatumCylinder {
            id: 7,
            feature_id: 3,
            reversed: false,
            offset_in_payload: 0,
            frame: crate::surface::PositionalCylinderFrame::new(
                [1., -2., 0.],
                [0., 0., 1.],
                [1., 0., 0.],
                4.,
                Some(4.),
            )
            .expect("bounded cylinder frame"),
        });
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 9,
            faces: [7, 8],
            offset: 13,
            samples: vec![
                [[0., 2.], [4., 0.]],
                [[std::f64::consts::FRAC_PI_2, 2.], [0., 4.]],
                [[std::f64::consts::PI, 2.], [-4., 0.]],
            ],
        });
    let axis = Vector3::new(0., 0., 1.);
    let reference = Vector3::new(1., 0., 0.);
    let surfaces = [
        Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("creo:actdatums:surface#7").expect("cylinder id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(Point3::new(1., -2., 0.), axis, reference, 4.)
                    .expect("cylinder"),
            )),
            source_object: None,
        },
        Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("creo:visibgeom:surface#8").expect("plane id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(Point3::new(1., -2., 2.), axis, reference)
                    .expect("cap plane"),
            )),
            source_object: None,
        },
    ];
    let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(Point3::new(1., -2., 2.), axis, reference, 4.).expect("circle"),
    ));
    let endpoints = [[5., -2., 2.], [-3., -2., 2.]];
    let source = crate::decode::source_carriers::SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| -> Result<(), cadmpeg_core::CodecError> {
        for points in [endpoints, [endpoints[1], endpoints[0]]] {
            let mut geometry = circle.clone();
            let super::SampledCircleRange::Admitted(range) = super::sampled_hole_circle_range(
                ctx,
                &scan,
                &mut geometry,
                (9, [7, 8]),
                &surfaces,
                points,
                &source,
            )?
            else {
                panic!("ordered half-circle interval")
            };
            assert_eq!(range[0], 0.);
            assert!((range[1] - std::f64::consts::PI).abs() < 1.0e-12);
            for (parameter, expected) in range.into_iter().zip(points) {
                let actual = cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter),
                )?
                .expect("finite circle endpoint")
                .get();
                assert!(([actual.x, actual.y, actual.z].into_iter().zip(expected))
                    .all(|(a, b)| (a - b).abs() < 1.0e-12));
            }
        }
        scan.curves.two_chart_pcurves[0].samples[1][1][1] = 5.;
        let mut geometry = circle.clone();
        let super::SampledCircleRange::Refused(loss) = super::sampled_hole_circle_range(
            ctx,
            &scan,
            &mut geometry,
            (9, [7, 8]),
            &surfaces,
            endpoints,
            &source,
        )?
        else {
            panic!("conflicting sample refusal")
        };
        assert_eq!(
            loss.code,
            crate::loss::CreoLossCode::HoleCircleIntervalUnresolved.kind()
        );
        assert!(loss.message.contains("Hole curve 9 at byte 13"));
        assert_eq!(geometry, circle);
        scan.features.rows[0].root_schema_class =
            Some(crate::feature::schema::SchemaClass::Protrusion);
        assert!(matches!(
            super::sampled_hole_circle_range(
                ctx,
                &scan,
                &mut geometry,
                (9, [7, 8]),
                &surfaces,
                endpoints,
                &source,
            )?,
            super::SampledCircleRange::Unrelated
        ));
        let frame = scan.planes.datum_cylinders[0].frame;
        let shifted_pi = f64::from_bits(std::f64::consts::PI.to_bits() + 2);
        let mut generator = super::HoleGeneratorProof {
            curve_id: 9,
            offset: 13,
            frames: [frame; 2],
            bounds: [
                [[0., std::f64::consts::PI], [0., 4.]],
                [[std::f64::consts::PI, std::f64::consts::TAU], [0., 4.]],
            ],
            paths: [[[std::f64::consts::PI, 0.], [shifted_pi, 4.]]; 2],
        };
        let points = [[-3., -2., 0.], [-3., -2., 4.]];
        let line = generator
            .geometry(points)
            .expect("shared boundary generator");
        assert!(matches!(
            line,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ));
        for (parameter, expected) in [0., 4.].into_iter().zip(points) {
            let actual = cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, &line, parameter),
            )?
            .expect("finite generator point")
            .get();
            assert!([actual.x, actual.y, actual.z]
                .into_iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1.0e-12));
        }
        generator.bounds[1][0] = [0., std::f64::consts::TAU];
        let loss = generator
            .geometry(points)
            .expect_err("full cylinder domain refusal");
        assert_eq!(
            loss.code,
            crate::loss::CreoLossCode::HoleGeneratorUnresolved.kind()
        );
        assert!(loss.message.contains("Hole curve 9 at byte 13"));
        generator.bounds[1][0] = [std::f64::consts::PI, std::f64::consts::TAU];
        generator.paths[1][1][0] += std::f64::consts::TAU;
        assert!(generator.geometry(points).is_err());
        Ok(())
    })
    .expect("sampled hole interval proof");
}

/// A protrusion edge, curve 9, between a cylinder (face 7) and a plane
/// (face 8) that share one circle, with the paired chart samples given.
fn sampled_circle_fixture(
    samples: Vec<[[f64; 2]; 2]>,
) -> (crate::container::ContainerScan<'static>, CadIr) {
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt("sampled", &[]));
    scan.features.rows.push(crate::feature::rows::FeatureRow {
        feature_id: 3,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("feature row"),
        body_offset: 0,
        offset: 0,
    });
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 9,
            type_byte: 0,
            feature_id: 3,
            directions: [0x01, 0xf6],
            faces: [7, 8].map(std::num::NonZeroU32::new),
            next_edges: [9, 9],
            offset: 11,
        });
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 9,
            faces: [7, 8],
            offset: 13,
            samples,
        });
    scan.curves.angular_two_chart_curve_ids.insert(9);
    let side = |side| crate::topology::HalfEdgeId { curve_id: 9, side };
    scan.topology.half_edges = vec![
        crate::topology::HalfEdge {
            id: side(crate::topology::Side::Zero),
            face_id: std::num::NonZeroU32::new(7),
            next: None,
        },
        crate::topology::HalfEdge {
            id: side(crate::topology::Side::One),
            face_id: std::num::NonZeroU32::new(8),
            next: None,
        },
    ];
    scan.topology.vertices = [
        (1, crate::topology::Side::Zero),
        (2, crate::topology::Side::One),
    ]
    .into_iter()
    .map(|(id, half_edge)| {
        crate::topology::TopologicalVertex::new_for_test(id, vec![side(half_edge)])
            .expect("vertex fixture")
    })
    .collect();
    scan.topology.half_edge_vertex_incidence = [
        (1, 2, crate::topology::Side::Zero),
        (2, 1, crate::topology::Side::One),
    ]
    .into_iter()
    .map(
        |(start, end, half_edge)| crate::topology::HalfEdgeVertexIncidence {
            half_edge: side(half_edge),
            start_vertex_id: std::num::NonZeroU32::new(start).expect("vertex id"),
            end_vertex_id: std::num::NonZeroU32::new(end),
        },
    )
    .collect();
    let mut ir = CadIr::empty();
    ir.geometry.surfaces = vec![
        Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("creo:visibgeom:surface#7").expect("surface"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0., 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                    3.,
                )
                .expect("cylinder"),
            )),
            source_object: None,
        },
        Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("creo:visibgeom:surface#8").expect("surface"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0., 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                )
                .expect("plane"),
            )),
            source_object: None,
        },
    ];
    (scan, ir)
}

/// The sample at angle `theta` on the radius-3 circle, one chart point on the
/// cylinder and one on the plane.
fn circle_sample(theta: f64) -> [[f64; 2]; 2] {
    [[theta, 0.], [3. * theta.cos(), 3. * theta.sin()]]
}

fn run_sampled_circles(
    scan: &crate::container::ContainerScan<'_>,
    ir: &mut CadIr,
) -> (usize, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut losses = Vec::new();
    let mut source = crate::decode::source_carriers::SourceUnitCarriers::default();
    let transferred = crate::decode::with_service_context(|ctx| {
        super::transfer_sampled_sweep_circles(
            ctx,
            scan,
            ir,
            &mut AnnotationBuilder::new(),
            &mut losses,
            &mut source,
        )
    })
    .expect("sampled sweep circles");
    (transferred, losses)
}

fn charged_messages(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    code: crate::loss::CreoLossCode,
) -> Vec<&str> {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn complete_paired_sweep_charts_transfer_one_circle_and_charge_the_summary() {
    let pi = std::f64::consts::PI;
    let (scan, mut ir) =
        sampled_circle_fixture([0., pi / 2., pi].into_iter().map(circle_sample).collect());
    let (transferred, losses) = run_sampled_circles(&scan, &mut ir);
    assert_eq!(transferred, 1);
    assert_eq!(ir.geometry.curves.len(), 1);
    assert_eq!(ir.geometry.curves[0].id.as_str(), "creo:visibgeom:curve#9");
    let summary = charged_messages(
        &losses,
        crate::loss::CreoLossCode::CarrierSampledSweepCircles,
    );
    assert_eq!(summary.len(), 1);
    assert!(summary[0].contains("Transferred 1 circular boundaries"));
}

#[test]
fn repeated_sweep_sample_paths_leave_the_circle_native() {
    let pi = std::f64::consts::PI;
    let (mut scan, mut ir) =
        sampled_circle_fixture([0., pi / 2., pi].into_iter().map(circle_sample).collect());
    let repeated = scan.curves.two_chart_pcurves[0].clone();
    scan.curves.two_chart_pcurves.push(repeated);
    let (transferred, losses) = run_sampled_circles(&scan, &mut ir);
    assert_eq!(transferred, 0);
    assert!(ir.geometry.curves.is_empty());
    assert!(charged_messages(
        &losses,
        crate::loss::CreoLossCode::CarrierSampledSweepCircles
    )
    .is_empty());
    let refused = charged_messages(
        &losses,
        crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved,
    );
    assert!(!refused.is_empty());
    assert!(refused
        .iter()
        .all(|message| message.contains("multiple complete sweep sample paths")));
}

#[test]
fn unordered_sweep_samples_leave_the_circle_native() {
    let pi = std::f64::consts::PI;
    let (scan, mut ir) = sampled_circle_fixture(
        [0., pi / 2., pi / 4., pi]
            .into_iter()
            .map(circle_sample)
            .collect(),
    );
    let (transferred, losses) = run_sampled_circles(&scan, &mut ir);
    assert_eq!(transferred, 0);
    assert!(ir.geometry.curves.is_empty());
    assert!(charged_messages(
        &losses,
        crate::loss::CreoLossCode::CarrierSampledSweepCircles
    )
    .is_empty());
    let refused = charged_messages(
        &losses,
        crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved,
    );
    assert_eq!(refused.len(), 1);
    assert!(refused[0].contains("no unique circular sweep construction"));
}

const CYLINDER_ENVELOPE_BODY: [u8; 18] = [
    0x18, 0xe4, 0x11, 0x2f, 0x10, 0x00, 0x48, 0x08, 0x00, 0x18, 0xe4, 0x2f, 0x08, 0x00, 0xe4, 0x2f,
    0x10, 0x00,
];

/// A new-layout part whose protrusion feature 3 states cylinder rows at the
/// given offsets from its section start, one cylinder prototype record at
/// each of `prototypes`, and an envelope body for the last row.
fn envelope_replay_scan(
    rows: &[(u32, usize)],
    prototypes: &[usize],
) -> crate::container::ContainerScan<'static> {
    let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "envelope",
        &[("ND:0:VisibGeom:0", vec![0; 64])],
    ));
    let base = scan.framing.sections.first().expect("one section").offset();
    scan.framing.data = Vec::new().into();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.features.rows.push(crate::feature::rows::FeatureRow {
        feature_id: 3,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("feature row"),
        body_offset: 0,
        offset: 0,
    });
    scan.surfaces.rows = rows
        .iter()
        .map(|(id, offset)| crate::surface::SurfaceRow {
            id: *id,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 3,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: base + offset,
        })
        .collect();
    scan.surfaces.prototype_records = prototypes
        .iter()
        .map(|offset| crate::surface::SurfacePrototypeRecord {
            family: crate::surface::SurfacePrototypeFamily::Cylinder,
            parameters: Vec::new(),
            offset: base + offset,
        })
        .collect();
    let (last, last_offset) = rows.last().expect("a replay row");
    scan.surfaces
        .parameters
        .push(crate::surface::SurfaceParameterRecord {
            surface_id: *last,
            body: CYLINDER_ENVELOPE_BODY.to_vec(),
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Cylinder,
            ),
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
            offset: base + last_offset,
            body_offset: base + last_offset,
        });
    scan
}

fn first_instance_cylinder(id: u32) -> cadmpeg_ir::geometry::Surface {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint(format!("creo:visibgeom:surface#{id}"))
            .expect("surface"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                3.,
            )
            .expect("cylinder"),
        )),
        source_object: None,
    }
}

fn run_envelope_replays(
    scan: &crate::container::ContainerScan<'_>,
    ir: &mut CadIr,
) -> (usize, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut losses = Vec::new();
    let mut source = crate::decode::source_carriers::SourceUnitCarriers::default();
    let transferred = crate::decode::with_service_context(|ctx| {
        super::transfer_envelope_replay_surfaces(
            ctx,
            scan,
            ir,
            &mut AnnotationBuilder::new(),
            &mut losses,
            &mut source,
        )
    })
    .expect("envelope replay surfaces");
    (transferred, losses)
}

#[test]
fn a_matching_angular_envelope_replays_the_first_instance_carrier_and_charges_the_summary() {
    let scan = envelope_replay_scan(&[(7, 10), (8, 30)], &[20]);
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(first_instance_cylinder(7));
    let (transferred, losses) = run_envelope_replays(&scan, &mut ir);
    assert_eq!(transferred, 1);
    assert_eq!(ir.geometry.surfaces.len(), 2);
    assert_eq!(
        ir.geometry.surfaces[1].id.as_str(),
        "creo:visibgeom:surface#8"
    );
    assert_eq!(
        ir.geometry.surfaces[1].geometry,
        ir.geometry.surfaces[0].geometry
    );
    let summary = charged_messages(
        &losses,
        crate::loss::CreoLossCode::CarrierSweepEnvelopeReplays,
    );
    assert_eq!(summary.len(), 1);
    assert!(summary[0].contains("Transferred 1 analytic surfaces"));
}

#[test]
fn an_envelope_replay_without_a_resolved_first_instance_stays_native() {
    let scan = envelope_replay_scan(&[(7, 10), (8, 30)], &[20]);
    let mut ir = CadIr::empty();
    let (transferred, losses) = run_envelope_replays(&scan, &mut ir);
    assert_eq!(transferred, 0);
    assert!(ir.geometry.surfaces.is_empty());
    assert!(charged_messages(
        &losses,
        crate::loss::CreoLossCode::CarrierSweepEnvelopeReplays
    )
    .is_empty());
    let refused = charged_messages(
        &losses,
        crate::loss::CreoLossCode::SweepEnvelopeReplayUnresolved,
    );
    assert_eq!(refused.len(), 1);
    assert!(refused[0].contains("no resolved first-instance carrier for surface 7"));
}

#[test]
fn an_envelope_replay_with_two_qualifying_prototypes_stays_native() {
    let scan = envelope_replay_scan(&[(6, 5), (7, 10), (8, 30)], &[8, 20]);
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([first_instance_cylinder(6), first_instance_cylinder(7)]);
    let (transferred, losses) = run_envelope_replays(&scan, &mut ir);
    assert_eq!(transferred, 0);
    assert_eq!(ir.geometry.surfaces.len(), 2);
    assert!(charged_messages(
        &losses,
        crate::loss::CreoLossCode::CarrierSweepEnvelopeReplays
    )
    .is_empty());
    let refused = charged_messages(
        &losses,
        crate::loss::CreoLossCode::SweepEnvelopeReplayUnresolved,
    );
    assert_eq!(refused.len(), 1);
    assert!(refused[0].contains("has 2 qualifying first-instance prototypes"));
}
