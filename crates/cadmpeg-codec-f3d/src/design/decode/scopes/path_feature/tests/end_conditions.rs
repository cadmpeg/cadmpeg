// SPDX-License-Identifier: Apache-2.0

use super::super::loft_end_condition_loss;
use super::{
    listed_loft, loft_prefix, loft_scope_with_members, push_loft_body, LISTED_LOFT_MEMBERS,
};
use crate::loss::F3dLossCode;
use crate::records::feature::path_features::DesignLoftEndCondition;

/// A Loft whose first section has the parameters `Start Weight` 1 and
/// `Start TakeOff Angle` 60 deg and whose last section is free, from its
/// indexed header to the end condition after its section list.
const DIRECTION_AT_THE_FIRST_SECTION: [u8; 137] = [
    0x03, 0x00, 0x00, 0x00, 0x33, 0x37, 0x36, 0x21, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x01, 0x04, 0x00, 0x00,
    0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x38,
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x28, 0x01,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x30, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    0x26, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x23,
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
/// A Loft whose first section is free and whose last section is a point with
/// the parameter `End Weight`.
const TANGENT_POINT_AT_THE_LAST_SECTION: [u8; 127] = [
    0x03, 0x00, 0x00, 0x00, 0x33, 0x37, 0x39, 0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x01, 0x04, 0x00, 0x00,
    0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05,
    0x00, 0x00, 0x00, 0x01, 0x22, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x34, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x24, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x01, 0x2c, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

fn padded(frame: &[u8]) -> Vec<u8> {
    let mut bytes = frame.to_vec();
    bytes.resize(240, 0);
    bytes
}

#[test]
fn the_end_condition_after_the_section_list_is_that_of_the_first_section() {
    let members = vec![291, 294, 297, 300, 305, 308, 312];
    let loft = listed_loft(&padded(&DIRECTION_AT_THE_FIRST_SECTION), members);
    assert_eq!(loft.section_records, [296, 304]);
    let first = loft.first_condition.unwrap();
    assert_eq!(
        (first.value, first.angle_owner, first.weight_owner),
        (3, Some(294), Some(291))
    );
    let last = loft.last_condition.unwrap();
    assert_eq!(
        (last.value, last.angle_owner, last.weight_owner),
        (0, None, None)
    );
    assert_eq!(loft.merge_flag.unwrap().value, 1);
}

#[test]
fn an_end_with_an_owner_outside_the_reference_table_has_no_condition() {
    const FIRST_CONDITION_WORD: usize = 122;
    for value in [3, 0, 4] {
        let mut frame = DIRECTION_AT_THE_FIRST_SECTION;
        assert_eq!(frame[FIRST_CONDITION_WORD], 3);
        frame[FIRST_CONDITION_WORD] = value;
        for (unlisted, stated) in [(None, true), (Some(291), false), (Some(294), false)] {
            let members = [291, 294, 297, 300, 305, 308, 312]
                .into_iter()
                .filter(|member| Some(*member) != unlisted)
                .collect();
            let loft = listed_loft(&padded(&frame), members);
            assert_eq!(loft.section_records, [296, 304]);
            assert_eq!(
                loft.first_condition.map(|first| first.value),
                stated.then_some(u32::from(value))
            );
            assert_eq!(loft.last_condition.map(|last| last.value), Some(0));
        }
    }
}

#[test]
fn the_end_condition_before_the_rail_list_is_that_of_the_last_section() {
    let members = vec![290, 293, 296, 301, 304, 308];
    let loft = listed_loft(&padded(&TANGENT_POINT_AT_THE_LAST_SECTION), members);
    assert_eq!(loft.section_records, [292, 300]);
    let first = loft.first_condition.unwrap();
    assert_eq!(
        (first.value, first.angle_owner, first.weight_owner),
        (0, None, None)
    );
    let last = loft.last_condition.unwrap();
    assert_eq!(
        (last.value, last.angle_owner, last.weight_owner),
        (5, None, Some(290))
    );
}

#[test]
fn a_loft_body_without_the_condition_word_states_no_end_condition() {
    for (stated, value) in [(true, Some(0)), (false, None)] {
        let mut bytes = loft_prefix(29, true, false);
        bytes.truncate(33);
        bytes.push(0);
        push_loft_body(&mut bytes, stated, &[40], &[29, 44], false);
        let loft = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
        assert_eq!(loft.section_records, [29, 44]);
        assert_eq!(
            loft.last_condition
                .map(|condition: DesignLoftEndCondition| condition.value),
            value
        );
    }
}

#[test]
fn an_end_condition_of_a_loft_scope_type_version_other_than_nine_keeps_its_value_and_is_charged() {
    let direction = vec![291, 294, 297, 300, 305, 308, 312];
    let point = vec![290, 293, 296, 301, 304, 308];
    let mut last_only = direction.clone();
    last_only.retain(|member| *member != 291);
    for (bytes, members, first, last) in [
        (
            padded(&DIRECTION_AT_THE_FIRST_SECTION),
            direction,
            Some(3),
            Some(0),
        ),
        (
            padded(&DIRECTION_AT_THE_FIRST_SECTION),
            last_only,
            None,
            Some(0),
        ),
        (
            padded(&TANGENT_POINT_AT_THE_LAST_SECTION),
            point,
            Some(0),
            Some(5),
        ),
    ] {
        let scope = loft_scope_with_members(members.clone());
        let loft = listed_loft(&bytes, members);
        assert_eq!(loft.first_condition.map(|end| end.value), first);
        assert_eq!(loft.last_condition.map(|end| end.value), last);
        assert_eq!(loft_end_condition_loss(&scope, &loft, Some(9)), None);
        for version in [Some(8), Some(10), None] {
            assert_eq!(
                loft_end_condition_loss(&scope, &loft, version).map(|loss| loss.code),
                Some(F3dLossCode::FeatureLoftEndConditionAssumed.kind())
            );
        }
    }
}

#[test]
fn a_loft_that_states_no_end_condition_has_no_end_condition_loss() {
    let scope = loft_scope_with_members(LISTED_LOFT_MEMBERS.to_vec());
    let mut bytes = loft_prefix(29, true, false);
    bytes.truncate(33);
    bytes.push(0);
    push_loft_body(&mut bytes, false, &[40], &[29, 44], false);
    let loft = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(loft.section_records, [29, 44]);
    assert_eq!(loft_end_condition_loss(&scope, &loft, Some(8)), None);
}
