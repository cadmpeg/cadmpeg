// SPDX-License-Identifier: Apache-2.0

use super::super::exact_scale_operation;
use crate::design::decode::parameters::parse_design_parameter_record;
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::design::test_support::{indexed_record_offsets_for_test, parameter_record};
use crate::layout::indexed_design_record_header;
use crate::test_support::lp_utf16;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::body_ops::{DesignScaleFactors, DesignScaleOperation};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterOwner, DesignParameterOwnerWire,
};
use cadmpeg_ir::scalar::PositiveReal;

const EPS_SCALE_VALUE: f64 = 1.0e-12;
const SCALE_TYPE_GUID: &str = "D45FD6C4-161B-4240-BFAC-83A7C2C97A0C";

#[test]
fn legacy_scale_with_short_or_extended_tail_resolves_center_and_history_states() {
    for (start, tail) in [(0, 77), (13, 78)] {
        let (bytes, position_at) = scale_fixture(5, tail, start);
        let scope = parse_scope(&bytes, start).expect("synthetic Scale scope");
        let offset = u64_from_index(start);
        assert_eq!(scope.frame_length(), 231 + u64_from_index(tail));
        assert_eq!(scope.reference_count_offset(), offset + 154);
        assert_eq!(scope.kind_offset(), offset + 221);
        assert_eq!(scope.feature_ordinal_offset(), offset + 231);
        assert_eq!(scope.previous_history_state_id_offset(), Some(offset + 262));
        assert_eq!(scope.history_state_id(), Some(19));
        assert_eq!(scope.previous_history_state_id(), Some(17));

        let operation = decode_scale(
            &bytes,
            start,
            &crate::design::decode::meta::StreamTypes::default(),
        )
        .expect("uniform Scale with fixed tail");
        assert_eq!(operation.body_group_record_index, 102);
        assert_eq!(operation.center_record_index, 105);
        assert_eq!(uniform(&operation).unwrap().1, offset + 21);
        assert!((uniform(&operation).unwrap().0.get() - 2.5).abs() < EPS_SCALE_VALUE);
        let center = operation.center_position.expect("point-data center");
        assert_eq!(center.offset, u64_from_index(position_at));
        for (actual, expected) in center.value.into_iter().zip([1.25, -2.5, 3.75]) {
            assert!((actual.get() - expected).abs() < EPS_SCALE_VALUE);
        }
    }
}

#[test]
fn legacy_scale_with_extended_tail_refuses_invalid_factors() {
    let (bytes, _) = scale_fixture(5, 78, 0);
    assert!(decode_scale(
        &bytes,
        0,
        &crate::design::decode::meta::StreamTypes::default()
    )
    .is_some());
    for factor in [
        0.0f64,
        -0.0,
        -1.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        let mut invalid = bytes.clone();
        invalid[21..29].copy_from_slice(&factor.to_le_bytes());
        assert!(decode_scale(
            &invalid,
            0,
            &crate::design::decode::meta::StreamTypes::default()
        )
        .is_none());
    }
}

#[test]
fn legacy_scale_with_extended_tail_requires_complete_matching_references() {
    let (bytes, _) = scale_fixture(5, 78, 0);
    assert!(decode_scale(
        &bytes,
        0,
        &crate::design::decode::meta::StreamTypes::default()
    )
    .is_some());
    for marker in [29, 40, 64] {
        for delta in 0..11 {
            let mut invalid = bytes.clone();
            invalid[marker + delta] ^= 1;
            assert!(decode_scale(
                &invalid,
                0,
                &crate::design::decode::meta::StreamTypes::default()
            )
            .is_none());
        }
    }
    for offset in (16..21).chain(51..64) {
        let mut invalid = bytes.clone();
        invalid[offset] ^= 1;
        assert!(decode_scale(
            &invalid,
            0,
            &crate::design::decode::meta::StreamTypes::default()
        )
        .is_none());
    }
}

#[test]
fn a_scale_charges_a_byte_that_its_layout_states_otherwise() {
    let (bytes, _) = scale_fixture(5, 78, 0);
    let (stated, none) = decode_scale_with_losses(
        &bytes,
        0,
        &crate::design::decode::meta::StreamTypes::default(),
    );
    assert!(none.is_empty());
    for offset in [11, 15, 75, 79, 150, 151, 153] {
        let mut other = bytes.clone();
        other[offset] ^= 1;
        assert_eq!(
            decode_scale_with_losses(
                &other,
                0,
                &crate::design::decode::meta::StreamTypes::default()
            ),
            (assumed(stated.clone()), layout_loss()),
            "{offset}"
        );
    }
}

/// `operation` with an assumed layout.
fn assumed(operation: Option<DesignScaleOperation>) -> Option<DesignScaleOperation> {
    operation.map(|operation| DesignScaleOperation {
        assumed_layout: true,
        ..operation
    })
}

fn uniform(operation: &DesignScaleOperation) -> Option<(PositiveReal, u64)> {
    match operation.factors {
        DesignScaleFactors::Uniform { factor, offset } => Some((factor, offset)),
        DesignScaleFactors::PerAxis { .. } => None,
    }
}

fn layout_loss() -> Vec<String> {
    vec!["feature.scale-layout-assumed".to_owned()]
}

/// Appends the construction group `record` of `members` and its paired header.
fn append_scale_group(bytes: &mut Vec<u8>, record: u32, members: &[u32]) {
    append_scale_fixture_header(bytes, *b"337", record);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for &member in members {
        append_marked_reference(bytes, member);
    }
    append_scale_fixture_header(bytes, *b"259", record);
}

#[test]
fn a_scale_charges_a_reference_table_that_contradicts_its_body_group() {
    for (table, members, stated) in [
        (&[101, 102, 103, 104, 105][..], &[103][..], true),
        (&[101, 102, 103, 104, 106, 105], &[103, 104], true),
        (&[101, 102, 103, 104, 106, 105], &[104, 103], false),
        (&[101, 102, 103, 104, 106, 105], &[103], false),
        (&[101, 102, 103, 104, 105], &[107], false),
        (&[101, 102, 103, 104, 105], &[], true),
        (&[101, 102, 103, 104, 106, 105], &[], false),
    ] {
        let mut bytes = labeled_scale_fixture(legacy_uniform_prefix(), table);
        if !members.is_empty() {
            append_scale_group(&mut bytes, 102, members);
        }
        let (operation, losses) = decode_scale_with_losses(
            &bytes,
            0,
            &crate::design::decode::meta::StreamTypes::default(),
        );
        let operation = operation.expect("uniform Scale");
        assert_eq!(operation.assumed_layout, !stated, "{table:?} {members:?}");
        assert_eq!(losses.is_empty(), stated, "{table:?} {members:?}");
        assert_eq!(operation.body_group_record_index, 102);
    }
}

/// A body group with a property block, and with members that carry their type.
#[test]
fn a_scale_reads_the_members_of_a_group_with_properties_or_typed_references() {
    const MEMBER_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
    for (properties, typed) in [(true, false), (false, true), (true, true)] {
        for (members, stated) in [([103, 104], true), ([104, 103], false)] {
            let (mut bytes, _) = scale_fixture(6, 76, 0);
            append_scale_fixture_header(&mut bytes, *b"337", 102);
            bytes.extend_from_slice(&[0; 9]);
            bytes.push(u8::from(properties));
            if properties {
                bytes.extend_from_slice(&[0; 4]);
            }
            bytes.extend_from_slice(&2_u32.to_le_bytes());
            for member in members {
                if typed {
                    crate::test_support::typed_local_reference(
                        &mut bytes,
                        u64::from(member),
                        MEMBER_TYPE,
                    );
                } else {
                    append_marked_reference(&mut bytes, member);
                }
            }
            append_scale_fixture_header(&mut bytes, *b"259", 102);
            let (operation, losses) = decode_scale_with_losses(
                &bytes,
                0,
                &crate::design::decode::meta::StreamTypes::default(),
            );
            let assumed = operation.expect("uniform Scale").assumed_layout;
            assert_eq!(assumed, !stated, "{properties} {typed} {members:?}");
            assert_eq!(losses.is_empty(), stated, "{properties} {typed}");
        }
    }
}

#[test]
fn a_scale_states_no_center_position_without_finite_point_data_of_the_correct_type() {
    let (bytes, position_at) = scale_fixture(5, 78, 0);
    let point_type = crate::design::decode::meta::StreamTypes::from_iter([(
        105,
        ("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 3),
    )]);
    let center = |bytes: &[u8], types: &crate::design::decode::meta::StreamTypes<'_>| {
        let operation = decode_scale(bytes, 0, types).expect("uniform Scale");
        assert_eq!(operation.center_record_index, 105);
        operation.center_position
    };
    assert!(center(&bytes, &point_type).is_some());
    for axis in 0..3 {
        for coordinate in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut invalid = bytes.clone();
            let at = position_at + axis * 8;
            invalid[at..at + 8].copy_from_slice(&coordinate.to_le_bytes());
            assert_eq!(center(&invalid, &point_type), None);
        }
    }
    let other_type = crate::design::decode::meta::StreamTypes::from_iter([(
        105,
        ("00000000-0000-0000-0000-000000000001", 3),
    )]);
    assert_eq!(center(&bytes, &other_type), None);
}

#[test]
fn a_scale_reads_at_each_frame_length_and_reference_count() {
    for (count, tail_length) in [
        (5, 72),
        (5, 76),
        (5, 77),
        (5, 78),
        (5, 87),
        (6, 72),
        (6, 76),
        (6, 77),
        (6, 78),
    ] {
        let (bytes, _) = scale_fixture(count, tail_length, 0);
        let (operation, losses) = decode_scale_with_losses(
            &bytes,
            0,
            &crate::design::decode::meta::StreamTypes::default(),
        );
        let operation = operation.expect("uniform Scale");
        assert_eq!(operation.body_group_record_index, 102);
        assert_eq!(operation.center_record_index, 105);
        let stated = count == 5 && (76..=78).contains(&tail_length);
        assert_eq!(losses.is_empty(), stated, "{count} {tail_length}");
        assert_eq!(operation.assumed_layout, !stated);
    }
}

#[test]
fn a_uniform_scale_charges_a_tail_that_its_head_and_references_do_not_have() {
    let several = [101, 102, 103, 104, 107, 106, 105];
    let labeled = |table: &[u32]| labeled_scale_fixture(legacy_uniform_prefix(), table);
    let plain = |count, tail| scale_fixture(count, tail, 0).0;
    for (marked_head, bytes, members, stated) in [
        (false, plain(5, 76), &[103][..], true),
        (false, plain(5, 78), &[103], true),
        (false, plain(6, 76), &[103, 104], true),
        (false, plain(6, 77), &[103, 104], false),
        (false, plain(6, 78), &[103, 104], false),
        (false, labeled(&[101, 102, 103, 104, 105]), &[103], true),
        (
            false,
            labeled(&[101, 102, 103, 104, 106, 105]),
            &[103, 104],
            true,
        ),
        (false, labeled(&several), &[103, 104, 107], false),
        (true, plain(5, 76), &[103], false),
        (true, plain(5, 77), &[103], true),
        (true, plain(5, 78), &[103], true),
        (true, plain(6, 72), &[103, 104], true),
        (true, plain(6, 77), &[103, 104], true),
        (true, labeled(&several), &[103, 104, 107], true),
    ] {
        let mut bytes = bytes;
        append_scale_group(&mut bytes, 102, members);
        if marked_head {
            bytes.splice(20..21, [1, 0, 0, 0, 0]);
        }
        let mut losses = Vec::new();
        let operation = decode_scale_into(
            &bytes,
            0,
            &crate::design::decode::meta::StreamTypes::default(),
            &mut losses,
        )
        .unwrap_or_else(|| panic!("no Scale: {marked_head} {members:?} {}", bytes.len()));
        assert_eq!(
            operation.assumed_layout, !stated,
            "{marked_head} {members:?}"
        );
        assert_eq!(losses.len(), usize::from(!stated));
        for loss in losses {
            assert!(
                loss.message
                    .contains("has a scope tail of another length than its head marker"),
                "{}",
                loss.message
            );
        }
    }
}

#[test]
fn a_scale_reads_under_any_kind_spelling() {
    for (count, tail_length) in [(5, 72), (5, 76), (5, 77), (5, 78), (6, 76), (6, 78)] {
        let (english, _) = named_scale_fixture("Scale", count, tail_length, 0);
        let (french, _) = named_scale_fixture("Echelle", count, tail_length, 0);
        let english = decode_typed_scale(&english).expect("English legacy Scale");
        let french = decode_typed_scale(&french).expect("French legacy Scale");
        assert_eq!(
            french.body_group_record_index,
            english.body_group_record_index
        );
        assert_eq!(french.center_record_index, english.center_record_index);
        assert_eq!(french.assumed_layout, english.assumed_layout);
        assert_eq!(uniform(&french).unwrap().1, uniform(&english).unwrap().1);
        assert!((uniform(&french).unwrap().0.get() - 2.5).abs() < EPS_SCALE_VALUE);
    }
}

#[test]
fn modern_scale_projects_the_short_fixed_tail() {
    let (mut bytes, _) = scale_fixture(5, 77, 0);
    let prefix = legacy_uniform_prefix();
    let modern = [&[1, 0, 0, 0][..], &prefix[20..]].concat();
    bytes.splice(20..prefix.len(), modern);
    let operation = decode_scale(
        &bytes,
        0,
        &crate::design::decode::meta::StreamTypes::default(),
    )
    .expect("short modern Scale");
    assert_eq!(operation.body_group_record_index, 102);
    assert_eq!(operation.center_record_index, 105);
    let (factor, offset) = uniform(&operation).unwrap();
    assert_eq!(offset, 25);
    assert!((factor.get() - 2.5).abs() < EPS_SCALE_VALUE);
    assert!(!operation.assumed_layout);
    bytes[79] = 0;
    assert_eq!(
        decode_scale(
            &bytes,
            0,
            &crate::design::decode::meta::StreamTypes::default()
        ),
        assumed(Some(operation))
    );
}

#[test]
fn named_legacy_scale_projects_one_body_group_member() {
    let prefix = legacy_uniform_prefix();
    let bytes = labeled_scale_fixture(prefix, &[101, 102, 103, 104, 105]);
    let scope = parse_scope(&bytes, 0).unwrap();
    assert_eq!(scope.label.as_ref().unwrap().value, "Example");
    assert_eq!(scope.previous_history_state_id(), Some(17));
    let operation = decode_scale(
        &bytes,
        0,
        &crate::design::decode::meta::StreamTypes::default(),
    )
    .expect("named uniform Scale");
    assert_eq!(operation.body_group_record_index, 102);
    assert_eq!(operation.center_record_index, 105);
    assert!((uniform(&operation).unwrap().0.get() - 2.5).abs() < EPS_SCALE_VALUE);
}

#[test]
fn named_legacy_scale_projects_a_group_of_two_members() {
    let bytes = labeled_scale_fixture(legacy_uniform_prefix(), &[101, 102, 103, 104, 106, 105]);
    let operation = decode_scale(
        &bytes,
        0,
        &crate::design::decode::meta::StreamTypes::default(),
    )
    .expect("named uniform Scale");
    assert_eq!(operation.body_group_record_index, 102);
    assert_eq!(operation.center_record_index, 105);
}

/// The members of a Scale record from its header through its body groups.
struct ScaleMembers {
    marked_head: bool,
    typed: bool,
    factor: f64,
    uniform_flag: u8,
    uniform_owner: Option<u32>,
    axis_owners: [Option<u32>; 3],
    groups: Vec<u32>,
    type_guids: [&'static str; 3],
}

impl ScaleMembers {
    fn uniform() -> Self {
        Self {
            marked_head: false,
            typed: false,
            factor: 2.5,
            uniform_flag: 1,
            uniform_owner: Some(101),
            axis_owners: [None; 3],
            groups: vec![102],
            type_guids: [
                "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44",
                "D91D429C-1BB5-4640-B49F-69AF14F463E9",
                "2CA5A1CD-C99B-4C9B-91AF-57989148E841",
            ],
        }
    }

    fn fixture(&self, references: &[u32]) -> Vec<u8> {
        let [center_type, owner_type, group_type] = self.type_guids;
        let mut prefix = Vec::new();
        append_scale_fixture_header(&mut prefix, *b"350", 100);
        prefix.extend_from_slice(&[0; 9]);
        prefix.push(u8::from(self.marked_head));
        if self.marked_head {
            prefix.extend_from_slice(&[0; 4]);
        }
        prefix.extend_from_slice(&self.factor.to_le_bytes());
        let reference = |prefix: &mut Vec<u8>, target: Option<u32>, type_guid: &str| match target {
            None => prefix.push(0),
            Some(target) if self.typed => {
                crate::test_support::typed_local_reference(prefix, u64::from(target), type_guid);
            }
            Some(target) => append_marked_reference(prefix, target),
        };
        reference(&mut prefix, Some(105), center_type);
        reference(&mut prefix, self.uniform_owner, owner_type);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&[0, self.uniform_flag]);
        for owner in self.axis_owners {
            reference(&mut prefix, owner, owner_type);
        }
        prefix.extend_from_slice(&u32::try_from(self.groups.len()).unwrap().to_le_bytes());
        for &group in &self.groups {
            reference(&mut prefix, Some(group), group_type);
        }
        labeled_scale_fixture(prefix, references)
    }
}

#[test]
fn a_scale_reads_marked_and_typed_references_after_either_head() {
    for typed in [false, true] {
        for marked_head in [false, true] {
            for groups in [vec![102], vec![102, 103]] {
                let members = ScaleMembers {
                    marked_head,
                    typed,
                    groups: groups.clone(),
                    ..ScaleMembers::uniform()
                };
                let bytes = members.fixture(&[101, 102, 103, 104, 105]);
                let (operation, losses) = decode_scale_with_losses(
                    &bytes,
                    0,
                    &crate::design::decode::meta::StreamTypes::default(),
                );
                let operation = operation.expect("uniform Scale record");
                let assumed = typed || groups.len() > 1;
                assert_eq!(
                    losses,
                    assumed
                        .then_some("feature.scale-layout-assumed")
                        .into_iter()
                        .collect::<Vec<_>>()
                );
                assert_eq!(operation.body_group_record_index, groups[0]);
                assert_eq!(operation.further_body_group_record_indices, groups[1..]);
                assert_eq!(operation.center_record_index, 105);
                assert!(operation.center_position.is_some());
                let (factor, offset) = uniform(&operation).unwrap();
                assert!((factor.get() - 2.5).abs() < EPS_SCALE_VALUE);
                assert_eq!(offset, if marked_head { 25 } else { 21 });
            }
        }
    }
}

#[test]
fn a_typed_scale_reference_requires_the_type_of_its_role() {
    let table = [101, 102, 103, 104, 105];
    for role in 0..3 {
        let mut members = ScaleMembers {
            typed: true,
            ..ScaleMembers::uniform()
        };
        assert!(decode_scale(
            &members.fixture(&table),
            0,
            &crate::design::decode::meta::StreamTypes::default()
        )
        .is_some());
        members.type_guids[role] = "00000000-0000-0000-0000-000000000001";
        assert!(
            decode_scale(
                &members.fixture(&table),
                0,
                &crate::design::decode::meta::StreamTypes::default()
            )
            .is_none(),
            "{role}"
        );
    }
}

#[test]
fn a_scale_requires_the_owners_of_its_uniform_flag_and_a_body_group() {
    let table = [101, 102, 103, 104, 105];
    let axes = [Some(201), Some(205), Some(209)];
    for (uniform_flag, uniform_owner, axis_owners) in [
        (0, Some(101), [None; 3]),
        (1, None, [None; 3]),
        (1, None, axes),
        (1, Some(101), axes),
        (2, Some(101), [None; 3]),
    ] {
        let members = ScaleMembers {
            uniform_flag,
            uniform_owner,
            axis_owners,
            ..ScaleMembers::uniform()
        };
        let owners = [uniform_owner].into_iter().chain(axis_owners).flatten();
        let table = owners.chain([102, 103, 105]).collect::<Vec<_>>();
        assert!(
            decode_scale(
                &members.fixture(&table),
                0,
                &crate::design::decode::meta::StreamTypes::default()
            )
            .is_none(),
            "{uniform_flag} {uniform_owner:?} {axis_owners:?}"
        );
    }
    let ungrouped = ScaleMembers {
        groups: Vec::new(),
        ..ScaleMembers::uniform()
    };
    assert!(decode_scale(
        &ungrouped.fixture(&table),
        0,
        &crate::design::decode::meta::StreamTypes::default()
    )
    .is_none());
}

#[test]
fn a_scale_requires_the_table_order_of_its_owner_group_and_center() {
    for table in [
        [102, 101, 103, 104, 105],
        [101, 103, 102, 104, 105],
        [101, 102, 103, 105, 104],
    ] {
        let bytes = ScaleMembers::uniform().fixture(&table);
        assert!(
            decode_scale(
                &bytes,
                0,
                &crate::design::decode::meta::StreamTypes::default()
            )
            .is_none(),
            "{table:?}"
        );
    }
}

#[test]
fn a_scale_with_two_groups_lists_each_group_before_its_members() {
    let members = ScaleMembers {
        groups: vec![102, 110],
        ..ScaleMembers::uniform()
    };
    let read = |table: &[u32]| {
        decode_scale(
            &members.fixture(table),
            0,
            &crate::design::decode::meta::StreamTypes::default(),
        )
        .map(|operation| operation.further_body_group_record_indices)
    };
    assert_eq!(read(&[101, 102, 103, 110, 111, 104, 105]), Some(vec![110]));
    assert_eq!(read(&[101, 110, 111, 102, 103, 104, 105]), None);
    assert_eq!(read(&[101, 102, 103, 111, 104, 105]), None);
}

#[test]
fn a_scale_record_of_another_type_charges_its_assumed_layout() {
    let bytes = ScaleMembers::uniform().fixture(&[101, 102, 103, 104, 105]);
    for (type_guid, expected) in [
        (SCALE_TYPE_GUID, &[][..]),
        (
            "548B7CBE-2184-4DB5-8B56-24418E5005DF",
            &["feature.scale-layout-assumed"][..],
        ),
    ] {
        let types = crate::design::decode::meta::StreamTypes::from_iter([(100, (type_guid, 3))]);
        let (operation, losses) = decode_scale_with_losses(&bytes, 0, &types);
        assert!(operation.is_some(), "{type_guid}");
        assert_eq!(losses, expected);
    }
    let scope = parse_scope(&bytes, 0).unwrap();
    let mut losses = Vec::new();
    let untyped = exact_scale_operation(
        &bytes,
        &indexed_record_offsets_for_test(&bytes),
        &scope,
        None,
        &crate::design::decode::meta::StreamTypes::default(),
        &[],
        &[],
        &mut losses,
    );
    assert!(untyped.unwrap().assumed_layout);
    let [loss] = losses.as_slice() else {
        panic!("one loss")
    };
    assert!(loss
        .message
        .contains("has a record type that the type table does not give; its members"));
}

#[test]
fn a_scale_requires_each_named_record_in_its_reference_table() {
    for absent in [101, 102, 105] {
        let table =
            [101, 102, 103, 104, 105].map(|record| if record == absent { 200 } else { record });
        let bytes = ScaleMembers::uniform().fixture(&table);
        assert!(
            decode_scale(
                &bytes,
                0,
                &crate::design::decode::meta::StreamTypes::default()
            )
            .is_none(),
            "{absent}"
        );
    }
}

#[test]
fn counted_group_scale_projects_the_ordered_groups() {
    let prefix = legacy_uniform_prefix();
    for groups in [&[102_u32][..], &[102, 103][..]] {
        let mut prefix = prefix[..51].to_vec();
        prefix.push(1);
        prefix.extend_from_slice(&u32::try_from(groups.len()).unwrap().to_le_bytes());
        for &group in groups {
            append_marked_reference(&mut prefix, group);
        }
        prefix.extend_from_slice(&1_u32.to_le_bytes());
        prefix.extend_from_slice(&0_u32.to_le_bytes());
        let refs = [&[101][..], groups, &[104, 105][..]].concat();
        let bytes = labeled_scale_fixture(prefix.clone(), &refs);
        let operation = decode_scale(
            &bytes,
            0,
            &crate::design::decode::meta::StreamTypes::default(),
        )
        .expect("counted-group Scale");
        assert_eq!(operation.body_group_record_index, groups[0]);
        assert_eq!(operation.further_body_group_record_indices, groups[1..]);
        assert_eq!(operation.center_record_index, 105);
        assert!((uniform(&operation).unwrap().0.get() - 2.5).abs() < EPS_SCALE_VALUE);
        assert!(operation.center_position.is_some());
        let other_type = crate::design::decode::meta::StreamTypes::from_iter([(
            105,
            ("00000000-0000-0000-0000-000000000001", 3),
        )]);
        assert_eq!(
            decode_scale(&bytes, 0, &other_type),
            Some(DesignScaleOperation {
                center_position: None,
                ..operation
            })
        );

        let mut wrong_order = refs;
        wrong_order[1] = 200;
        let bytes = labeled_scale_fixture(prefix, &wrong_order);
        assert!(decode_scale(
            &bytes,
            0,
            &crate::design::decode::meta::StreamTypes::default()
        )
        .is_none());
    }
}

#[test]
fn axis_owner_scale_resolves_only_its_linked_positive_axis_factors() {
    for modern in [false, true] {
        axis_owner_scale_form(modern);
    }
}

/// The owner-backed per-axis form with its legacy head, or with the modern head that moves the later fields four bytes.
fn axis_owner_scale_form(modern: bool) {
    const STREAM: &str = "f3d:synthetic/BulkStream.dat";
    let mut prefix = legacy_uniform_prefix()[..40].to_vec();
    prefix[21..29].fill(0);
    if modern {
        prefix = legacy_uniform_prefix()[..11].to_vec();
        prefix.extend_from_slice(&[0; 9]);
        prefix.extend_from_slice(&1_u32.to_le_bytes());
        prefix.extend_from_slice(&[0; 9]);
        append_marked_reference(&mut prefix, 105);
    }
    prefix.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0]);
    let axis_records = [201_u32, 205, 209];
    for record in axis_records {
        append_marked_reference(&mut prefix, record);
    }
    prefix.extend_from_slice(&1_u32.to_le_bytes());
    append_marked_reference(&mut prefix, 102);
    let mut two_bodies =
        labeled_scale_fixture(prefix.clone(), &[201, 205, 209, 102, 103, 104, 106, 105]);
    append_scale_group(&mut two_bodies, 102, &[103, 104]);
    let bytes = labeled_scale_fixture(prefix, &[201, 205, 209, 102, 103, 104, 105]);
    let mut scope = parse_scope(&bytes, 0).unwrap();
    scope.id = format!("{STREAM}:design-parameter-scope#0");
    let records = indexed_record_offsets_for_test(&bytes);
    let values = [1.5_f64, 0.75, 2.0];
    let mut parameters = Vec::new();
    let mut owners = Vec::new();
    for (ordinal, ((record, kind), value)) in axis_records
        .into_iter()
        .zip(["ScaleX", "ScaleY", "ScaleZ"])
        .zip(values)
        .enumerate()
    {
        let parameter_index = record - 1;
        let mut bytes = parameter_record(Some(record), &value.to_string(), kind, None, kind, value);
        bytes[7..11].copy_from_slice(&parameter_index.to_le_bytes());
        let mut parameter = parse_design_parameter_record(&bytes).unwrap();
        parameter.id = format!("{STREAM}:design-parameter#{parameter_index}");
        parameters.push(parameter);
        let offset = u64::from(record) * 150;
        owners.push(
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("{STREAM}:design-parameter-owner#{record}"),
                byte_offset: offset,
                frame_length: 104,
                class_tag: "296".to_owned().try_into().unwrap(),
                record_index: record,
                scope_record_index: scope.record_index,
                local_ordinal: u32::try_from(ordinal).unwrap(),
                evaluated_value: value,
                evaluated_value_offset: offset + 40,
                parameter_record_index: parameter_index,
                owned_ordinal: 1,
                variant: Some(0),
                companion_record_index: record + 1,
            })
            .unwrap(),
        );
    }
    let types = crate::design::decode::meta::StreamTypes::from_iter([(100, (SCALE_TYPE_GUID, 3))]);
    let read = |bytes: &[u8], parameters: &[DesignParameter], owners: &[DesignParameterOwner]| {
        exact_scale_operation(
            bytes,
            &records,
            &scope,
            Some(SCALE_TYPE_GUID),
            &types,
            parameters,
            owners,
            &mut Vec::new(),
        )
    };
    let decode = |parameters: &[_], owners: &[_]| read(&bytes, parameters, owners);
    let operation = decode(&parameters, &owners).expect("owner-backed Scale");
    let DesignScaleFactors::PerAxis { factors, offsets } = operation.factors else {
        panic!("per-axis factors");
    };
    for (actual, expected) in factors.into_iter().zip(values) {
        assert!((actual.get() - expected).abs() < EPS_SCALE_VALUE);
    }
    assert_eq!(
        offsets,
        std::array::from_fn(|i| owners[i].evaluated_value_offset())
    );
    if modern {
        for (at, value) in [(20, 2), (20, 0), (24, 1)] {
            let mut invalid = bytes.clone();
            invalid[at] = value;
            assert!(read(&invalid, &parameters, &owners).is_none(), "{at}");
        }
    }
    let mut unused_factor = bytes.clone();
    unused_factor[if modern { 32 } else { 28 }] = 0x40;
    assert_eq!(
        read(&unused_factor, &parameters, &owners),
        assumed(decode(&parameters, &owners))
    );
    let typed = ScaleMembers {
        marked_head: modern,
        typed: true,
        factor: 0.0,
        uniform_flag: 0,
        uniform_owner: None,
        axis_owners: axis_records.map(Some),
        ..ScaleMembers::uniform()
    }
    .fixture(&[201, 205, 209, 102, 103, 104, 105]);
    let mut typed_scope = parse_scope(&typed, 0).unwrap();
    typed_scope.id.clone_from(&scope.id);
    let mut two_body_scope = parse_scope(&two_bodies, 0).unwrap();
    two_body_scope.id.clone_from(&scope.id);
    let mut unlabeled = scope.clone();
    unlabeled.label = None;
    let layout = [crate::loss::F3dLossCode::FeatureScaleLayoutAssumed.kind()];
    for (bytes, scope, expected) in [
        (&bytes, &scope, &[][..]),
        (&unused_factor, &scope, &layout[..]),
        (&typed, &typed_scope, &layout[..]),
        (&bytes, &unlabeled, &layout[..]),
        (&two_bodies, &two_body_scope, &layout[..]),
    ] {
        let mut losses = Vec::new();
        let read = exact_scale_operation(
            bytes,
            &indexed_record_offsets_for_test(bytes),
            scope,
            Some(SCALE_TYPE_GUID),
            &types,
            &parameters,
            &owners,
            &mut losses,
        )
        .expect("owner-backed Scale");
        assert_eq!(read.factors, operation.factors);
        assert_eq!(read.assumed_layout, !expected.is_empty());
        assert_eq!(read.body_group_record_index, 102);
        let codes = losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>();
        assert_eq!(codes, expected);
    }
    for (uniform_flag, uniform_owner, is_read) in [
        (0, None, true),
        (0, Some(101), false),
        (1, None, false),
        (2, None, false),
    ] {
        let members = ScaleMembers {
            marked_head: modern,
            factor: 0.0,
            uniform_flag,
            uniform_owner,
            axis_owners: axis_records.map(Some),
            ..ScaleMembers::uniform()
        };
        let named = uniform_owner.into_iter().chain(axis_records);
        let bytes = members.fixture(&named.chain([102, 103, 105]).collect::<Vec<_>>());
        let mut scope = parse_scope(&bytes, 0).unwrap();
        scope.id = format!("{STREAM}:design-parameter-scope#0");
        let operation = exact_scale_operation(
            &bytes,
            &indexed_record_offsets_for_test(&bytes),
            &scope,
            Some(SCALE_TYPE_GUID),
            &types,
            &parameters,
            &owners,
            &mut Vec::new(),
        );
        assert_eq!(
            operation.is_some(),
            is_read,
            "{uniform_flag} {uniform_owner:?}"
        );
    }
    assert!(decode(&parameters, &owners[..2]).is_none());
    owners.push(owners[1].clone());
    assert!(decode(&parameters, &owners).is_none());
    owners.pop();
    parameters[1].try_set_evaluated_value(2.0).unwrap();
    assert!(decode(&parameters, &owners).is_none());
}

#[test]
fn legacy_scale_with_extended_tail_requires_a_complete_scope_envelope() {
    let (bytes, _) = scale_fixture(5, 78, 0);
    assert!(decode_scale(
        &bytes,
        0,
        &crate::design::decode::meta::StreamTypes::default()
    )
    .is_some());
    for offset in [154, 155, 156, 157, 217, 218, 219, 220, 221, 316] {
        let mut invalid = bytes.clone();
        invalid[offset] ^= 1;
        assert!(decode_scale(
            &invalid,
            0,
            &crate::design::decode::meta::StreamTypes::default()
        )
        .is_none());
    }
    for ordinal in 0..5 {
        for delta in [0, 5, 6, 7, 8, 9, 10] {
            let mut invalid = bytes.clone();
            invalid[158 + ordinal * 11 + delta] ^= 1;
            assert!(decode_scale(
                &invalid,
                0,
                &crate::design::decode::meta::StreamTypes::default()
            )
            .is_none());
        }
    }
    let mut invalid_ordinal = bytes.clone();
    invalid_ordinal[231..235].fill(0);
    assert!(decode_scale(
        &invalid_ordinal,
        0,
        &crate::design::decode::meta::StreamTypes::default()
    )
    .is_none());

    let mut invalid_previous_state = bytes.clone();
    invalid_previous_state[262..266].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_scale(
        &invalid_previous_state,
        0,
        &crate::design::decode::meta::StreamTypes::default()
    )
    .is_none());

    // The center record behind the scope is no part of it.
    let paired = parse_scope(&bytes, 0).unwrap().paired_byte_offset();
    let scope_end = usize::try_from(paired).unwrap() + indexed_design_record_header::LEN;
    for end in 0..scope_end {
        assert!(decode_scale(
            &bytes[..end],
            0,
            &crate::design::decode::meta::StreamTypes::default()
        )
        .is_none());
    }
}

fn parse_scope(bytes: &[u8], start: usize) -> Option<DesignParameterScope> {
    crate::design::test_support::parse_scope_record(bytes, 100, "350", start)
}

fn decode_typed_scale(bytes: &[u8]) -> Option<DesignScaleOperation> {
    let records = indexed_record_offsets_for_test(bytes);
    let class_tag = "350".to_owned().try_into().unwrap();
    let scope = parse_parameter_scope_with_type_guid(
        bytes,
        &records,
        100,
        &class_tag,
        0,
        Some(SCALE_TYPE_GUID),
    )
    .unwrap()?;
    exact_scale_operation(
        bytes,
        &records,
        &scope,
        Some(SCALE_TYPE_GUID),
        &crate::design::decode::meta::StreamTypes::from_iter([(100, (SCALE_TYPE_GUID, 3))]),
        &[],
        &[],
        &mut Vec::new(),
    )
}

fn decode_scale(
    bytes: &[u8],
    start: usize,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignScaleOperation> {
    decode_scale_with_losses(bytes, start, stream_types).0
}

fn decode_scale_with_losses(
    bytes: &[u8],
    start: usize,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> (Option<DesignScaleOperation>, Vec<String>) {
    let mut losses = Vec::new();
    let operation = decode_scale_into(bytes, start, stream_types, &mut losses);
    let codes = losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect();
    (operation, codes)
}

fn decode_scale_into(
    bytes: &[u8],
    start: usize,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<DesignScaleOperation> {
    let scope = parse_scope(bytes, start)?;
    let records = indexed_record_offsets_for_test(bytes);
    let mut types = stream_types.clone();
    if !types.contains_key(100) {
        types.insert(100, (SCALE_TYPE_GUID, 3));
    }
    exact_scale_operation(
        bytes,
        &records,
        &scope,
        types.get(100).map(|(guid, _)| guid),
        &types,
        &[],
        &[],
        losses,
    )
}

fn scale_fixture(reference_count: usize, tail_length: usize, start: usize) -> (Vec<u8>, usize) {
    named_scale_fixture("Scale", reference_count, tail_length, start)
}

fn legacy_uniform_prefix() -> Vec<u8> {
    let (mut bytes, _) = scale_fixture(5, 78, 0);
    bytes.truncate(75);
    bytes
}

fn append_marked_reference(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
}

fn append_scale_fixture_header(bytes: &mut Vec<u8>, class: [u8; 3], record: u32) {
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&class);
    bytes.extend_from_slice(&record.to_le_bytes());
}

fn labeled_scale_fixture(mut prefix: Vec<u8>, references: &[u32]) -> Vec<u8> {
    let (bytes, _) = scale_fixture(5, 78, 0);
    lp_utf16(&mut prefix, "00000000-0000-0000-0000-000000000000");
    prefix.extend_from_slice(&[0; 3]);
    prefix.extend_from_slice(&u32::try_from(references.len()).unwrap().to_le_bytes());
    for &record in references {
        append_marked_reference(&mut prefix, record);
    }
    prefix.extend_from_slice(&19_u32.to_le_bytes());
    lp_utf16(&mut prefix, "Scale");
    prefix.extend_from_slice(&3_u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 4]);
    lp_utf16(&mut prefix, "Example");
    prefix.extend_from_slice(&[0; 7]);
    prefix.extend_from_slice(&[1, 2]);
    prefix.extend_from_slice(&[0; 10]);
    prefix.extend_from_slice(&17_u32.to_le_bytes());
    prefix.extend_from_slice(&252_u32.to_le_bytes());
    prefix.extend_from_slice(&0.25_f64.to_le_bytes());
    prefix.extend_from_slice(&252_u32.to_le_bytes());
    prefix.extend_from_slice(&[1, 3]);
    prefix.extend_from_slice(&[0; 9]);
    prefix.extend_from_slice(&[1, 0, 0, 1, 4]);
    prefix.extend_from_slice(&[0; 11]);
    let paired = usize::try_from(parse_scope(&bytes, 0).unwrap().paired_byte_offset()).unwrap();
    prefix.extend_from_slice(&bytes[paired..]);
    prefix
}

fn named_scale_fixture(
    kind: &str,
    reference_count: usize,
    tail_length: usize,
    start: usize,
) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; start];
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"350");
    bytes.extend_from_slice(&100u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2.5f64.to_le_bytes());
    for target in [105u32, 101] {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(target).to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&102u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&u32::try_from(reference_count).unwrap().to_le_bytes());
    let references: &[u32] = match reference_count {
        5 => &[101, 102, 103, 104, 105],
        6 => &[101, 102, 103, 104, 106, 105],
        _ => panic!("synthetic Scale reference count"),
    };
    for target in references {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(*target).to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend_from_slice(&19u32.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    let tail_at = bytes.len();
    bytes.resize(tail_at + tail_length, 0);
    bytes[tail_at..tail_at + 4].copy_from_slice(&3u32.to_le_bytes());
    let previous_at = tail_at
        + match tail_length {
            72 | 76 => 30,
            77 | 78 => 31,
            87 => 41,
            _ => panic!("synthetic Scale tail length"),
        };
    bytes[previous_at..previous_at + 4].copy_from_slice(&17u32.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"263");
    bytes.extend_from_slice(&100u32.to_le_bytes());

    let point_at = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"282");
    bytes.extend_from_slice(&105u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 27]);
    let position_at = bytes.len();
    for value in [1.25f64, -2.5, 3.75] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&7u32.to_le_bytes());
    for _ in 0..3 {
        bytes.extend_from_slice(&(-1.0f64).to_le_bytes());
    }
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for target in [104u64, 103] {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.resize(point_at + 208, 0);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"259");
    bytes.extend_from_slice(&105u32.to_le_bytes());
    (bytes, position_at)
}

/// The class tag of the record gives its type also when no entity list of the
/// type table holds the record.
#[test]
fn a_scale_takes_its_record_type_from_its_class_tag() {
    const OTHER: &str = "548B7CBE-2184-4DB5-8B56-24418E5005DF";
    let (mut bytes, _) = scale_fixture(5, 78, 0);
    bytes[4..7].copy_from_slice(b"256");
    for (types, stated) in [
        (&[("", &[100][..]), (OTHER, &[])][..], true),
        (&[("", &[])], true),
        (&[("", &[]), (OTHER, &[100])], false),
    ] {
        let rows = types
            .iter()
            .map(|(guid, entities)| {
                let guid = if guid.is_empty() {
                    SCALE_TYPE_GUID
                } else {
                    *guid
                };
                (guid, "", 3, "Fusion", *entities)
            })
            .collect::<Vec<_>>();
        let archive = crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            &[],
            &[],
            &bytes,
            &crate::test_support::streams_fixture::design_metastream_with_records(
                &rows,
                &[(100, 0)],
            ),
        );
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let types = crate::design::decode::meta::decode_types(scan).unwrap();
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let decoded = crate::design::decode::scopes::parameter_scope::decode_parameter_scopes(
                &ctx,
                scan,
                &crate::design::decode::scopes::parameter_scope::ParameterScopeSources {
                    types: &types,
                    ..Default::default()
                },
            )
            .unwrap();
            let [scope] = decoded.scopes.as_slice() else {
                panic!("one scope")
            };
            let operation = scope.scale_operation().expect("uniform Scale");
            assert_eq!(operation.assumed_layout, !stated, "{rows:?}");
        });
    }
}
