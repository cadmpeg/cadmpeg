// SPDX-License-Identifier: Apache-2.0

use super::{linear_pattern_lines, LinearPatternLines};
use cadmpeg_ir::math::Vector3;

const HANDLE: [u8; 4] = [0xc7, 0xcf, 0xff, 0xff];
const FILLER: u8 = 0x11;

/// The reverse-flag word, u16 `0`, and the head of the first direction's
/// reference: its declaration, a declared entity class, a token, u32 `2`,
/// three bytes and two equal u32 values.
fn flags(first: u8, second: u8) -> Vec<u8> {
    let mut bytes = vec![first, second, 0, 0, 0, 0];
    bytes.extend(b"\xff\xff\x01\x00\x0b\x00moLineRef_w");
    let entity = b"moCompSketchEntHandle_c";
    bytes.extend([0xff, 0xff, 0x01, 0x00]);
    bytes.extend(u16::try_from(entity.len()).unwrap().to_le_bytes());
    bytes.extend(entity);
    bytes.extend([0x05, 0x80]);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0x40, 0, 0]);
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend(7_u32.to_le_bytes());
    bytes
}

/// A line block with `handles` handle words and `lead` zero bytes before a
/// tail whose line runs along `direction`.
fn block(handles: usize, lead: usize, direction: [f64; 3]) -> Vec<u8> {
    let mut bytes = HANDLE.repeat(handles);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(11000_u32.to_le_bytes());
    bytes.extend(vec![0; lead]);
    for value in [0.02, 0.0, 0.01, 0.0].into_iter().chain(direction) {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(0);
    bytes
}

fn lane(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = vec![FILLER; 16];
    for part in parts {
        payload.extend(part);
        payload.extend([FILLER; 24]);
    }
    payload
}

fn lines(payload: &[u8]) -> Option<LinearPatternLines> {
    linear_pattern_lines(payload, 0, payload.len())
}

fn raw(lines: &LinearPatternLines) -> Vec<Vector3> {
    lines
        .directions
        .iter()
        .map(|direction| *direction.as_raw())
        .collect()
}

#[test]
fn the_line_blocks_give_the_directions_in_order_with_their_flags() {
    let payload = lane(&[
        flags(1, 0),
        block(2, 8, [1.0, 0.0, 0.0]),
        block(3, 20, [0.0, -1.0, 0.0]),
    ]);
    let lines = lines(&payload).unwrap();
    assert_eq!(
        raw(&lines),
        [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0)]
    );
    assert_eq!(lines.reversed, Some([true, false]));
}

#[test]
fn two_directions_on_one_line_keep_their_own_senses() {
    let payload = lane(&[
        flags(0, 1),
        block(2, 16, [0.0, 0.0, 1.0]),
        block(2, 16, [0.0, 0.0, 1.0]),
    ]);
    let lines = lines(&payload).unwrap();
    assert_eq!(raw(&lines), [Vector3::new(0.0, 0.0, 1.0); 2]);
    assert_eq!(lines.reversed, Some([false, true]));
}

#[test]
fn an_instance_token_can_stand_for_the_declarations_of_the_reference() {
    let mut head = vec![1, 1, 0, 0, 0, 0, 0x10, 0x80, 0x11, 0x80, 0x05, 0x80];
    head.extend(2_u32.to_le_bytes());
    head.extend([0, 0, 0]);
    head.extend([9, 0, 0, 0, 9, 0, 0, 0]);
    let payload = lane(&[head, block(2, 8, [1.0, 0.0, 0.0])]);
    assert_eq!(lines(&payload).unwrap().reversed, Some([true, true]));
}

#[test]
fn a_flag_word_far_before_the_first_line_block_states_no_sense() {
    let mut payload = lane(&[flags(1, 0)]);
    payload.extend([FILLER; 400]);
    payload.extend(block(2, 8, [1.0, 0.0, 0.0]));
    let lines = lines(&payload).unwrap();
    assert_eq!(raw(&lines), [Vector3::new(1.0, 0.0, 0.0)]);
    assert_eq!(lines.reversed, None);
}

#[test]
fn a_flag_word_needs_the_reference_after_it() {
    let mut head = flags(1, 0);
    // The two u32 values after u32 `2` differ.
    let last = head.len() - 1;
    head[last] = 8;
    let payload = lane(&[head, block(2, 8, [1.0, 0.0, 0.0])]);
    assert_eq!(lines(&payload).unwrap().reversed, None);
    for flag in [2, 0xff] {
        let payload = lane(&[flags(flag, 0), block(2, 8, [1.0, 0.0, 0.0])]);
        assert_eq!(lines(&payload).unwrap().reversed, None);
    }
}

#[test]
fn more_than_two_line_blocks_give_no_direction() {
    let payload = lane(&[
        flags(0, 0),
        block(2, 8, [1.0, 0.0, 0.0]),
        block(2, 8, [0.0, 1.0, 0.0]),
        block(2, 8, [0.0, 0.0, 1.0]),
    ]);
    assert!(lines(&payload).unwrap().directions.is_empty());
}

#[test]
fn a_block_needs_its_zero_bytes_and_a_positive_unit_tail() {
    assert!(lines(&lane(&[block(2, 12, [1.0, 0.0, 0.0])])).is_none());
    assert!(lines(&lane(&[block(3, 8, [1.0, 0.0, 0.0])])).is_none());
    assert!(lines(&lane(&[block(2, 8, [0.6, 0.0, 0.0])])).is_none());
    let mut nonzero = block(2, 8, [1.0, 0.0, 0.0]);
    nonzero[20] = 1;
    assert!(lines(&lane(&[nonzero])).is_none());
    let mut open = block(2, 8, [1.0, 0.0, 0.0]);
    *open.last_mut().unwrap() = 1;
    assert!(lines(&lane(&[open])).is_none());
    let mut negative = block(2, 8, [1.0, 0.0, 0.0]);
    negative[24..32].copy_from_slice(&(-0.02_f64).to_le_bytes());
    assert!(lines(&lane(&[negative])).is_none());
}
