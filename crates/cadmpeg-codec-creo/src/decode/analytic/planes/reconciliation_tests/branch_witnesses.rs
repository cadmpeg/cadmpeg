// SPDX-License-Identifier: Apache-2.0

use crate::decode::analytic::equations::CylinderEquation;
use crate::decode::analytic::planes::{
    fc05_cylinder_model_witness, fc05_cylinder_resolved_plane_witness, plane_candidates,
    select_stored_frame_branches, select_stored_frame_carrier_pcurve_branches,
    stored_parameter_normal_candidates, unique_round_edge_origin_candidate,
};
use crate::plane::PlaneEquation;
use crate::plane::{PlaneCandidate, PlaneChart};
use crate::surface::{LocalSystemClassification, PlaneLocalSystem};
use crate::test_support::positional_cylinder_frame;
use crate::test_support::{model_surface, plane_geometry};

fn fc05_witness_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([
        crate::surface::SurfaceRow {
            id: 1,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 4,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code01,
            next_surface: 0,
            offset: 1,
        },
        crate::surface::SurfaceRow {
            id: 2,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 4,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code01,
            next_surface: 0,
            offset: 2,
        },
    ]);
    scan.curves.fc05_circles.push(crate::curve::Fc05Circle {
        curve_id: 7,
        center_row_frame: [0.0, 0.0],
        radius_mm: 1.0,
        sample_direction_row_frame: cadmpeg_ir::scalar::HypotDirection2::normalized_with_length([
            1.0, 0.0,
        ])
        .expect("unit sample direction")
        .0,
        angle_parameter: crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [1.0, 0.0],
        },
        cap_ordinate_row_frame: Some(0.0),
        point_count: 8,
        max_residual: 0.0,
        offset: 7,
    });
    scan.references.circles.push(
        crate::reference::ReferenceCircle::try_new(
            7,
            crate::reference::ReferenceCircleCenter::Stored(
                cadmpeg_ir::scalar::FinitePoint3::new([1.0, 0.0, 0.5].into())
                    .expect("finite center"),
            ),
            cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("positive radius"),
            cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
            [
                cadmpeg_ir::scalar::FinitePoint3::new([2.0, 0.0, 0.5].into())
                    .expect("finite start"),
                cadmpeg_ir::scalar::FinitePoint3::new([1.0, 0.0, 1.5].into()).expect("finite end"),
            ],
            8,
        )
        .expect("checked reference geometry"),
    );
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 7,
            type_byte: 5,
            feature_id: 4,
            directions: [0; 2],
            faces: [std::num::NonZeroU32::new(2), std::num::NonZeroU32::new(1)],
            next_edges: [0; 2],
            offset: 9,
        });
    scan.planes.local_systems.push(PlaneLocalSystem {
        surface_id: 1,
        body: Vec::new(),
        slots: [
            Some(0.8),
            Some(0.0),
            Some(-0.6),
            Some(0.0),
            Some(0.0),
            Some(0.0),
            Some(0.6),
            Some(0.0),
            Some(0.8),
            Some(0.0),
            Some(0.0),
            Some(0.0),
        ],
        layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
        classification: LocalSystemClassification::Unclassified,
        row_offset: 10,
        offset: 11,
    });

    scan
}

#[test]
fn fc05_model_witness_uses_a_unique_reference_when_tangency_improves() {
    let scan = fc05_witness_scan();
    let witness = {
        fc05_cylinder_model_witness(
            &scan,
            &crate::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id),
            2,
            CylinderEquation {
                origin: [0.0, 0.0, 0.0],
                axis: [0.0, 1.0, 0.0],
                ref_direction: [1.0, 0.0, 0.0],
                radius: 1.0,
            },
        )
    };

    assert_eq!(witness.origin, [1.0, 0.0, 0.5]);
    assert_eq!(witness.axis, [0.0, 1.0, 0.0]);
    assert_eq!(witness.radius, 1.0);
}

#[test]
fn resolved_adjacent_plane_selects_the_bound_reference_circle() {
    let scan = fc05_witness_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        1,
        plane_geometry([2.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ));
    let legacy = CylinderEquation {
        origin: [0.0, 0.0, 0.0],
        axis: [0.0, 1.0, 0.0],
        ref_direction: [1.0, 0.0, 0.0],
        radius: 1.0,
    };
    let (witness, assumed) = fc05_cylinder_resolved_plane_witness(
        &scan,
        &crate::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id),
        2,
        legacy,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
    );
    assert!(!assumed);
    for (actual, expected) in witness.origin.into_iter().zip([1.0, 0.0, 0.5]) {
        assert!((actual - expected).abs() < 1.0e-12);
    }
}

#[test]
fn a_cap_circle_on_two_rows_of_one_curve_id_gives_no_cylinder_witness() {
    let mut scan = fc05_witness_scan();
    scan.planes.outlines.push(crate::surface::OutlinePlane {
        surface_id: 1,
        origin: [0.0, 2.0, 0.0],
        normal: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
        u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
        offset: 5,
    });
    assert!(!super::super::fc05_cylinder_branch_witnesses(&scan).is_empty());
    let mut second = scan.curves.topology_rows[0].clone();
    second.faces[1] = std::num::NonZeroU32::new(3);
    second.offset = 19;
    scan.curves.topology_rows.push(second);
    assert!(super::super::fc05_cylinder_branch_witnesses(&scan).is_empty());
}

#[test]
fn a_cylinder_with_two_equal_positions_is_reported() {
    let mut scan = fc05_witness_scan();
    scan.planes.local_systems.clear();
    scan.planes.outlines.push(crate::surface::OutlinePlane {
        surface_id: 1,
        origin: [0.0, 2.0, 0.0],
        normal: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
        u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
        offset: 5,
    });
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        crate::decode::surfaces::fc05::transfer_fc05_cap_cylinders(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::annotations::AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer the cap circle");
    assert_eq!(ir.geometry.surfaces.len(), 1);
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&crate::loss::CreoLossCode::CylinderPositionAssumed.kind()]
    );
}

fn stored_frame_branch_scan(with_pcurve: bool) -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    for id in [1, 2] {
        scan.surfaces.rows.push(crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 4,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code01,
            next_surface: 0,
            offset: usize::try_from(id).expect("fixture index fits usize"),
        });
    }
    scan.planes.local_systems.extend([
        crate::surface::PlaneLocalSystem {
            surface_id: 1,
            body: Vec::new(),
            slots: [0.6, 0.0, 0.8, 0.0, 0.0, 0.0, 0.8, 0.0, -0.6, 0.0, 0.0, 0.0].map(Some),
            layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
            classification: LocalSystemClassification::Unclassified,
            row_offset: 1,
            offset: 10,
        },
        crate::surface::PlaneLocalSystem {
            surface_id: 2,
            body: Vec::new(),
            slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0].map(Some),
            layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
            classification: LocalSystemClassification::Simple,
            row_offset: 2,
            offset: 20,
        },
    ]);
    if with_pcurve {
        scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
            curve_id: 7,
            faces: [1, 2].map(std::num::NonZeroU32::new),
            face_0_endpoints: [[1.0, 1.0], [2.0, 1.0]],
            face_1_endpoints: [[0.6, 0.8], [1.2, 1.6]],
            offset: 30,
        });
    }
    scan
}

fn carrier_pcurve_branch_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = stored_frame_branch_scan(false);
    scan.surfaces.rows[1].kind = crate::surface::SurfaceKind::Cylinder;
    let frame =
        positional_cylinder_frame([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 1.0, None);
    scan.surfaces
        .parameters
        .push(crate::surface::SurfaceParameterRecord {
            surface_id: 2,
            body: Vec::new(),
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: crate::surface::SurfaceParameterCarrier::Resolved(
                crate::surface::InlineSurfaceCarrier::Cylinder {
                    frame,
                    split_bounds: None,
                },
            ),
            boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
            offset: 2,
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            body_offset: 2,
        });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [1, 2].map(std::num::NonZeroU32::new),
        face_0_endpoints: [[1.0, 0.0], [0.0, 1.0]],
        face_1_endpoints: [[0.0, 0.0], [0.0, 1.0]],
        offset: 7,
    });
    scan
}

fn carrier_branch_domains() -> std::collections::BTreeMap<u32, Vec<PlaneCandidate>> {
    let candidate = |origin| PlaneCandidate {
        equation: PlaneEquation {
            origin,
            normal: [0.0, 1.0, 0.0],
        },
        chart: Some(PlaneChart {
            origin,
            normal: [0.0, 1.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
        }),
        offset: 1,
    };
    std::collections::BTreeMap::from([(
        1,
        vec![candidate([0.0, 0.0, 0.0]), candidate([10.0, 0.0, 0.0])],
    )])
}

#[test]
fn carrier_pcurve_branch_selects_incident_cylinder() {
    let scan = carrier_pcurve_branch_scan();
    let domains = carrier_branch_domains();
    let mut selected = domains.clone();
    { select_stored_frame_carrier_pcurve_branches(&scan, &domains, &mut selected) }
        .expect("select the stored frame carrier pcurve branches");
    assert_eq!(selected[&1].len(), 1);
    assert_eq!(selected[&1][0].equation.origin, [0.0, 0.0, 0.0]);
}

fn two_variable_plane_branch_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = stored_frame_branch_scan(true);
    scan.planes.local_systems[1].slots =
        [0.0, 0.6, 0.8, 0.0, 0.0, 0.0, 0.0, 0.8, -0.6, 0.0, 0.0, 0.0].map(Some);
    scan.planes.local_systems[1].classification = LocalSystemClassification::Unclassified;
    scan.curves.pcurves[0].face_0_endpoints = [[0.0, 0.0], [0.8, -0.48]];
    scan.curves.pcurves[0].face_1_endpoints = [[0.0, 0.0], [0.8, 0.48]];
    scan
}

#[test]
fn two_variable_plane_branches_keep_mirror_ambiguity() {
    let scan = two_variable_plane_branch_scan();
    let mut candidates = std::collections::BTreeMap::new();
    select_stored_frame_branches(&scan, &mut candidates, &std::collections::BTreeMap::new())
        .expect("select the stored frame branches");
    assert!(candidates.is_empty());
}

#[test]
fn stored_parameter_normal_frame_exposes_both_mirror_branches() {
    let scan = stored_frame_branch_scan(false);
    let frame = &scan.planes.local_systems[0];
    let (candidates, count) = stored_parameter_normal_candidates(frame).expect("ambiguous frame");
    assert_eq!(count, 2);
    assert!(candidates[..count].iter().any(|candidate| {
        candidate.equation.normal == [0.8, 0.0, 0.6]
            && candidate.chart.expect("chart").u_axis == [0.6, 0.0, -0.8]
    }));
    assert!(candidates[..count].iter().any(|candidate| {
        candidate.equation.normal == [0.8, 0.0, -0.6]
            && candidate.chart.expect("chart").u_axis == [0.6, 0.0, 0.8]
    }));

    let mut nonzero_origin = frame.clone();
    nonzero_origin.slots[11] = Some(2.0);
    let (candidates, count) =
        stored_parameter_normal_candidates(&nonzero_origin).expect("ambiguous frame");
    assert_eq!(count, 2);
    assert!(candidates[..count]
        .iter()
        .all(|candidate| candidate.equation.origin[2] == 2.0));

    let mut invalid = frame.clone();
    invalid.slots[4] = Some(1.0);
    assert!(stored_parameter_normal_candidates(&invalid).is_none());

    let mut compact = frame.clone();
    compact.classification = LocalSystemClassification::Simple;
    assert!(stored_parameter_normal_candidates(&compact).is_none());
}

#[test]
fn stored_parameter_normal_branch_uses_unique_pcurve_endpoint_witness() {
    let scan = stored_frame_branch_scan(true);
    let candidates = plane_candidates(&scan).expect("find the plane candidates");
    let candidates = candidates.get(&1).expect("selected plane");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].equation.normal, [0.8, 0.0, 0.6]);
    assert_eq!(candidates[0].chart.expect("chart").u_axis, [0.6, 0.0, -0.8]);
}

#[test]
fn rotation_frames_keep_their_column_normal_under_a_pcurve_witness() {
    const EPS_ROTATION_NORMAL_TEST: f64 = 1e-12;
    for layout in [
        crate::scalar::PlaneSupportFrameLayout::CompactRotation,
        crate::scalar::PlaneSupportFrameLayout::SupportTriples,
    ] {
        let mut scan = stored_frame_branch_scan(true);
        scan.planes.local_systems[0].layout = Some(layout);
        assert!(stored_parameter_normal_candidates(&scan.planes.local_systems[0]).is_none());
        let candidates = plane_candidates(&scan).expect("find the plane candidates");
        let candidates = candidates.get(&1).expect("selected plane");
        assert_eq!(candidates.len(), 1);
        let normal = candidates[0].equation.normal;
        let u_axis = candidates[0].chart.expect("chart").u_axis;
        for (actual, expected) in normal.into_iter().zip([0.0, 1.0, 0.0]) {
            assert!((actual - expected).abs() <= EPS_ROTATION_NORMAL_TEST);
        }
        for (actual, expected) in u_axis.into_iter().zip([0.6, 0.0, 0.8]) {
            assert!((actual - expected).abs() <= EPS_ROTATION_NORMAL_TEST);
        }
    }
}

#[test]
fn stored_parameter_normal_branch_considers_every_bounded_frame_candidate() {
    let mut scan = stored_frame_branch_scan(true);
    let mut later = scan.planes.local_systems[0].clone();
    later.offset += 1;
    later.slots[9] = Some(5.0);
    later.slots[10] = Some(5.0);
    scan.planes.local_systems.push(later);

    let candidates = plane_candidates(&scan).expect("find the plane candidates");
    let candidates = candidates.get(&1).expect("selected plane");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].equation.origin, [0.0, 0.0, 0.0]);
    assert_eq!(candidates[0].equation.normal, [0.8, 0.0, 0.6]);
}

#[test]
fn stored_parameter_normal_branch_uses_unique_two_chart_endpoint_witness() {
    let mut scan = stored_frame_branch_scan(false);
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id: 7,
            faces: [1, 2],
            samples: vec![[[1.0, 1.0], [0.6, 0.8]], [[2.0, 1.0], [1.2, 1.6]]],
            offset: 30,
        });
    let candidates = plane_candidates(&scan).expect("find the plane candidates");
    let candidates = candidates.get(&1).expect("selected plane");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].equation.normal, [0.8, 0.0, 0.6]);
    assert_eq!(candidates[0].chart.expect("chart").u_axis, [0.6, 0.0, -0.8]);
}

#[test]
fn stored_parameter_normal_branch_keeps_existing_frame_without_witness() {
    let scan = stored_frame_branch_scan(false);
    let candidates = plane_candidates(&scan).expect("find the plane candidates");
    let candidates = candidates.get(&1).expect("existing plane");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].equation.normal, [0.8, 0.0, -0.6]);
    assert_eq!(candidates[0].chart.expect("chart").u_axis, [0.6, 0.0, 0.8]);
}

#[test]
fn round_edge_origin_witness_selects_the_plane_with_an_incident_endpoint() {
    let positive = PlaneCandidate {
        equation: PlaneEquation {
            origin: [0.0, 5.5, 0.0],
            normal: [0.0, 1.0, 0.0],
        },
        chart: Some(PlaneChart {
            origin: [0.0, 5.5, 0.0],
            normal: [0.0, 1.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
        }),
        offset: 0,
    };
    let negative = PlaneCandidate {
        equation: PlaneEquation {
            origin: [0.0, -5.5, 0.0],
            normal: [0.0, 1.0, 0.0],
        },
        chart: Some(PlaneChart {
            origin: [0.0, -5.5, 0.0],
            normal: [0.0, 1.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
        }),
        offset: 0,
    };
    let envelope = crate::surface::Type24RoundEdgeEnvelope {
        parameter_interval: [0.0, 1.0],
        vertices: [[-30.0, -5.7, 0.0], [-29.8, -5.5, 1.0]],
        generated_entity_reference: None,
    };

    assert_eq!(
        unique_round_edge_origin_candidate(&[positive, negative], &[envelope])
            .expect("incident plane candidate")
            .equation
            .origin,
        [0.0, -5.5, 0.0]
    );
    assert!(unique_round_edge_origin_candidate(&[positive, negative], &[]).is_none());
}

const SMALL_TANGENT_SPHERE_RADIUS: f64 = 1.0e-10;

#[test]
fn numerical_seventh_sphere_tangency_and_membership_preserve_scale() {
    use super::super::{point_on_carrier, tangent_plane_sphere_point, tangent_sphere_point};
    use crate::decode::analytic::equations::{CarrierEquation, SphereEquation};
    for radius in [SMALL_TANGENT_SPHERE_RADIUS, 1.0, 1.0e200] {
        let sphere = |x| SphereEquation {
            center: [x, 0.0, 0.0],
            ref_direction: [1.0, 0.0, 0.0],
            radius,
        };
        assert!(point_on_carrier(
            [radius, 0.0, 0.0],
            CarrierEquation::Sphere(sphere(0.0))
        ));
        assert!(!point_on_carrier(
            [1.5 * radius, 0.0, 0.0],
            CarrierEquation::Sphere(sphere(0.0))
        ));
        assert!(tangent_sphere_point(sphere(0.0), sphere(3.0 * radius)).is_none());
        let tangent = tangent_sphere_point(sphere(0.0), sphere(2.0 * radius))
            .expect("externally tangent spheres share one point");
        assert!((tangent[0] / radius - 1.0).abs() <= 8.0 * f64::EPSILON);
        let plane = PlaneEquation {
            origin: [0.0; 3],
            normal: [1.0, 0.0, 0.0],
        };
        assert!(tangent_plane_sphere_point(plane, sphere(3.0 * radius)).is_none());
        assert_eq!(
            tangent_plane_sphere_point(plane, sphere(radius)),
            Some([0.0; 3])
        );
    }
}

#[test]
fn numerical_followup_fc05_tangency_is_relative_to_radius() {
    for radius in [1e-200, 1e-10, 1.0, 1e200] {
        let cylinder = CylinderEquation {
            origin: [0.; 3],
            axis: [0., 0., 1.],
            ref_direction: [1., 0., 0.],
            radius,
        };
        for offset in [0., radius] {
            let plane = PlaneCandidate {
                equation: PlaneEquation {
                    origin: [offset, 0., 0.],
                    normal: [1., 0., 0.],
                },
                chart: None,
                offset: 0,
            };
            assert_eq!(
                super::super::plane_candidate_is_fc05_tangent(plane, cylinder),
                offset == radius
            );
        }
    }
}

#[test]
fn point_on_carrier_scales_plane_and_floors_origin_apex_cone() {
    use super::super::point_on_carrier;
    use crate::decode::analytic::equations::{CarrierEquation, ConeEquation};

    let target = [1.0e10, 1.0e10, 1.0e10];
    let normal = crate::vecmath::normalize([1.0, 0.3, -0.2]).expect("unit normal");
    let shifted = [target[0] + 1.0e-5, target[1], target[2]];
    assert!(point_on_carrier(
        shifted,
        CarrierEquation::Plane(PlaneEquation {
            origin: target,
            normal,
        })
    ));
    assert!(
        !point_on_carrier(
            [target[0] + 1.0e3, target[1], target[2]],
            CarrierEquation::Plane(PlaneEquation {
                origin: target,
                normal,
            })
        ),
        "1 m off-plane at 1e10 mm must be rejected"
    );
    assert!(
        !point_on_carrier(
            [1.0e6 + 0.1, 0.0, 0.0],
            CarrierEquation::Plane(PlaneEquation {
                origin: [1.0e6, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            })
        ),
        "0.1 mm off-plane at 1e6 mm must be rejected"
    );

    let apex_cone = ConeEquation::new(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        0.0,
        1.0,
        std::f64::consts::FRAC_PI_4,
    )
    .expect("apex cone");
    assert!(point_on_carrier(
        [1.0e-14, 0.0, 0.0],
        CarrierEquation::Cone(apex_cone)
    ));
}

#[test]
fn solve_carriers_merges_near_equal_points_at_large_coordinates() {
    use super::super::solve_carriers_with_diagnostics;
    use crate::decode::analytic::equations::CarrierEquation;

    let target = [1.0e12_f64, 1.3e12, -0.7e12];
    let normals = [
        [1.0_f64, 0.3, -0.2],
        [-0.4, 1.0, 0.5],
        [0.2, -0.7, 1.0],
        [0.6, 0.6, -0.5],
    ]
    .map(|normal| crate::vecmath::normalize(normal).expect("unit normal"));
    let carriers: Vec<_> = normals
        .into_iter()
        .enumerate()
        .map(|(i, n)| {
            let tangent = [n[1], -n[0], 0.0];
            let shift = [1.0e6, 2.0e6, 3.0e6, 4.0e6][i];
            CarrierEquation::Plane(PlaneEquation {
                origin: std::array::from_fn(|k| target[k] + tangent[k] * shift),
                normal: n,
            })
        })
        .collect();
    let (point, diagnostics) =
        crate::decode::with_service_context(|ctx| solve_carriers_with_diagnostics(ctx, &carriers))
            .expect("solve carriers");
    assert_eq!(diagnostics.unique_solutions, 1);
    assert!(point.is_some());

    // Negative bounds for unique_carrier_points: distinct vertices stay unmerged while small-part floor holds.
    assert_eq!(
        super::super::unique_carrier_points(vec![[1.0e6, 0.0, 0.0], [1.0e6 + 1.0e-4, 0.0, 0.0]])
            .len(),
        2
    );
    assert_eq!(
        super::super::unique_carrier_points(vec![[1.0e12, 0.0, 0.0], [1.0e12 + 1.0e9, 0.0, 0.0]])
            .len(),
        2
    );
    assert_eq!(
        super::super::unique_carrier_points(vec![[1.0, 0.0, 0.0], [1.0 + 5.0e-8, 0.0, 0.0]]).len(),
        1
    );
    assert_eq!(
        super::super::unique_carrier_points(vec![[1.0e12, 0.0, 0.0], [1.0e12 + 1.0e-3, 0.0, 0.0]])
            .len(),
        1
    );
}

#[test]
fn contradicted_stored_frame_branches_are_not_committed() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.planes.local_systems.push(PlaneLocalSystem {
        surface_id: 1,
        body: Vec::new(),
        slots: [
            Some(0.8),
            Some(0.0),
            Some(-0.6),
            Some(0.0),
            Some(0.0),
            Some(0.0),
            Some(0.6),
            Some(0.0),
            Some(0.8),
            Some(0.0),
            Some(0.0),
            Some(0.0),
        ],
        layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
        classification: LocalSystemClassification::Unclassified,
        row_offset: 0,
        offset: 1,
    });
    let options = stored_parameter_normal_candidates(&scan.planes.local_systems[0])
        .expect("two plane branches");
    let branch_a = options.0[0];
    let branch_b = options.0[1];
    let fixed = |origin, normal, u_axis| PlaneCandidate {
        equation: PlaneEquation { origin, normal },
        chart: Some(PlaneChart {
            origin,
            normal,
            u_axis,
        }),
        offset: 0,
    };
    let pt_a = super::super::plane_chart_point(branch_a, [1.0, 0.0]).expect("a");
    let pt_b = super::super::plane_chart_point(branch_b, [1.0, 0.0]).expect("b");
    let mut candidates = std::collections::BTreeMap::new();
    candidates.insert(1, options.0[..options.1].to_vec());
    // z = pt_a.z contains branch A's [1,0]..[1,1] segment and excludes branch B's.
    candidates.insert(
        2,
        vec![fixed([0.0, 0.0, pt_a.z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])],
    );
    // z = pt_b.z contains branch B's [1,0]..[1,1] segment and excludes branch A's.
    candidates.insert(
        3,
        vec![fixed([0.0, 0.0, pt_b.z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])],
    );
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 10,
        faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(2)],
        face_0_endpoints: [[1.0, 0.0], [1.0, 1.0]],
        face_1_endpoints: [[0.0, 0.0], [0.0, 1.0]],
        offset: 10,
    });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 11,
        faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(3)],
        face_0_endpoints: [[1.0, 0.0], [1.0, 1.0]],
        face_1_endpoints: [[0.0, 0.0], [0.0, 1.0]],
        offset: 11,
    });
    // Non-contradicted neighbor face 4 sharing an edge with face 1 and fixed plane 2 must not be emptied.
    let mut neighbor_frame = scan.planes.local_systems[0].clone();
    neighbor_frame.surface_id = 4;
    scan.planes.local_systems.push(neighbor_frame);
    candidates.insert(4, options.0[..options.1].to_vec());
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 12,
        faces: [std::num::NonZeroU32::new(4), std::num::NonZeroU32::new(2)],
        face_0_endpoints: [[1.0, 0.0], [1.0, 1.0]],
        face_1_endpoints: [[0.0, 0.0], [0.0, 1.0]],
        offset: 12,
    });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 13,
        faces: [std::num::NonZeroU32::new(1), std::num::NonZeroU32::new(4)],
        face_0_endpoints: [[1.0, 0.0], [1.0, 1.0]],
        face_1_endpoints: [[1.0, 0.0], [1.0, 1.0]],
        offset: 13,
    });
    let before = candidates[&1].len();
    let contradicted =
        select_stored_frame_branches(&scan, &mut candidates, &std::collections::BTreeMap::new())
            .expect("select stored frame branches");
    assert_eq!(before, 2);
    assert!(
        contradicted.contains(&1),
        "face 1 must be reported contradicted"
    );
    assert!(
        candidates[&1].is_empty(),
        "contradicted face must have no committed branch"
    );
    assert_eq!(
        candidates[&4].len(),
        1,
        "contradiction on face 1 must not cascade to uncontradicted neighbor face 4"
    );
}

#[test]
fn fc05_branch_witness_rejects_missing_cap_ordinate() {
    let mut scan = fc05_witness_scan();
    scan.planes.outlines.push(crate::surface::OutlinePlane {
        surface_id: 1,
        origin: [0.0, 0.0, 0.0],
        normal: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
        u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
        offset: 0,
    });
    assert!(!super::super::fc05_cylinder_branch_witnesses(&scan).is_empty());
    scan.curves.fc05_circles[0].cap_ordinate_row_frame = None;
    let witnesses = super::super::fc05_cylinder_branch_witnesses(&scan);
    assert!(witnesses.is_empty());
}
