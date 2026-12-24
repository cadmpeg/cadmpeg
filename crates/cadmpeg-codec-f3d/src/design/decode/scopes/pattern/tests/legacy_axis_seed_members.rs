// SPDX-License-Identifier: Apache-2.0
//! The earlier circular-pattern axis record with one entry per seed member.

use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::indexed_header;
use crate::test_support::lp_utf16;
use crate::test_support::push_marked_reference;

#[test]
fn circular_pattern_axis_record_lists_one_entry_per_seed_member() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScopeDraft};
    fn marked(bytes: &mut Vec<u8>, index: u32) {
        bytes.push(1);
        bytes.extend_from_slice(&index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    let scope = DesignParameterScope::try_new(
        DesignParameterScopeDraft {
            id: "f3d:Design/BulkStream.dat:design-parameter-scope#1".into(),
            byte_offset: 0,
            class_tag: "291".to_owned().try_into().unwrap(),
            record_index: 1,
            frame_length: 329,
            kind_offset: 0,
            feature_ordinal: std::num::NonZeroU32::MIN,
            feature_ordinal_offset: 0,
            label: None,
            history_state_id: None,
            previous_history_state_id: None,
            previous_history_state_id_offset: None,
            reference_count_offset: 9,
            reference_members: crate::records::identity::ReferenceRun::from_columns(
                vec![20, 21],
                vec![0, 0],
                "reference_members",
            )
            .unwrap(),
            payload: DesignFeatureKind::CPattern.try_into().unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: "258".to_owned().try_into().unwrap(),
            paired_byte_offset: 329,
        }
        .with_fixture_layout(),
    )
    .unwrap();
    // (second seed reference, second wrapper identity, separator, accepted)
    for (second_seed, second_identity, separator, accepted) in [
        (21, 503u64, true, true),
        (21, 503, false, true),
        (22, 503, true, false),
        (21, 504, true, false),
    ] {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"357", 50);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        marked(&mut bytes, 80);
        marked(&mut bytes, 90);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        for (seed, wrapper) in [(20, 80), (second_seed, 90)] {
            marked(&mut bytes, seed);
            bytes.extend_from_slice(&1u32.to_le_bytes());
            marked(&mut bytes, wrapper);
        }
        marked(&mut bytes, 1);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(&0.5f64.to_le_bytes());
        bytes.extend_from_slice(&7u32.to_le_bytes());
        marked(&mut bytes, 52);
        if separator {
            bytes.push(1);
        }
        bytes.extend_from_slice(&[0; 2]);
        marked(&mut bytes, 51);
        bytes.push(0);
        marked(&mut bytes, 1);
        let paired_at = bytes.len();
        assert_eq!(paired_at, if separator { 167 } else { 166 });
        indexed_header(&mut bytes, *b"258", 50);
        for (wrapper, identity) in [(80u32, 503u64), (90, second_identity)] {
            indexed_header(&mut bytes, *b"349", wrapper);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&40u64.to_le_bytes());
            lp_utf16(&mut bytes, "384d79a0-c23e-42aa-b993-74df1f8dfcae");
            lp_utf16(&mut bytes, "352c47d7-42ba-443e-9de1-ae0e37cc129d");
            bytes.extend_from_slice(&2u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 4]);
            push_marked_reference(&mut bytes, wrapper + 1);
            indexed_header(&mut bytes, *b"305", wrapper + 1);
            bytes.extend_from_slice(&[0; 10]);
            push_marked_reference(&mut bytes, wrapper + 2);
            indexed_header(&mut bytes, *b"366", wrapper + 2);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&identity.to_le_bytes());
            indexed_header(&mut bytes, *b"308", wrapper + 3);
        }
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let parsed = crate::design::decode::scopes::pattern::exact_legacy_circular_pattern_axis(
            &bytes, &records, 0, paired_at, 50, &scope,
        )
        .unwrap();
        if !accepted {
            assert!(parsed.is_none());
            continue;
        }
        let (axis, selection, separator_flag) = parsed.unwrap();
        assert_eq!(selection, 20);
        assert_eq!(separator_flag, separator.then_some(141));
        assert!(matches!(
            axis,
            crate::records::feature::patterns::DesignCircularPatternAxis::HistoricalEdge {
                wrappers, persistent_identity: 503, resolved: None,
            } if wrappers.len() == 4
        ));
    }
}
