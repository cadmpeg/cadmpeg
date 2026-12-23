// SPDX-License-Identifier: Apache-2.0
//! Compact legacy placements with a one-byte ordinal prefix.

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::compact_generation::carrier;
use crate::layout::legacy_attributed_external_placement_prefix as prefix;
use crate::loss::F3dLossCode;
use crate::test_support::{local_reference, lp_ascii, lp_utf16};

const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
const MATRIX: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 2.0],
    [1.0, 0.0, 0.0, 3.0],
    [0.0, 0.0, 1.0, 4.0],
    [0.0, 0.0, 0.0, 1.0],
];
/// The record index that [`carrier`] stores.
const RECORD: u64 = 10;

/// The parts of an object prelude.
#[derive(Clone)]
struct Prelude {
    object: Vec<u8>,
    names: Vec<&'static str>,
    flag: u8,
    record: u64,
    map: Vec<u8>,
    entity: u64,
}

/// A prelude whose object reference names record 34 of segment 3.
fn cross_segment() -> Prelude {
    let mut object = vec![1];
    object.extend_from_slice(&34_u64.to_le_bytes());
    object.extend([0, 1]);
    object.extend_from_slice(&3_u32.to_le_bytes());
    Prelude {
        object,
        names: vec!["Appearance", "Geometry"],
        flag: 1,
        record: RECORD,
        map: local_reference(35),
        entity: 3,
    }
}

fn null_object() -> Prelude {
    Prelude {
        object: vec![0],
        flag: 0,
        map: vec![0],
        ..cross_segment()
    }
}

impl Prelude {
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = self.object.clone();
        bytes.extend_from_slice(&u32::try_from(self.names.len()).unwrap().to_le_bytes());
        for name in &self.names {
            lp_ascii(&mut bytes, name);
        }
        bytes.push(self.flag);
        bytes.extend(local_reference(self.record));
        bytes.extend_from_slice(&self.map);
        bytes.push(1);
        bytes.extend_from_slice(&self.entity.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&71_u64.to_le_bytes());
        bytes.push(0);
        lp_ascii(&mut bytes, "E03784ED-5E19-4E14-B9F2-3B07017018CD");
        bytes.push(0);
        lp_utf16(&mut bytes, "0_10");
        bytes
    }
}

/// [`carrier`] with `ordinal_prefix` before its ordinal, and the offset of the
/// prefix. `attributes` stores the empty property block, which `prelude`
/// follows.
fn prefixed(
    attributes: bool,
    prelude: Option<&Prelude>,
    ordinal_prefix: u8,
    transform: Option<[[f64; 4]; 4]>,
) -> (Vec<u8>, usize) {
    let mut frame = carrier(ROLE, attributes, transform);
    let at = prefix::LEN + if attributes { 5 } else { 1 };
    let mut inserted = prelude.map(Prelude::bytes).unwrap_or_default();
    let prefix_at = at + inserted.len();
    inserted.push(ordinal_prefix);
    frame.splice(at..at, inserted);
    (frame, prefix_at)
}

#[test]
fn prefixed_legacy_placements_keep_their_owner_key_and_insertion_frame() {
    let (cross, null) = (cross_segment(), null_object());
    for (attributes, prelude) in [
        (false, None),
        (true, None),
        (true, Some(&cross)),
        (true, Some(&null)),
    ] {
        for ordinal_prefix in [0, 1] {
            for transform in [None, Some(MATRIX)] {
                let (frame, _) = prefixed(attributes, prelude, ordinal_prefix, transform);
                let details = super::super::compact_legacy_placement_details(&frame).unwrap();
                assert_eq!(details.owner, 7);
                assert_eq!(details.carrier_record_index, RECORD);
                assert_eq!(details.ordinal_prefix, Some(ordinal_prefix));
                assert_eq!(details.transform, transform);
                assert_eq!(
                    details.occurrence_guid.as_str(),
                    "66666666-7777-8888-9999-aaaaaaaaaaaa"
                );
                assert_eq!(super::super::legacy_placement_target(&frame), Some((3, 71)));
                let decoded = crate::F3dCodec
                    .decode(
                        &mut std::io::Cursor::new(super::document_with_placement(ROLE, frame)),
                        &DecodeOptions::default(),
                    )
                    .unwrap();
                let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
                let reference = &native.xref_references[0];
                assert!(super::super::placement_source_matches(reference).unwrap());
                assert_eq!(
                    reference
                        .transform
                        .map(crate::records::xref::XrefPlacementTransform::rows),
                    transform
                );
                let source = reference.placement_source.as_ref().unwrap();
                assert_eq!(source.owner.as_ref().unwrap().target, 7);
                let count = |code: F3dLossCode| {
                    let losses = &decoded.report().losses;
                    losses
                        .iter()
                        .filter(|loss| loss.code == code.kind())
                        .count()
                };
                assert_eq!(count(F3dLossCode::XrefPlacementUndecoded), 0);
                assert_eq!(count(F3dLossCode::XrefPlacementIdentityAssumed), 0);
                assert_eq!(count(F3dLossCode::XrefPlacementMetadataNative), 1);
                // No operation table and no component path states the pose.
                assert_eq!(count(F3dLossCode::XrefPlacementPoseUnstated), 1);
                assert_eq!(
                    count(F3dLossCode::XrefPlacementOrdinalPrefixOneAssumed),
                    usize::from(ordinal_prefix)
                );
            }
        }
    }
}

#[test]
fn a_prefixed_legacy_placement_with_one_wrong_field_does_not_close() {
    let details = |frame: &[u8]| super::super::compact_legacy_placement_details(frame).is_some();
    let cross = cross_segment();
    for (attributes, prelude) in [(false, None), (true, None), (true, Some(&cross))] {
        let (frame, prefix_at) = prefixed(attributes, prelude, 0, Some(MATRIX));
        assert!(details(&frame));
        for end in 0..frame.len() {
            assert!(!details(&frame[..end]));
        }
        let mut other_prefix = frame.clone();
        other_prefix[prefix_at] = 2;
        assert!(!details(&other_prefix));
        let mut zero_ordinal = frame;
        zero_ordinal[prefix_at + 1..prefix_at + 5].fill(0);
        assert!(!details(&zero_ordinal));
    }
    // The object prelude follows the property block.
    assert!(!details(&prefixed(false, Some(&cross), 0, None).0));
    let with = |change: &dyn Fn(&mut Prelude)| {
        let mut prelude = cross.clone();
        change(&mut prelude);
        prefixed(true, Some(&prelude), 0, None).0
    };
    assert!(details(&with(&|_| {})));
    for frame in [
        with(&|prelude| prelude.object = vec![0]),
        with(&|prelude| prelude.object = local_reference(34)),
        with(&|prelude| prelude.flag = 0),
        with(&|prelude| prelude.names.clear()),
        with(&|prelude| prelude.names[0] = "two words"),
        with(&|prelude| prelude.record = 11),
        with(&|prelude| prelude.map = local_reference(0)),
        with(&|prelude| prelude.entity = 4),
    ] {
        assert!(!details(&frame));
    }
}

#[test]
fn an_operation_table_states_the_pose_of_a_prefixed_legacy_placement() {
    let (frame, _) = prefixed(false, None, 0, Some(MATRIX));
    let records = super::super::indexed_records(&frame);
    for (posed, unstated) in [([11], 1), ([RECORD], 0)] {
        let (placements, failures) = super::super::occurrence_placements_with_failures(
            &frame,
            &records,
            None,
            None,
            Some(&std::collections::HashSet::from(posed)),
        )
        .unwrap();
        assert_eq!(placements.len(), 1);
        assert_eq!(failures.len(), unstated);
    }
}
