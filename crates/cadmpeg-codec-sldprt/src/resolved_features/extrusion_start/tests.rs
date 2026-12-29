//! The shared start predicate, the compact start reader and the extrusion
//! enrichment that records the start.

use super::{
    common_condition, object_condition, object_starts, start_tokens, StartCondition, DECLARATION,
    SHORT_BLOCK_LEN,
};
use crate::carchive::start_blocks::WORD_BLOCK_LEN;
use cadmpeg_test_support::bytes::push_fields;

const BLOCK_AT: usize = 100;
const START_TOKEN: [u8; 2] = [0xb0, 0x83];

fn dimension_child() -> Vec<u8> {
    let mut child = vec![0x4f, 0x82];
    push_fields(&mut child, "00*16 ff ff 00 00 01 ff*4 00*4 f32:-1.0");
    child
}

const BLOCK_HEADER: [u8; 8] = [0, 0, 1, 0, 0, 1, 0, 0];

fn block(with_word: bool) -> Vec<u8> {
    let mut bytes = BLOCK_HEADER.to_vec();
    bytes.extend_from_slice(&[0; 56]);
    if with_word {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        assert_eq!(bytes.len(), WORD_BLOCK_LEN);
    } else {
        bytes.extend_from_slice(&[0; 8]);
        assert_eq!(bytes.len(), SHORT_BLOCK_LEN);
    }
    bytes
}

fn payload(kind: u32, declared: bool, with_word: bool) -> Vec<u8> {
    let mut payload = vec![0; BLOCK_AT];
    payload.extend(block(with_word));
    if declared {
        payload.extend_from_slice(DECLARATION);
    } else {
        payload.extend_from_slice(&START_TOKEN);
    }
    if kind == 0 {
        payload.extend_from_slice(&[0; 40]);
    } else {
        payload.extend_from_slice(&kind.to_le_bytes());
        payload.extend(dimension_child());
        payload.extend_from_slice(&[0; 300]);
    }
    payload.extend_from_slice(&[0; 40]);
    payload
}

fn condition_of(payload: &[u8]) -> Option<StartCondition> {
    object_condition(&object_starts(
        payload,
        0..payload.len(),
        &start_tokens(payload, &[]),
    ))
}

#[test]
fn a_start_off_the_profile_plane_outweighs_a_profile_plane_reading_of_the_same_object() {
    let mut payload = payload(0, false, true);
    payload.extend(self::payload(5, false, false));
    assert_eq!(condition_of(&payload), Some(StartCondition::Offset));
    let mut payload = self::payload(0, false, true);
    payload.extend(self::payload(1, false, false));
    assert_eq!(condition_of(&payload), Some(StartCondition::Unresolved));
    assert_eq!(
        common_condition(&[StartCondition::ProfilePlane, StartCondition::Unresolved]),
        StartCondition::Unresolved
    );
    assert_eq!(
        common_condition(&[StartCondition::Offset, StartCondition::Unresolved]),
        StartCondition::Unresolved
    );
    assert_eq!(
        common_condition(&[StartCondition::ProfilePlane, StartCondition::Offset]),
        StartCondition::Offset
    );
    assert_eq!(
        common_condition(&[StartCondition::ProfilePlane]),
        StartCondition::ProfilePlane
    );
}

/// The archive walk accepts a 34-byte drafted tail whose flag is 0 and a
/// 28-byte second-slot tail. A start that follows either one is a start.
#[test]
fn a_start_after_the_long_drafted_tail_or_the_second_slot_tail_is_read() {
    let tail = |leading: usize, flag: u32, trailing: usize| {
        let mut bytes = vec![0; leading];
        bytes.extend_from_slice(&flag.to_le_bytes());
        bytes.extend(std::iter::repeat_n(0, trailing));
        bytes
    };
    let start_after = |tail: &[u8]| {
        let mut payload = tail.to_vec();
        payload.extend_from_slice(&START_TOKEN);
        payload.extend_from_slice(&5u32.to_le_bytes());
        payload.extend(dimension_child());
        payload.extend_from_slice(&[0; 40]);
        payload
    };
    let token = u16::from_le_bytes(START_TOKEN);
    for payload in [start_after(&tail(22, 0, 8)), start_after(&tail(20, 1, 4))] {
        let starts = object_starts(&payload, 0..payload.len(), &[token]);
        assert!(
            starts.iter().any(|&(_, kind)| kind == 5),
            "no offset start in {starts:?}"
        );
    }
}
