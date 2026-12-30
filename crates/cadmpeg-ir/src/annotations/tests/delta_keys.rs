// SPDX-License-Identifier: Apache-2.0
use crate::annotations::{AnnotationBuilder, AnnotationKey, AnnotationTarget, StreamHandle};
use crate::design::ids::EvaluationId;
use crate::ids::FaceId;
use crate::provenance::Exactness;

const EVALUATION: &str = "test:design:evaluation#1";
const FACE: &str = "test:brep:face#2";

fn evaluation() -> EvaluationId {
    EvaluationId::mint(EVALUATION).unwrap()
}

fn face() -> FaceId {
    FaceId::mint(FACE).unwrap()
}

#[test]
fn a_key_with_a_space_names_a_record_of_a_delta() {
    let key = AnnotationKey::in_delta(&evaluation(), &face());
    assert_eq!(key.as_str(), "test:design:evaluation#1 test:brep:face#2");
    assert_eq!(
        key.target(),
        AnnotationTarget::Delta {
            qualifier: EVALUATION,
            record: FACE
        }
    );
    assert_eq!(key.owner(), EVALUATION);
    assert_eq!(read(FACE).target(), AnnotationTarget::Entity(FACE));
}

fn read(text: &str) -> AnnotationKey {
    cadmpeg_core::serde_erase::json::from_value(serde_json::Value::from(text)).unwrap()
}

#[test]
fn a_malformed_key_is_read_by_its_first_space() {
    for (text, qualifier, record) in [
        ("a  b", "a", " b"),
        (" b", "", "b"),
        ("a ", "a", ""),
        (" ", "", ""),
    ] {
        let key = read(text);
        assert_eq!(key.as_str(), text);
        assert_eq!(key.target(), AnnotationTarget::Delta { qualifier, record });
        assert_eq!(key.owner(), qualifier);
    }
}

#[test]
fn a_delta_key_is_annotated_retained_by_its_qualifier_and_remapped_per_id() {
    let key = AnnotationKey::in_delta(&evaluation(), &face());
    let stream = StreamHandle::new(crate::stream_name!("source"));
    let mut builder = AnnotationBuilder::new();
    builder.note(&key, &stream, 7, Some("face"));
    builder.derived(&key, "tolerance").unwrap();
    builder.exactness(FACE, Exactness::Inferred);
    builder.retain_exactness(|owner| owner == EVALUATION);
    let mut annotations = builder.build();
    assert_eq!(annotations.provenance[key.as_str()].offset, Some(7));
    assert_eq!(
        annotations.exactness()[key.as_str()].fields()["tolerance"],
        Exactness::Derived
    );
    assert!(!annotations.exactness().contains_key(FACE));

    let mut calls = Vec::new();
    annotations
        .map_ids(|id| {
            calls.push(id.to_owned());
            Ok(format!("{id}-mapped"))
        })
        .unwrap()
        .unwrap();
    assert_eq!(calls, [FACE, EVALUATION]);
    let mapped = "test:design:evaluation#1-mapped test:brep:face#2-mapped";
    assert_eq!(annotations.provenance[mapped].offset, Some(7));
    assert!(annotations.exactness().contains_key(mapped));

    annotations.retain_entities(|owner| owner != "test:design:evaluation#1-mapped");
    assert!(annotations.provenance.is_empty());
    assert!(annotations.exactness().is_empty());
}
