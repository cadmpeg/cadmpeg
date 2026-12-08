// SPDX-License-Identifier: Apache-2.0
//! Synthetic `sgSketch` record lists (`docs/formats/sldprt.md`, "Sketch
//! objects").

/// The 64-byte head of an `sgSketch` record (`docs/formats/sldprt.md`,
/// "Sketch objects").
pub(crate) fn sketch_record_head(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03]);
    out.extend_from_slice(&[0xff; 8]);
    out.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0x04, 0x00, 0x02, 0x00]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&[0; 9]);
    out.extend_from_slice(&1.0f64.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
}

/// Where a record writes its u16 state.
const STATE: usize = 29;
/// Where a record writes its u16 selector.
const SELECTOR: usize = 37;
/// The selector bit of a construction curve.
const SELECTOR_CONSTRUCTION_BIT: u16 = 8;

/// A lane payload holding one `sgSketch` object with point records at
/// `points` (metres) and curve records `(start, end, selector)` that are
/// lines, each of state `1`, or `0` for a construction line. Returns the
/// payload and the record offsets.
pub(crate) fn framed_line_sketch(
    points: &[[f64; 2]],
    lines: &[(u16, u16, u16)],
) -> (Vec<u8>, Vec<u64>, Vec<u64>) {
    let lines = lines
        .iter()
        .map(|&(start, end, selector)| {
            let state = u16::from(selector & SELECTOR_CONSTRUCTION_BIT == 0);
            (start, end, selector, state)
        })
        .collect::<Vec<_>>();
    framed_line_sketch_with_states(points, &lines)
}

/// [`framed_line_sketch`] with curve records `(start, end, selector, state)`.
/// The u32 after a record's endpoint indices repeats its state.
pub(crate) fn framed_line_sketch_with_states(
    points: &[[f64; 2]],
    lines: &[(u16, u16, u16, u16)],
) -> (Vec<u8>, Vec<u64>, Vec<u64>) {
    let offset = |payload: &Vec<u8>| u64::try_from(payload.len()).unwrap();
    let mut payload = vec![0; 7];
    payload.extend_from_slice(&u32::try_from(points.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&[0; 6]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    let mut point_offsets = Vec::new();
    for [u, v] in points {
        point_offsets.push(offset(&payload));
        sketch_record_head(&mut payload);
        payload.extend_from_slice(&0x1eu16.to_le_bytes());
        payload.extend_from_slice(&u.to_le_bytes());
        payload.extend_from_slice(&v.to_le_bytes());
        payload.extend_from_slice(&[0; 10]);
        payload.extend_from_slice(&(-2i32).to_le_bytes());
        payload.extend_from_slice(&[0; 46]);
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    let mut line_offsets = Vec::new();
    for &(start, end, selector, state) in lines {
        let at = payload.len();
        line_offsets.push(offset(&payload));
        sketch_record_head(&mut payload);
        payload[at + STATE..at + STATE + 2].copy_from_slice(&state.to_le_bytes());
        payload[at + SELECTOR..at + SELECTOR + 2].copy_from_slice(&selector.to_le_bytes());
        payload.extend_from_slice(&start.to_le_bytes());
        payload.extend_from_slice(&end.to_le_bytes());
        payload.extend_from_slice(&u32::from(state).to_le_bytes());
        payload.extend_from_slice(&(-1.0f64).to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&[0; 12]);
    }
    (payload, point_offsets, line_offsets)
}

/// A component edge and its named handle tail. Returns the bytes and the component end.
pub(crate) fn named_edge_reference(
    version: u32,
    short: bool,
    data_version: u32,
) -> (Vec<u8>, usize) {
    let mut out = vec![1, 0x80, 2, 0x80, 2, 0, 0, 0];
    out.extend([0; 39]);
    if version >= 11000 {
        out.extend([0xff; 16]);
        out.extend([0; 8]);
    }
    out.extend([0; 3]);
    let component_end = out.len();
    out.extend(std::iter::repeat_n(0, if short { 54 } else { 58 }));
    out.extend([0; 8]);
    out.extend(0_u32.to_le_bytes());
    out.extend(17_u32.to_le_bytes());
    out.extend([0; 12]);
    for _ in 0..2 {
        out.extend((-12345_i32).to_le_bytes());
    }
    out.extend(0_u32.to_le_bytes());
    out.extend(data_version.to_le_bytes());
    out.extend([0; 18]);
    out.extend([0xff, 0xfe, 0xff, 1, b'e', 0]);
    (out, component_end)
}

/// A linear sketch-pattern direction, its optional word, and a counted member list.
pub(crate) fn linear_sketch_pattern(
    version: u32,
    tail_word: bool,
    members: u16,
) -> (Vec<u8>, usize) {
    let mut out = 7_u32.to_le_bytes().to_vec();
    out.extend(4_u32.to_le_bytes());
    out.extend([0; 6]);
    for _ in 0..4 {
        out.extend(2_u16.to_le_bytes());
    }
    out.extend([0; 4]);
    for value in [1.0_f64, 0.0, 0.0] {
        out.extend(value.to_le_bytes());
    }
    for slot in [1_u16, 2] {
        pattern_line_handle(&mut out, slot);
    }
    out.extend(1_u16.to_le_bytes());
    out.extend([0; 8]);
    out.extend([0; 2]);
    out.extend(0.125_f64.to_le_bytes());
    if tail_word {
        out.extend(1_u16.to_le_bytes());
    }
    let pattern_end = out.len();
    out.extend(members.to_le_bytes());
    for _ in 0..members {
        out.extend([0; 8]);
        out.extend([0xff; 4]);
        out.extend([0; 14]);
        if version >= 10000 {
            out.extend([0; 2]);
        }
        out.extend(57_u32.to_le_bytes());
        out.extend(2_u32.to_le_bytes());
        out.extend(std::iter::repeat_n(0, if version < 10000 { 4 } else { 2 }));
        out.extend(0_u32.to_le_bytes());
        for slot in [1_u16, 2] {
            pattern_line_handle(&mut out, slot);
        }
        out.extend([0; 8]);
        out.extend([0xff; 8]);
        out.extend([0; 24 + 20]);
    }
    (out, pattern_end)
}

fn pattern_line_handle(out: &mut Vec<u8>, slot: u16) {
    out.extend(0x8001_u16.to_le_bytes());
    out.extend(slot.to_le_bytes());
    out.extend([0xff; 4]);
    out.extend([0; 4]);
}
