//! The shared start predicate, the compact start reader and the extrusion
//! enrichment that records the start.

use super::{
    common_condition, object_condition, object_starts, start_tokens, StartCondition, DECLARATION,
    SHORT_BLOCK_LEN, WORD_BLOCK_LEN,
};

/// Where the extrusion's block starts.
const BLOCK_AT: usize = 100;
/// A class token the synthetic start object uses.
const START_TOKEN: [u8; 2] = [0xb0, 0x83];

/// A display-dimension child written with a class token.
fn dimension_child() -> Vec<u8> {
    let mut child = vec![0x4f, 0x82];
    child.extend_from_slice(&[0; 16]);
    child.extend_from_slice(&[0xff, 0xff, 0, 0, 1]);
    child.extend_from_slice(&[0xff; 4]);
    child.extend_from_slice(&[0; 4]);
    child.extend_from_slice(&(-1.0f32).to_le_bytes());
    child
}

/// The first eight bytes of the extrusion's 72-byte and 76-byte blocks.
const BLOCK_HEADER: [u8; 8] = [0, 0, 1, 0, 0, 1, 0, 0];

/// The block of an extrusion: with eight zero bytes after its u32 word (76
/// bytes) or four (72).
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

/// An extrusion payload: padding, the block, and a start object of `kind`
/// that names its class by token or by declaration. A nonzero type word is
/// followed by a display dimension.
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
