// SPDX-License-Identifier: Apache-2.0
//! A part beside an external document that no occurrence places.

use super::split_face_pattern::{attach_sketch, body_pattern};
use super::stored_base::{append_body, box_geometry, remember_records, stored as stored_operation};
use super::*;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::ExternalDocument;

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

fn roll_back_before(ir: &mut CadIr, feature: &str) {
    let root = ir.design.scopes[0].roots[0].clone();
    for container in &mut ir.design.containers {
        if container.id() == &root {
            let Container::Ordered { rollback, .. } = container else {
                panic!("ordered root");
            };
            *rollback = Some(Rollback::Before(Member::Feature(design::feature_id(
                feature,
            ))));
        }
    }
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
    roll_back_before(&mut ir, "Later");
    state_after(ir, design::feature_id("Boss"), EvaluationStatus::Current)
}

fn second_box() -> Topology {
    box_geometry([10.0, 10.0, 10.0], [30.0, 0.0, 0.0])
}

/// A box whose ids are not those of another box.
fn box_with_ids(ids: &str, x: f64) -> Topology {
    let geometry = box_geometry([5.0, 5.0, 5.0], [x, 0.0, 0.0]);
    let geometry = cadmpeg_core::serde_erase::json::to_string(&geometry).unwrap();
    let geometry = geometry.replace('#', &format!("#{ids}-"));
    cadmpeg_core::serde_erase::json::from_slice(geometry.as_bytes()).unwrap()
}

fn third_box() -> Topology {
    box_with_ids("third", 60.0)
}

/// The name of the top face of the extrusion `Boss`.
fn boss_top() -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: design::feature_id("Boss"),
        role: Some(cadmpeg_ir::design::names::GenerationRole::End),
        generator: None,
        index: None,
    }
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

/// A body pattern of an extrusion of one rectangle.
fn patterned() -> CadIr {
    let mut ir = extrusion_and_box();
    design::push_feature(&mut ir, "Copies", body_pattern("Boss", false));
    remember_records(&mut ir, "Boss", design::cube().geometry);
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
        (state_current(patterned()), true),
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

/// The state after each feature but the last states how many bodies it makes.
#[test]
fn a_stated_state_holds_the_several_bodies_of_an_earlier_feature_beside_an_external_document() {
    let plain = state_current(two_rectangles_and_a_square());
    let base = with_source(&plain);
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
    let expected = part(&build(&plain).unwrap());
    let code = SolidcraftLossCode::WriterFeatureBodiesAssumed.kind();
    for bodies in [vec![first.clone(), second_box()], vec![first.clone()]] {
        let built = build(&after_boss(&bodies)).unwrap();
        assert_eq!(built.frozen_imports, 0);
        assert_eq!(part(&built), expected);
        let assumed = built.losses.iter().filter(|loss| loss.code == code);
        assert_eq!(assumed.count(), 1);
    }
    assert_refused(&after_boss(&[first, second_box(), third_box()]));
}

/// A record that names a body behind a feature that makes several stays as in
/// the part without the external document, and the loss states that the name
/// can be that of another body.
#[test]
fn a_record_names_a_body_behind_several_bodies_beside_an_external_document() {
    let boss = two_rectangles();
    let mut ir = with_later(boss.clone(), Some(Boolean::NewBody));
    append_body(&mut ir, third_box());
    remember_records(&mut ir, "Boss", boss.geometry);
    let ir = state_current(ir);
    assert!(build(&with_source(&ir)).is_ok());

    let mut on_face = ir;
    attach_sketch(&mut on_face, "Small", boss_top(), [31.0, 1.0, 10.0]);
    assert_part_with_assumed_bodies(&on_face);
}

/// The name of the one body that a pattern copies is certain. It can be that of
/// another body where the copied feature makes several.
#[test]
fn a_record_names_a_body_beside_its_copies_and_an_external_document() {
    let mut ir = with_later(extrusion_and_box(), None);
    attach_sketch(&mut ir, "Small", boss_top(), [1.0, 1.0, 10.0]);
    design::push_feature(&mut ir, "Copies", body_pattern("Boss", false));
    remember_records(&mut ir, "Boss", design::cube().geometry);
    assert_part_with_uncounted_bodies(&state_current(ir), 0);

    let mut several = two_rectangles();
    let after_boss = several.geometry.clone();
    remember_records(&mut several, "Boss", after_boss);
    design::push_feature(&mut several, "Copies", body_pattern("Boss", false));
    append_body(&mut several, third_box());
    assert_part_with_assumed_bodies(&state_current(several));
}

/// Asserts that an external document leaves the part `ir` as it is, with the
/// loss of the bodies that the writer does not count and that of the name.
fn assert_part_with_assumed_bodies(ir: &CadIr) {
    assert_part_with_uncounted_bodies(ir, 1);
}

/// Asserts that an external document leaves the part `ir` as it is, with the
/// loss of the bodies that the writer does not count and `names` losses of a
/// name.
fn assert_part_with_uncounted_bodies(ir: &CadIr, names: usize) {
    let expected = build(ir).unwrap();
    let built = build(&with_source(ir)).unwrap();
    assert_eq!(built.frozen_imports, 0);
    assert_eq!(part(&built), part(&expected));
    for (code, count) in [
        (SolidcraftLossCode::WriterFeatureBodiesAssumed, 1),
        (SolidcraftLossCode::WriterBodyNameAssumed, names),
    ] {
        let assumed = built.losses.iter().filter(|loss| loss.code == code.kind());
        assert_eq!(assumed.count(), count);
    }
}

/// A feature without a serializer that makes the first body, and an extrusion
/// of one square after it.
pub(super) fn unsupported_and_a_square() -> CadIr {
    with_square(unsupported())
}

/// A feature without a serializer that makes the one body.
fn unsupported() -> CadIr {
    let mut ir = design::cube();
    let first = ir.geometry.clone();
    super::assembly_unlock::add_native(&mut ir, "Unsupported", None);
    remember_records(&mut ir, "Unsupported", first);
    ir
}

/// `ir` with a later extrusion of one square, which makes a body.
fn with_square(mut ir: CadIr) -> CadIr {
    design::push_sketch(
        &mut ir,
        "Square",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[30.0, 0.0], [40.0, 0.0], [40.0, 10.0], [30.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Pad", "Square", Boolean::NewBody, 10.0);
    append_body(&mut ir, second_box());
    ir
}

/// An external document that no occurrence places does not move the cut of a
/// part, also where the timeline is rolled back.
#[test]
fn a_part_keeps_the_features_behind_its_cut_beside_an_external_document() {
    let current = state_current(unsupported_and_a_square());
    let mut rolled = unsupported_and_a_square();
    design::push_sketch(
        &mut rolled,
        "Later",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [5.0, 0.0], [5.0, 5.0], [0.0, 5.0]]),
    );
    roll_back_before(&mut rolled, "Later");
    let rolled = state_after(rolled, design::feature_id("Pad"), EvaluationStatus::Current);
    for (base, count) in [(current, 3), (rolled, 4)] {
        let expected = build(&base).unwrap();
        let built = build(&with_source(&base)).unwrap();
        assert_eq!(built.frozen_imports, 1);
        assert_eq!(built.document["features"].as_array().unwrap().len(), count);
        assert_eq!(built.document["components"], source_component());
        assert_eq!(part(&built), part(&expected));
        assert_eq!(built.losses, expected.losses);
    }
}

/// The features behind a cut make a body that only a stated state counts.
#[test]
fn a_cut_of_a_part_reports_the_bodies_that_a_state_counts_beside_an_external_document() {
    let mut ir = unsupported_and_a_square();
    append_body(&mut ir, third_box());
    let after_pad = ir.geometry.clone();
    remember_records(&mut ir, "Pad", after_pad);
    append_body(&mut ir, box_with_ids("fourth", 90.0));
    let ir = state_current(with_later(ir, Some(Boolean::NewBody)));
    let expected = build(&ir).unwrap();
    let mut built = build(&with_source(&ir)).unwrap();
    assert_eq!(built.document["features"].as_array().unwrap().len(), 5);
    assert_eq!(part(&built), part(&expected));
    let code = SolidcraftLossCode::WriterFeatureBodiesAssumed.kind();
    let count = built.losses.len();
    built.losses.retain(|loss| loss.code != code);
    assert_eq!(count - built.losses.len(), 1);
    assert_eq!(built.losses, expected.losses);
}

/// Asserts that one import holds all bodies of the part `ir`.
fn assert_whole_import(ir: &CadIr, built: &BuiltDocument) {
    let [import] = built.document["features"].as_array().unwrap().as_slice() else {
        panic!("one import: {}", built.document["features"]);
    };
    let names = import["body_names"].as_array().unwrap();
    assert_eq!(names.len(), ir.geometry.bodies.len());
}

/// A feature behind a cut can make the body that the writer does not count, but
/// no state shows it. The import of all bodies stays, also where a later state
/// allows a second cut and beside a body pattern.
#[test]
fn a_cut_of_a_part_without_a_counted_body_keeps_the_whole_import_beside_an_external_document() {
    let mut last = unsupported_and_a_square();
    append_body(&mut last, third_box());

    let mut two_cuts = unsupported_and_a_square();
    let after_pad = two_cuts.geometry.clone();
    remember_records(&mut two_cuts, "Pad", after_pad);
    append_body(&mut two_cuts, third_box());
    append_body(&mut two_cuts, box_with_ids("fourth", 90.0));
    let two_cuts = with_later(two_cuts, Some(Boolean::NewBody));

    let mut copies = last.clone();
    design::push_feature(&mut copies, "Copies", body_pattern("Pad", false));

    for ir in [last, two_cuts, copies] {
        let ir = state_current(ir);
        assert_whole_import(&ir, &build(&with_source(&ir)).unwrap());
    }
}

/// A rolled-back feature makes no body, and a join can leave fewer bodies than
/// the writer counts. Neither count hides a body that no feature makes.
#[test]
fn a_count_above_the_bodies_of_a_cut_hides_no_body_beside_an_external_document() {
    let import = || {
        let mut ir = design::cube();
        let first = ir.geometry.clone();
        super::assembly_unlock::add_native(&mut ir, "Unsupported", None);
        (ir, first)
    };
    let (mut ir, first) = import();
    remember_records(&mut ir, "Unsupported", first);
    append_body(&mut ir, second_box());
    let mut ir = with_later(ir, Some(Boolean::NewBody));
    roll_back_before(&mut ir, "Later");
    let rolled = state_after(ir, design::feature_id("Small"), EvaluationStatus::Current);
    let Err(CodecError::NotImplemented(reason)) = build(&with_source(&rolled)) else {
        panic!("a rolled-back feature makes no body");
    };
    assert_eq!(reason, "assembly STEP import cannot preserve rollback");

    let join = Boolean::Apply {
        op: BooleanOp::Join,
        targets: None,
    };
    let (mut ir, mut before) = import();
    let mut other = box_with_ids("other", 5.0);
    before.bodies.append(&mut other.bodies);
    before.regions.append(&mut other.regions);
    before.shells.append(&mut other.shells);
    before.faces.append(&mut other.faces);
    before.loops.append(&mut other.loops);
    before.coedges.append(&mut other.coedges);
    before.edges.append(&mut other.edges);
    before.vertices.append(&mut other.vertices);
    before.points.append(&mut other.points);
    before.curves.append(&mut other.curves);
    before.surfaces.append(&mut other.surfaces);
    remember_records(&mut ir, "Unsupported", before);
    append_body(&mut ir, second_box());
    let joined = state_current(with_later(ir, Some(join)));
    let plain = build(&joined).unwrap();
    assert_eq!(plain.document["features"].as_array().unwrap().len(), 3);
    assert_whole_import(&joined, &build(&with_source(&joined)).unwrap());
}

/// A Boolean cut can remove the one body that the writer counts. Without a
/// stated state after it, the import of all bodies stays.
#[test]
fn a_boolean_cut_of_the_one_body_needs_a_stated_state_beside_an_external_document() {
    let cut = Boolean::Apply {
        op: BooleanOp::Cut,
        targets: None,
    };
    let unstated = with_square(with_later(unsupported(), Some(cut)));
    let plain = build(&state_current(unstated.clone())).unwrap();
    assert_eq!(plain.document["features"].as_array().unwrap().len(), 5);
    let ir = state_current(unstated.clone());
    assert_whole_import(&ir, &build(&with_source(&ir)).unwrap());

    let mut stated = unstated;
    remember_records(&mut stated, "Later", design::cube().geometry);
    let built = build(&with_source(&state_current(stated))).unwrap();
    assert_eq!(part(&built), part(&plain));
}

/// A state that is not current does not count the bodies that the last feature
/// behind a cut leaves.
#[test]
fn a_stale_state_does_not_hold_the_bodies_of_a_cut_beside_an_external_document() {
    let cut = Boolean::Apply {
        op: BooleanOp::Cut,
        targets: None,
    };
    let mut ir = with_later(unsupported_and_a_square(), Some(cut));
    let after = ir.geometry.clone();
    remember_records(&mut ir, "Later", after);
    let current = state_current(ir);
    let built = build(&with_source(&current)).unwrap();
    assert_eq!(built.document["features"].as_array().unwrap().len(), 5);

    let mut stale = current;
    stale.design.evaluations.last_mut().unwrap().status = EvaluationStatus::Stale;
    assert_whole_import(&stale, &build(&with_source(&stale)).unwrap());
}

/// A join can reunite pieces that the writer does not count. Without a stated
/// state after it, the import of all bodies stays.
#[test]
fn a_join_of_uncounted_pieces_needs_a_stated_state_beside_an_external_document() {
    let boolean = |op| Boolean::Apply { op, targets: None };
    let mut ir = with_later(unsupported(), Some(boolean(BooleanOp::Cut)));
    let mut pieces = design::cube();
    append_body(&mut pieces, box_with_ids("piece", 20.0));
    remember_records(&mut ir, "Later", pieces.geometry);
    design::push_extrusion(&mut ir, "Union", "Small", boolean(BooleanOp::Join), 5.0);
    append_body(&mut ir, second_box());
    let ir = state_current(ir);
    let plain = build(&ir).unwrap();
    assert_eq!(plain.document["features"].as_array().unwrap().len(), 4);
    assert_whole_import(&ir, &build(&with_source(&ir)).unwrap());
}

/// An import of all bodies cannot state a rollback. A cut that leaves a body
/// uncounted does not replace that refusal.
#[test]
fn a_rolled_back_part_without_a_counted_body_is_refused_beside_an_external_document() {
    let mut ir = unsupported_and_a_square();
    append_body(&mut ir, third_box());
    let mut ir = with_later(ir, None);
    roll_back_before(&mut ir, "Small");
    let ir = state_after(ir, design::feature_id("Pad"), EvaluationStatus::Current);
    let Err(CodecError::NotImplemented(reason)) = build(&with_source(&ir)) else {
        panic!("a cut leaves out a body");
    };
    assert_eq!(reason, "assembly STEP import cannot preserve rollback");
}

/// The search for a cut that reaches the limit of the state chains leaves the
/// import of all bodies.
#[test]
fn a_cut_past_the_state_chain_limit_keeps_the_whole_import_beside_an_external_document() {
    let ir = with_source(&state_current(unsupported_and_a_square()));
    let under = |max_state_chain_depth| {
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_state_chain_depth = max_state_chain_depth;
        crate::test_support::with_policy(&policy, |ctx| {
            build_document(ctx, &ir, Encoding::Json, Some(test_step_exporter)).unwrap()
        })
    };
    let cut = under(1);
    assert_eq!(cut.document["features"].as_array().unwrap().len(), 3);
    assert_whole_import(&ir, &under(0));
}

/// A cut that leaves out a body does not replace the import of all bodies.
#[test]
fn a_part_with_a_body_that_no_feature_makes_is_imported_whole_beside_an_external_document() {
    let mut ir = design::cube();
    let first = ir.geometry.clone();
    super::assembly_unlock::add_native(&mut ir, "Unsupported", None);
    remember_records(&mut ir, "Unsupported", first);
    append_body(&mut ir, second_box());
    let ir = state_current(with_later(ir, None));
    let built = build(&with_source(&ir)).unwrap();
    assert_eq!(built.document["features"].as_array().unwrap().len(), 1);
    let code = SolidcraftLossCode::WriterHistoryStepFallback.kind();
    assert!(built.losses.iter().any(|loss| loss.code == code));
}

/// `ir` with a later sketch of a small square, and with the extrusion `Later`
/// of it where `boolean` is stated.
fn with_later(mut ir: CadIr, boolean: Option<Boolean>) -> CadIr {
    design::push_sketch(
        &mut ir,
        "Small",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]]),
    );
    if let Some(boolean) = boolean {
        design::push_extrusion(&mut ir, "Later", "Small", boolean, 5.0);
    }
    ir
}

fn suppressed(mut ir: CadIr, feature: &str) -> CadIr {
    design::feature(&mut ir, feature).suppressed = Some(Dimension::Literal(true));
    ir
}

/// Only a feature that is not suppressed and that is not a stored result can
/// make more bodies than the writer counts.
#[test]
fn a_feature_that_makes_no_further_body_keeps_the_body_count_beside_an_external_document() {
    let ir = suppressed(state_current(design::cube_with_extrusion()), "Boss");
    assert_refused(&with_source(&ir));

    let mut stored = design::cube();
    let body = stored.geometry.bodies[0].id.clone();
    design::push_feature(&mut stored, "Base", stored_operation(vec![body]));
    append_body(&mut stored, second_box());
    assert_refused(&with_source(&state_current(stored)));
}

/// A later record that can make or change a body, also of a suppressed or a
/// rolled-back feature, makes the count uncertain. One that names a body does
/// not.
#[test]
fn no_later_record_changes_the_body_count_of_a_part_beside_an_external_document() {
    let boss = || design::feature_id("Boss");
    let sketch = with_later(two_rectangles(), None);
    let current = state_after(sketch.clone(), boss(), EvaluationStatus::Current);
    assert!(build(&with_source(&current)).is_ok());

    let new_body = with_later(two_rectangles(), Some(Boolean::NewBody));
    let later = state_after(new_body, boss(), EvaluationStatus::Current);
    assert_refused(&with_source(&suppressed(later, "Later")));

    let mut on_face = current;
    attach_sketch(&mut on_face, "Small", boss_top(), [31.0, 1.0, 10.0]);
    let plain = build(&on_face).unwrap();
    assert_eq!(plain.document["features"][2]["plane"]["type"], "face");
    assert_part_with_assumed_bodies(&on_face);
}

/// The stated states of the design do not hold the body that no feature makes.
#[test]
fn a_stated_last_state_holds_each_body_of_a_part_beside_an_external_document() {
    let small = design::feature_id("Small");
    let ir = with_later(extrusion_and_box(), None);
    let mut ir = with_source(&state_after(ir, small, EvaluationStatus::Current));
    assert!(build(&ir).is_ok());
    let mut other = ir.clone();
    remember_records(&mut ir, "Boss", design::cube().geometry);
    assert_refused(&ir);

    let bodies = &mut other.design.scopes[0].current[0].bodies;
    let last = bodies.pop().unwrap();
    let mut second = other.design.scopes[0].current[0].clone();
    second.bodies = vec![last];
    other.design.scopes[0].current.push(second);
    assert_refused(&other);
}

/// The current state is that after the last feature that changes a body.
#[test]
fn the_current_state_follows_the_last_feature_of_a_part_beside_an_external_document() {
    let early = design::feature_id("Rectangles");
    let early = state_after(two_rectangles(), early, EvaluationStatus::Current);
    assert_refused(&with_source(&early));

    let mut ir = with_source(&state_current(two_rectangles()));
    let Container::Ordered { id, rollback, .. } = &mut ir.design.containers[0] else {
        panic!("ordered root");
    };
    *rollback = None;
    let at = Position::After(Member::Container(id.clone()));
    ir.design.scopes[0].current[0].at = at;
    assert!(build(&ir).is_ok());
}

/// A state that an edit makes stale does not state the bodies of a feature.
#[test]
fn a_stale_earlier_state_states_no_body_count_beside_an_external_document() {
    let mut ir = with_source(&state_current(two_rectangles_and_a_square()));
    remember_records(&mut ir, "Boss", design::cube().geometry);
    assert!(build(&ir).is_ok());
    ir.design.evaluations[0].status = EvaluationStatus::Stale;
    assert_refused(&ir);
}

/// The state after a feature is that of its container, and the writer counts
/// the bodies of all of them.
#[test]
fn features_of_two_containers_keep_the_body_count_beside_an_external_document() {
    let mut ir = with_source(&state_current(two_rectangles_and_a_square()));
    remember_records(&mut ir, "Boss", design::cube().geometry);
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
