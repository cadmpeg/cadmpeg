// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::motion_link::LinkedRatio;
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::records::identity::ReferenceRun;
use cadmpeg_core::serde_erase::json;

#[test]
fn motion_link_reads_and_retains_two_ordered_rotations() {
    for (length, shift, joint_version) in [
        (relation::LEN, 0, 5),
        (SHORT_PREFIX_LEN, SHORT_PREFIX_SHIFT, 6),
    ] {
        two_ordered_rotations(length, shift, joint_version);
    }
}

/// The relation of `length` bytes whose fields from the repeated joint
/// references on stand `shift` bytes before their offsets in the table.
fn two_ordered_rotations(length: usize, shift: usize, joint_version: u32) {
    const FIRST: u32 = 20;
    const SECOND: u32 = 23;
    const RELATION: u32 = 35;
    const LINK: u32 = RELATION + 1;
    let start = length;
    let end = start + envelope::LEN;
    let mut bytes = vec![0; end];
    bytes[..7].copy_from_slice(b"\x03\x00\x00\x00408");
    bytes[7..11].copy_from_slice(&RELATION.to_le_bytes());
    for (offset, index) in [
        (relation::FIRST_PARENT, FIRST),
        (relation::SECOND_PARENT, SECOND),
        (relation::FIRST_JOINT - shift, FIRST),
        (relation::SECOND_JOINT - shift, SECOND),
        (start + envelope::RELATION, RELATION),
    ] {
        bytes[offset] = 1;
        bytes[offset + 1..offset + 5].copy_from_slice(&index.to_le_bytes());
    }
    for (offset, value) in [
        (relation::PARENT_COUNT, 2),
        (relation::FIRST_AXIS - shift, ROTATE_Z),
        (relation::SECOND_AXIS - shift, ROTATE_Z),
    ] {
        bytes[offset..][..size_of::<u32>()].copy_from_slice(&value.to_le_bytes());
    }
    bytes[relation::FIRST_VALUE - shift..][..size_of::<f64>()]
        .copy_from_slice(&0.5_f64.to_le_bytes());
    bytes[relation::SECOND_VALUE - shift..][..size_of::<f64>()]
        .copy_from_slice(&1.25_f64.to_le_bytes());

    let mut scope = DesignParameterScope::empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{start}"),
        DesignFeatureKind::MotionLink,
        LINK,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = start.try_into().unwrap();
            draft.frame_length = envelope::LEN.try_into().unwrap();
            draft.reference_count_offset = draft.byte_offset + 165;
            draft.reference_members = ReferenceRun::unlocated(vec![42, 44]);
            draft.paired_byte_offset = end.try_into().unwrap();
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut types = crate::design::decode::meta::StreamTypes::from_iter([
        (u64::from(FIRST), (JOINT_TYPE_GUID, joint_version)),
        (u64::from(SECOND), (JOINT_TYPE_GUID, joint_version)),
        (u64::from(RELATION), (RELATION_TYPE, 2)),
        (u64::from(LINK), (SCOPE_TYPE, 3)),
    ]);

    let records = IndexedRecordOffsets::build(&bytes);
    let parse = |bytes: &[u8], types: &_| read(View::over_retained(bytes), &records, &scope, types);
    let link = parse(&bytes, &types).unwrap();
    assert_eq!(link.joints, [FIRST, SECOND]);
    let turns = |link: &DesignLinkedMotions| match link.ratio() {
        Some(LinkedRatio::Rotations(ratio)) => ratio.get(),
        other => panic!("two rotations: {other:?}"),
    };
    assert!((turns(&link) - 2.5).abs() < f64::EPSILON);
    assert!(parse(&bytes[..end - 1], &types).is_none());
    for invalid_byte in [
        relation::PARENT_COUNT,
        relation::SECOND_JOINT + 1 - shift,
        relation::SECOND_AXIS - shift,
        relation::PHASE - shift,
        relation::ZERO_RUN - shift,
        start + envelope::RELATION,
    ] {
        bytes[invalid_byte] ^= 1;
        assert!(parse(&bytes, &types).is_none());
        bytes[invalid_byte] ^= 1;
    }
    let direction = relation::REVERSED - shift;
    bytes[direction] = 1;
    let reversed = parse(&bytes, &types).unwrap();
    assert!((turns(&reversed) + 2.5).abs() < f64::EPSILON);
    // The values are 0.5 and 1.25: radians, or centimetres of a translation.
    for (freedoms, expected) in [
        ([ROTATE_Z, SLIDE_Z], Some((0, -0.04))),
        ([SLIDE_Z, ROTATE_Z], Some((1, -0.25))),
        ([SLIDE_Z, SLIDE_Z], None),
    ] {
        for (offset, code) in [relation::FIRST_AXIS, relation::SECOND_AXIS]
            .into_iter()
            .zip(freedoms)
        {
            bytes[offset - shift..][..size_of::<u32>()].copy_from_slice(&code.to_le_bytes());
        }
        let link = parse(&bytes, &types).unwrap();
        assert_eq!(link.freedoms, freedoms);
        match (link.ratio(), expected) {
            (Some(LinkedRatio::RackPinion { ratio, pinion }), Some((joint, value))) => {
                assert_eq!(pinion, joint);
                assert!((ratio.get() - value).abs() < 1e-12, "{ratio:?}");
            }
            (None, None) => {}
            other => panic!("{freedoms:?}: {other:?}"),
        }
    }
    for offset in [relation::FIRST_AXIS, relation::SECOND_AXIS] {
        bytes[offset - shift..][..size_of::<u32>()].copy_from_slice(&ROTATE_Z.to_le_bytes());
    }
    bytes[direction] = 2;
    assert!(parse(&bytes, &types).is_none());
    bytes[direction] = 1;
    types.remove(&u64::from(SECOND));
    assert!(parse(&bytes, &types).is_none());

    let DesignScopePayloadMut::MotionLink(slot) = scope.payload_mut() else {
        panic!("MotionLink scope");
    };
    *slot = Some(reversed);
    let saved = json::to_value(&scope).unwrap();
    assert_eq!(
        json::from_value::<DesignParameterScope>(saved.clone()).unwrap(),
        scope
    );
    let mut malformed = saved;
    malformed["linked_motions"]["joints"] = cadmpeg_core::json!([FIRST, FIRST]);
    assert!(json::from_value::<DesignParameterScope>(malformed).is_err());
}
