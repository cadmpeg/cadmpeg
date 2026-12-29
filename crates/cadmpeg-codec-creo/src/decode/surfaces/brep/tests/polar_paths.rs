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
    // Four quarter-arcs closing the z = x crossing ellipse:
    //   curve 20: [3*PI/4, PI, 5*PI/4] crosses the seam x = -1 (theta = PI), so
    //     cylinder_intersection::projected_pcurve returns None (meets_half_turn) and
    //     transfer_native_brep falls back to sampled_chart_pcurve (in inches).
    //   curves 21..=23 close the loop v2 -> v3 -> v4 -> v1 on both cylinders.
    let end_point = |theta: f64| {
        let x = theta.cos();
        [x, theta.sin(), x]
    };
    let face_0_uv = |theta: f64| [theta, end_point(theta)[2]];
    let face_1_uv = |theta: f64| {
        let p = end_point(theta);
        [p[2].atan2(p[1]), p[0]]
    };
    let quarter_arcs: [(u32, [f64; 3], u32, u32); 4] = [
        (
            20,
            [
                std::f64::consts::FRAC_PI_4 * 3.0,
                std::f64::consts::PI,
                std::f64::consts::FRAC_PI_4 * 5.0,
            ],
            1,
            2,
        ),
        (
            21,
            [
                std::f64::consts::FRAC_PI_4 * 5.0,
                std::f64::consts::FRAC_PI_2 * 3.0,
                std::f64::consts::FRAC_PI_4 * 7.0,
            ],
            2,
            3,
        ),
        (
            22,
            [
                std::f64::consts::FRAC_PI_4 * 7.0,
                std::f64::consts::TAU,
                std::f64::consts::TAU + std::f64::consts::FRAC_PI_4,
            ],
            3,
            4,
        ),
        (
            23,
            [
                std::f64::consts::TAU + std::f64::consts::FRAC_PI_4,
                std::f64::consts::TAU + std::f64::consts::FRAC_PI_2,
                std::f64::consts::TAU + std::f64::consts::FRAC_PI_4 * 3.0,
            ],
            4,
            1,
        ),
    ];
    let target_start_z = end_point(quarter_arcs[0].1[0])[2];
    let mut vertex_half_edges: [Vec<crate::topology::HalfEdgeId>; 4] = Default::default();
    let mut loop_zero = Vec::new();
    let mut loop_one = Vec::new();
    let mut curve_ids = Vec::new();
    for (id, arc_angles, start_v, end_v) in quarter_arcs {
        curve_ids.push(id);
        let samples = arc_angles
            .into_iter()
            .map(|theta| [face_0_uv(theta), face_1_uv(theta)])
            .collect::<Vec<_>>();
        scan.curves
            .two_chart_pcurves
            .push(crate::curve::TwoChartPcurveSamples {
                curve_id: id,
                faces: [first_face, second_face],
                samples,
                offset: 0,
            });
        scan.curves
            .topology_rows
            .push(crate::curve::CurveTopologyRow {
                directions: [0x01, 0x01],
                faces: [NonZeroU32::new(first_face), NonZeroU32::new(second_face)],
                ..crate::test_support::curve_topology_row(id, 0, [first_face, second_face])
            });
        scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
            curve_id: id,
            faces: [NonZeroU32::new(first_face), NonZeroU32::new(second_face)],
            face_0_endpoints: [face_0_uv(arc_angles[0]), face_0_uv(arc_angles[2])],
            face_1_endpoints: [face_1_uv(arc_angles[0]), face_1_uv(arc_angles[2])],
            offset: 0,
        });
        let he_zero = crate::topology::HalfEdgeId {
            curve_id: id,
            side: crate::topology::Side::Zero,
        };
        let he_one = crate::topology::HalfEdgeId {
            curve_id: id,
            side: crate::topology::Side::One,
        };
        loop_zero.push(he_zero);
        loop_one.push(he_one);
        vertex_half_edges[usize::try_from(start_v - 1).expect("vertex index")].push(he_zero);
        vertex_half_edges[usize::try_from(end_v - 1).expect("vertex index")].push(he_one);
        for (half_edge, face, from, to) in [
            (he_zero, first_face, start_v, end_v),
            (he_one, second_face, end_v, start_v),
        ] {
            scan.topology.half_edges.push(crate::topology::HalfEdge {
                id: half_edge,
                face_id: NonZeroU32::new(face),
                next: None,
            });
            scan.topology.half_edge_vertex_incidence.push(
                crate::topology::HalfEdgeVertexIncidence {
                    half_edge,
                    start_vertex_id: NonZeroU32::new(from).expect("vertex"),
                    end_vertex_id: NonZeroU32::new(to),
                },
            );
        }
    }
    loop_one.reverse();
    scan.topology.loops.push(crate::test_support::closed_loop(
        NonZeroU32::new(first_face),
        loop_zero,
    ));
    scan.topology.loops.push(crate::test_support::closed_loop(
        NonZeroU32::new(second_face),
        loop_one,
    ));
    for (idx, half_edges) in vertex_half_edges.into_iter().enumerate() {
        let vid = u32::try_from(idx + 1).expect("small vertex id");
        scan.topology.vertices.push(
            crate::topology::TopologicalVertex::new_for_test(vid, half_edges).expect("vertex"),
        );
    }
    scan.topology.face_components.push(
        crate::topology::FaceComponent::new_for_test(vec![first_face, second_face], curve_ids)
            .expect("component"),
    );
    let mut losses = Vec::new();
    let mut annotations = AnnotationBuilder::new();
    let carrier_state =
        crate::decode::analytic::carriers::PlacedCarrierState::new(&scan).expect("carrier state");
    crate::decode::with_service_context(|ctx| {
        super::super::transfer_native_brep(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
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
    let annotations = annotations.build();
    let tag_of = |key: &str| {
        annotations
            .provenance
            .iter()
            .find(|(k, _)| k.to_string() == key)
            .and_then(|(_, note)| note.tag.as_deref())
    };
    let curve_key = format!("creo:visibgeom:curve#{curve_id}");
    assert_eq!(
        tag_of(&curve_key),
        Some("paired_cylinder_intersection"),
        "expected paired_cylinder_intersection on {curve_key}; losses={losses:?}"
    );
    let pcurve_key = format!("creo:visibgeom:pcurve#{curve_id}:{first_face}");
    let pcurve = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == pcurve_key)
        .expect("emitted pcurve on cylinder intersection fallback");
    assert_eq!(
        tag_of(&pcurve_key),
        Some("sampled_chart_pcurve"),
        "expected sampled_chart_pcurve on {pcurve_key}; losses={losses:?}"
    );
    let expected_z = target_start_z * 25.4;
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
