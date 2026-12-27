// SPDX-License-Identifier: Apache-2.0
//! A part beside an external document that no occurrence places.

use super::stored_base::{append_body, box_geometry, remember_records, retarget};
use super::*;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};

/// `base` with an external document that no occurrence places.
fn with_source(base: &CadIr) -> CadIr {
    let mut ir = base.clone();
    let mut source = ProductDefinition::new(
        "synthetic:test:product#source".try_into().unwrap(),
        Storage::External(ExternalDocument::default()),
    );
    source.label = Some("Source".to_owned());
    ir.model.product_definitions.push(source);
    ir
}

fn build(ir: &CadIr) -> Result<BuiltDocument, CodecError> {
    built_document(ir, Encoding::Json, Some(test_step_exporter))
}

/// The document of `built` without its components.
fn part(built: &BuiltDocument) -> Value {
    let mut document = built.document.clone();
    document.as_object_mut().unwrap().remove("components");
    document
}

fn source_component() -> Value {
    json!([{"id": 1, "name": "Source", "parent": 0}])
}

/// States that the geometry of `ir` is current after its last feature.
fn state_current(ir: CadIr) -> CadIr {
    let last = ir.design.features.last().unwrap().id.clone();
    state_after(ir, last, EvaluationStatus::Current)
}

fn state_after(mut ir: CadIr, feature: FeatureId, status: EvaluationStatus) -> CadIr {
    ir.design.scopes[0].current = vec![CurrentState {
        bodies: ir.model.product_definitions[0].bodies.clone(),
        ..CurrentState::new(Position::After(Member::Feature(feature)), status)
    }];
    ir
}

/// An extrusion of two rectangles, which makes two bodies.
fn two_rectangles() -> CadIr {
    let square =
        |x: f64| design::polygon(&[[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]]);
    let mut ir = design::cube();
    append_body(&mut ir, second_box());
    design::push_sketch(
        &mut ir,
        "Rectangles",
        design::frame(UnitVector3::Z_AXIS),
        [square(0.0), square(30.0)].concat(),
    );
    design::push_extrusion(&mut ir, "Boss", "Rectangles", Boolean::NewBody, 10.0);
    ir
}

/// [`two_rectangles`] rolled back to before a later sketch.
fn rolled_back() -> CadIr {
    let mut ir = two_rectangles();
    design::push_sketch(
        &mut ir,
        "Later",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [5.0, 0.0], [5.0, 5.0], [0.0, 5.0]]),
    );
    let root = ir.design.scopes[0].roots[0].clone();
    for container in &mut ir.design.containers {
        if container.id() == &root {
            let Container::Ordered { rollback, .. } = container else {
                panic!("ordered root");
            };
            *rollback = Some(Rollback::Before(Member::Feature(design::feature_id(
                "Later",
            ))));
        }
    }
    state_after(ir, design::feature_id("Boss"), EvaluationStatus::Current)
}

fn second_box() -> Topology {
    box_geometry([10.0, 10.0, 10.0], [30.0, 0.0, 0.0])
}

fn third_box() -> Topology {
    let mut geometry = box_geometry([5.0, 5.0, 5.0], [60.0, 0.0, 0.0]);
    let body = "synthetic:test:body#third".try_into().unwrap();
    retarget(&mut geometry, &body);
    geometry
}

/// States that no feature makes the last body of `ir`.
fn unproduced_last(ir: CadIr) -> CadIr {
    let mut ir = state_current(ir);
    let last = ir.design.scopes[0].current[0].bodies.pop().unwrap();
    ir.design.scopes[0].unproduced.insert(last);
    ir
}

/// [`two_rectangles`] and an extrusion of one square after it.
fn two_rectangles_and_a_square() -> CadIr {
    let mut ir = two_rectangles();
    design::push_sketch(
        &mut ir,
        "Square",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[60.0, 0.0], [65.0, 0.0], [65.0, 5.0], [60.0, 5.0]]),
    );
    design::push_extrusion(&mut ir, "Pad", "Square", Boolean::NewBody, 5.0);
    append_body(&mut ir, third_box());
    ir
}

fn assert_refused(ir: &CadIr) {
    let Err(CodecError::NotImplemented(reason)) = build(ir) else {
        panic!("a feature makes more bodies than the writer counts")
    };
    let expected = "has bodies without a producing feature";
    assert!(reason.ends_with(expected), "{reason}");
}

/// An extrusion of one rectangle beside a body for which the design states no
/// feature.
fn extrusion_and_box() -> CadIr {
    let mut ir = design::cube_with_extrusion();
    append_body(&mut ir, second_box());
    ir
}

/// An external document that no occurrence places changes no feature of these
/// parts. A loss names a part with more bodies than the writer counts.
#[test]
fn an_unplaced_external_document_adds_only_its_component_to_a_part() {
    let edited = state_after(
        two_rectangles(),
        design::feature_id("Boss"),
        EvaluationStatus::Stale,
    );
    for (base, assumed) in [
        (state_current(design::cube_with_extrusion()), false),
        (state_current(two_rectangles()), true),
        (state_current(extrusion_and_box()), true),
        (edited, true),
        (rolled_back(), true),
    ] {
        let expected = build(&base).unwrap();
        assert!(expected.document.get("components").is_none());
        let mut built = build(&with_source(&base)).unwrap();
        assert_eq!(built.frozen_imports, 0);
        assert_eq!(built.document["components"], source_component());
        assert_eq!(part(&built), part(&expected));
        let code = SolidcraftLossCode::WriterFeatureBodiesAssumed.kind();
        let count = built.losses.len();
        built.losses.retain(|loss| loss.code != code);
        assert_eq!(count - built.losses.len(), usize::from(assumed));
        assert_eq!(built.losses, expected.losses);
    }
}

/// A body that no feature makes is not left out: the document is refused.
#[test]
fn a_part_with_an_unproduced_body_is_refused_beside_an_external_document() {
    assert_refused(&with_source(&unproduced_last(two_rectangles())));
}

/// A definition of the design itself is a component, and its owner is no part.
#[test]
fn an_embedded_definition_keeps_the_body_count_of_a_component() {
    let mut ir = with_source(&state_current(two_rectangles()));
    ir.model.product_definitions[1].storage = Storage::Embedded;
    assert_refused(&ir);
}

/// Only the last feature that changes a body can make more bodies than the
/// writer counts. The state after each earlier one is stated and has the bodies
/// that the writer counts.
#[test]
fn only_the_last_feature_of_a_part_makes_several_bodies_beside_an_external_document() {
    let base = with_source(&state_current(two_rectangles_and_a_square()));
    assert_refused(&base);
    let after_boss = |bodies: &[Topology]| {
        let mut ir = base.clone();
        let mut stated = design::cube();
        stated.geometry = bodies[0].clone();
        for body in &bodies[1..] {
            append_body(&mut stated, body.clone());
        }
        remember_records(&mut ir, "Boss", stated.geometry);
        ir
    };
    let first = design::cube().geometry;
    assert_refused(&after_boss(&[first.clone(), second_box()]));
    let built = build(&after_boss(&[first])).unwrap();
    assert_eq!(built.frozen_imports, 0);
    assert_eq!(built.document["features"].as_array().unwrap().len(), 4);
}

fn suppressed(mut ir: CadIr, feature: &str) -> CadIr {
    design::feature(&mut ir, feature).suppressed = Some(Dimension::Literal(true));
    ir
}

/// A suppressed feature makes no body.
#[test]
fn a_suppressed_feature_makes_no_body_of_a_part_beside_an_external_document() {
    let ir = suppressed(state_current(design::cube_with_extrusion()), "Boss");
    assert_refused(&with_source(&ir));
}

/// The state after the last feature that changes a body does not hold the body
/// that no feature makes.
#[test]
fn a_stated_last_state_holds_each_body_of_a_part_beside_an_external_document() {
    let mut ir = with_source(&state_current(extrusion_and_box()));
    remember_records(&mut ir, "Boss", design::cube().geometry);
    assert_refused(&ir);
}

/// The writer knows one name for the bodies of the last feature, so a record
/// after it, also a suppressed one, cannot name one of them.
#[test]
fn a_record_after_several_bodies_names_none_of_them_beside_an_external_document() {
    let mut ir = two_rectangles();
    design::push_sketch(
        &mut ir,
        "Square",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]]),
    );
    let of_boss = TopoName::made_body(design::feature_id("Boss"), Some(1));
    let target =
        Picks::Named(Members::new(vec![Picked::new(PickTarget::Entity(of_boss))]).unwrap());
    let cut = Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(Selection::new(Anchor::Input, target))),
    };
    design::push_extrusion(&mut ir, "Cut", "Square", cut, 5.0);
    let ir = suppressed(state_current(ir), "Cut");
    let plain = build(&ir).unwrap();
    assert_eq!(plain.document["features"][3]["targets"], json!(["Body1"]));
    assert_refused(&with_source(&ir));
}

/// The state after a feature is that of its container, and the writer counts
/// the bodies of all of them.
#[test]
fn features_of_two_containers_keep_the_body_count_beside_an_external_document() {
    let mut ir = with_source(&state_current(two_rectangles_and_a_square()));
    remember_records(&mut ir, "Boss", design::cube().geometry);
    assert!(build(&ir).is_ok());
    let other = cadmpeg_ir::design::ids::ContainerId::mint("synthetic:test:container#other");
    let mut container = ir.design.containers[0].clone();
    let later = design::members(&mut ir).split_off(2);
    let Container::Ordered { id, members, .. } = &mut container else {
        panic!("ordered root");
    };
    *id = other.unwrap();
    *members = later;
    ir.design.scopes[0].roots.push(id.clone());
    ir.design.containers.push(container);
    assert_refused(&ir);
}

/// The look of a body or a face of the last feature is left out, because the
/// writer does not know which of the bodies has the name.
#[test]
fn the_looks_of_several_bodies_are_reported_beside_an_external_document() {
    use cadmpeg_ir::design::names::{GenerationRole, NameEntry};
    let mut ir = with_source(&state_current(two_rectangles()));
    let blue = cadmpeg_ir::topology::Color::new(0.0, 0.0, 1.0, 1.0).unwrap();
    let boss = design::feature_id("Boss");
    let named = |name| NameEntry {
        name: Some(name),
        ..NameEntry::new()
    };
    let mut both = design::cube();
    append_body(&mut both, second_box());
    remember_records(&mut ir, "Boss", both.geometry);
    let body = ir.geometry.bodies[1].id.clone();
    let state = ir.design.evaluations.last_mut().unwrap();
    state.content.as_mut().unwrap().delta.names.insert(
        EntityRef::Body(body),
        Some(named(TopoName::made_body(boss.clone(), Some(1)))),
    );
    ir.geometry.bodies[1].color = Some(blue);
    let face = ir.geometry.faces.last_mut().unwrap();
    face.color = Some(blue);
    let mut names = ir.design.names.entries().clone();
    names.insert(
        EntityRef::Face(face.id.clone()),
        named(TopoName::Generated {
            kind: NameKind::Face,
            feature: boss,
            role: Some(GenerationRole::End),
            generator: None,
            index: None,
        }),
    );
    ir.design.names = names.into();
    let looks = |ir: &CadIr| {
        let built = build(ir).unwrap();
        let omitted = SolidcraftLossCode::WriterLookOmitted.kind();
        let count = built
            .losses
            .iter()
            .filter(|loss| loss.code == omitted)
            .count();
        (built.document["appearances"].clone(), count)
    };
    assert_eq!(looks(&ir), (json!({"bodies": {}}), 1));
    ir.model.product_definitions.pop();
    let (plain, omitted) = looks(&ir);
    assert!(plain["bodies"].get("Body1").is_some() && plain.get("faces").is_some());
    assert_eq!(omitted, 0);
}
