// SPDX-License-Identifier: Apache-2.0
//! The `Loft` prefixes with two flag bytes and with one.

use super::super::loft_settings_loss;
use super::exact_path_feature_construction;
use crate::loss::F3dLossCode;
use crate::test_support::{indexed_header, local_reference, typed_local_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignLoftConstruction, DesignPathFeatureConstruction,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::references::DesignClassTag;

const START: usize = 200;
const TABLE: usize = START + 300;
const FRAME: usize = 523;

fn loft_scope() -> DesignParameterScope {
    let mut scope =
        DesignParameterScope::try_empty("generated:loft#90", DesignFeatureKind::Loft, 90).unwrap();
    scope.class_tag = DesignClassTag::try_from("277".to_owned()).unwrap();
    scope.paired_class_tag = DesignClassTag::try_from("263".to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = u64_from_index(START);
            draft.frame_length = u64_from_index(FRAME);
            draft.reference_count_offset = u64_from_index(TABLE);
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.reference_members = ReferenceRun::unlocated(vec![2, 3, 5, 6, 8, 9]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The prefix with `flags` before `operation`, then a scope body with the rail
/// group 8 and the section records 4 and 1.
fn loft_bytes(flags: &[u8], operation: u32, typed: bool) -> Vec<u8> {
    let reference = |bytes: &mut Vec<u8>, target: u64| {
        if typed {
            typed_local_reference(bytes, target, "11111111-2222-3333-4444-555555555555");
        } else {
            bytes.extend(local_reference(target));
        }
    };
    let short_end = [0; 6];
    let mut bytes = vec![0; START];
    indexed_header(&mut bytes, *b"277", 90);
    bytes.extend([0; 9]);
    bytes.push(1);
    bytes.extend([0; 4]);
    bytes.extend(flags);
    bytes.extend(operation.to_le_bytes());
    bytes.push(0);
    bytes.extend(short_end);
    bytes.extend(1_u32.to_le_bytes());
    reference(&mut bytes, 8);
    bytes.extend([0, 1, 0, 0, 0, 0]);
    reference(&mut bytes, 9);
    bytes.extend(2_u32.to_le_bytes());
    reference(&mut bytes, 4);
    reference(&mut bytes, 1);
    bytes.extend(short_end);
    assert!(bytes.len() <= TABLE);
    bytes.resize(START + FRAME + 100, 0);
    bytes
}

fn read(bytes: &[u8]) -> Option<DesignLoftConstruction> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    match exact_path_feature_construction(bytes, &records, &loft_scope(), &[])? {
        DesignPathFeatureConstruction::Loft(loft) => Some(loft),
        _ => None,
    }
}

#[test]
fn a_loft_with_two_flags_or_one_reads_its_operation_and_its_lists() {
    for (flags, offset) in [(&[1, 0][..], 27), (&[1][..], 26)] {
        for (word, operation) in [
            (1, DesignExtrudeOperation::Join),
            (2, DesignExtrudeOperation::Cut),
            (4, DesignExtrudeOperation::NewBody),
        ] {
            for typed in [false, true] {
                let bytes = loft_bytes(flags, word, typed);
                let loft = read(&bytes).expect("a Loft");
                assert_eq!(loft.operation, operation);
                assert_eq!(loft.operation_offset, u64_from_index(START + offset));
                assert_eq!(loft.section_records, [4, 1]);
                assert_eq!(loft.rail_groups, [8]);
                assert_eq!(loft.reference_target, None);
                assert!(loft.closed_flag.is_none() && loft.solid_flag.is_none());
                assert!(loft.merge_flag.is_none());
                assert!(loft.first_condition.is_none() && loft.last_condition.is_none());
                let loss = loft_settings_loss(&bytes, &loft_scope(), &loft).expect("open flags");
                assert_eq!(loss.code, F3dLossCode::FeatureLoftSettingsAssumed.kind());
            }
        }
    }
}

#[test]
fn a_loft_with_two_flags_or_one_needs_its_flags_and_its_lists() {
    for flags in [&[1, 0][..], &[1][..]] {
        let bytes = loft_bytes(flags, 1, false);
        let null_reference = START + 25 + flags.len() + 4;
        let section_count = null_reference + 1 + 6 + 4 + 11 + 6 + 11;
        assert!(read(&bytes).is_some());
        for (at, value) in [
            (START + 11, 1),
            (START + 25, 2),
            (null_reference, 1),
            (section_count, 1),
        ] {
            let mut edited = bytes.clone();
            edited[at] = value;
            assert_eq!(read(&edited), None, "{flags:?} {at}");
        }
    }
}
