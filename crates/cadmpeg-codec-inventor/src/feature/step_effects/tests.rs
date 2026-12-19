// SPDX-License-Identifier: Apache-2.0
use std::collections::HashSet;

use cadmpeg_asm::history::EntityChange;
use cadmpeg_asm::sab::{Record, Token};

use super::{decide_record_level, decide_with_reach, StepChange, StepEffect};

fn record(name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index: 0,
        name: name.to_owned(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

/// The five common attribute fields of an attribute record.
fn common() -> Vec<Token> {
    vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Ref(1),
    ]
}

fn attrib(name: &str) -> Record {
    let mut tokens = common();
    tokens.push(Token::Long(38));
    record(name, tokens)
}

fn body(key: i64, attrib_ref: i64) -> Record {
    record(
        "body",
        vec![
            Token::Ref(attrib_ref),
            Token::Long(key),
            Token::Long(0),
            Token::Ref(-1),
        ],
    )
}

fn face(attrib_ref: i64, surface: i64) -> Record {
    record(
        "face",
        vec![
            Token::Ref(attrib_ref),
            Token::Long(0),
            Token::Long(0),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(surface),
        ],
    )
}

fn insert(slot: i64, after: Option<&Record>) -> StepChange<'_> {
    StepChange {
        change: EntityChange::Insert { new: slot },
        slot,
        before: None,
        after,
    }
}

fn delete(slot: i64, before: Option<&Record>) -> StepChange<'_> {
    StepChange {
        change: EntityChange::Delete { old: slot },
        slot,
        before,
        after: None,
    }
}

fn update<'a>(slot: i64, before: Option<&'a Record>, after: Option<&'a Record>) -> StepChange<'a> {
    StepChange {
        change: EntityChange::Update {
            old: slot,
            new: slot,
        },
        slot,
        before,
        after,
    }
}

fn keys(keys: &[i64]) -> HashSet<i64> {
    keys.iter().copied().collect()
}

fn slots(slots: &[i64]) -> HashSet<i64> {
    slots.iter().copied().collect()
}

#[test]
fn attribute_only_step_classes_attributes_only() {
    let tag = attrib("NMx_Generated_Brep_tag-NMx_Brep_tag-NamingMatching-attrib");
    let face_before = face(-1, 40);
    let face_after = face(77, 40);
    let steps = vec![
        insert(90, Some(&tag)),
        update(12, Some(&face_before), Some(&face_after)),
    ];
    assert_eq!(
        decide_record_level(&steps, &keys(&[1])),
        Some(StepEffect::AttributesOnly)
    );
}

#[test]
fn step_touching_geometry_is_not_attribute_only() {
    let tag = attrib("NMx_Generated_Brep_tag-NMx_Brep_tag-NamingMatching-attrib");
    let plane_before = record("plane", vec![Token::Ref(-1), Token::Long(0)]);
    let plane_after = record("plane", vec![Token::Ref(-1), Token::Long(1)]);
    let steps = vec![
        insert(90, Some(&tag)),
        update(40, Some(&plane_before), Some(&plane_after)),
    ];
    assert_eq!(decide_record_level(&steps, &keys(&[1])), None);
}

#[test]
fn body_insert_with_part_solid_key_makes_a_part_solid() {
    let made = body(7, -1);
    let steps = vec![insert(3, Some(&made))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[7])),
        Some(StepEffect::MakesOrRemovesPartSolid)
    );
    // The same body record with a key no part-solid link states is not a
    // part solid.
    assert_eq!(decide_record_level(&steps, &keys(&[8])), None);
}

#[test]
fn body_delete_with_part_solid_key_removes_a_part_solid() {
    let removed = body(7, -1);
    let steps = vec![delete(3, Some(&removed))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[7])),
        Some(StepEffect::MakesOrRemovesPartSolid)
    );
}

#[test]
fn body_update_is_neither_made_nor_removed() {
    // An update that changes a payload field is not attribute-only, and the
    // body check looks at insertions and deletions alone.
    let before = body(7, -1);
    let after = body(8, -1);
    let steps = vec![update(3, Some(&before), Some(&after))];
    assert_eq!(decide_record_level(&steps, &keys(&[7, 8])), None);
}

#[test]
fn body_update_of_the_attribute_reference_alone_is_attribute_only() {
    let before = body(7, -1);
    let after = body(7, 3);
    let steps = vec![update(3, Some(&before), Some(&after))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[7])),
        Some(StepEffect::AttributesOnly)
    );
}

#[test]
fn empty_step_has_no_record_level_class() {
    assert_eq!(decide_record_level(&[], &keys(&[7])), None);
}

#[test]
fn step_outside_the_part_solid_reach_touches_no_part_solid() {
    let tag = attrib("NMx_Matched_Entity-NamingMatching-attrib");
    let steps = vec![insert(90, Some(&tag)), delete(91, Some(&tag))];
    let effect = decide_with_reach(&steps, &slots(&[1, 2, 3]), &slots(&[1, 2, 3]));
    assert_eq!(effect, StepEffect::NoPartSolidTouched);
}

#[test]
fn inserted_record_inside_the_reach_changes_the_solid() {
    let plane = record("plane", vec![Token::Ref(-1), Token::Long(0)]);
    let steps = vec![insert(50, Some(&plane))];
    let effect = decide_with_reach(&steps, &slots(&[50]), &slots(&[1, 2]));
    assert_eq!(effect, StepEffect::ChangesSolid);
}

#[test]
fn deleted_record_inside_the_before_reach_changes_the_solid() {
    let old_face = face(-1, 40);
    let steps = vec![delete(50, Some(&old_face))];
    let effect = decide_with_reach(&steps, &slots(&[1, 2]), &slots(&[50]));
    assert_eq!(effect, StepEffect::ChangesSolid);
}

#[test]
fn update_equal_beyond_the_first_field_does_not_touch_the_solid() {
    let before = face(-1, 40);
    let after = face(77, 40);
    let steps = vec![update(50, Some(&before), Some(&after))];
    let effect = decide_with_reach(&steps, &slots(&[50]), &slots(&[50]));
    assert_eq!(effect, StepEffect::NoPartSolidTouched);
}

#[test]
fn update_changing_payload_inside_the_reach_changes_the_solid() {
    let before = face(-1, 40);
    let after = face(-1, 41);
    let steps = vec![update(50, Some(&before), Some(&after))];
    let effect = decide_with_reach(&steps, &slots(&[50]), &slots(&[50]));
    assert_eq!(effect, StepEffect::ChangesSolid);
}
