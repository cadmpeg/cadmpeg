// SPDX-License-Identifier: Apache-2.0
//! A `Fold` input's edges in the fixture cube's current state.

use cadmpeg_core::serde_erase::json;

use cadmpeg_core::json;
use serde_json::Value;

use cadmpeg_ir::test_support::design::document;

use super::super::fixture::apart;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{CurveGeometry, PlacedCurve, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::EdgeCarrier;
use cadmpeg_ir::transform::Transform;

fn edge_pick(ir: &CadIr, key: usize, edge: usize) -> Value {
    json!({
        "target": {"kind": "native", "value": {}},
        "native": {"codec": "test", "value": {"kind": "text", "value": format!("edge{key}")}},
        "resolved": [{"kind": "edge", "value": ir.geometry.edges[edge].id.as_str()}]
    })
}

fn folded(edges: [usize; 4]) -> CadIr {
    let mut ir = document();
    let picks: Vec<Value> = edges
        .iter()
        .enumerate()
        .map(|(key, edge)| edge_pick(&ir, key, *edge))
        .collect();
    ir.design.features[0].definition.operation = json::from_value(json!({"kind": "datum", "value": {
        "element": {"kind": "frame", "value": {
            "inputs": [{
                "role": {"subject": "whole", "relation": {"kind": "fold"}},
                "reference": {"kind": "picks", "value": {"at": {"kind": "current"}, "picks": {"kind": "named", "value": picks}}}
            }],
            "after": [],
            "resolved_in": {}
        }},
        "native_options": {},
        "source_settings": {}
    }}))
    .unwrap();
    ir
}

fn corner(ir: &CadIr) -> (usize, usize, usize) {
    let vertex = ir.geometry.edges[0].start().unwrap();
    let at: Vec<usize> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| edge.vertices().any(|end| end == vertex))
        .map(|(index, _)| index)
        .collect();
    (at[0], at[1], at[2])
}

fn fold_errors(ir: &CadIr) -> Vec<String> {
    crate::validate::design::fixture::design_rule_findings(
        ir,
        "design.fold-straight-edge-picks",
        Some(Severity::Error),
    )
    .into_iter()
    .map(|finding| finding.message)
    .collect()
}

#[test]
fn fold_edges_share_one_end_vertex_and_lie_in_one_plane() {
    let ir = document();
    let (first, second, third) = corner(&ir);
    assert!(fold_errors(&folded([first, second, first, second])).is_empty());
    let errors = fold_errors(&folded([first, second, third, first]));
    assert!(
        errors
            .iter()
            .any(|message| message.contains("do not lie in one plane")),
        "{errors:?}"
    );
    let errors = fold_errors(&folded([0, apart(&ir), 0, apart(&ir)]));
    assert!(
        errors
            .iter()
            .any(|message| message.contains("do not share one end vertex")),
        "{errors:?}"
    );
}

fn conic_on(ir: &mut CadIr, edge: usize, placed: bool) {
    let (EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _)) =
        ir.geometry.edges[edge].carrier.clone()
    else {
        panic!("the fixture's edges lie on curves");
    };
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    let mut carrier = SolvedCurveGeometry::Circle(circle);
    if placed {
        carrier = SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(
                Box::new(carrier),
                Transform::affine([
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .unwrap(),
            )
            .unwrap(),
        );
    }
    let record = ir
        .geometry
        .curves
        .iter_mut()
        .find(|record| record.id == curve)
        .unwrap();
    record.geometry = CurveGeometry::Solved(carrier);
}

#[test]
fn a_fold_refuses_a_placed_conic() {
    let ir = document();
    let (first, second, _) = corner(&ir);
    let mut plain = folded([first, second, first, second]);
    assert!(fold_errors(&plain).is_empty());
    conic_on(&mut plain, first, false);
    let errors = fold_errors(&plain);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("not straight")),
        "{errors:?}"
    );
    let mut placed = folded([first, second, first, second]);
    conic_on(&mut placed, first, true);
    let errors = fold_errors(&placed);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("not straight")),
        "{errors:?}"
    );
}

#[test]
fn a_fold_refuses_a_curved_nurbs_edge() {
    let mut ir = document();
    let (first, second, _) = corner(&ir);
    ir = folded([first, second, first, second]);
    let (EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _)) =
        &ir.geometry.edges[first].carrier
    else {
        panic!("the fixture's edges lie on curves");
    };
    let nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let record = ir
        .geometry
        .curves
        .iter_mut()
        .find(|record| record.id == *curve)
        .unwrap();
    record.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
    let errors = fold_errors(&ir);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("not straight")),
        "{errors:?}"
    );
}
