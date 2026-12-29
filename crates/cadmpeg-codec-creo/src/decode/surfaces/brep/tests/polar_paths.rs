// SPDX-License-Identifier: Apache-2.0

use super::super::stored_path_replaces_polar;
use cadmpeg_ir::geometry::pcurve::{
    PcurveGeometry, PolarNurbsPole, PolarNurbsPoles, PolarPcurveNurbs,
};
use cadmpeg_ir::math::Point2;

fn polar(radial_v: f64) -> PcurveGeometry {
    let pole = |u, v, axial| PolarNurbsPole {
        radial: Point2::new(u, v),
        axial,
    };
    PcurveGeometry::PolarNurbs {
        nurbs: PolarPcurveNurbs::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            PolarNurbsPoles::Polynomial {
                poles: vec![pole(1.0, 0.0, 0.0), pole(0.5, radial_v, 1.0)],
            },
            false,
        )
        .expect("polar line"),
    }
}

#[test]
fn a_projection_on_the_negative_branch_yields_only_to_an_admitted_stored_path() {
    let negative = polar(-0.5);
    assert!(stored_path_replaces_polar(
        Some("sampled_chart_pcurve"),
        Some(&negative)
    ));
    // A stored path that misses its corner leaves no stored path behind.
    assert!(!stored_path_replaces_polar(None, Some(&negative)));
    assert!(!stored_path_replaces_polar(
        Some("native_endpoint_pcurve"),
        Some(&negative)
    ));
}

#[test]
fn a_projection_on_the_positive_branch_is_kept_and_a_missing_one_is_not() {
    let positive = polar(0.5);
    assert!(!stored_path_replaces_polar(
        Some("sampled_chart_pcurve"),
        Some(&positive)
    ));
    assert!(stored_path_replaces_polar(None, None));
    assert!(stored_path_replaces_polar(
        Some("sampled_chart_pcurve"),
        None
    ));
}

#[test]
fn inch_cylinder_intersection_fallback_scales_sampled_chart_pcurve() {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::scalar::PositiveReal;
    use cadmpeg_ir::AnnotationBuilder;
    use std::collections::BTreeSet;
    use std::num::NonZeroU32;

    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    let first_face = 10_u32;
    let second_face = 11_u32;
    let curve_id = 20_u32;
    // Two perpendicular equal cylinders of radius 1.0 in inches:
    //   face 10: x^2 + y^2 = 1 (axis Z, ref +X -> seam at x = -1, theta = PI)
    //   face 11: y^2 + z^2 = 1 (axis X, ref +Y)
    // On the z = x crossing ellipse, points with angle in (3*PI/4, 5*PI/4) cross x = -1,
    // so cylinder_intersection::projected_pcurve returns None (meets_half_turn) and
    // transfer_native_brep falls back to sampled_chart_pcurve (in file units = inches).
    let scale = PositiveReal::new(25.4).expect("inch scale");
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::new(Some(scale));
    let mut ir = CadIr::empty();
    let cyl_first = crate::test_support::cylinder_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        1.0,
    );
    let cyl_second = crate::test_support::cylinder_geometry(
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        1.0,
    );
    for (face, geom) in [(first_face, cyl_first), (second_face, cyl_second)] {
        scan.surfaces.rows.push(crate::test_support::surface_row(
            face,
            crate::surface::SurfaceKind::Cylinder,
            1,
            0,
        ));
        crate::decode::with_service_context(|ctx| {
            carriers.admit_surface(
                ctx,
                &mut ir,
                Surface::new(
                    SurfaceId::mint(format!("creo:visibgeom:surface#{face}")).expect("surface id"),
                    SurfaceGeometry::Solved(geom),
                ),
            )
        })
        .expect("admit surface");
    }
    let angles = [
        std::f64::consts::FRAC_PI_4 * 3.0,
        std::f64::consts::PI,
        std::f64::consts::FRAC_PI_4 * 5.0,
    ];
    let samples = angles
        .iter()
        .map(|&theta| {
            let x = theta.cos();
            let y = theta.sin();
            let z = x;
            let phi = z.atan2(y);
            [[theta, z], [phi, x]]
        })
        .collect::<Vec<_>>();
    let end_point = |theta: f64| {
        let x = theta.cos();
        [x, theta.sin(), x]
    };
    scan.curves
        .two_chart_pcurves
        .push(crate::curve::TwoChartPcurveSamples {
            curve_id,
            faces: [first_face, second_face],
            samples,
            offset: 0,
        });
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            directions: [0x01, 0x01],
            faces: [NonZeroU32::new(first_face), NonZeroU32::new(second_face)],
            ..crate::test_support::curve_topology_row(curve_id, 0, [first_face, second_face])
        });
    let side = |side| crate::topology::HalfEdgeId { curve_id, side };
    for (id, face) in [
        (crate::topology::Side::Zero, first_face),
        (crate::topology::Side::One, second_face),
    ] {
        scan.topology.half_edges.push(crate::topology::HalfEdge {
            id: side(id),
            face_id: NonZeroU32::new(face),
            next: None,
        });
        scan.topology
            .half_edge_vertex_incidence
            .push(crate::topology::HalfEdgeVertexIncidence {
                half_edge: side(id),
                start_vertex_id: NonZeroU32::new(if id == crate::topology::Side::Zero {
                    1
                } else {
                    2
                })
                .expect("vertex"),
                end_vertex_id: NonZeroU32::new(if id == crate::topology::Side::Zero {
                    2
                } else {
                    1
                }),
            });
        scan.topology.loops.push(crate::test_support::closed_loop(
            NonZeroU32::new(face),
            vec![side(id)],
        ));
    }
    scan.topology.vertices.extend([
        crate::topology::TopologicalVertex::new_for_test(
            1,
            vec![side(crate::topology::Side::Zero)],
        )
        .expect("v1"),
        crate::topology::TopologicalVertex::new_for_test(2, vec![side(crate::topology::Side::One)])
            .expect("v2"),
    ]);
    scan.topology.face_components.push(
        crate::topology::FaceComponent::new_for_test(vec![first_face, second_face], vec![curve_id])
            .expect("component"),
    );
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id,
        faces: [NonZeroU32::new(first_face), NonZeroU32::new(second_face)],
        face_0_endpoints: [
            [angles[0], end_point(angles[0])[2]],
            [angles[2], end_point(angles[2])[2]],
        ],
        face_1_endpoints: [
            [
                end_point(angles[0])[2].atan2(end_point(angles[0])[1]),
                end_point(angles[0])[0],
            ],
            [
                end_point(angles[2])[2].atan2(end_point(angles[2])[1]),
                end_point(angles[2])[0],
            ],
        ],
        offset: 0,
    });
    let mut losses = Vec::new();
    let carrier_state =
        crate::decode::analytic::carriers::PlacedCarrierState::new(&scan).expect("carrier state");
    crate::decode::with_service_context(|ctx| {
        super::super::transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            super::super::NativeBrepInputs {
                carriers: &carrier_state,
                derived_intersections: &BTreeSet::new(),
                nurbs_endpoints: &BTreeSet::new(),
            },
            &mut losses,
            &mut carriers,
        )
    })
    .expect("transfer");
    let pcurve = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| {
            pcurve
                .id
                .as_str()
                .starts_with(&format!("creo:visibgeom:pcurve#{curve_id}:"))
        })
        .expect("emitted pcurve on cylinder intersection fallback");
    let expected_z = end_point(angles[0])[2] * 25.4;
    let start_v = match &pcurve.geometry {
        PcurveGeometry::Nurbs { nurbs } => nurbs.control_points()[0].get().v,
        PcurveGeometry::Line(line) => line.origin().get().v,
        other => panic!("expected sampled chart pcurve, got {other:?}"),
    };
    assert!(
        (start_v - expected_z).abs() < 1.0e-6,
        "expected mm-scaled start_v={expected_z}, got {start_v}"
    );
}
