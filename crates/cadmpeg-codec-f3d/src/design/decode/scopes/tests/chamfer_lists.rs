// SPDX-License-Identifier: Apache-2.0
//! The set lists of `Chamfer` scopes: the numbers of their sets, and lists that
//! have no known layout.

use super::super::chamfer_set::{chamfer_statement, ChamferVersions};
use super::push_fixed_scalar;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::loss::F3dLossCode;
use crate::test_support::{indexed_header, optional_reference};
use cadmpeg_f3d_native::records::feature::chamfer_set::DesignChamferSetList;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_ir::report::loss::LossNote;

const SCOPE: u32 = 90;

const LANE: u32 = 91;

fn losses(corner_type: u32, fixed: bool) -> Vec<LossNote> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", SCOPE);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&corner_type.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&[0xff; 16]);
    bytes.resize(200, 0);
    if fixed {
        push_fixed_scalar(&mut bytes, LANE, SCOPE, 0, 0.2);
    }
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#90",
        DesignFeatureKind::Chamfer,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 200;
            if fixed {
                draft.reference_members = ReferenceRun::unlocated(vec![LANE]);
            }
            draft.layout_fixture_in_frame();
        })
        .unwrap();
    let mut losses = Vec::new();
    let statement = chamfer_statement(
        &bytes,
        &indexed_record_offsets_for_test(&bytes),
        &scope,
        ChamferVersions::default(),
        &[],
        &mut losses,
    );
    assert!(statement.sets.is_none() && statement.specification.is_none());
    assert_eq!(statement.fixed.is_some(), fixed);
    losses
}

#[test]
fn a_set_list_that_no_layout_reads_is_one_loss() {
    assert_eq!(
        losses(1, false)
            .iter()
            .map(|loss| &loss.code)
            .collect::<Vec<_>>(),
        [&F3dLossCode::FeatureChamferSetListUnread.kind()]
    );
}

#[test]
fn a_scope_with_a_fixed_distance_states_no_unread_list() {
    assert!(losses(1, true).is_empty());
}

const SETS: [u32; 2] = [120, 130];
const GROUPS: [u32; 2] = [140, 150];
const OWNERS: [u32; 2] = [160, 170];

/// The list of two equal-distance sets whose entries name the sets `entries`
/// and whose records store the numbers `stored`.
fn set_list(entries: &[u8], stored: [u32; 2]) -> Option<DesignChamferSetList> {
    let reference = |bytes: &mut Vec<u8>, record: u32| {
        optional_reference(bytes, u64::from(record), None);
    };
    let count = |bytes: &mut Vec<u8>, count: usize| {
        bytes.extend_from_slice(&u32::try_from(count).unwrap().to_le_bytes());
    };
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", SCOPE);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.push(1);
    count(&mut bytes, entries.len());
    for (key, &set) in (1_u64..).zip(entries) {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&[set, 0]);
    }
    for records in [SETS, GROUPS] {
        count(&mut bytes, records.len());
        for record in records {
            reference(&mut bytes, record);
        }
    }
    count(&mut bytes, 36);
    bytes.resize(200, 0);
    indexed_header(&mut bytes, *b"257", SCOPE);
    for (((set, group), owner), number) in SETS.into_iter().zip(GROUPS).zip(OWNERS).zip(stored) {
        indexed_header(&mut bytes, *b"258", set);
        // The tangent chain, the reversal and the null angle follow ten zeros.
        bytes.extend_from_slice(&[0; 13]);
        reference(&mut bytes, owner);
        bytes.push(0);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        reference(&mut bytes, group);
        bytes.extend_from_slice(&[0; 2]);
        bytes.extend_from_slice(&number.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        reference(&mut bytes, set + 1);
        bytes.push(0);
        reference(&mut bytes, SCOPE);
        indexed_header(&mut bytes, *b"259", set);
    }
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#90",
        DesignFeatureKind::Chamfer,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 200;
            draft.layout_fixture_in_frame();
        })
        .unwrap();
    let versions = ChamferVersions {
        scope: Some(2),
        set: Some(2),
        item: Some(1),
    };
    let records = indexed_record_offsets_for_test(&bytes);
    chamfer_statement(&bytes, &records, &scope, versions, &[], &mut Vec::new()).sets
}

#[test]
fn the_numbers_of_chamfer_sets_increase_and_can_have_gaps() {
    for (entries, stored) in [
        ([1, 1, 2], [1, 2]),
        ([2, 1, 1], [1, 2]),
        ([3, 3, 7], [3, 7]),
    ] {
        let list = set_list(&entries, stored).expect("the set list");
        let named = list.sets.iter().map(|set| set.group_record_index);
        assert_eq!(named.collect::<Vec<_>>(), GROUPS.map(Some), "{entries:?}");
        let counts = list.sets.iter().map(|set| set.entry_count);
        assert_eq!(counts.sum::<u32>(), 3);
    }
    for (entries, stored) in [
        // The records store other numbers than the entries.
        ([3, 3, 7], [1, 2]),
        ([3, 3, 7], [7, 3]),
        // The entries name one set or three sets.
        ([3, 3, 3], [3, 7]),
        ([3, 5, 7], [3, 7]),
    ] {
        assert!(set_list(&entries, stored).is_none(), "{entries:?}");
    }
}
