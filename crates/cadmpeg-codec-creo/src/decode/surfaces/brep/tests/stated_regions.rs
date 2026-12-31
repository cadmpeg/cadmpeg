// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::super::stated_regions::{separate_regions, StatedFace};
use super::{cylinder_boundaries, side_zero_loop, CylinderBoundaries};

const LOW: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
const HIGH: [[f64; 2]; 4] = [[0.0, 3.0], [1.0, 3.0], [1.0, 4.0], [0.0, 4.0]];

struct Case {
    polygons: [[[f64; 2]; 4]; 2],
    accuracy: Option<f64>,
    /// Distance of one corner of the first loop from the ends of its paths.
    gap: f64,
    /// End of the last path of the first loop, on the same corner.
    last_end: Option<[f64; 2]>,
    /// The directions that every curve row states.
    directions: [u8; 2],
}

fn region_count(case: &Case) -> Option<usize> {
    let first = side_zero_loop(10..14);
    let second = side_zero_loop(20..24);
    let CylinderBoundaries {
        surface,
        bindings,
        mut solved_vertices,
        mut native_pcurves,
    } = cylinder_boundaries([&first, &second], case.polygons);
    solved_vertices.get_mut(&1).expect("first corner")[2] += case.gap;
    if let Some(end) = case.last_end {
        for (endpoints, _) in native_pcurves.get_mut(&(13, 5)).expect("last path") {
            endpoints[1] = end;
        }
    }
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.model_accuracy = case
        .accuracy
        .and_then(cadmpeg_ir::scalar::PositiveReal::new);
    scan.curves.topology_rows = (10..14)
        .chain(20..24)
        .map(|id| crate::curve::CurveTopologyRow {
            id,
            type_byte: 0,
            feature_id: 0,
            directions: case.directions,
            faces: [std::num::NonZeroU32::new(5), None],
            next_edges: [0, 0],
            offset: 0,
        })
        .collect();
    crate::decode::with_service_context(|ctx| {
        separate_regions(
            ctx,
            &scan,
            &StatedFace {
                face_id: 5,
                surface: &surface,
                incidence: &incidence,
                solved_vertices: &solved_vertices,
                native_pcurves: &native_pcurves,
                chart_paths: &crate::curve::ChartPaths::new(&scan.curves.two_chart_pcurves),
            },
            &[&first, &second],
        )
    })
    .expect("separate the stated regions")
    .map(|regions| regions.len())
}

#[test]
fn stated_accuracy_splits_loops_whose_paths_end_beside_their_corners() {
    let case = |accuracy, gap| Case {
        polygons: [LOW, HIGH],
        accuracy,
        gap,
        last_end: None,
        directions: [0x01, 0xf6],
    };
    assert_eq!(region_count(&case(Some(0.1), 0.05)), Some(2));
    assert_eq!(region_count(&case(Some(0.1), 0.2)), None);
    assert_eq!(region_count(&case(None, 0.05)), None);
}

#[test]
fn loops_that_the_stated_accuracy_does_not_keep_apart_state_no_regions() {
    let raised = |height: f64| LOW.map(|[u, v]| [u, v + height]);
    let case = |height| Case {
        polygons: [LOW, raised(height)],
        accuracy: Some(0.1),
        gap: 0.0,
        last_end: None,
        directions: [0x01, 0xf6],
    };
    assert_eq!(region_count(&case(1.3)), Some(2));
    assert_eq!(region_count(&case(1.1)), None);
    assert_eq!(region_count(&case(0.5)), None);
}

#[test]
fn a_loop_that_goes_round_the_cylinder_states_no_region() {
    let round = [[0.0, 0.0], [2.0, 0.0], [4.0, 0.0], [5.0, 0.5]];
    let case = |last_end| Case {
        polygons: [round, HIGH],
        accuracy: Some(0.1),
        gap: 0.0,
        last_end,
        directions: [0x01, 0xf6],
    };
    assert_eq!(region_count(&case(None)), Some(2));
    assert_eq!(
        region_count(&case(Some([std::f64::consts::TAU, 0.0]))),
        None
    );
}

#[test]
fn an_edge_shorter_than_the_stated_accuracy_takes_its_stored_direction() {
    let nicked = [[0.0, 0.0], [1.0, 0.0], [1.0, 0.05], [0.0, 1.0]];
    let case = |directions| Case {
        polygons: [nicked, HIGH],
        accuracy: Some(0.1),
        gap: 0.0,
        last_end: None,
        directions,
    };
    assert_eq!(region_count(&case([0x01, 0xf6])), Some(2));
    assert_eq!(region_count(&case([0x00, 0x00])), None);
}

#[test]
fn stated_accuracy_splits_disjoint_nonperiodic_nurbs_loops_only() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;
    use std::num::NonZeroU32;

    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                    vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
                ],
                None,
            ),
            false,
        )
        .expect("bilinear planar NURBS"),
    ));
    let run = |second: [[f64; 2]; 4], gap: f64, accuracy: Option<f64>| {
        let first_poly = [[0.0, 0.0], [0.4, 0.0], [0.4, 0.6], [0.0, 0.4]];
        let first = side_zero_loop(10..14);
        let second_loop = side_zero_loop(20..24);
        let mut vertices = BTreeMap::new();
        let mut bindings = Vec::new();
        let mut native_pcurves = super::super::NativePcurveCandidates::new();
        let mut next_v = 1u32;
        for (lp, poly) in [(&first, first_poly), (&second_loop, second)] {
            let start_v = next_v;
            for (i, he) in lp.half_edges().iter().enumerate() {
                let u0 = poly[i];
                let u1 = poly[(i + 1) % poly.len()];
                let v0 = start_v + u32::try_from(i).expect("vertex index");
                let v1 = if i + 1 == poly.len() { start_v } else { v0 + 1 };
                vertices.insert(
                    v0,
                    [u0[0] * 10.0, u0[1] * 10.0, if v0 == 1 { gap } else { 0.0 }],
                );
                bindings.push(crate::topology::HalfEdgeVertexIncidence {
                    half_edge: *he,
                    start_vertex_id: NonZeroU32::new(v0).expect("vertex"),
                    end_vertex_id: NonZeroU32::new(v1),
                });
                native_pcurves.insert((he.curve_id, 5), vec![([u0, u1], 0)]);
                next_v = next_v.max(v0 + 1);
            }
        }
        let incidence = bindings
            .iter()
            .map(|binding| (binding.half_edge, binding))
            .collect::<BTreeMap<_, _>>();
        let mut scan = crate::test_support::empty_container_scan();
        scan.framing.model_accuracy = accuracy.and_then(cadmpeg_ir::scalar::PositiveReal::new);
        scan.curves.topology_rows = (10..14)
            .chain(20..24)
            .map(|id| crate::curve::CurveTopologyRow {
                id,
                type_byte: 0,
                feature_id: 0,
                directions: [0x01, 0xf6],
                faces: [NonZeroU32::new(5), None],
                next_edges: [0, 0],
                offset: 0,
            })
            .collect();
        crate::decode::with_service_context(|ctx| {
            separate_regions(
                ctx,
                &scan,
                &StatedFace {
                    face_id: 5,
                    surface: &surface,
                    incidence: &incidence,
                    solved_vertices: &vertices,
                    native_pcurves: &native_pcurves,
                    chart_paths: &crate::curve::ChartPaths::new(&scan.curves.two_chart_pcurves),
                },
                &[&first, &second_loop],
            )
        })
        .expect("separate non-periodic NURBS regions")
        .map(|regions| regions.len())
    };
    // Two disjoint slanted quads whose bounding boxes overlap split cleanly.
    let disjoint_slanted = [[0.0, 0.5], [0.4, 0.7], [0.4, 1.0], [0.0, 1.0]];
    assert_eq!(run(disjoint_slanted, 0.05, Some(0.1)), Some(2));
    assert_eq!(run(disjoint_slanted, 0.2, Some(0.1)), None);
    assert_eq!(run(disjoint_slanted, 0.05, None), None);
    // Overlapping loops must fail closed.
    let overlapping = [[0.2, 0.2], [0.8, 0.2], [0.8, 0.8], [0.2, 0.8]];
    assert_eq!(run(overlapping, 0.05, Some(0.1)), None);
    // Nested loop must fail closed.
    let nested = [[0.05, 0.05], [0.2, 0.05], [0.2, 0.2], [0.05, 0.2]];
    assert_eq!(run(nested, 0.05, Some(0.1)), None);
}
