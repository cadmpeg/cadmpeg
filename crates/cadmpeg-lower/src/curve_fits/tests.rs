// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_test_support::cacheless::state_first_edge_as_an_offset;

#[test]
fn a_curve_is_fitted_between_the_vertices_of_an_edge_that_states_no_range() {
    let mut ir = cadmpeg_test_support::solids::source_less_cube();
    let curve = state_first_edge_as_an_offset(&mut ir);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let context = DecodeContext::new(
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
        cadmpeg_core::decode::DecodeDepth::Design,
    );
    let edges = ir.geometry.edges.clone();
    let (written, fitted) =
        with_fitted_curves(&context, Cow::Borrowed(&ir), |_| true).expect("the fit completes");
    assert_eq!(fitted, std::slice::from_ref(&curve));
    assert_eq!(written.geometry.edges, edges);
    let ends = edges[0].ends.as_ref().expect("the edge has ends");
    let index = ModelIndex::build(&written);
    for (vertex, end) in [(&ends.start, 0), (&ends.end, 1)] {
        let at = index
            .vertices(vertex.as_str(), StandardIndex)
            .and_then(|vertex| index.points(vertex.point.as_str(), StandardIndex))
            .expect("the vertex has a point")
            .position();
        let carrier = index
            .curves(curve.as_str(), StandardIndex)
            .map(|curve| &curve.geometry);
        let Some(CurveGeometry::Procedural {
            cache: Some(SolvedCurveGeometry::Nurbs(form)),
            ..
        }) = carrier
        else {
            panic!("the curve has a fitted form: {carrier:?}");
        };
        let points = form.control_points();
        let pole = if end == 0 {
            points.first()
        } else {
            points.last()
        };
        let gap = pole.expect("a pole").distance(at.get());
        assert!(gap < 1.0e-9, "{gap}");
    }
}
