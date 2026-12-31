// SPDX-License-Identifier: Apache-2.0

use super::{transfer_saved_spline_curves, ModelSurfaceIndex};
use crate::test_support::cylinder_geometry;
use crate::test_support::feature_entity_table;
use crate::test_support::model_surface;
use crate::test_support::plane_geometry;
use crate::test_support::positional_cylinder_frame;
use crate::test_support::surface_row;
use crate::test_support::table_entry;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::losses::charged_kind;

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
        section_3d: Some(crate::test_support::blank_section()),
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
    use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};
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
    definition.order_table = Some(crate::test_support::order_table(vec![
        crate::feature::definitions::FeatureOrderRow {
            external_id: 7,
            internal_id: 1,
            bitmask: 0,
            offset: 0,
        },
    ]));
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
        crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
        40,
        0,
    ));
    scan.features.entity_tables.push(
        feature_entity_table(40, 29, vec![table_entry(20, 200, Some(7))]).with_surface_ids([20]),
    );
    for (id, z) in [(21, -1.0), (22, 1.0)] {
        scan.surfaces
            .rows
            .push(surface_row(id, crate::surface::SurfaceKind::Plane, 40, 0));
        scan.planes.outlines.push(crate::surface::OutlinePlane {
            surface_id: id,
            origin: [0.0, 0.0, z],
            normal: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                0.0, 0.0, 1.0,
            ))
            .expect("normal"),
            u_axis: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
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
fn different_ends_at_one_angle_bound_no_arc() {
    use cadmpeg_ir::math::{Point3, Vector3};
    let circle = cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                3.,
            )
            .expect("circle"),
        ),
    );
    let around = |last: [f64; 3]| {
        let samples = [
            [3., 0., 0.],
            [0., 3., 0.],
            [-3., 0., 0.],
            [0., -3., 0.],
            last,
        ];
        super::orient_sampled_circle(&circle, &samples, [samples[0], last])
    };
    assert!(around([3. + 1.0e-7, 0., 0.]).is_none());
    let (_, range) = around([3., 0., 0.]).expect("a whole turn");
    assert_eq!(range, [0., std::f64::consts::TAU]);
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
            cadmpeg_ir::geometry::Surface::new(
                mint::<cadmpeg_ir::ids::SurfaceId>("creo:visibgeom:surface#7"),
                cylinder.clone(),
            ),
            model_surface(8, plane_geometry([0., 0., 0.], [0., 0., 1.], [1., 0., 0.])),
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
            crate::plane::PlaneEquation {
                origin: [1., 0., 0.],
                normal: [1., 0., 0.],
            },
        ));
        assert!(!super::endpoints_on_incident_carriers(endpoints, &incident));
        let source = crate::decode::source_carriers::SourceUnitCarriers::default();
        let index = ModelSurfaceIndex::new(&charts);
        let unresolved = std::collections::BTreeSet::new();
        assert!(super::paired_points(ctx, &path, &index, &source)?.is_some());
        let empty = crate::container::scan_bytes_ok(crate::test_support::build_prt("angular", &[]));
        let mut binding_losses = Vec::new();
        assert!(!super::admit_angular_constraints(
            ctx,
            &empty,
            &path,
            &index,
            &unresolved,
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
        assert!(!super::admit_angular_constraints(
            ctx,
            &empty,
            &path,
            &ModelSurfaceIndex::new(&charts[..1]),
            &unresolved,
            &source,
            Some(&mut pair_losses)
        )?);
        assert_eq!(pair_losses.len(), 1);
        assert_eq!(
            pair_losses[0].code,
            crate::loss::CreoLossCode::AngularPcurvePairUnresolved.kind()
        );
        assert!(pair_losses[0].message.contains("Curve 9 at byte 13"));
        assert!(pair_losses[0].message.contains("agreeing pair"));
        let mut with_unresolved = empty;
        with_unresolved
            .planes
            .outlines
            .push(crate::surface::OutlinePlane {
                surface_id: 8,
                origin: [0.0, 0.0, 0.0],
                normal: cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(0.0, 0.0, 1.0))
                    .expect("normal"),
                u_axis: cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(1.0, 0.0, 0.0))
                    .expect("u axis"),
                offset: 0,
            });
        let mut unresolved_losses = Vec::new();
        assert!(!super::admit_angular_constraints(
            ctx,
            &with_unresolved,
            &path,
            &index,
            &std::collections::BTreeSet::from([8]),
            &source,
            Some(&mut unresolved_losses)
        )?);
        assert_eq!(unresolved_losses.len(), 1);
        assert!(unresolved_losses[0].message.contains("agreeing pair"));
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
            frame: positional_cylinder_frame(
                [1., -2., 0.],
                [0., 0., 1.],
                [1., 0., 0.],
                4.,
                Some(4.),
            ),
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
        Surface::new(
            mint::<cadmpeg_ir::ids::SurfaceId>("creo:actdatums:surface#7"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(Point3::new(1., -2., 0.), axis, reference, 4.)
                    .expect("cylinder"),
            )),
        ),
        Surface::new(
            mint::<cadmpeg_ir::ids::SurfaceId>("creo:visibgeom:surface#8"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(Point3::new(1., -2., 2.), axis, reference)
                    .expect("cap plane"),
            )),
        ),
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
                (&[&scan.curves.two_chart_pcurves[0]], [7, 8]),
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
            (&[&scan.curves.two_chart_pcurves[0]], [7, 8]),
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
                (&[&scan.curves.two_chart_pcurves[0]], [7, 8]),
                &surfaces,
                endpoints,
                &source,
            )?,
            super::SampledCircleRange::Unrelated
        ));
        let frame = scan.planes.datum_cylinders[0].frame;
        let shifted_pi = f64::from_bits(std::f64::consts::PI.to_bits() + 2);
        let mut patches = [
            [0., std::f64::consts::PI],
            [std::f64::consts::PI, std::f64::consts::TAU],
        ]
        .map(|angular| super::CylinderPatch {
            frame,
            bounds: [angular, [0., 4.]],
        });
        let mut paths = [[[std::f64::consts::PI, 0.], [shifted_pi, 4.]]; 2];
        let points = [[-3., -2., 0.], [-3., -2., 4.]];
        let line = super::hole_generator((9, 13), &patches, paths, points)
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
        patches[1].bounds[0] = [0., std::f64::consts::TAU];
        let loss = super::hole_generator((9, 13), &patches, paths, points)
            .expect_err("full cylinder domain refusal");
        assert_eq!(
            loss.code,
            crate::loss::CreoLossCode::HoleGeneratorUnresolved.kind()
        );
        assert!(loss.message.contains("Hole curve 9 at byte 13"));
        patches[1].bounds[0] = [std::f64::consts::PI, std::f64::consts::TAU];
        paths[1][1][0] += std::f64::consts::TAU;
        assert!(super::hole_generator((9, 13), &patches, paths, points).is_err());
        Ok(())
    })
    .expect("sampled hole interval proof");
}

fn sampled_circle_fixture(
    samples: Vec<[[f64; 2]; 2]>,
) -> (crate::container::ContainerScan<'static>, CadIr) {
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
        model_surface(
            7,
            cylinder_geometry([0., 0., 0.], [0., 0., 1.], [1., 0., 0.], 3.),
        ),
        model_surface(8, plane_geometry([0., 0., 0.], [0., 0., 1.], [1., 0., 0.])),
    ];
    (scan, ir)
}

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
    charged_kind(losses, &code.kind())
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
        .map(|(id, offset)| {
            surface_row(*id, crate::surface::SurfaceKind::Cylinder, 3, base + offset)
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

fn first_instance_cylinder_geometry() -> cadmpeg_ir::geometry::SolvedSurfaceGeometry {
    cylinder_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 3.0)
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
    ir.geometry
        .surfaces
        .push(model_surface(7, first_instance_cylinder_geometry()));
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
    ir.geometry.surfaces.extend([
        model_surface(6, first_instance_cylinder_geometry()),
        model_surface(7, first_instance_cylinder_geometry()),
    ]);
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

#[test]
fn hole_cone_circle_interval_admits_matching_same_feature_circle_and_refuses_mismatch() {
    use cadmpeg_ir::geometry::{analytic::ConeSurface, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("apex cone"),
    ));
    let plane = SurfaceGeometry::Solved(plane_geometry(
        [0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let circle = cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                3.0,
            )
            .expect("circle on cone at z=3"),
        ),
    );
    let surfaces = vec![
        cadmpeg_ir::geometry::Surface::new(
            mint::<cadmpeg_ir::ids::SurfaceId>("creo:visibgeom:surface#11"),
            cone,
        ),
        cadmpeg_ir::geometry::Surface::new(
            mint::<cadmpeg_ir::ids::SurfaceId>("creo:visibgeom:surface#12"),
            plane,
        ),
    ];
    let make_scan = |class, samples: Vec<[[f64; 2]; 2]>| {
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.rows.push(crate::feature::rows::FeatureRow {
            feature_id: 50,
            root_schema_class: Some(class),
            stream_offset: 0,
            body: vec![0; 2].try_into().expect("row body"),
            body_offset: 0,
            offset: 0,
        });
        scan.surfaces
            .rows
            .push(surface_row(11, crate::surface::SurfaceKind::Cone, 50, 0));
        scan.surfaces
            .rows
            .push(surface_row(12, crate::surface::SurfaceKind::Plane, 50, 0));
        scan.curves
            .topology_rows
            .push(crate::curve::CurveTopologyRow {
                id: 19,
                type_byte: 0,
                feature_id: 50,
                directions: [0x01, 0xf6],
                faces: [std::num::NonZeroU32::new(11), std::num::NonZeroU32::new(12)],
                next_edges: [19, 19],
                offset: 0,
            });
        scan.curves
            .two_chart_pcurves
            .push(crate::curve::TwoChartPcurveSamples {
                curve_id: 19,
                faces: [11, 12],
                samples,
                offset: 0,
            });
        scan
    };
    let good_samples = vec![
        [[0.0, 3.0], [3.0, 0.0]],
        [[std::f64::consts::FRAC_PI_2, 3.0], [0.0, 3.0]],
        [[std::f64::consts::PI, 3.0], [-3.0, 0.0]],
    ];
    let hole_scan = make_scan(
        crate::feature::schema::SchemaClass::Hole,
        good_samples.clone(),
    );
    let endpoints = [[3.0, 0.0, 3.0], [-3.0, 0.0, 3.0]];
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| {
        let mut admitted_circle = circle.clone();
        let admitted = super::sampled_hole_circle_range(
            ctx,
            &hole_scan,
            &mut admitted_circle,
            (&[&hole_scan.curves.two_chart_pcurves[0]], [11, 12]),
            &surfaces,
            endpoints,
            &carriers,
        )?;
        match admitted {
            super::SampledCircleRange::Admitted(range) => {
                assert!((range[0] - 0.0).abs() < 1.0e-12);
                assert!((range[1] - std::f64::consts::PI).abs() < 1.0e-12);
            }
            _ => panic!("expected matching hole cone circle interval to be admitted"),
        }

        let mut mismatched = good_samples.clone();
        mismatched[1][1] = [0.0, 4.0];
        let bad_scan = make_scan(crate::feature::schema::SchemaClass::Hole, mismatched);
        let mut bad_circle = circle.clone();
        let refused = super::sampled_hole_circle_range(
            ctx,
            &bad_scan,
            &mut bad_circle,
            (&[&bad_scan.curves.two_chart_pcurves[0]], [11, 12]),
            &surfaces,
            endpoints,
            &carriers,
        )?;
        assert!(matches!(refused, super::SampledCircleRange::Refused(_)));

        let protrusion_scan = make_scan(
            crate::feature::schema::SchemaClass::Protrusion,
            good_samples,
        );
        let mut unrelated_circle = circle.clone();
        let unrelated = super::sampled_hole_circle_range(
            ctx,
            &protrusion_scan,
            &mut unrelated_circle,
            (&[&protrusion_scan.curves.two_chart_pcurves[0]], [11, 12]),
            &surfaces,
            endpoints,
            &carriers,
        )?;
        assert!(matches!(unrelated, super::SampledCircleRange::Unrelated));
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .expect("hole cone circle range evaluation");
}

#[test]
fn duplicate_and_ambiguous_saved_entities_do_not_emit_extrusion_surface_conflicts() {
    use crate::feature::definitions::{
        FeatureOrderRow, FeatureSavedEntity, FeatureSavedLine, FeatureSavedSection,
    };
    use crate::surface::SurfaceKind;

    let make_scan = |entity_ids: [u32; 2], duplicate_segment_ext: bool| {
        let mut scan = crate::test_support::empty_container_scan();
        let mut definition = saved_spline_definition();
        definition.order_table = Some(crate::test_support::order_table(vec![FeatureOrderRow {
            external_id: 7,
            internal_id: 1,
            bitmask: 0,
            offset: 0,
        }]));
        definition.saved_section = Some(FeatureSavedSection {
            entities: vec![
                FeatureSavedEntity::Line(FeatureSavedLine {
                    entity_id: entity_ids[0],
                    references: Vec::new(),
                    attributes: Vec::new(),
                    endpoints: [
                        [Some(0.0), Some(0.0), Some(0.0)],
                        [Some(4.0), Some(0.0), Some(0.0)],
                    ],
                    body: Vec::new(),
                    offset: 10,
                }),
                FeatureSavedEntity::Line(FeatureSavedLine {
                    entity_id: entity_ids[1],
                    references: Vec::new(),
                    attributes: Vec::new(),
                    endpoints: [
                        [Some(0.0), Some(0.0), Some(0.0)],
                        [Some(2.0), Some(3.0), Some(0.0)],
                    ],
                    body: Vec::new(),
                    offset: 20,
                }),
            ],
            offset: 0,
        });
        if duplicate_segment_ext {
            definition.segments = Some(crate::test_support::segment_table(vec![
                crate::feature::definitions::FeatureSegment {
                    construction: false,
                    kind: crate::feature::definitions::FeatureSegmentKind::Line([10, 11]),
                    directions: [None; 3],
                    center_id: None,
                    arc_orientation: None,
                    vertical_horizontal: None,
                    radius_ref: None,
                    radius2_ref: None,
                    external_id: 7,
                    body: Vec::new(),
                    offset: 1,
                },
                crate::feature::definitions::FeatureSegment {
                    construction: false,
                    kind: crate::feature::definitions::FeatureSegmentKind::Line([12, 13]),
                    directions: [None; 3],
                    center_id: None,
                    arc_orientation: None,
                    vertical_horizontal: None,
                    radius_ref: None,
                    radius2_ref: None,
                    external_id: 7,
                    body: Vec::new(),
                    offset: 2,
                },
            ]));
        }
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
        scan.surfaces
            .rows
            .push(surface_row(20, SurfaceKind::Plane, 40, 0));
        scan.features.entity_tables.push(
            feature_entity_table(40, 29, vec![table_entry(20, 200, Some(7))])
                .with_surface_ids([20]),
        );
        for (id, z) in [(21, -1.0), (22, 1.0)] {
            scan.surfaces
                .rows
                .push(surface_row(id, SurfaceKind::Plane, 40, 0));
            scan.planes.outlines.push(crate::surface::OutlinePlane {
                surface_id: id,
                origin: [0.0, 0.0, z],
                normal: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                    0.0, 0.0, 1.0,
                ))
                .expect("normal"),
                u_axis: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                    1.0, 0.0, 0.0,
                ))
                .expect("axis"),
                offset: 0,
            });
        }
        scan
    };

    let run = |scan: &crate::container::ContainerScan<'_>| {
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let count = crate::decode::with_service_context(|ctx| {
            super::transfer_feature_extrusion_surfaces(
                ctx,
                scan,
                &mut ir,
                &mut AnnotationBuilder::new(),
                &mut losses,
                &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
            )
        })
        .expect("extrusion surface transfer");
        (count, losses)
    };

    // Unique saved internal_id maps cleanly to the generated plane surface.
    let (unique_count, unique_losses) = run(&make_scan([1, 2], false));
    assert_eq!(unique_count, 1);
    assert!(unique_losses.is_empty());

    // Duplicate saved internal_id must not map either row onto the generated surface.
    let (dup_count, dup_losses) = run(&make_scan([1, 1], false));
    assert_eq!(dup_count, 0);
    assert!(dup_losses.is_empty());

    // Ambiguous segment external_id must also refuse the saved-section join.
    let (amb_count, amb_losses) = run(&make_scan([1, 2], true));
    assert_eq!(amb_count, 0);
    assert!(amb_losses.is_empty());
}

#[test]
fn transfer_saved_spline_curves_keeps_repeated_entity_and_definition_ids() {
    let make_spline = |entity_id: u32, y: f64, offset: usize| {
        crate::feature::definitions::FeatureSavedEntity::Spline(
            crate::feature::definitions::FeatureSavedSpline {
                entity_id: Some(entity_id),
                declared_point_count: Some(2),
                interpolation_points: vec![[0.0, y, 0.0], [1.0, y, 0.0]],
                interpolation_points_body: Vec::new(),
                endpoint_tangents: Some(crate::feature::definitions::DecodedField {
                    value: [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
                    body: Vec::new(),
                }),
                parameters: Some(crate::feature::definitions::DecodedField {
                    value: vec![0.0, 1.0],
                    body: Vec::new(),
                }),
                offset,
            },
        )
    };
    let mut scan = crate::test_support::empty_container_scan();
    let mut def1 = crate::test_support::axis_line_section_definition();
    def1.offset = 10;
    def1.saved_section = Some(crate::feature::definitions::FeatureSavedSection {
        entities: vec![make_spline(7, 1.0, 20), make_spline(7, 2.0, 40)],
        offset: 15,
    });
    scan.features.definitions.push(def1);
    let transform = crate::placement::FeatureSectionTransform::new(
        scan.features.definitions[0].identity.id(),
        Some(40),
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        scan.features.definitions[0]
            .section_3d
            .as_ref()
            .expect("section_3d")
            .offset,
    )
    .expect("transform");
    scan.features.section_transforms.push(transform);

    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let count = crate::decode::with_service_context(|ctx| {
        super::transfer_saved_spline_curves(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer saved splines");
    assert_eq!(
        count, 2,
        "expected both repeated-id splines to transfer, losses={losses:?}"
    );
}

#[test]
fn revolved_section_surface_scales_on_axis_threshold_at_large_coordinates() {
    use crate::decode::operation::RevolutionAxis;
    use crate::decode::section::SectionGeometry;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};

    let axis = RevolutionAxis {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("origin"),
        direction: NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("direction"),
    };
    let transform = crate::placement::FeatureSectionTransform::new(
        1,
        Some(1),
        [0.0, 1.0e-7, 1.0e8],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        0,
    )
    .expect("transform");
    let line = SectionGeometry::line(Point2::new(1.0e-7, 0.0), Point2::new(100.0, 100.0))
        .expect("cone generator");
    let surface = super::revolved_section_surface(&transform, &line, &axis);
    assert!(
        matches!(
            surface,
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)))
        ),
        "expected cone at large z with tiny axis roundoff, got {surface:?}"
    );
}

#[test]
fn invalid_linear_extrusion_saved_spline_emits_one_loss_across_both_passes() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut definition = saved_spline_definition();
    definition.order_table = Some(crate::test_support::order_table(vec![
        crate::feature::definitions::FeatureOrderRow {
            external_id: 7,
            internal_id: 1,
            bitmask: 0,
            offset: 0,
        },
    ]));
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
        crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
        40,
        0,
    ));
    scan.features.entity_tables.push(
        feature_entity_table(40, 29, vec![table_entry(20, 200, Some(7))]).with_surface_ids([20]),
    );
    for (id, z) in [(21, -1.0), (22, 1.0)] {
        scan.surfaces
            .rows
            .push(surface_row(id, crate::surface::SurfaceKind::Plane, 40, 0));
        scan.planes.outlines.push(crate::surface::OutlinePlane {
            surface_id: id,
            origin: [0.0, 0.0, z],
            normal: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                0.0, 0.0, 1.0,
            ))
            .expect("normal"),
            u_axis: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                1.0, 0.0, 0.0,
            ))
            .expect("axis"),
            offset: 0,
        });
    }
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut losses = Vec::new();
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| {
        transfer_saved_spline_curves(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut losses,
            &mut carriers,
        )?;
        crate::decode::sketch_transfer::transfer::transfer_sketches(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut losses,
            &mut carriers,
        )?;
        super::transfer_feature_extrusion_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut losses,
            &mut carriers,
        )
    })
    .expect("all three passes");
    let spline_losses =
        charged_messages(&losses, crate::loss::CreoLossCode::SectionSplineUnresolved);
    assert_eq!(spline_losses.len(), 1, "{spline_losses:?}");
}

#[test]
fn existing_extrusion_surface_does_not_leave_orphan_directrix_curve() {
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
    definition.order_table = Some(crate::test_support::order_table(vec![
        crate::feature::definitions::FeatureOrderRow {
            external_id: 7,
            internal_id: 1,
            bitmask: 0,
            offset: 0,
        },
    ]));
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
        crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
        40,
        0,
    ));
    scan.features.entity_tables.push(
        feature_entity_table(40, 29, vec![table_entry(20, 200, Some(7))]).with_surface_ids([20]),
    );
    for (id, z) in [(21, -1.0), (22, 1.0)] {
        scan.surfaces
            .rows
            .push(surface_row(id, crate::surface::SurfaceKind::Plane, 40, 0));
        scan.planes.outlines.push(crate::surface::OutlinePlane {
            surface_id: id,
            origin: [0.0, 0.0, z],
            normal: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                0.0, 0.0, 1.0,
            ))
            .expect("normal"),
            u_axis: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                1.0, 0.0, 0.0,
            ))
            .expect("axis"),
            offset: 0,
        });
    }
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        20,
        plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ));
    let count = crate::decode::with_service_context(|ctx| {
        super::transfer_feature_extrusion_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("extrusion surface transfer");
    assert_eq!(count, 0);
    assert!(
        ir.geometry.curves.is_empty(),
        "orphan directrix curve emitted: {:?}",
        ir.geometry.curves
    );
}

#[test]
fn sampled_sweep_circle_loss_can_be_withdrawn_by_curve_id() {
    let pi = std::f64::consts::PI;
    let (scan, mut ir) = sampled_circle_fixture(
        [0., pi / 2., pi / 4., pi]
            .into_iter()
            .map(circle_sample)
            .collect(),
    );
    let (_, mut losses) = run_sampled_circles(&scan, &mut ir);
    assert!(!charged_messages(
        &losses,
        crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved,
    )
    .is_empty());
    cadmpeg_ir::report::loss::withdraw(
        &mut losses,
        &crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind(),
        9,
    );
    assert!(
        charged_messages(
            &losses,
            crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved,
        )
        .is_empty(),
        "loss for curve 9 was not withdrawn: {losses:?}"
    );
}
