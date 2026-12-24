// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::sab::{framed_history_record, record as named_record};

fn record(attribute: i64, carrier: i64) -> Record {
    Record {
        index: 1,
        name: "face".into(),
        tokens: vec![
            Token::Ref(attribute),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(carrier),
            Token::False,
            Token::False,
        ]
        .into(),
        offset: 0,
        len: 0,
    }
}

fn named(name: &str, tokens: Vec<Token>) -> Record {
    named_record(1, name, tokens)
}

#[test]
fn transition_geometry_compares_positions_parameters_and_senses() {
    for (old, new) in [
        (
            Token::Position([0.0, 2.0, 3.0]),
            Token::Position([1.0, 2.0, 3.0]),
        ),
        (Token::Vector2([0.0, 1.0]), Token::Vector2([0.0, 2.0])),
        (Token::Double(1.0), Token::Double(2.0)),
        (Token::False, Token::True),
        (Token::Ref(2), Token::Ref(3)),
    ] {
        let mut before = record(20, 30);
        let mut after = record(21, 30);
        before.tokens = vec![Token::Ref(20), old].into();
        after.tokens = vec![Token::Ref(21), new].into();
        assert!(!same_content(&before, &after));
    }
}

#[test]
fn transition_geometry_requires_matching_record_type_and_prefix() {
    let before = record(20, 30);
    let mut after = record(21, 30);
    after.name = "edge".into();
    assert!(!same_content(&before, &after));
    after.name = "face".into();
    after.tokens = before.tokens[1..].to_vec().into();
    assert!(!same_content(&before, &after));
}

#[test]
fn transition_geometry_reads_the_wrapped_snapshot_record_after_its_name_chain() {
    let active = framed_history_record(false, &["body"], &[61, -1, 8, -1, -1]);
    let snapshot = framed_history_record(true, &["body"], &[70, -1, 8, -1, -1]);
    assert_eq!(snapshot.name, "body");
    assert!(same_content(&snapshot, &active));
    assert!(same_content(&active, &snapshot));
    let moved = framed_history_record(true, &["body"], &[70, -1, 9, -1, -1]);
    assert!(!same_content(&moved, &active));
    let surface = framed_history_record(false, &["plane", "surface"], &[61, -1, 8]);
    let snapshot_surface = framed_history_record(true, &["plane", "surface"], &[70, -1, 8]);
    assert_eq!(snapshot_surface.name, "plane-surface");
    assert!(same_content(&snapshot_surface, &surface));
}

#[test]
fn transition_geometry_keeps_a_payload_identifier_that_is_not_the_record_name() {
    let before = named("body", vec![Token::Ident("lump".into()), Token::Ref(3)]);
    let after = named("body", vec![Token::Ref(3)]);
    assert!(!same_content(&before, &after));
}

#[test]
fn a_wrapped_name_can_contain_hyphens_inside_an_identifier() {
    let mut wrapped = record(1, 2);
    wrapped.name = "a-b-c-d".into();
    wrapped.tokens = vec![
        Token::SubIdent("a-b".into()),
        Token::Ident("c-d".into()),
        Token::Long(7),
    ]
    .into();
    assert_eq!(payload(&wrapped), &[Token::Long(7)]);
    wrapped.name = "a-bc-d".into();
    assert_eq!(payload(&wrapped), wrapped.tokens.as_ref());
}

#[test]
fn an_archived_body_name_is_framing_in_the_geometry_flag() {
    let archived = named(
        "body",
        vec![Token::Ident("body".into()), Token::Ref(9), Token::Ref(3)],
    );
    let live = named("body", vec![Token::Ref(2), Token::Ref(3)]);
    assert!(same_content(&archived, &live));
    assert!(same_content(&live, &archived));
    let changed = named("body", vec![Token::Ref(2), Token::Ref(5)]);
    assert!(!same_content(&archived, &changed));
    assert!(!same_content(&changed, &archived));
}

#[test]
fn an_attribute_record_ends_its_name_chain_in_the_attribute_base_class() {
    let is_attribute = |name: &str| named(name, Vec::new()).is_attribute();
    assert!(is_attribute("ATTRIB_CUSTOM-attrib"));
    assert!(is_attribute("name_attrib-gen-attrib"));
    assert!(is_attribute("attrib"));
    assert!(!is_attribute("name_attrib"));
    assert!(!is_attribute("face"));
}

#[test]
fn a_changed_attribute_value_is_a_change_of_attribute_data() {
    let attribute = |value| {
        named(
            "ATTRIB_CUSTOM-attrib",
            vec![Token::Ref(-1), Token::Long(value)],
        )
    };
    let (before, after) = (attribute(1), attribute(2));
    assert!(!same_content(&before, &after));
    assert!(changes_attributes_only(Some(&before), Some(&after)));
    assert!(changes_attributes_only(None, Some(&after)));
    assert!(changes_attributes_only(Some(&before), None));
    let face = record(20, 30);
    assert!(changes_attributes_only(Some(&face), Some(&record(21, 30))));
    assert!(!changes_attributes_only(Some(&face), Some(&record(21, 31))));
    assert!(!changes_attributes_only(Some(&face), Some(&after)));
    assert!(!changes_attributes_only(None, Some(&face)));
}
