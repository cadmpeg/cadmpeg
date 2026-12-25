// SPDX-License-Identifier: Apache-2.0
//! Synthetic `sgSketch` record lists (`docs/formats/sldprt.md`, "Sketch
//! objects").

use crate::layout::current_terminal_relation_carrier as terminal;
use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink, SketchInputLinks};
use crate::test_support::put_class_declaration;

/// The marker `id` of the feature `feature` in the lane `"lane"`, at `ordinal`
/// and `offset`, with state value `1`.
pub(crate) fn lane_marker(
    id: &str,
    feature: &str,
    ordinal: u32,
    offset: u64,
    kind: SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    let mut marker = SketchInputEntity::new(id, "lane", ordinal, offset, kind);
    marker.feature_ref = Some(feature.into());
    marker.state_value = cadmpeg_ir::scalar::FiniteReal::new(1.0);
    marker.coordinates_m = coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
    marker
}

/// The marker `id` of the feature `feature` in the lane `"lane"`, with no
/// state value and no links.
pub(crate) fn unstated_marker(
    id: &str,
    feature: &str,
    ordinal: u32,
    offset: u64,
    kind: SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    let mut marker = lane_marker(id, feature, ordinal, offset, kind, coordinates_m);
    marker.state_value = None;
    marker
}

/// Appends a point record with the +17 value `code` at `u`, `v` and returns its
/// offset.
pub(crate) fn coded_point_record(out: &mut Vec<u8>, code: u32, u: f64, v: f64) -> usize {
    let at = out.len();
    coded_record_head(out, code, 4);
    out.extend_from_slice(&0x1eu16.to_le_bytes());
    out.extend_from_slice(&u.to_le_bytes());
    out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(&(-2i32).to_le_bytes());
    out.extend_from_slice(&[0; 46]);
    at
}

/// The marker links of selector `selector`, one to each `(local_id, entity_ref)`.
pub(crate) fn marker_links(selector: u16, links: &[(u16, &str)]) -> Option<SketchInputLinks> {
    SketchInputLinks::new(
        selector,
        links
            .iter()
            .map(|&(local_id, entity_ref)| SketchInputLink {
                local_id,
                entity_ref: entity_ref.into(),
            })
            .collect(),
    )
}

/// Writes the head of a sketch marker record at `at`: `marker`, eight `ff`
/// bytes and the f32 `-1`.
pub(crate) fn put_marker_head(payload: &mut [u8], at: usize, marker: &[u8]) {
    payload[at..at + marker.len()].copy_from_slice(marker);
    payload[at + 5..at + 13].fill(0xff);
    payload[at + 13..at + 17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
}

/// A zeroed payload of `len` bytes that opens with [`put_marker_head`].
pub(crate) fn marker_payload(marker: &[u8], len: usize) -> Vec<u8> {
    let mut payload = vec![0; len];
    put_marker_head(&mut payload, 0, marker);
    payload
}

/// Writes a coordinate record at `at`: the tag `1e 00`, then u and v as f64.
pub(crate) fn put_marker_point(payload: &mut [u8], at: usize, [u, v]: [f64; 2]) {
    payload[at..at + 2].copy_from_slice(&[0x1e, 0x00]);
    payload[at + 2..at + 10].copy_from_slice(&u.to_le_bytes());
    payload[at + 10..at + 18].copy_from_slice(&v.to_le_bytes());
}

/// Writes a spatial coordinate record at `at`: the tag `0e 00`, then x, y and z
/// as f64.
pub(crate) fn put_spatial_point(payload: &mut [u8], at: usize, coordinates: [f64; 3]) {
    payload[at..at + 2].copy_from_slice(&[0x0e, 0x00]);
    for (index, value) in coordinates.into_iter().enumerate() {
        let start = at + 2 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
}

/// Writes an operand link cell at `at`: the u16 `tag`, the u16 `local_id`, then
/// four `ff` bytes.
pub(crate) fn put_link_cell(payload: &mut [u8], at: usize, tag: u16, local_id: u16) {
    payload[at..at + 2].copy_from_slice(&tag.to_le_bytes());
    payload[at + 2..at + 4].copy_from_slice(&local_id.to_le_bytes());
    payload[at + 4..at + 8].fill(0xff);
}

/// The 64-byte head of an `sgSketch` record (`docs/formats/sldprt.md`,
/// "Sketch objects") with the u32 `code` at +17 and `selector` at +37.
pub(crate) fn coded_record_head(out: &mut Vec<u8>, code: u32, selector: u16) {
    out.extend_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03]);
    out.extend_from_slice(&[0xff; 8]);
    out.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0x04, 0x00, 0x02, 0x00]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&selector.to_le_bytes());
    out.extend_from_slice(&[0; 9]);
    out.extend_from_slice(&1.0f64.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
}

/// [`coded_record_head`] with code `1` and selector `4`.
pub(crate) fn sketch_record_head(out: &mut Vec<u8>) {
    coded_record_head(out, 1, 4);
}

/// A spline record (curve type `2`) from the first to the last of the fit
/// points `fit` (`docs/formats/sldprt.md`, "Sketch objects"), written from
/// the bytes the spec states: the fit-point list object, two u16 flags and a
/// u32, two f64 `-1000`, eight zero bytes and u32 `9`, 50 further bytes, the
/// knot vector, the control points in metres and a u32 weight count of
/// `weights`.
pub(crate) fn spline_record(
    out: &mut Vec<u8>,
    fit: &[u16],
    knots: &[f64],
    poles: &[[f64; 3]],
    weights: u32,
) -> usize {
    let at = out.len();
    sketch_record_head(out);
    out[at + 29..at + 31].copy_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&fit[0].to_le_bytes());
    out.extend_from_slice(&fit[fit.len() - 1].to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(-1.0f64).to_le_bytes());
    out.extend_from_slice(&2i32.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    let name = b"cptsSplineList_c";
    out.extend_from_slice(&[0xff, 0xff]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&u16::try_from(fit.len()).unwrap().to_le_bytes());
    for &index in fit {
        out.extend_from_slice(&0x8305u16.to_le_bytes());
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&(-1i32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&(-1000.0f64).to_le_bytes());
    out.extend_from_slice(&(-1000.0f64).to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&9u32.to_le_bytes());
    out.extend_from_slice(&[0; 50]);
    out.extend_from_slice(&u32::try_from(knots.len()).unwrap().to_le_bytes());
    for knot in knots {
        out.extend_from_slice(&knot.to_le_bytes());
    }
    out.extend_from_slice(&u32::try_from(poles.len()).unwrap().to_le_bytes());
    for pole in poles {
        for coordinate in pole {
            out.extend_from_slice(&coordinate.to_le_bytes());
        }
    }
    out.extend_from_slice(&weights.to_le_bytes());
    out.extend_from_slice(&[0; 10]);
    at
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

/// A current terminal relation carrier of the sketch marker `marker`, followed
/// by its `sgCircleDim` class declaration.
pub(crate) fn current_terminal_relation_payload(marker: &[u8]) -> Vec<u8> {
    const CLASS: &str = "sgCircleDim";
    let mut payload = vec![0; terminal::LEN];
    payload[terminal::MARKER..terminal::MARKER + marker.len()].copy_from_slice(marker);
    payload[terminal::NATIVE_KIND..terminal::NATIVE_KIND + 4].copy_from_slice(&2u32.to_le_bytes());
    payload[terminal::GEOMETRY_LOCUS..terminal::GEOMETRY_LOCUS + 4]
        .copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    payload[terminal::ROLE..terminal::ROLE + 2].copy_from_slice(&1u16.to_le_bytes());
    payload[terminal::STATE..terminal::STATE + 2].copy_from_slice(&1u16.to_le_bytes());
    payload[terminal::SELECTOR..terminal::SELECTOR + 8]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[terminal::STATE_VALUE..terminal::STATE_VALUE + 8]
        .copy_from_slice(&1.0f64.to_le_bytes());
    payload[terminal::TERMINAL_HEADER..terminal::TERMINAL_HEADER + 4]
        .copy_from_slice(&[1, 0, 1, 0]);
    payload[terminal::ENDPOINT_SELECTOR..terminal::ENDPOINT_SELECTOR + 4]
        .copy_from_slice(&1u32.to_le_bytes());
    payload[terminal::SIGNED_SELECTOR..terminal::SIGNED_SELECTOR + 8]
        .copy_from_slice(&(-1.0f64).to_le_bytes());
    payload[terminal::TERMINAL_SELECTOR..terminal::TERMINAL_SELECTOR + 4]
        .copy_from_slice(&1u32.to_le_bytes());
    for relative in (terminal::REFERENCE_SENTINELS..terminal::REFERENCE_SENTINELS + 16).step_by(4) {
        payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[terminal::TERMINAL_TAG..terminal::TERMINAL_TAG + 2]
        .copy_from_slice(&3u16.to_le_bytes());
    put_class_declaration(&mut payload, 1, CLASS);
    payload
}
