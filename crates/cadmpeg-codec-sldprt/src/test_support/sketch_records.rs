// SPDX-License-Identifier: Apache-2.0
//! Synthetic `sgSketch` record lists (`docs/formats/sldprt.md`, "Sketch
//! objects").

use crate::records::{SketchInputEntity, SketchInputKind};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FiniteVector;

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

/// The two shorter heads of an `sgSketch` record of schema `07 00`
/// (`docs/formats/sldprt.md`, "Sketch objects").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShorterHead {
    /// f64 `1` at +40; fields at +48.
    Bytes48,
    /// Fields at +42.
    Bytes42,
}

/// A shorter record head with kind `kind` at +13, state `state` at +25 and
/// selector `selector` at +29 (48-byte head) or +31 (42-byte head).
pub(crate) fn shorter_record_head(
    out: &mut Vec<u8>,
    form: ShorterHead,
    kind: u32,
    state: u16,
    selector: u16,
) {
    out.extend_from_slice(&[0xff, 0xff, 0x07, 0x00, 0x01]);
    out.extend_from_slice(&[0xff; 8]);
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&state.to_le_bytes());
    match form {
        ShorterHead::Bytes48 => {
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(&selector.to_le_bytes());
            out.extend_from_slice(&[0; 9]);
            out.extend_from_slice(&1.0f64.to_le_bytes());
        }
        ShorterHead::Bytes42 => {
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&selector.to_le_bytes());
            out.extend_from_slice(&[0; 9]);
        }
    }
}

/// The 14-byte `sgSketch` header before `count` point records.
pub(crate) fn sgsketch_header(out: &mut Vec<u8>, count: u32) {
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
    out.extend_from_slice(&1u32.to_le_bytes());
}

/// A point record of point type `0` at `[u, v]` metres after a shorter head of
/// kind `kind` and selector `selector`. Returns its offset.
pub(crate) fn shorter_point_record(
    out: &mut Vec<u8>,
    form: ShorterHead,
    kind: u32,
    selector: u16,
    [u, v]: [f64; 2],
) -> usize {
    let at = out.len();
    shorter_record_head(out, form, kind, 0, selector);
    out.extend_from_slice(&0x1eu16.to_le_bytes());
    out.extend_from_slice(&u.to_le_bytes());
    out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(&(-2i32).to_le_bytes());
    out.extend_from_slice(&[0; 46]);
    at
}

/// A line record of kind `2` and state `1` between the point records at
/// `indices`. After the 48-byte head its curve type `0` follows its f64 `-1`;
/// after the 42-byte head no curve type stands there, and the u16 `tail`
/// opens the ten bytes that end the record. Returns its offset.
pub(crate) fn shorter_line_record(
    out: &mut Vec<u8>,
    form: ShorterHead,
    selector: u16,
    indices: [u16; 2],
    tail: u16,
) -> usize {
    let at = out.len();
    shorter_record_head(out, form, 2, 1, selector);
    out.extend_from_slice(&indices[0].to_le_bytes());
    out.extend_from_slice(&indices[1].to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(-1.0f64).to_le_bytes());
    if form == ShorterHead::Bytes48 {
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out.extend_from_slice(&tail.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    at
}

/// A counterclockwise arc record of kind `1`, state `1` and selector `4` from
/// the point record at `indices[0]` to `indices[1]` about `center`; a full
/// circle when the two are equal. Returns its offset.
pub(crate) fn shorter_arc_record(
    out: &mut Vec<u8>,
    form: ShorterHead,
    indices: [u16; 2],
    center: u16,
) -> usize {
    let at = out.len();
    shorter_record_head(out, form, 1, 1, 4);
    out.extend_from_slice(&indices[0].to_le_bytes());
    out.extend_from_slice(&indices[1].to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(-1.0f64).to_le_bytes());
    out.extend_from_slice(&1i32.to_le_bytes());
    out.extend_from_slice(&center.to_le_bytes());
    for _ in 0..4 {
        out.extend_from_slice(&(-2i32).to_le_bytes());
    }
    out.extend_from_slice(&[0; 10]);
    at
}

/// A marker of lane `lane` that `feature` owns, with a unit state value.
pub(crate) fn lane_marker(
    id: impl Into<String>,
    feature: &str,
    ordinal: u32,
    offset: u64,
    kind: SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    let mut marker = SketchInputEntity::new(id, "lane", ordinal, offset, kind);
    marker.feature_ref = Some(feature.to_owned());
    marker.state_value = FiniteReal::new(1.0);
    marker.coordinates_m = coordinates_m.and_then(FiniteVector::new);
    marker
}
