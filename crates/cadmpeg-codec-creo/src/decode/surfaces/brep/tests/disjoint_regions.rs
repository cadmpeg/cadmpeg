// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::SurfaceGeometry;

use super::super::{
    disjoint_native_parameter_regions, NativeCurveEvidence, NativePcurveCandidates,
};
use super::{cylinder_boundaries, side_zero_loop, CylinderBoundaries};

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
        let first = side_zero_loop(10..14);
        let second = side_zero_loop(20..24);
        let CylinderBoundaries {
            surface,
            bindings,
            solved_vertices,
            native_pcurves,
        } = cylinder_boundaries([&first, &second], [first_polygon, second_polygon]);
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
