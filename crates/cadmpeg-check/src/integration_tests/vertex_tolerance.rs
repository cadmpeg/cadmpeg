// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::codec::vertex_tolerance::widen;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::decode::DecodeLossCode;
use cadmpeg_ir::test_support::vertex_tolerance::{
    assert_close, assert_widened_in_deltas, chained_corner_points, delta_vertex_tolerance,
    moved_corner_gap, moved_origin_corner, vertex_id, vertex_tolerance,
};
use cadmpeg_ir::CadIr;

fn gaps_on(ir: &CadIr, holder: &str) -> usize {
    validate_neutral(ir)
        .unwrap()
        .findings
        .iter()
        .filter(|finding| {
            finding.message.contains("miss the edge's vertex positions")
                && (finding.entity.as_deref() == Some(holder)
                    || finding.related.first().map(String::as_str) == Some(holder))
        })
        .count()
}

#[test]
fn an_evaluation_vertex_off_an_edge_its_delta_does_not_restate_is_widened_in_its_delta() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let corner = moved_origin_corner(&ir);
    let evaluation = &mut ir.design.evaluations[0];
    let holder = evaluation.id.as_str().to_owned();
    evaluation.content.as_mut().unwrap().delta.records.points = vec![corner];
    assert!(gaps_on(&ir, &holder) > 0);
    let key = format!("{holder} {}", vertex_id(&ir, 0));
    let ir = assert_widened_in_deltas(ir, &[key]);
    let delta = &ir.design.evaluations[0].content.as_ref().unwrap().delta;
    assert_close(delta_vertex_tolerance(delta, 0), moved_corner_gap());
    assert_eq!(delta.records.vertices.len(), 1);
    assert_eq!(vertex_tolerance(&ir.geometry, 0), None);
    assert_eq!(gaps_on(&ir, &holder), 0);
}

#[test]
fn a_base_vertex_that_a_delta_moves_an_edge_away_from_is_widened_in_that_delta() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let mut line = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str().ends_with("curve#0"))
        .unwrap()
        .clone();
    line.geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, -0.05),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
    );
    let evaluation = &mut ir.design.evaluations[0];
    let holder = evaluation.id.as_str().to_owned();
    evaluation.content.as_mut().unwrap().delta.records.curves = vec![line];
    assert!(gaps_on(&ir, &holder) > 0);
    let keys = [0, 1].map(|corner| format!("{holder} {}", vertex_id(&ir, corner)));
    let ir = assert_widened_in_deltas(ir, &keys);
    let delta = &ir.design.evaluations[0].content.as_ref().unwrap().delta;
    assert_close(delta_vertex_tolerance(delta, 0), 0.05);
    assert_close(delta_vertex_tolerance(delta, 1), 0.05);
    for corner in 0..8 {
        assert_eq!(vertex_tolerance(&ir.geometry, corner), None);
    }
    assert_eq!(gaps_on(&ir, &holder), 0);
}

fn gaps(ir: &CadIr) -> usize {
    validate_neutral(ir)
        .unwrap()
        .findings
        .iter()
        .filter(|finding| finding.message.contains("miss the edge's vertex positions"))
        .count()
}

#[test]
fn a_chain_of_vertices_each_kept_by_a_miss_at_the_one_before_is_widened_in_turn() {
    let mut ir = unit_cube().unwrap();
    for moved in chained_corner_points(&ir) {
        for point in &mut ir.geometry.points {
            if point.id == moved.id {
                *point = moved.clone();
            }
        }
    }
    assert!(gaps(&ir) > 0);
    let mut annotations = Annotations::default();
    let losses = widen(&mut ir, &mut annotations, &DecodePolicy::default());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        DecodeLossCode::VertexToleranceWidened.note("").code
    );
    let vertices = [0, 1, 2].map(|corner| vertex_id(&ir, corner));
    assert!(
        loss.message.starts_with("widened 3 vertex tolerance(s)")
            && loss
                .message
                .ends_with(&format!(": {}", vertices.join(", "))),
        "{}",
        loss.message
    );
    assert_close(
        vertex_tolerance(&ir.geometry, 0).unwrap(),
        moved_corner_gap(),
    );
    assert_close(vertex_tolerance(&ir.geometry, 1).unwrap(), 0.015_625);
    assert_close(vertex_tolerance(&ir.geometry, 2).unwrap(), 0.011_718_75);
    let largest: f64 = loss
        .message
        .split_once("the largest widening is ")
        .and_then(|(_, rest)| rest.split_once(" mm"))
        .map(|(value, _)| value.parse().unwrap())
        .unwrap();
    assert_close(largest, moved_corner_gap() - ir.tolerances.linear.get());
    assert_eq!(gaps(&ir), 0);
}

#[test]
fn a_chain_of_state_vertices_each_kept_by_a_miss_at_the_one_before_is_widened_in_its_delta() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let points = chained_corner_points(&ir);
    let evaluation = &mut ir.design.evaluations[0];
    let holder = evaluation.id.as_str().to_owned();
    evaluation.content.as_mut().unwrap().delta.records.points = points;
    assert!(gaps_on(&ir, &holder) > 0);
    let keys = [0, 1, 2].map(|corner| format!("{holder} {}", vertex_id(&ir, corner)));
    let ir = assert_widened_in_deltas(ir, &keys);
    let delta = &ir.design.evaluations[0].content.as_ref().unwrap().delta;
    assert_close(delta_vertex_tolerance(delta, 0), moved_corner_gap());
    assert_close(delta_vertex_tolerance(delta, 1), 0.015_625);
    assert_close(delta_vertex_tolerance(delta, 2), 0.011_718_75);
    assert_eq!(gaps_on(&ir, &holder), 0);
}
