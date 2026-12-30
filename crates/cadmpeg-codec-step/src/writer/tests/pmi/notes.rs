// SPDX-License-Identifier: Apache-2.0
//! Notes as semantic text.

use super::components::{assembly, within, PART, ROOT};
use super::presentations::{placed, presentation};
use super::{
    annotation, charged, cube, face, faces, id, is, parse, read, references, round_trips, write,
    PmiAnnotation, PmiDefinition, StepLossCode, StepSchema, Value,
};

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
