// SPDX-License-Identifier: Apache-2.0
//! Synthetic `sgSketch` record lists (`docs/formats/sldprt.md`, "Sketch
//! objects").

use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink, SketchInputLinks};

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
