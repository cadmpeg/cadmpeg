// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{EdgeCarrier, ParameterInterval, Point};
use cadmpeg_test_support::cacheless::{
    state_first_edge_as_an_ellipse_offset, state_first_edge_as_an_offset,
};
use cadmpeg_test_support::solids::source_less_cube;

#[track_caller]
fn fitted_where(ir: &CadIr, unwritten: bool) -> FittedCurves<'_> {
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    with_fitted_curves(&context, Cow::Borrowed(ir), |_| unwritten, |_| false)
        .expect("the fit completes")
}

#[track_caller]
fn fitted(ir: &CadIr) -> FittedCurves<'_> {
    fitted_where(ir, true)
}

fn form<'ir>(ir: &'ir CadIr, id: &CurveId) -> Option<&'ir SolvedCurveGeometry> {
    let curve = ir.geometry.curves.iter().find(|curve| curve.id == *id);
    curve.expect("the curve stays").geometry.solved()
}

/// A cube with its first edge on the offset of an ellipse, and the ends of the
/// edge at `parameters` of the offset.
fn edge_on_an_ellipse_offset(parameters: [f64; 2]) -> (CadIr, CurveId, [Point3; 2]) {
    let mut ir = source_less_cube();
    let curve = state_first_edge_as_an_ellipse_offset(&mut ir);
    let places = {
        let index = ModelIndex::build(&ir);
        parameters.map(|parameter| {
            cadmpeg_ir::eval::model_curve_point_by_id(
                EvaluationAdmission::Standard,
                &index,
                &curve,
                parameter,
            )
            .expect("the offset has a point")
        })
    };
    let ends = ir.geometry.edges[0]
        .ends
        .clone()
        .expect("an edge with ends");
    for (vertex, place) in [ends.start, ends.end].iter().zip(places) {
        let vertex = ir.geometry.vertices.iter().find(|row| row.id == *vertex);
        let point = vertex.expect("the vertex of the edge").point.clone();
        let row = ir.geometry.points.iter_mut().find(|row| row.id == point);
        *row.expect("the point of the vertex") = Point::new(point, place, None);
    }
    (ir, curve, places.map(cadmpeg_ir::units::FinitePoint3::get))
}

#[test]
fn a_curve_is_fitted_between_the_vertices_of_an_edge_that_states_no_range() {
    let mut ir = source_less_cube();
    let edge = ir.geometry.edges[0].curve().cloned().expect("a curve");
    let line = form(&ir, &edge).cloned();
    let curve = state_first_edge_as_an_offset(&mut ir);
    let written = fitted(&ir);
    assert_eq!(written.curves, std::slice::from_ref(&curve));
    assert!(line.is_some());
    assert_eq!(form(&written.ir, &curve), line.as_ref());
    assert!(written.ir.geometry.edges[0].param_range().is_some());
    assert_eq!(written.ir.geometry.edges[1..], ir.geometry.edges[1..]);
}

#[test]
fn a_document_with_no_curve_to_fit_comes_back_as_it_is() {
    let mut ir = source_less_cube();
    state_first_edge_as_an_offset(&mut ir);
    let written = fitted_where(&ir, false);
    assert!(matches!(written.ir, Cow::Borrowed(_)));
    assert!(written.curves.is_empty() && written.assumptions.is_empty());
}

#[test]
fn an_edge_on_the_offset_of_an_ellipse_takes_the_range_between_its_vertices() {
    let parameters = [0.2, 1.1];
    let (ir, curve, ends) = edge_on_an_ellipse_offset(parameters);
    let written = fitted(&ir);
    assert_eq!(written.curves, std::slice::from_ref(&curve));
    let range = written.ir.geometry.edges[0].param_range().expect("a range");
    let form = form(&written.ir, &curve).expect("a solved form");
    let linear = ir.tolerances.linear.get();
    for ((found, stated), end) in range.get().into_iter().zip(parameters).zip(ends) {
        assert!((found - stated).abs() <= linear, "{found} is not {stated}");
        let at = cadmpeg_ir::eval::decode::curve_point_solved(
            EvaluationAdmission::Standard,
            form,
            found,
        )
        .expect("the form has a point");
        assert!(at.get().distance(end) <= 2.0 * linear);
    }
}

#[test]
fn a_curve_with_an_edge_that_gets_no_range_keeps_no_form() {
    let mut ir = source_less_cube();
    let curve = state_first_edge_as_an_ellipse_offset(&mut ir);
    let alone = fitted(&ir);
    assert!(alone.curves.is_empty());
    assert_eq!(form(&alone.ir, &curve), None);
    assert_eq!(alone.ir.geometry.edges, ir.geometry.edges);

    let (mut ir, curve, _) = edge_on_an_ellipse_offset([0.2, 1.1]);
    let range = ParameterInterval::new([0.2, 1.1]).expect("an interval");
    ir.geometry.edges[0].carrier = EdgeCarrier::Bounded(curve.clone(), range);
    assert_eq!(fitted(&ir).curves, std::slice::from_ref(&curve));
    let apart = ir
        .geometry
        .edges
        .iter()
        .rposition(|edge| edge.ends.is_some())
        .expect("another edge");
    ir.geometry.edges[apart].carrier = EdgeCarrier::Curve(curve.clone());
    let shared = fitted(&ir);
    assert!(shared.curves.is_empty());
    assert_eq!(form(&shared.ir, &curve), None);
    assert_eq!(shared.ir.geometry.edges, ir.geometry.edges);
}

#[test]
fn a_refused_resource_stops_the_fit() {
    let (mut ir, curve, _) = edge_on_an_ellipse_offset([0.2, 1.1]);
    let range = ParameterInterval::new([0.2, 1.1]).expect("an interval");
    ir.geometry.edges[0].carrier = EdgeCarrier::Bounded(curve, range);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 1;
    let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let refused = context.charge_entities(2, "a test over its ceiling");
    refused.expect_err("two entities are over the ceiling");
    let fit = with_fitted_curves(&context, Cow::Borrowed(&ir), |_| true, |_| false);
    let refusal = fit.expect_err("a refused session fits no curve");
    assert!(
        matches!(refusal, CodecError::ResourceLimit(_)),
        "{refusal:?}"
    );
}
