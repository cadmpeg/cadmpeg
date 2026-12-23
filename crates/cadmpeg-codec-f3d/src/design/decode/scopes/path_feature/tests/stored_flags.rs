// SPDX-License-Identifier: Apache-2.0

use super::super::loft_merge_flag_loss;
use super::{
    exact_path_feature_construction, listed_loft, loft_prefix, loft_scope_with_members,
    push_loft_body, six_lane_sweep_bytes, six_lane_sweep_scope, DesignPathFeatureConstruction,
    LISTED_LOFT_MEMBERS,
};
use crate::records::feature::path_features::DesignStoredFlag;
use cadmpeg_core::decode::u64_from_index;

/// Length of a same-segment reference and of a typed reference in a list.
const REFERENCE: usize = 11;
const TYPED_REFERENCE: usize = 51;
/// Length of the body head before the first reference of the Loft body.
const BODY_HEAD: usize = 12;

fn flag(value: u8, offset: usize) -> DesignStoredFlag {
    DesignStoredFlag {
        value,
        offset: u64_from_index(offset),
    }
}

#[test]
fn standard_and_compact_loft_bodies_store_the_closed_and_solid_flags_after_the_rail_list() {
    let mut standard = loft_prefix(29, true, false);
    standard.truncate(33);
    standard.push(0);
    let body = standard.len();
    push_loft_body(&mut standard, true, &[40, 50], &[29, 44], false);
    // The head, the null reference, the selector, the null reference, and
    // the counted rail list.
    let trailer = body + BODY_HEAD + 1 + 4 + 1 + 4 + 2 * REFERENCE;
    standard[trailer] = 1;
    let construction = listed_loft(&standard, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.rail_groups, vec![40, 50]);
    assert_eq!(construction.closed_flag, Some(flag(1, trailer)));
    assert_eq!(construction.solid_flag, Some(flag(0, trailer + 1)));

    let mut compact = loft_prefix(25, false, false);
    compact.truncate(30);
    let body = compact.len();
    push_loft_body(&mut compact, false, &[50], &[29, 44], true);
    let trailer = body + BODY_HEAD + 1 + 1 + 4 + TYPED_REFERENCE;
    compact[trailer + 1] = 7;
    let construction = listed_loft(&compact, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.rail_groups, vec![50]);
    assert_eq!(construction.closed_flag, Some(flag(0, trailer)));
    assert_eq!(construction.solid_flag, Some(flag(7, trailer + 1)));
}

#[test]
fn loft_lists_that_reach_the_reference_table_keep_their_reading_and_store_no_flags() {
    let mut bytes = loft_prefix(29, true, false);
    bytes.truncate(33);
    bytes.push(0);
    let body = bytes.len();
    push_loft_body(&mut bytes, true, &[40, 50], &[29, 44], false);
    let trailer = body + BODY_HEAD + 1 + 4 + 1 + 4 + 2 * REFERENCE;
    let mut scope = loft_scope_with_members(LISTED_LOFT_MEMBERS.to_vec());
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = u64_from_index(trailer + 2);
            draft.layout_fixture_references();
        })
        .unwrap();
    let Some(DesignPathFeatureConstruction::Loft(construction)) = exact_path_feature_construction(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &[],
    ) else {
        panic!("a Loft")
    };
    assert_eq!(construction.section_records, vec![29, 44]);
    assert_eq!(construction.rail_groups, vec![40, 50]);
    assert_eq!(
        (construction.closed_flag, construction.solid_flag),
        (None, None)
    );
}

#[test]
fn three_flag_loft_bodies_and_unread_lists_store_no_flags() {
    let mut three_flag = loft_prefix(24, false, true);
    three_flag.truncate(29);
    push_loft_body(&mut three_flag, true, &[40], &[29, 44], false);
    let construction = listed_loft(&three_flag, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.operation_offset, 24);
    assert_eq!(construction.section_records, vec![29, 44]);
    assert_eq!(
        (construction.closed_flag, construction.solid_flag),
        (None, None)
    );

    let mut unread = loft_prefix(29, true, false);
    unread.truncate(33);
    unread.push(0);
    push_loft_body(&mut unread, true, &[60], &[29, 44], false);
    let construction = listed_loft(&unread, LISTED_LOFT_MEMBERS.to_vec());
    assert!(construction.section_records.is_empty());
    assert_eq!(
        (construction.closed_flag, construction.solid_flag),
        (None, None)
    );
}

#[test]
fn six_lane_sweep_scopes_store_the_solid_flag_eleven_bytes_after_the_operation() {
    for (prologue, operation) in [
        (vec![(20, 1), (25, 4), (29, 1), (30, 3), (36, 0)], 225),
        (vec![(21, 2), (25, 1), (26, 3), (32, 1)], 221),
    ] {
        let (bytes, _) = six_lane_sweep_bytes(&prologue);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
            exact_path_feature_construction(&bytes, &records, &six_lane_sweep_scope(), &[])
        else {
            panic!("a six-lane Sweep: {prologue:?}")
        };
        assert_eq!(sweep.operation_offset, operation);
        let at = usize::try_from(operation).unwrap() + 11;
        assert_eq!(sweep.solid_flag, Some(flag(bytes[at], at)), "{prologue:?}");
    }
}

#[test]
fn a_six_lane_sweep_solid_flag_at_the_reference_table_is_not_read() {
    let (bytes, _) = six_lane_sweep_bytes(&[(20, 1), (25, 4), (29, 1), (30, 3), (36, 1)]);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut scope = six_lane_sweep_scope();
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = draft.byte_offset + 36;
            draft.layout_fixture_references();
        })
        .unwrap();
    let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
        exact_path_feature_construction(&bytes, &records, &scope, &[])
    else {
        panic!("a six-lane Sweep")
    };
    assert_eq!(sweep.operation_offset, 225);
    assert_eq!(sweep.solid_flag, None);
}

#[test]
fn a_six_lane_sweep_of_another_prologue_or_scope_body_start_stores_no_solid_flag() {
    for prologue in [
        vec![(15, 1), (21, 2), (25, 4), (29, 1), (30, 3), (36, 1)],
        vec![
            (20, 1),
            (25, 4),
            (29, 1),
            (30, 1),
            (32, 1),
            (33, 1),
            (34, 1),
        ],
        vec![(20, 1), (25, 4), (29, 1), (33, 1), (34, 1), (36, 1)],
        vec![(21, 2), (25, 1), (26, 3), (31, 1), (32, 1)],
    ] {
        let (bytes, _) = six_lane_sweep_bytes(&prologue);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let Some(DesignPathFeatureConstruction::Sweep(sweep)) =
            exact_path_feature_construction(&bytes, &records, &six_lane_sweep_scope(), &[])
        else {
            panic!("a six-lane Sweep: {prologue:?}")
        };
        assert_eq!(sweep.solid_flag, None, "{prologue:?}");
    }
}

/// The standard and the compact four-flag Loft whose merge flag is `merge`,
/// with a body that omits the condition word.
fn four_flag_lofts(merge: u8) -> [Vec<u8>; 2] {
    let mut standard = loft_prefix(29, true, false);
    standard[28] = merge;
    standard.truncate(33);
    standard.push(0);
    let mut compact = loft_prefix(25, false, false);
    compact[24] = merge;
    compact.truncate(30);
    [standard, compact].map(|mut bytes| {
        push_loft_body(&mut bytes, false, &[40], &[29, 44], false);
        bytes
    })
}

#[test]
fn the_merge_flag_of_a_loft_scope_type_version_other_than_nine_is_charged() {
    let scope = loft_scope_with_members(LISTED_LOFT_MEMBERS.to_vec());
    for merge in [0, 1] {
        for bytes in four_flag_lofts(merge) {
            let construction = listed_loft(&bytes, LISTED_LOFT_MEMBERS.to_vec());
            assert_eq!(construction.merge_flag.map(|flag| flag.value), Some(merge));
            assert_eq!(loft_merge_flag_loss(&scope, &construction, Some(9)), None);
            for version in [Some(8), Some(10), None] {
                assert_eq!(
                    loft_merge_flag_loss(&scope, &construction, version).map(|loss| loss.code),
                    Some(crate::loss::F3dLossCode::FeatureLoftMergeFlagAssumed.kind())
                );
            }
        }
    }
}

#[test]
fn a_loft_that_states_no_merge_flag_has_no_merge_flag_loss() {
    let scope = loft_scope_with_members(LISTED_LOFT_MEMBERS.to_vec());
    let mut three_flags = loft_prefix(24, false, true);
    three_flags.truncate(29);
    push_loft_body(&mut three_flags, false, &[40], &[29, 44], false);
    let construction = listed_loft(&three_flags, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(construction.section_records, [29, 44]);
    assert_eq!(loft_merge_flag_loss(&scope, &construction, Some(7)), None);

    let [mut standard, _] = four_flag_lofts(1);
    standard[28] = 7;
    let construction = listed_loft(&standard, LISTED_LOFT_MEMBERS.to_vec());
    assert_eq!(loft_merge_flag_loss(&scope, &construction, Some(8)), None);
}
