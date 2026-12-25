// SPDX-License-Identifier: Apache-2.0
//! Which points a sketch keeps, and which curves share one.

use cadmpeg_core::json;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Operand, Planar, PlanarCurve, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

use super::sketch_writer::generate;
use crate::test_support::design_ir;

fn sketch_document(points: &Value, curves: &Value, constraints: &Value) -> Value {
    json!({"format": "solidcraft/87", "name": "Lines", "units": "mm", "params": [],
        "features": [{"id": 1, "name": "Sketch", "suppressed": false, "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": points, "curves": curves, "constraints": constraints}}]})
}

fn geometry(entity: &SketchEntity<Planar>) -> &PlanarCurve {
    let EntityDefinition::Free(curve) = &entity.definition else {
        panic!("a defined entity");
    };
    curve
}

fn count(ir: &CadIr, wanted: impl Fn(&PlanarCurve) -> bool) -> usize {
    ir.design
        .sketch_entities
        .iter()
        .filter(|entity| wanted(geometry(entity)))
        .count()
}

/// Checks `ir`: a 3-4-5 infinite line through (1, 1) that a segment starts on.
fn check_infinite_line(ir: &CadIr) {
    let validation = cadmpeg_ir::validate::validate_neutral(ir).unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
    let (line, through, direction) = ir
        .design
        .sketch_entities
        .iter()
        .find_map(|entity| match geometry(entity) {
            PlanarCurve::InfiniteLine { through, direction } => Some((entity, through, direction)),
            _ => None,
        })
        .expect("an infinite line");
    let [du, dv] = direction.get();
    assert!((du - 0.6).abs() < 1.0e-12 && (dv - 0.8).abs() < 1.0e-12);
    let through = through.get();
    assert!(((through.u - 1.0) * dv - (through.v - 1.0) * du).abs() < 1.0e-12);
    assert_eq!(line.construction, Some(true));
    // The ends of the segment. The other point of the line has no use.
    assert_eq!(count(ir, |curve| matches!(curve, PlanarCurve::Point(_))), 2);
    assert_eq!(
        count(ir, |curve| matches!(curve, PlanarCurve::Line { .. })),
        1
    );
    let on_line = ir
        .design
        .sketch_constraints
        .iter()
        .filter(|constraint| {
            matches!(&constraint.relation, SketchRelation::Coincident { a: Operand::Entity(_), b }
                if *b == Operand::Entity(line.id.clone()))
        })
        .count();
    assert_eq!(on_line, 1);
}

#[test]
fn an_infinite_line_has_no_ends_and_survives_a_write() {
    let document = sketch_document(
        &json!([{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "p1", "pos": [1.0, 1.0]},
            {"id": "p2", "pos": [4.0, 5.0]}, {"id": "p3", "pos": [9.0, 1.0]}]),
        &json!([{"id": "l1", "type": "line", "a": 1, "b": 2, "infinite": true, "construction": true},
            {"id": "l2", "type": "line", "a": 2, "b": 3}]),
        &json!([]),
    );
    let mut ir = design_ir(&document);
    check_infinite_line(&ir);
    ir.source = None;
    let written = generate(&ir);
    let curve = written["features"][0]["sketch"]["curves"]
        .as_array()
        .unwrap()
        .iter()
        .find(|curve| curve["infinite"] == true)
        .expect("an infinite line record");
    assert_eq!(curve["type"], "line");
    assert_eq!(curve["construction"], true);
    let mut again = design_ir(&written);
    check_infinite_line(&again);
    again.source = None;
    assert_eq!(
        generate(&again)["features"][0]["sketch"]["points"]
            .as_array()
            .unwrap()
            .len(),
        written["features"][0]["sketch"]["points"]
            .as_array()
            .unwrap()
            .len()
    );
}

#[test]
fn an_infinite_line_through_the_origin_stays_on_it() {
    let document = sketch_document(
        &json!([{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "p1", "pos": [0.0, 7.0]}]),
        &json!([{"id": "l1", "type": "line", "a": 0, "b": 1, "infinite": true}]),
        &json!([]),
    );
    let ir = design_ir(&document);
    assert_eq!(ir.design.sketch_entities.len(), 1);
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("{:?}", ir.design.sketch_constraints);
    };
    assert_eq!(
        constraint.relation,
        SketchRelation::Coincident {
            a: Operand::Frame(PrincipalEntity::Origin),
            b: Operand::Entity(ir.design.sketch_entities[0].id.clone()),
        }
    );
}

#[test]
fn a_middle_or_a_length_of_an_infinite_line_stays_native() {
    let document = sketch_document(
        &json!([{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "p1", "pos": [1.0, 1.0]},
            {"id": "p2", "pos": [4.0, 5.0]}, {"id": "p3", "pos": [2.5, 3.0]}]),
        &json!([{"id": "l1", "type": "line", "a": 1, "b": 2, "infinite": true}]),
        &json!([{"id": "k1", "type": "midpoint", "p": 3, "l": 0},
            {"id": "k2", "type": "length", "l": 0, "value": 5.0}]),
    );
    let ir = design_ir(&document);
    let validation = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
    let relations: Vec<_> = ir
        .design
        .sketch_constraints
        .iter()
        .map(|constraint| &constraint.relation)
        .collect();
    assert_eq!(relations.len(), 2, "{relations:?}");
    assert!(relations
        .iter()
        .all(|relation| matches!(relation, SketchRelation::Native { .. })));
}

#[test]
fn a_point_of_two_infinite_lines_holds_them_together() {
    let document = sketch_document(
        &json!([{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "p1", "pos": [7.0, 7.0]},
            {"id": "p2", "pos": [9.0, 7.0]}, {"id": "p3", "pos": [7.0, 9.0]}]),
        &json!([{"id": "l1", "type": "line", "a": 1, "b": 2, "infinite": true},
            {"id": "l2", "type": "line", "a": 1, "b": 3, "infinite": true}]),
        &json!([]),
    );
    let mut ir = design_ir(&document);
    for _ in 0..2 {
        let validation = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
        assert!(validation.is_ok(), "{:?}", validation.findings);
        let points: Vec<_> = ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| matches!(geometry(entity), PlanarCurve::Point(_)))
            .collect();
        let [joint] = points.as_slice() else {
            panic!("{points:?}");
        };
        assert_eq!(joint.construction, Some(true));
        let held: Vec<_> = ir
            .design
            .sketch_constraints
            .iter()
            .map(|constraint| constraint.relation.clone())
            .collect();
        let lines = ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| matches!(geometry(entity), PlanarCurve::InfiniteLine { .. }));
        let expected: Vec<_> = lines
            .map(|line| SketchRelation::Coincident {
                a: Operand::Entity(joint.id.clone()),
                b: Operand::Entity(line.id.clone()),
            })
            .collect();
        assert_eq!(expected.len(), 2);
        assert_eq!(held, expected);
        ir.source = None;
        ir = design_ir(&generate(&ir));
    }
}
