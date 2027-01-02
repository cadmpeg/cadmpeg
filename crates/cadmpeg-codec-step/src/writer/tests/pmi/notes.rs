// SPDX-License-Identifier: Apache-2.0
//! Notes as semantic text.

use super::components::{assembly, within, PART, ROOT};
use super::presentations::{placed, presentation};
use super::{
    annotation, charged, cube, face, faces, id, is, parse, read, references, round_trips, write,
    PmiAnnotation, PmiDefinition, StepLossCode, StepSchema, Value,
};
use crate::test_support::two_cubes::append_second_cube;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

fn note(key: &str, targets: &Value, text: &str) -> PmiAnnotation {
    annotation(
        key,
        targets,
        &cadmpeg_core::json!({"kind": "note", "text": text}),
    )
}

fn product(id: &str) -> Value {
    cadmpeg_core::json!([{"entity": {"kind": "product", "product": id}}])
}

#[test]
fn notes_of_faces_parts_and_instances_read_back() {
    round_trips(&assembly(vec![
        note("faces", &faces(&["top", "left"]), "4X R0.15 MAX"),
        note(
            "instance",
            &cadmpeg_core::json!([within("one", "top")]),
            "#{counterbore} \u{2334}\u{f055}",
        ),
        note("part", &product(PART), "NOTES:\n \n  2. IT'S\n\n1. A\n"),
        note("root", &product(ROOT), " "),
        note("again", &cadmpeg_core::json!([face("top")]), "4X R0.15 MAX"),
    ]));
}

#[test]
fn a_presentation_keeps_the_note_that_it_depicts() {
    round_trips(&cube(vec![
        note("requirement", &faces(&["top"]), "INDICATED AREA"),
        presentation(
            "drawn",
            &faces(&[]),
            &cadmpeg_core::json!({
                "text": "INDICATED AREA", "placement": placed(None),
                "semantics": [id("requirement")]
            }),
        ),
    ]));
}

#[test]
fn a_note_is_one_property_with_an_item_for_each_line() {
    let ir = cube(vec![
        note("first", &faces(&["top"]), "B\nA"),
        note("second", &faces(&["left"]), "C"),
    ]);
    let (text, _) = write(&ir, StepSchema::Ap242Edition2);
    let exchange = parse(&text);
    let count = |entity: &str| {
        let records = exchange.records().values();
        records.filter(|record| is(record, entity)).count()
    };
    assert_eq!(
        text.matches("PROPERTY_DEFINITION('semantic text'").count(),
        2
    );
    assert_eq!(count("GENERAL_PROPERTY"), 1);
    assert_eq!(count("GENERAL_PROPERTY_ASSOCIATION"), 2);
    let item = |value: &str| {
        let row = format!("DESCRIPTIVE_REPRESENTATION_ITEM('first','{value}')");
        let line = text.lines().find(|line| line.contains(&row)).expect("item");
        line[1..]
            .split_once('=')
            .expect("id")
            .0
            .trim()
            .parse::<u64>()
            .expect("id")
    };
    let lines = [item("B"), item("A")];
    assert!(exchange
        .records()
        .values()
        .filter(|record| is(record, "REPRESENTATION"))
        .any(|record| references(&record.partials.first().parameters[1]) == lines));
}

#[test]
fn a_note_without_a_target_is_on_the_part_and_charged() {
    let ir = cube(vec![note("general", &faces(&[]), "DEBURR")]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    let charged = charged(&report);
    let [(StepLossCode::PmiAnnotationReduced, message)] = charged[..] else {
        panic!("{charged:#?}");
    };
    assert!(message.contains(&id("general")), "{message}");
    let back = read(&text);
    let [back] = &back.model.pmi[..] else {
        panic!("{:#?}", back.model.pmi);
    };
    assert_eq!(
        back.definition,
        PmiDefinition::Note {
            text: "DEBURR".into()
        }
    );
    assert_eq!(back.targets.len(), 1);
}

#[test]
fn a_note_named_as_a_dimension_loses_the_name_and_not_the_text() {
    let key = "Linear Dimension.1";
    let ir = cube(vec![note(key, &faces(&["top"]), "F65")]);
    let (text, report) = write(&ir, StepSchema::Ap242Edition3);
    let charged = charged(&report);
    let [(StepLossCode::PmiAnnotationReduced, message)] = charged[..] else {
        panic!("{charged:#?}");
    };
    assert!(message.contains(&id(key)), "{message}");
    let back = read(&text);
    let [back] = &back.model.pmi[..] else {
        panic!("{:#?}", back.model.pmi);
    };
    assert_eq!(back.name, None);
    assert_eq!(back.definition, PmiDefinition::Note { text: "F65".into() });
}

#[test]
fn a_schema_without_semantic_text_charges_each_note() {
    let ir = cube(vec![
        note("first", &faces(&["top"]), "A"),
        note("second", &faces(&[]), "B"),
        annotation(
            "datum",
            &faces(&["left"]),
            &cadmpeg_core::json!({"kind": "datum", "identification": "A"}),
        ),
    ]);
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
        let (text, report) = write(&ir, schema);
        assert!(!text.contains("semantic text"), "{schema:?}");
        let charged = charged(&report);
        assert_eq!(charged.len(), 3, "{charged:#?}");
        for key in ["first", "second", "datum"] {
            let named = charged.iter().filter(|(code, message)| {
                *code == StepLossCode::PmiAnnotationNotWritten && message.contains(&id(key))
            });
            assert_eq!(named.count(), 1, "{schema:?} {key}: {charged:#?}");
        }
    }
}

/// Two parts hold a body each, and no definition is marked as the root.
#[test]
fn a_document_without_a_marked_root_keeps_its_drawing_and_its_pmi() {
    let mut ir = assembly(vec![note("general", &faces(&[]), "DEBURR")]);
    append_second_cube(&mut ir);
    let part_id = ProductDefinitionId::mint("test:model:definition#second").expect("identity");
    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part.label = Some("second".into());
    part.bodies = vec![ir.geometry.bodies[1].id.clone()];
    let occurrence = Occurrence::new(
        "test:model:occurrence#third".try_into().expect("identity"),
        part_id,
        Some(Transform::identity()),
    );
    let root = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
        .expect("assembly root");
    root.storage = Storage::Embedded;
    root.occurrences.push(occurrence.id.clone());
    ir.model.product_definitions.push(part);
    ir.model
        .product_definitions
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir.model.occurrences.push(occurrence);
    ir.model
        .occurrences
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir.model.drawings = vec![json::from_value(cadmpeg_core::json!({
        "id": "test:model:drawing#top",
        "name": "Top",
        "definition": {"kind": "view", "shows": [], "direction": [0.0, 0.0, 1.0],
            "x_direction": [1.0, 0.0, 0.0], "edge_classes": {}, "curves": [
                {"geometry": {"kind": "line", "start": [-5.0, 0.0], "end": [5.0, 1.0]}}]},
        "assets": [],
        "native_options": {},
        "source_settings": {},
    }))
    .expect("drawing")];

    let (text, _) = write(&ir, StepSchema::Ap242Edition3);
    let back = read(&text);
    let names: Vec<_> = back
        .model
        .drawings
        .iter()
        .map(|d| d.name.as_deref())
        .collect();
    assert_eq!(names, [Some("Top")], "{text}");
    let [note] = &back.model.pmi[..] else {
        panic!("{:#?}", back.model.pmi);
    };
    let root = back
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.label.as_deref() == Some("root"))
        .expect("root definition");
    let targets = json::to_value(&note.targets).expect("targets serialize");
    assert_eq!(
        targets[0]["entity"]["product"],
        root.id.as_str(),
        "{targets}"
    );
}
