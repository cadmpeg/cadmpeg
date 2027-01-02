// SPDX-License-Identifier: Apache-2.0

use super::super::{record, SketchSource};
use super::*;
use crate::writer::lower::Lineage;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::{DefiningRole, Operand, RadialMeasure};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::{Length, UnitVector3};
use cadmpeg_test_support::design::{self, arc, circle, entity_id, line};
use cadmpeg_test_support::losses::charged_kind;
use std::f64::consts::FRAC_PI_2;

const ARC_END_RESIDUAL_MM: f64 = 1.0e-9;

fn sketch(curves: Vec<PlanarCurve>) -> CadIr {
    let mut ir = design::cube();
    let frame = design::frame(UnitVector3::Z_AXIS);
    design::push_sketch(&mut ir, "Sketch", frame, curves);
    ir
}

fn origin_source(mode: DerivationMode) -> Derivation {
    let source = design::picked(PickTarget::Principal {
        entity: PrincipalEntity::Origin,
        container: None,
    });
    Derivation::new(mode, source)
}

fn define(ir: &mut CadIr, key: &str, form: EntityForm<Planar>, is_solved: bool) {
    let id = entity_id(key);
    let mut entities = ir.design.sketch_entities.iter_mut();
    let entity = entities.find(|entity| entity.id == id).unwrap();
    let solved = entity.definition.solved_curve().cloned();
    entity.definition = EntityDefinition::Defined {
        form: Box::new(form),
        solved: solved.filter(|_| is_solved),
    };
}

fn derive(ir: &mut CadIr, keys: &[&str], mode: &DerivationMode) {
    for key in keys {
        let derivation = Box::new(origin_source(mode.clone()));
        define(ir, key, EntityForm::Derived(derivation), true);
    }
}

fn project(ir: &mut CadIr, keys: &[&str]) {
    derive(ir, keys, &DerivationMode::Project);
}

fn write(ir: &CadIr) -> Result<(Value, Vec<LossNote>), CodecError> {
    let lineage = Lineage::default();
    let id = design::sketch_id("Sketch");
    let (written, _) = record(
        &SketchSource::new(ir),
        &id,
        1,
        "Sketch",
        false,
        false,
        &lineage,
    )?;
    let losses = lineage.losses.borrow().clone();
    Ok((written["sketch"].clone(), losses))
}

fn charged(losses: &[LossNote], code: SolidcraftLossCode) -> usize {
    charged_kind(losses, &code.kind()).len()
}

fn kinds(sketch: &Value) -> Vec<&str> {
    let constraints = sketch["constraints"].as_array().unwrap();
    constraints
        .iter()
        .map(|constraint| constraint["type"].as_str().unwrap())
        .collect()
}

fn is_fixed_point(sketch: &Value, curve: usize, field: &str) -> bool {
    let index = indexed_point(&sketch["curves"][curve][field]).unwrap();
    sketch["points"][index]["fixed"] == true
}

fn at(sketch: &Value, curve: usize, field: &str) -> [f64; 2] {
    let index = indexed_point(&sketch["curves"][curve][field]).unwrap();
    let position = &sketch["points"][index]["pos"];
    [0, 1].map(|axis| position[axis].as_f64().unwrap())
}

fn of(key: &str) -> Operand<Planar> {
    Operand::Entity(entity_id(key))
}

fn distance(a: &str, b: &str, value: f64) -> SketchRelation<Planar> {
    SketchRelation::Distance {
        a: of(a),
        b: of(b),
        along: None,
        doubled: None,
        value: Dimension::Literal(Length::new(value).unwrap()),
    }
}

fn horizontal(key: &str) -> SketchRelation<Planar> {
    SketchRelation::Horizontal {
        a: of(key),
        b: None,
    }
}

#[test]
fn projected_curves_are_fixed_beside_free_lines() {
    let mut ir = sketch(vec![
        line([20.0, 0.0], [30.0, 0.0]),
        line([0.0, 1.0], [8.0, 1.0]),
        circle([4.0, 12.0], 3.0),
        arc([-9.0, 5.0], 2.0, 0.0, FRAC_PI_2),
    ]);
    project(&mut ir, &["Sketch-1", "Sketch-2", "Sketch-3"]);
    ir.design.sketch_entities[2].construction = Some(true);
    let (written, losses) = write(&ir).unwrap();

    let curves = &written["curves"];
    assert_ne!(curves[0]["fixed"], true);
    assert!(!is_fixed_point(&written, 0, "a") && !is_fixed_point(&written, 0, "b"));
    for (curve, fields) in [(1, "ab"), (2, "c"), (3, "cab")] {
        assert_eq!(curves[curve]["fixed"], true);
        for field in fields.chars().map(String::from) {
            assert!(is_fixed_point(&written, curve, &field), "{curve} {field}");
        }
    }
    assert_eq!(at(&written, 1, "a"), [0.0, 1.0]);
    assert_eq!(at(&written, 1, "b"), [8.0, 1.0]);
    assert_eq!(at(&written, 2, "c"), [4.0, 12.0]);
    assert_eq!(curves[2]["r"], 3.0);
    assert_eq!(curves[2]["construction"], true);
    let [u, v] = at(&written, 3, "b");
    assert!((u + 9.0).hypot(v - 7.0) <= ARC_END_RESIDUAL_MM);

    let baked = SolidcraftLossCode::WriterSketchCurveBaked.kind();
    let notes = charged_kind(&losses, &baked);
    assert_eq!(notes.len(), 1);
    assert_eq!(losses.len(), 1);
    assert!(notes[0].contains(design::sketch_id("Sketch").as_str()));
}

#[test]
fn every_derivation_with_a_solved_curve_is_fixed() {
    let offset = DerivationMode::Offset {
        distance: Dimension::Literal(Length::new(1.5).unwrap()),
    };
    for mode in [
        offset,
        DerivationMode::Include,
        DerivationMode::Intersect,
        DerivationMode::Silhouette,
        DerivationMode::Native(NonBlankString::new("wrap").unwrap()),
    ] {
        let mut ir = sketch(vec![line([0.0, 1.5], [6.0, 1.5])]);
        derive(&mut ir, &["Sketch-0"], &mode);
        let (written, losses) = write(&ir).unwrap();
        assert_eq!(written["curves"][0]["fixed"], true);
        assert_eq!(
            charged(&losses, SolidcraftLossCode::WriterSketchCurveBaked),
            1
        );
    }
}

#[test]
fn a_projected_point_is_fixed() {
    let mut ir = sketch(vec![line([0.0, 5.0], [6.0, 5.0])]);
    design::push_defining_point(&mut ir, "Sketch", "corner", [2.0, 3.0], &[]);
    project(&mut ir, &["corner"]);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        distance("corner", "Sketch-0", 2.0),
    );
    let (written, losses) = write(&ir).unwrap();
    let gap = &written["constraints"][0];
    assert_eq!(gap["type"], "point_line_distance");
    assert!(gap["driven"].is_null());
    let point = &written["points"][indexed_point(&gap["p"]).unwrap()];
    assert_eq!(point["fixed"], true);
    assert_eq!(point["pos"], json!([2.0, 3.0]));
    assert_eq!(
        charged(&losses, SolidcraftLossCode::WriterSketchCurveBaked),
        1
    );
}

#[test]
fn a_dimension_from_a_projected_line_drives_a_free_line() {
    for ends in [["Sketch-0", "Sketch-1"], ["Sketch-1", "Sketch-0"]] {
        let mut ir = sketch(vec![
            line([0.0, 0.0], [10.0, 0.0]),
            line([0.0, 4.0], [10.0, 4.0]),
        ]);
        project(&mut ir, &["Sketch-0"]);
        design::push_constraint(&mut ir, "Sketch", "gap", distance(ends[0], ends[1], 4.0));
        let (written, losses) = write(&ir).unwrap();
        assert_eq!(kinds(&written), ["parallel", "point_line_distance"]);
        let gap = &written["constraints"][1];
        assert_eq!(gap["value"], 4.0);
        assert!(gap["driven"].is_null());
        assert!(!is_fixed_point(&written, 1, "a"));
        assert_eq!(
            charged(&losses, SolidcraftLossCode::WriterSketchRelationOmitted),
            0
        );
    }
}

#[test]
fn a_held_direction_needs_no_parallel_to_a_projected_line() {
    let mut ir = sketch(vec![
        line([0.0, 0.0], [10.0, 0.0]),
        line([0.0, 4.0], [10.0, 4.0]),
    ]);
    project(&mut ir, &["Sketch-0"]);
    design::push_constraint(&mut ir, "Sketch", "level", horizontal("Sketch-1"));
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        distance("Sketch-0", "Sketch-1", 4.0),
    );
    let (written, _) = write(&ir).unwrap();
    assert_eq!(kinds(&written), ["horizontal", "point_line_distance"]);
}

#[test]
fn relations_between_projected_lines_do_not_constrain() {
    let mut ir = sketch(vec![
        line([0.0, 0.0], [10.0, 0.0]),
        line([0.0, 4.0], [10.0, 4.0]),
    ]);
    project(&mut ir, &["Sketch-0", "Sketch-1"]);
    design::push_constraint(&mut ir, "Sketch", "level", horizontal("Sketch-0"));
    design::push_constraint(
        &mut ir,
        "Sketch",
        "along",
        SketchRelation::Parallel {
            a: of("Sketch-0"),
            b: of("Sketch-1"),
        },
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        distance("Sketch-0", "Sketch-1", 4.0),
    );
    let (written, losses) = write(&ir).unwrap();
    assert_eq!(kinds(&written), ["point_line_distance"]);
    let gap = &written["constraints"][0];
    assert_eq!((&gap["driven"], &gap["id"]), (&json!(true), &json!("k1")));
    let omitted = SolidcraftLossCode::WriterSketchRelationOmitted.kind();
    let notes = charged_kind(&losses, &omitted);
    assert_eq!(notes.len(), 2);
    for (note, keys) in notes.iter().zip([&["level", "along"][..], &["gap"][..]]) {
        assert!(keys.iter().all(|key| note.contains(key)), "{note}");
    }
}

#[test]
fn a_dimension_that_no_record_holds_between_projected_lines_is_left_out() {
    let mut ir = sketch(vec![
        line([0.0, 0.0], [10.0, 0.0]),
        line([0.0, 4.0], [10.0, 9.0]),
    ]);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "gap",
        distance("Sketch-0", "Sketch-1", 4.0),
    );
    assert!(matches!(write(&ir), Err(CodecError::NotImplemented(_))));
    project(&mut ir, &["Sketch-0"]);
    assert!(matches!(write(&ir), Err(CodecError::NotImplemented(_))));
    project(&mut ir, &["Sketch-1"]);
    let (written, losses) = write(&ir).unwrap();
    assert!(kinds(&written).is_empty());
    assert_eq!(
        charged(&losses, SolidcraftLossCode::WriterSketchRelationOmitted),
        1
    );
}

#[test]
fn a_driven_dimension_does_not_name_its_parameter() {
    let curve = json!({"type": "line", "a": 1, "b": 2, "fixed": true});
    let fixed = Fixed::of(BTreeSet::new(), &[curve]);
    let mut constraints = vec![
        json!({"id": "k1", "type": "radius", "c": 4, "value": 2.0, "param": "bore"}),
        json!({"id": "k2", "type": "length", "l": 0, "value": 5.0, "param": "width"}),
        json!({"id": "k3", "type": "radius", "c": 4, "value": 2.0, "param": "bore"}),
    ];
    let mut redundant = Redundant::default();
    redundant.settle(&fixed, "width", 1, &mut constraints);
    assert_eq!(
        constraints,
        [
            json!({"id": "k1", "type": "radius", "c": 4, "value": 2.0, "param": "bore"}),
            json!({"id": "k2", "type": "length", "l": 0, "value": 5.0, "driven": true}),
            json!({"id": "k3", "type": "radius", "c": 4, "value": 2.0, "param": "bore"}),
        ]
    );
    assert_eq!(redundant.measured, ["width"]);
    assert!(redundant.omitted.is_empty());
}

#[test]
fn a_circle_about_a_projected_centre_keeps_its_radius_dimension() {
    let mut ir = sketch(vec![circle([3.0, 2.0], 5.0), circle([3.0, 2.0], 1.0)]);
    let centre = DefiningRole::Center;
    design::push_defining_point(
        &mut ir,
        "Sketch",
        "centre",
        [3.0, 2.0],
        &[("Sketch-0", centre.clone()), ("Sketch-1", centre)],
    );
    project(&mut ir, &["Sketch-0"]);
    for (key, value) in [("Sketch-0", 5.0), ("Sketch-1", 1.0)] {
        design::push_constraint(
            &mut ir,
            "Sketch",
            key,
            SketchRelation::Radial {
                of: entity_id(key),
                measure: RadialMeasure::Radius,
                value: Dimension::Literal(Length::new(value).unwrap()),
            },
        );
    }
    let (written, _) = write(&ir).unwrap();
    assert_eq!(written["curves"][0]["c"], written["curves"][1]["c"]);
    assert!(is_fixed_point(&written, 1, "c"));
    assert_ne!(written["curves"][1]["fixed"], true);
    assert_eq!(written["constraints"][0]["driven"], true);
    assert!(written["constraints"][1]["driven"].is_null());
}

#[test]
fn an_equal_set_ties_a_free_line_to_projected_lines_once() {
    let mut ir = sketch(vec![
        line([0.0, 0.0], [5.0, 0.0]),
        line([0.0, 2.0], [5.0, 2.0]),
        line([0.0, 4.0], [5.0, 4.0]),
    ]);
    project(&mut ir, &["Sketch-0", "Sketch-2"]);
    design::push_constraint(
        &mut ir,
        "Sketch",
        "same",
        SketchRelation::Equal {
            members: ["Sketch-0", "Sketch-1", "Sketch-2"].map(of).to_vec(),
        },
    );
    let (written, losses) = write(&ir).unwrap();
    assert_eq!(kinds(&written), ["equal"]);
    let equal = &written["constraints"][0];
    assert_eq!((&equal["a"], &equal["b"]), (&json!(2), &json!(1)));
    assert_eq!(
        charged(&losses, SolidcraftLossCode::WriterSketchRelationOmitted),
        1
    );
}

#[test]
fn a_free_end_at_a_projected_corner_is_joined_once() {
    let mut ir = sketch(vec![
        line([10.0, 0.0], [4.0, 7.0]),
        line([0.0, 0.0], [10.0, 0.0]),
        line([10.0, 0.0], [10.0, 5.0]),
    ]);
    project(&mut ir, &["Sketch-1", "Sketch-2"]);
    let (written, losses) = write(&ir).unwrap();
    assert_eq!(kinds(&written), ["coincident"]);
    assert_eq!(
        charged(&losses, SolidcraftLossCode::WriterSketchJointAssumed),
        1
    );
}

#[test]
fn a_free_line_between_projected_ends_is_fixed() {
    let mut ir = sketch(vec![
        line([0.0, 0.0], [0.0, 5.0]),
        line([8.0, 0.0], [8.0, 5.0]),
        line([0.0, 5.0], [8.0, 5.0]),
    ]);
    for (key, at, roles) in [
        (
            "left",
            [0.0, 5.0],
            [
                ("Sketch-0", DefiningRole::End),
                ("Sketch-2", DefiningRole::Start),
            ],
        ),
        (
            "right",
            [8.0, 5.0],
            [
                ("Sketch-1", DefiningRole::End),
                ("Sketch-2", DefiningRole::End),
            ],
        ),
    ] {
        design::push_defining_point(&mut ir, "Sketch", key, at, &roles);
    }
    project(&mut ir, &["Sketch-0", "Sketch-1"]);
    design::push_constraint(&mut ir, "Sketch", "level", horizontal("Sketch-2"));
    design::push_constraint(
        &mut ir,
        "Sketch",
        "span",
        SketchRelation::Length {
            of: vec![entity_id("Sketch-2")],
            value: Dimension::Literal(Length::new(8.0).unwrap()),
        },
    );
    let (written, _) = write(&ir).unwrap();
    assert!(is_fixed_point(&written, 2, "a") && is_fixed_point(&written, 2, "b"));
    assert_eq!(kinds(&written), ["length"]);
    assert_eq!(written["constraints"][0]["driven"], true);
}

#[test]
fn a_fixed_relation_adds_nothing_to_a_projected_curve() {
    let mut ir = sketch(vec![line([0.0, 1.0], [5.0, 1.0])]);
    let start = [("Sketch-0", DefiningRole::Start)];
    design::push_defining_point(&mut ir, "Sketch", "start", [0.0, 1.0], &start);
    project(&mut ir, &["Sketch-0"]);
    for key in ["Sketch-0", "start"] {
        design::push_constraint(
            &mut ir,
            "Sketch",
            key,
            SketchRelation::Fixed { of: of(key) },
        );
    }
    let (written, losses) = write(&ir).unwrap();
    assert!(kinds(&written).is_empty());
    assert_eq!(losses.len(), 1);
}

#[test]
fn a_curve_without_a_solved_derivation_is_refused() {
    let form = EntityForm::Derived(Box::new(origin_source(DerivationMode::Project)));
    let native = EntityForm::Native(NonBlankString::new("trace").unwrap());
    for (form, is_solved) in [(form, false), (native, true)] {
        let mut ir = sketch(vec![line([0.0, 0.0], [5.0, 0.0])]);
        define(&mut ir, "Sketch-0", form, is_solved);
        assert!(matches!(write(&ir), Err(CodecError::NotImplemented(_))));
    }
}

#[test]
fn a_sketch_without_a_derived_curve_has_no_mark_and_no_report() {
    let mut ir = sketch(vec![
        line([0.0, 0.0], [10.0, 0.0]),
        line([0.0, 4.0], [10.0, 4.0]),
    ]);
    design::push_defining_point(
        &mut ir,
        "Sketch",
        "start",
        [0.0, 0.0],
        &[("Sketch-0", DefiningRole::Start)],
    );
    for (key, relation) in [
        ("pin", SketchRelation::Fixed { of: of("start") }),
        ("level", horizontal("Sketch-0")),
        ("gap", distance("Sketch-0", "Sketch-1", 4.0)),
    ] {
        design::push_constraint(&mut ir, "Sketch", key, relation);
    }
    let (written, losses) = write(&ir).unwrap();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        kinds(&written),
        ["fix", "horizontal", "parallel", "point_line_distance"]
    );
    let points = written["points"].as_array().unwrap();
    assert!(points.iter().skip(1).all(|point| point["fixed"].is_null()));
    let curves = written["curves"].as_array().unwrap();
    assert!(curves.iter().all(|curve| curve["fixed"].is_null()));
}

#[test]
fn a_distance_of_lines_that_lie_far_along_each_other_is_not_widened() {
    let written = |value: f64| {
        let mut ir = sketch(vec![
            line([0.0, 0.0], [1.0, 0.0]),
            line([101.0, 1.0], [102.0, 1.0]),
        ]);
        design::push_constraint(
            &mut ir,
            "Sketch",
            "gap",
            distance("Sketch-0", "Sketch-1", value),
        );
        let (written, losses) = write(&ir).unwrap();
        let omitted = charged(&losses, SolidcraftLossCode::WriterSketchRelationOmitted);
        (written["constraints"].as_array().unwrap().len(), omitted)
    };
    // A held distance of lines is a parallel and a point-line distance.
    assert_eq!(written(1.0), (2, 0));
    assert_eq!(written(1.015), (0, 1));
}
