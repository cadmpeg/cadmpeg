// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::{
    disjoint_native_parameter_regions, NativeCurveEvidence, NativePcurveCandidates,
};

fn disjoint_native_parameter_regions_service<'a>(
    loops: &[&'a crate::topology::Loop],
    face_id: u32,
    surface: &SurfaceGeometry,
    incidence: &BTreeMap<crate::topology::HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    native_pcurves: &NativePcurveCandidates,
    curve_evidence: NativeCurveEvidence<'_>,
) -> Option<Vec<Vec<&'a crate::topology::Loop>>> {
    crate::decode::with_service_context(|ctx| {
        disjoint_native_parameter_regions(
            ctx,
            loops,
            (face_id, surface),
            incidence,
            solved_vertices,
            native_pcurves,
            curve_evidence,
        )
    })
    .expect("split the disjoint native parameter regions")
}

#[test]
fn native_parameter_regions_split_disjoint_cylindrical_loops_only() {
    let surface = SurfaceGeometry::Solved(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let make_loop = |first_curve| {
        crate::test_support::closed_loop(
            std::num::NonZeroU32::new(5),
            (0_u32..4)
                .map(|index| crate::topology::HalfEdgeId {
                    curve_id: first_curve + index,
                    side: crate::topology::Side::Zero,
                })
                .collect(),
        )
    };
    let cases = [
        (
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            [[0.0, 3.0], [1.0, 3.0], [1.0, 4.0], [0.0, 4.0]],
            Some(2),
        ),
        (
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            [[0.5, 0.5], [1.5, 0.5], [1.5, 1.5], [0.5, 1.5]],
            None,
        ),
        (
            [[0.0, 0.0], [1.0, 0.0], [1.0, 4.0], [0.0, 4.0]],
            [[0.25, 1.0], [0.75, 1.0], [0.75, 3.0], [0.25, 3.0]],
            None,
        ),
    ];
    for (first_polygon, second_polygon, expected) in cases {
        let first = make_loop(10);
        let second = make_loop(20);
        let mut bindings = Vec::new();
        let mut solved_vertices = BTreeMap::new();
        let mut native_pcurves = BTreeMap::<(u32, u32), Vec<([[f64; 2]; 2], usize)>>::new();
        for (base_vertex, (lp, polygon)) in [
            (1_u32, (&first, first_polygon)),
            (5_u32, (&second, second_polygon)),
        ] {
            for index in 0..4 {
                let half_edge = lp.half_edges()[index];
                let offset = u32::try_from(index).expect("four boundary edges");
                let next_offset = u32::try_from((index + 1) % 4).expect("four boundary edges");
                let start_vertex_id = base_vertex + offset;
                let end_vertex_id = base_vertex + next_offset;
                let start_uv = polygon[index];
                let end_uv = polygon[(index + 1) % 4];
                let point = cadmpeg_ir::eval::decode::surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &surface,
                    start_uv[0],
                    start_uv[1],
                )
                .expect("analytic cylinder endpoint");
                solved_vertices.insert(start_vertex_id, [point.x, point.y, point.z]);
                bindings.push(crate::topology::HalfEdgeVertexIncidence {
                    half_edge,
                    start_vertex_id: std::num::NonZeroU32::new(start_vertex_id)
                        .expect("one-based vertex fixture"),
                    end_vertex_id: std::num::NonZeroU32::new(end_vertex_id),
                });
                native_pcurves
                    .entry((half_edge.curve_id, 5))
                    .or_default()
                    .push(([start_uv, end_uv], 0));
            }
        }
        let incidence = bindings
            .iter()
            .map(|binding| (binding.half_edge, binding))
            .collect::<BTreeMap<_, _>>();
        let curve_positions = crate::decode::uniqueness::NumberedIdentityPositions::new(
            std::iter::empty::<&str>(),
            "creo:visibgeom:curve#",
        );
        let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
        let curve_evidence = NativeCurveEvidence {
            typed_nonlinear_curve_ids: &BTreeSet::new(),
            model_curves: &[],
            curve_positions: &curve_positions,
            source_carriers: &source_carriers,
        };
        let regions = disjoint_native_parameter_regions_service(
            &[&first, &second],
            5,
            &surface,
            &incidence,
            &solved_vertices,
            &native_pcurves,
            curve_evidence,
        );
        assert_eq!(regions.map(|groups| groups.len()), expected);
    }
}
