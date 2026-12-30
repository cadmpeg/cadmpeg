// SPDX-License-Identifier: Apache-2.0
//! The names of bodies where a feature makes several.

use super::assembly_unlock::{
    add_cube_features, add_root_cube, assembly_cube, hole, joint_from_source,
};
use super::*;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
use cadmpeg_ir::design::names::{GenerationRole, NameEntry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::refs::Evaluated;
use cadmpeg_ir::topology::Color;

fn square(x: f64) -> Vec<PlanarCurve> {
    design::polygon(&[[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]])
}

fn cube(x: f64) -> Topology {
    let corners = [
        [x, 0.0, 0.0],
        [x + 10.0, 0.0, 0.0],
        [x + 10.0, 10.0, 0.0],
        [x, 10.0, 0.0],
        [x, 0.0, 10.0],
        [x + 10.0, 0.0, 10.0],
        [x + 10.0, 10.0, 10.0],
        [x, 10.0, 10.0],
    ];
    let faces = cadmpeg_test_support::polyhedron::box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let faces: Vec<_> = faces.iter().map(<[usize; 4]>::as_slice).collect();
    let solid = cadmpeg_test_support::polyhedron::polyhedron(&corners, &faces);
    let geometry = cadmpeg_core::serde_erase::json::to_string(&solid.unwrap().geometry).unwrap();
    let geometry = geometry.replace('#', &format!("#at{x}-"));
    cadmpeg_core::serde_erase::json::from_slice(geometry.as_bytes()).unwrap()
}

fn add(geometry: &mut Topology, mut other: Topology) {
    geometry.points.append(&mut other.points);
    geometry.vertices.append(&mut other.vertices);
    geometry.curves.append(&mut other.curves);
    geometry.surfaces.append(&mut other.surfaces);
    geometry.edges.append(&mut other.edges);
    geometry.coedges.append(&mut other.coedges);
    geometry.loops.append(&mut other.loops);
    geometry.faces.append(&mut other.faces);
    geometry.shells.append(&mut other.shells);
    geometry.regions.append(&mut other.regions);
    geometry.bodies.append(&mut other.bodies);
}

fn push(ir: &mut CadIr, name: &str, curves: Vec<PlanarCurve>, boolean: Boolean) {
    let sketch = format!("{name}-sketch");
    design::push_sketch(ir, &sketch, design::frame(UnitVector3::Z_AXIS), curves);
    design::push_extrusion(ir, name, &sketch, boolean, 10.0);
}

/// A cube and a box, the two bodies that the extrusion `Boss` makes.
fn two() -> CadIr {
    let mut ir = design::cube();
    add(&mut ir.geometry, cube(30.0));
    let body = ir.geometry.bodies[1].id.clone();
    ir.model.product_definitions[0].bodies.push(body);
    push(
        &mut ir,
        "Boss",
        [square(0.0), square(30.0)].concat(),
        Boolean::NewBody,
    );
    ir
}

fn top_of(feature: &str) -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: design::feature_id(feature),
        role: Some(GenerationRole::End),
        generator: None,
        index: None,
    }
}

/// States that the bodies `records` stand after `feature`.
fn state_after(ir: &mut CadIr, feature: &str, records: Topology) {
    let content = StateContent {
        base: StateBase::Empty,
        delta: StateDelta {
            records,
            ..Default::default()
        },
    };
    let after = Position::After(Member::Feature(design::feature_id(feature)));
    ir.design.evaluations.push(Evaluation {
        content: Some(content),
        ..Evaluation::new(
            format!("synthetic:test:evaluation#{feature}")
                .try_into()
                .unwrap(),
            ir.design.scopes[0].definition.clone(),
            Evaluated::State(after),
            EvaluationStatus::Current,
        )
    });
}

/// Names the last face of `ir`, a face of its last body, as the top of
/// `feature`, and colours it.
fn colour_top(ir: &mut CadIr, feature: &str) {
    let face = ir.geometry.faces.last_mut().unwrap();
    face.color = Color::new(0.0, 0.0, 1.0, 1.0);
    let mut names = ir.design.names.entries().clone();
    let name = NameEntry {
        name: Some(top_of(feature)),
        ..NameEntry::new()
    };
    names.insert(EntityRef::Face(face.id.clone()), name);
    ir.design.names = names.into();
}

fn apply(op: BooleanOp, target: PickTarget) -> Boolean {
    Boolean::Apply {
        op,
        targets: Some(Targets::Selected(design::picked(target))),
    }
}

fn cut(target: PickTarget) -> Boolean {
    apply(BooleanOp::Cut, target)
}

/// `ir` with a sketch on the top of `Boss`.
fn with_sketch_on_boss(mut ir: CadIr) -> CadIr {
    let frame = design::frame(UnitVector3::Z_AXIS);
    design::push_sketch(&mut ir, "Later", frame, square(31.0));
    let SketchPlane::Placed(plane) = &mut ir.design.sketches.last_mut().unwrap().plane else {
        panic!("sketch plane");
    };
    let top = PickTarget::Entity(top_of("Boss"));
    plane.inputs = vec![plane_input(Relation::Coincident, top, None, None)];
    ir
}

/// The document of `ir`, and how many of its losses have `code`.
fn written(ir: &CadIr, code: SolidcraftLossCode) -> (Value, usize) {
    let (document, _, _, _, losses) =
        document(ir, Encoding::Json, Some(test_step_exporter)).unwrap();
    let count = losses.iter().filter(|loss| loss.code == code.kind());
    (document, count.count())
}

const ASSUMED: SolidcraftLossCode = SolidcraftLossCode::WriterBodyNameAssumed;

#[test]
fn a_record_that_can_name_another_body_is_reported() {
    let mut plain = two();
    design::feature(&mut plain, "Boss").name = Some("Body1".into());
    assert_eq!(written(&plain, ASSUMED).1, 0);

    let sketch = with_sketch_on_boss(two());
    let (document, assumed) = written(&sketch, ASSUMED);
    let anchor = &document["features"][2]["plane"]["anchor"];
    assert_eq!(anchor["target"]["body"], "Body1");
    assert_eq!(assumed, 1);

    let mut look = two();
    colour_top(&mut look, "Boss");
    let (document, assumed) = written(&look, ASSUMED);
    assert_eq!(document["appearances"]["faces"][0]["body"], "Body1");
    assert_eq!(assumed, 1);

    let second = TopoName::made_body(design::feature_id("Boss"), Some(1));
    let mut pick = two();
    push(
        &mut pick,
        "Cut",
        square(31.0),
        cut(PickTarget::Entity(second)),
    );
    let (document, assumed) = written(&pick, ASSUMED);
    assert_eq!(document["features"][3]["targets"], json!(["Body1"]));
    assert_eq!(assumed, 1);
}

#[test]
fn a_design_whose_bodies_are_counted_has_no_assumed_name() {
    let mut one = design::cube();
    push(&mut one, "Boss", square(0.0), Boolean::NewBody);
    assert_eq!(written(&with_sketch_on_boss(one), ASSUMED).1, 0);

    let mut ir = with_sketch_on_boss(two());
    let last = ir.geometry.bodies[1].id.clone();
    ir.design.scopes[0].current[0]
        .bodies
        .retain(|body| *body != last);
    ir.design.scopes[0].unproduced.insert(last);
    assert_eq!(written(&ir, ASSUMED).1, 0);
}

fn roll_back(ir: &mut CadIr, before: &str) {
    let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] else {
        panic!("ordered root");
    };
    *rollback = Some(Rollback::Before(Member::Feature(design::feature_id(
        before,
    ))));
}

/// The writer counts the bodies before the rollback.
#[test]
fn a_rolled_back_feature_adds_no_body_to_the_count() {
    let mut ir = with_sketch_on_boss(two());
    push(&mut ir, "Pad", square(60.0), Boolean::NewBody);
    push(&mut ir, "Rib", square(90.0), Boolean::NewBody);
    roll_back(&mut ir, "Pad-sketch");
    assert_eq!(written(&ir, ASSUMED).1, 1);

    let mut ir = with_sketch_on_boss(two());
    let copies = super::split_face_pattern::body_pattern("Boss", false);
    design::push_feature(&mut ir, "Copies", copies);
    assert_eq!(written(&ir, ASSUMED).1, 0);
    roll_back(&mut ir, "Copies");
    assert_eq!(written(&ir, ASSUMED).1, 1);
}

/// The look of a body can be on another one, as that of a face can.
#[test]
fn the_look_of_a_body_beside_several_is_reported() {
    let mut ir = two();
    let mut first = cube(60.0);
    first.bodies[0].color = Color::new(0.0, 0.0, 1.0, 1.0);
    add(&mut ir.geometry, first.clone());
    push(&mut ir, "First", square(60.0), Boolean::NewBody);
    state_after(&mut ir, "First", first);
    let (document, assumed) = written(&ir, ASSUMED);
    let looks = document["appearances"]["bodies"].as_object().unwrap();
    assert_eq!(looks.keys().collect::<Vec<_>>(), ["Body2"]);
    assert_eq!(assumed, 1);
}

/// An import of the body `body` of the design.
fn push_import(ir: &mut CadIr, body: usize) {
    let base = ir.geometry.bodies[body].id.clone();
    let stored = FeatureOperation::Stored {
        bodies: Some(vec![base]),
        tessellations: Vec::new(),
        origin: cadmpeg_ir::design::feature::StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    design::push_feature(ir, "Base", stored);
    let geometry = ir.geometry.clone();
    state_after(ir, "Base", geometry);
}

/// An import states the names of its bodies, and they are certain where no
/// other feature changes a body and none before it makes one.
#[test]
fn the_bodies_of_an_import_have_their_names() {
    let blue = Color::new(0.0, 0.0, 1.0, 1.0);
    let mut ir = design::cube();
    add(&mut ir.geometry, cube(30.0));
    for body in &mut ir.geometry.bodies {
        body.color = blue;
    }
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][0]["type"], "import");
    assert_eq!(
        document["appearances"]["bodies"].as_object().unwrap().len(),
        2
    );
    assert_eq!(assumed, 0);

    let mut ir = design::cube();
    ir.geometry.bodies[0].color = blue;
    push(&mut ir, "Off", square(90.0), Boolean::NewBody);
    design::feature(&mut ir, "Off").suppressed = Some(Dimension::Literal(true));
    push_import(&mut ir, 0);
    add(&mut ir.geometry, cube(30.0));
    add(&mut ir.geometry, cube(60.0));
    push(
        &mut ir,
        "Boss",
        [square(30.0), square(60.0)].concat(),
        Boolean::NewBody,
    );
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][2]["body_names"], json!(["Body1"]));
    assert!(document["appearances"]["bodies"].get("Body1").is_some());
    assert_eq!(assumed, 0);
    assert_eq!(written(&with_sketch_on_boss(ir), ASSUMED).1, 1);

    let mut ir = two();
    add(&mut ir.geometry, cube(60.0));
    push_import(&mut ir, 2);
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][2]["body_names"], json!(["Body2"]));
    assert_eq!(assumed, 0);
    ir.geometry.bodies[2].color = blue;
    let (document, assumed) = written(&ir, ASSUMED);
    assert!(document["appearances"]["bodies"].get("Body2").is_some());
    assert_eq!(assumed, 1);
}

/// A feature takes the name of a suppressed import.
#[test]
fn the_names_of_a_suppressed_import_are_not_certain() {
    let mut ir = design::cube();
    push_import(&mut ir, 0);
    design::feature(&mut ir, "Base").suppressed = Some(Dimension::Literal(true));
    add(&mut ir.geometry, cube(30.0));
    push(
        &mut ir,
        "Boss",
        [square(0.0), square(30.0)].concat(),
        Boolean::NewBody,
    );
    let ir = with_sketch_on_boss(ir);
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][0]["body_names"], json!(["Body1"]));
    let anchor = &document["features"][3]["plane"]["anchor"];
    assert_eq!(anchor["target"]["body"], "Body1");
    assert_eq!(assumed, 1);
}

/// A feature on the body of an import can leave it in several pieces.
#[test]
fn the_name_of_an_import_that_a_feature_changes_is_reported() {
    let mut ir = design::cube();
    push_import(&mut ir, 0);
    add(&mut ir.geometry, cube(30.0));
    ir.geometry.bodies[0].color = Color::new(0.0, 0.0, 1.0, 1.0);
    super::split_face_pattern::push_datum(
        &mut ir,
        "Datum",
        plane_input(Relation::Coincident, xz_origin(), None, None),
        plane_value([0.0; 3], UnitVector3::Y_AXIS, UnitVector3::Z_AXIS),
    );
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][1]["type"], "construction_plane");
    assert!(document["appearances"]["bodies"].get("Body1").is_some());
    assert_eq!(assumed, 0);

    let base = || PickTarget::FeatureResult(design::feature_id("Base"));
    for op in [BooleanOp::Join, BooleanOp::Cut, BooleanOp::Intersect] {
        let mut ir = ir.clone();
        push(&mut ir, "Tool", square(15.0), apply(op, base()));
        assert_eq!(written(&ir, ASSUMED).1, 1);
        design::feature(&mut ir, "Tool").suppressed = Some(Dimension::Literal(true));
        let (document, assumed) = written(&ir, ASSUMED);
        assert_eq!(document["features"][3]["suppressed"], true);
        assert_eq!(document["features"][3]["targets"], json!(["Body1"]));
        assert_eq!(assumed, 0);
    }
    let targets = Targets::Selected(design::picked(base()));
    design::push_feature(&mut ir, "Hole", hole(None, Some(targets)));
    assert_eq!(written(&ir, ASSUMED).1, 1);
}

/// The import of the features that the writer does not state names its bodies
/// too.
#[test]
fn the_name_of_a_frozen_import_that_a_cut_can_part_is_reported() {
    let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
    assert_eq!(written(&ir, ASSUMED).1, 0);
    add(&mut ir.geometry, cube(30.0));
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][0]["type"], "import");
    assert_eq!(document["features"][2]["targets"], json!(["Body1"]));
    assert_eq!(assumed, 1);
}

/// The name of a body stays in the records after the body is removed.
#[test]
fn the_name_of_a_removed_body_is_reported() {
    let mut ir = two();
    let second = TopoName::made_body(design::feature_id("Boss"), Some(1));
    let removed = design::picked(PickTarget::Entity(second));
    let mut delete = cadmpeg_ir::design::ops::body::DeleteBodies::new(removed);
    delete.retain = Some(Retention::DeleteSelected);
    design::push_feature(
        &mut ir,
        "Remove",
        FeatureOperation::DeleteBodies(Box::new(delete)),
    );
    ir.geometry = design::cube().geometry;
    ir.model.product_definitions[0].bodies.pop();
    ir.design.scopes[0].current[0].bodies.pop();
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][2]["bodies"], json!(["Body1"]));
    assert_eq!(assumed, 1);
}

/// The writer counts no copy, and names only bodies before the copy.
#[test]
fn a_body_that_is_copied_has_no_assumed_name() {
    let mut ir = design::cube();
    add(&mut ir.geometry, cube(30.0));
    push(&mut ir, "Boss", square(0.0), Boolean::NewBody);
    let copies = super::split_face_pattern::body_pattern("Boss", false);
    design::push_feature(&mut ir, "Copies", copies);
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][2]["bodies"], json!(["Body1"]));
    assert_eq!(assumed, 0);
}

/// The bodies of a component that is left out are not in the count.
#[test]
fn a_component_that_is_left_out_adds_no_body_to_the_count() {
    let (mut ir, part) = assembly_cube(false);
    add_cube_features(&mut ir, Some(part), 10.0);
    add_root_cube(&mut ir);
    push(&mut ir, "Root", square(0.0), Boolean::NewBody);
    let root = PickTarget::FeatureResult(design::feature_id("Root"));
    push(&mut ir, "Cut", square(1.0), cut(root));
    for occurrence in &mut ir.model.occurrences {
        occurrence.suppressed = Some(true);
    }
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][3]["targets"], json!(["Body1"]));
    assert_eq!(assumed, 0);
}

/// The count holds the bodies of a component that an import states.
#[test]
fn a_component_with_a_refused_joint_keeps_its_bodies_in_the_count() {
    let (mut ir, part) = assembly_cube(false);
    let mut joint = joint_from_source();
    joint.kind = cadmpeg_ir::design::ops::shared::JointKind::Concentric {
        lock_rotation: None,
    };
    design::push_feature(&mut ir, "Joint", FeatureOperation::Joint(Box::new(joint)));
    design::feature(&mut ir, "Joint").component = Some(part);
    add_root_cube(&mut ir);
    push(&mut ir, "Root", square(0.0), Boolean::NewBody);
    let root = PickTarget::FeatureResult(design::feature_id("Root"));
    push(&mut ir, "Cut", square(1.0), cut(root));
    let (document, assumed) = written(&ir, ASSUMED);
    assert_eq!(document["features"][0]["type"], "import");
    assert_eq!(document["features"][4]["targets"], json!(["Body2"]));
    assert_eq!(assumed, 0);
}
