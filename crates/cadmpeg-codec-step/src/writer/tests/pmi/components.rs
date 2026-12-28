// SPDX-License-Identifier: Apache-2.0
//! Annotations of parts and of their instances in an assembly.

use super::{
    annotation, charged, cube, face, round_trips, target, write, CadIr, PmiAnnotation,
    StepLossCode, StepSchema, Value,
};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

pub(super) const PART: &str = "test:model:product-definition#part";
pub(super) const ROOT: &str = "test:model:product-definition#root";

pub(super) fn occurrence_id(name: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{name}")).expect("identity")
}

pub(super) fn assembly(annotations: Vec<PmiAnnotation>) -> CadIr {
    let mut ir = cube(annotations);
    let part_id = ProductDefinitionId::mint(PART).expect("identity");
    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    part.label = Some("part".into());
    part.bodies = vec![ir.geometry.bodies[0].id.clone()];
    let root_id = ProductDefinitionId::mint(ROOT).expect("identity");
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.label = Some("root".into());
    root.occurrences = vec![occurrence_id("one"), occurrence_id("two")];
    ir.model.product_definitions = vec![part, root];
    ir.model.occurrences = ["one", "two"]
        .into_iter()
        .zip([0.0, 50.0])
        .map(|(name, x)| {
            let mut rows = Transform::identity().affine_rows();
            rows[0][3] = x;
            let placement = Transform::affine(rows).expect("finite");
            let mut occurrence =
                Occurrence::new(occurrence_id(name), part_id.clone(), Some(placement));
            occurrence.name = Some(name.into());
            occurrence
        })
        .collect();
    ir
}

pub(super) fn within(occurrence: &str, name: &str) -> Value {
    let mut target = face(name);
    target["path"] = cadmpeg_core::json!([{
        "occurrence": {"kind": "occurrence", "value": occurrence_id(occurrence).to_string()}
    }]);
    target
}

pub(super) fn flatness(key: &str, targets: &Value) -> PmiAnnotation {
    annotation(
        key,
        targets,
        &cadmpeg_core::json!({
            "kind": "geometric_tolerance",
            "tolerance": {"kind": "flatness"},
            "magnitude": {"value": 0.1, "quantity": "length"},
            "modifiers": [],
            "zones": [],
        }),
    )
}

pub(super) fn location(key: &str, targets: &Value) -> PmiAnnotation {
    annotation(
        key,
        targets,
        &cadmpeg_core::json!({
            "kind": "dimension",
            "dimension": {"kind": "location"},
            "modifiers": [],
            "first_side": 1,
        }),
    )
}

#[test]
fn a_target_in_an_instance_reads_back() {
    round_trips(&assembly(vec![
        flatness("part", &cadmpeg_core::json!([face("top")])),
        flatness("one", &cadmpeg_core::json!([within("one", "top")])),
        flatness(
            "two",
            &cadmpeg_core::json!([within("two", "top"), within("two", "left")]),
        ),
        flatness("again", &cadmpeg_core::json!([within("one", "top")])),
        location(
            "across",
            &cadmpeg_core::json!([within("one", "top"), within("two", "top")]),
        ),
        location(
            "within",
            &cadmpeg_core::json!([within("one", "top"), within("one", "top")]),
        ),
    ]));
}

#[test]
fn one_face_in_two_instances_reads_back() {
    round_trips(&assembly(vec![flatness(
        "both",
        &cadmpeg_core::json!([within("one", "top"), within("two", "top")]),
    )]));
}

#[test]
fn a_datum_in_an_instance_reads_back() {
    round_trips(&assembly(vec![
        annotation(
            "A",
            &cadmpeg_core::json!([within("one", "bottom")]),
            &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
        ),
        flatness(
            "same feature",
            &cadmpeg_core::json!([within("one", "bottom")]),
        ),
    ]));
}

#[test]
fn a_tolerance_and_a_note_of_a_product_read_back() {
    let product = |id: &str| cadmpeg_core::json!([{"entity": {"kind": "product", "product": id}}]);
    let note = cadmpeg_core::json!({
        "kind": "presentation",
        "text": "note",
        "placement": {"kind": "plane", "value": {"plane": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]}},
        "semantics": [],
        "curves": [],
        "assets": [],
    });
    round_trips(&assembly(vec![
        flatness("root-tolerance", &product(ROOT)),
        flatness("part-tolerance", &product(PART)),
        annotation("part-note", &product(PART), &note),
    ]));
}

/// An assembly of two instances, `left` and `right`, of the assembly of two
/// instances of the cube.
fn nested(annotations: Vec<PmiAnnotation>) -> CadIr {
    const GROUP: &str = "test:model:product-definition#group";
    let mut ir = assembly(annotations);
    let group_id = ProductDefinitionId::mint(GROUP).expect("identity");
    let root = &mut ir.model.product_definitions[1];
    let held = std::mem::replace(
        &mut root.occurrences,
        vec![occurrence_id("left"), occurrence_id("right")],
    );
    let mut group = ProductDefinition::new(group_id.clone(), Storage::Embedded);
    group.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
    group.label = Some("group".into());
    group.occurrences = held;
    ir.model.product_definitions.insert(0, group);
    let placed = ["left", "right"].into_iter().zip([0.0, 200.0]);
    let placed = placed.map(|(name, y)| {
        let mut rows = Transform::identity().affine_rows();
        rows[1][3] = y;
        let placement = Transform::affine(rows).expect("finite");
        let mut occurrence =
            Occurrence::new(occurrence_id(name), group_id.clone(), Some(placement));
        occurrence.name = Some(name.into());
        occurrence
    });
    ir.model.occurrences.extend(placed);
    ir.model
        .occurrences
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

/// `target` with the path through the instances `names`, from the root.
fn through(mut target: Value, names: &[&str]) -> Value {
    let steps = names.iter().map(|name| {
        cadmpeg_core::json!({
            "occurrence": {"kind": "occurrence", "value": occurrence_id(name).to_string()}
        })
    });
    target["path"] = steps.collect::<Vec<_>>().into();
    target
}

#[test]
fn a_target_in_an_instance_of_an_instance_reads_back() {
    let top = |names: &[&str]| through(face("top"), names);
    let ir = nested(vec![
        flatness("left one", &cadmpeg_core::json!([top(&["left", "one"])])),
        flatness("again", &cadmpeg_core::json!([top(&["left", "one"])])),
        flatness("right one", &cadmpeg_core::json!([top(&["right", "one"])])),
        flatness("in the group", &cadmpeg_core::json!([within("one", "top")])),
        location(
            "across",
            &cadmpeg_core::json!([top(&["left", "two"]), top(&["right", "two"])]),
        ),
        annotation(
            "A",
            &cadmpeg_core::json!([through(face("bottom"), &["right", "two"])]),
            &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
        ),
    ]);
    round_trips(&ir);
    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    let paths = [
        ("left", "one"),
        ("right", "one"),
        ("left", "two"),
        ("right", "two"),
    ];
    assert_eq!(
        text.matches("MULTI_LEVEL_REFERENCE_DESIGNATOR(").count(),
        paths.len(),
        "{text}"
    );
}

/// The path of a length is of the assembly where its edges are in an instance,
/// at each depth.
#[test]
fn a_length_along_the_edges_of_an_instance_reads_back() {
    let length = |key: &str, names: &[&str]| {
        let edges = ["4", "5"].map(|edge| through(target("edge", edge), names));
        let definition = cadmpeg_core::json!({
            "kind": "dimension",
            "dimension": {"kind": "curve_length", "path": edges.to_vec()},
            "nominal": {
                "kind": "literal",
                "value": {"value": 2.0 * 10.0, "quantity": "length"},
            },
            "modifiers": [],
        });
        let on = cadmpeg_core::json!([through(face("top"), names)]);
        annotation(key, &on, &definition)
    };
    round_trips(&nested(vec![
        length("in the group", &["one"]),
        length("in the root", &["right", "two"]),
    ]));
}

/// A path whose second instance is not in the definition that the first one
/// places has no item, and no other annotation is on the aspect that would
/// stand for it.
#[test]
fn a_path_that_its_instances_do_not_connect_is_not_written() {
    let mut deep = within("one", "top");
    let step = deep["path"][0].clone();
    deep["path"].as_array_mut().expect("path").push(step);
    let ir = assembly(vec![flatness("deep", &cadmpeg_core::json!([deep]))]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    assert!(
        matches!(
            charged(&report)[..],
            [(StepLossCode::PmiAnnotationNotWritten, message)]
                if message.contains("none of the targets") && message.contains("deep")
        ),
        "{:#?}",
        charged(&report)
    );
    assert!(!text.contains("SHAPE_ASPECT"), "{text}");
}
