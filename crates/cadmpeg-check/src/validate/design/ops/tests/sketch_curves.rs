// SPDX-License-Identifier: Apache-2.0
//! The operands that are curves of a sketch (§6.1).

use cadmpeg_core::json;

use cadmpeg_ir::report::Severity;

use super::*;
use cadmpeg_ir::design::ops::sketch::{EntityForm, SketchOffset};
use cadmpeg_ir::design::selection::PrincipalEntity;

const TANGENT: &str = "design.tangent-curvature-operand-no-curve";

fn related(relation: SketchRelation<Planar>) -> CadIr {
    let mut ir = sketched();
    ir.design.sketch_constraints.push(constraint("c", relation));
    ir
}

fn finds(ir: &CadIr, rule: &str) -> bool {
    design_findings(ir)
        .iter()
        .any(|finding| finding.severity == Severity::Error && finding.rule.as_str() == rule)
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
            ..SketchOffset::new(Dimension::Literal(length(1.0)))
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
    assert!(!finds(
        &offset("line", "other"),
        "design.offset-member-no-curve"
    ));
    assert!(finds(
        &offset("line", "end"),
        "design.offset-member-no-curve"
    ));
    assert!(finds(
        &offset("start", "other"),
        "design.offset-member-no-curve"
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
    let along = "design.text-path-no-curve";
    assert!(!finds(&path("line"), along));
    assert!(finds(&path("start"), along));
    assert!(finds(&path("text"), along));
    let frame = |key: &str| {
        text(json!({"kind": "frame", "value": [format!("test:design:sketch-entity#{key}")]}))
    };
    let names = "design.text-frame-names-text";
    assert!(!finds(&frame("line"), names));
    assert!(finds(&frame("text"), names));
}

#[test]
fn the_first_radius_of_an_ellipse_is_its_greater_one() {
    let exceeds = "design.ellipse-second-radius-exceeds-first";
    let ellipse = |major: f64, minor: f64| PlanarCurve::Ellipse {
        center: point(0.0, 0.0),
        major: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [positive(major), positive(minor)],
        range: None,
    };
    let sketch = |definition: EntityDefinition<Planar>| {
        let mut ir = sketched();
        let mut entity = sketch_entity("ellipse", ellipse(2.0, 1.0), Vec::new());
        entity.definition = definition;
        ir.design.sketch_entities.push(entity);
        ir
    };
    let free = |major, minor| sketch(EntityDefinition::Free(ellipse(major, minor)));
    assert!(!finds(&free(2.0, 1.0), exceeds));
    assert!(!finds(&free(2.0, 2.0), exceeds));
    assert!(finds(&free(1.0, 2.0), exceeds));
    let solved = |major, minor| {
        sketch(EntityDefinition::Defined {
            form: Box::new(EntityForm::Native(cadmpeg_core::nonblank_literal!("test"))),
            solved: Some(ellipse(major, minor)),
        })
    };
    assert!(!finds(&solved(2.0, 1.0), exceeds));
    assert!(finds(&solved(1.0, 2.0), exceeds));
}
