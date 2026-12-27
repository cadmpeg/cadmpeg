// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_test_support::cacheless::state_first_edge_as_an_offset;

#[test]
fn a_curve_is_fitted_between_the_vertices_of_an_edge_that_states_no_range() {
    let mut ir = cadmpeg_test_support::solids::source_less_cube();
    let edge = ir.geometry.edges[0].curve().expect("an edge with a curve");
    let slot = ir
        .geometry
        .curves
        .iter()
        .position(|curve| curve.id == *edge)
        .expect("the curve of the edge");
    let line = ir.geometry.curves[slot].geometry.solved().cloned();
    let curve = state_first_edge_as_an_offset(&mut ir);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let context = DecodeContext::new(
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
        cadmpeg_core::decode::DecodeDepth::Design,
    );
    let (written, fitted) =
        with_fitted_curves(&context, Cow::Borrowed(&ir), |_| true).expect("the fit completes");
    assert_eq!(fitted, std::slice::from_ref(&curve));
    assert_eq!(written.geometry.edges, ir.geometry.edges);
    let CurveGeometry::Procedural { cache, .. } = &written.geometry.curves[slot].geometry else {
        panic!("the curve keeps its construction");
    };
    assert!(line.is_some());
    assert_eq!(*cache, line);
}
