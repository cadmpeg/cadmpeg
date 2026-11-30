// SPDX-License-Identifier: Apache-2.0
//! The operands that are curves of a sketch (§6.1).

use cadmpeg_core::json;

use super::*;
use crate::design::ops::sketch::{EntityForm, SketchOffset};
use crate::design::selection::PrincipalEntity;

const TANGENT: &str = "a Tangent or Curvature operand is no curve";

fn related(relation: SketchRelation<Planar>) -> CadIr {
    let mut ir = sketched();
    ir.design.sketch_constraints.push(constraint("c", relation));
    ir
}

fn finds(ir: &CadIr, fragment: &str) -> bool {
    design_findings(ir)
        .iter()
        .any(|finding| finding.severity == Severity::Error && finding.message.contains(fragment))
}

#[test]
fn tangent_and_curvature_hold_between_curves() {
    let tangent = |a, b| {
        related(SketchRelation::Tangent {
            a,
            b,
            contact: None,
        })
    };
    let axis = || Operand::Frame(PrincipalEntity::XAxis);
    assert!(!finds(&tangent(operand("line"), axis()), TANGENT));
    assert!(finds(&tangent(operand("line"), operand("start")), TANGENT));
    assert!(finds(
        &tangent(Operand::Frame(PrincipalEntity::Origin), operand("line")),
        TANGENT
    ));
    let curvature = related(SketchRelation::Curvature {
        a: operand("start"),
        b: axis(),
        contact: None,
    });
    assert!(finds(&curvature, TANGENT));
}

#[test]
fn an_offset_relates_curves() {
    let offset = |source: &str, result: &str| {
        let pair = [source, result].map(|key| id("sketch-entity", key));
        let mut ir = related(SketchRelation::Offset(SketchOffset {
            pairs: vec![pair],
            distance: Dimension::Literal(length(1.0)),
        }));
        let line = PlanarCurve::Line {
            start: point(0.0, 1.0),
            end: point(1.0, 1.0),
        };
        ir.design
            .sketch_entities
            .push(sketch_entity("other", line, Vec::new()));
        ir
    };
    assert!(!finds(&offset("line", "other"), "which is no curve"));
    assert!(finds(
        &offset("line", "end"),
        "entity test:design:sketch-entity#end, which is no curve"
    ));
    assert!(finds(
        &offset("start", "other"),
        "entity test:design:sketch-entity#start, which is no curve"
    ));
}

#[test]
fn a_text_runs_along_a_curve_and_fits_a_frame_of_no_text() {
    let text = |layout: serde_json::Value| {
        let form: EntityForm<Planar> = cadmpeg_core::serde_erase::json::from_value(json!({
            "kind": "text",
            "value": {"text": {"content": "label"}, "layout": layout}
        }))
        .unwrap();
        let mut ir = sketched();
        let mut entity = sketch_entity("text", PlanarCurve::Point(point(0.0, 0.0)), Vec::new());
        entity.definition = EntityDefinition::Defined {
            form: Box::new(form),
            solved: None,
        };
        ir.design.sketch_entities.push(entity);
        ir
    };
    let path = |key: &str| {
        text(
            json!({"kind": "path", "value": {"curve": format!("test:design:sketch-entity#{key}")}}),
        )
    };
    let along = "a text layout runs along entity";
    assert!(!finds(&path("line"), along));
    assert!(finds(&path("start"), along));
    assert!(finds(&path("text"), along));
    let frame = |key: &str| {
        text(json!({"kind": "frame", "value": [format!("test:design:sketch-entity#{key}")]}))
    };
    let names = "a text layout's frame names entity";
    assert!(!finds(&frame("line"), names));
    assert!(finds(&frame("text"), names));
}
