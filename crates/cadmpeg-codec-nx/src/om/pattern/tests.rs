// SPDX-License-Identifier: Apache-2.0

use super::{PatternAtom, PatternNarrow, PatternRows, PatternScalarEncoding, PatternWide};
use crate::om::operation_record::OperationPayload;
use crate::om::pattern_payload_transform_lane;

/// A `Pattern Feature` payload whose rows end with `ends`.
pub(in crate::om) fn transform_lane(ends: &[&[u8]]) -> Vec<u8> {
    let count = u8::try_from(ends.len() + 1).unwrap();
    let mut payload = vec![0xaa, 0x01, count];
    for end in ends {
        payload.extend_from_slice(&[0x60, 0x01, 0x00, 0x00, 0x50, 0x54, 0x00, 0x00]);
        payload.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00]);
        payload.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x01, 0x03]);
        payload.extend_from_slice(end);
        payload.extend_from_slice(&[0x00, 0x00, 0xff, 0x00, 0x00]);
    }
    payload.extend_from_slice(&[0x5f, 0x00, 0x00, 0x01]);
    payload
}

/// The place and the key of each row of the lane, with the offset of the place.
fn lane_instances(ends: &[&[u8]]) -> Option<Vec<([u32; 2], u32, usize)>> {
    let payload = transform_lane(ends);
    let record = OperationPayload::new(&payload, 0, "Pattern Feature").unwrap();
    let rows = pattern_payload_transform_lane(record)?.rows;
    assert!(matches!(rows, PatternRows::Scalar(_)));
    let instances = rows.instances();
    Some(
        instances
            .iter()
            .map(|end| (end.instance.place(), end.instance.key(), end.offset))
            .collect(),
    )
}

#[test]
fn a_row_ends_with_its_place_in_a_grid_and_its_key() {
    assert_eq!(
        lane_instances(&[&[2, 1, 1], &[1, 2, 4], &[2, 2, 5]]),
        Some(vec![([1, 0], 0, 25), ([0, 1], 3, 55), ([1, 1], 4, 85)])
    );
    assert_eq!(
        lane_instances(&[
            &[0x80, 0x80, 0x02, 0x81, 0x2c],
            &[0x01, 0x90, 0x10, 0x00, 0x02]
        ]),
        Some(vec![([128, 1], 300, 25), ([0, 4096], 1, 57)])
    );
}

#[test]
fn a_row_with_another_end_or_a_repeated_key_leaves_the_lane_unread() {
    for ends in [
        &[&[2, 1, 1][..], &[3, 1, 1]][..],
        &[&[2, 0, 1]],
        &[&[2, 1, 0]],
        &[&[2, 1]],
        &[&[2, 1, 1, 1]],
        &[&[0xff, 1, 1]],
    ] {
        assert_eq!(lane_instances(ends), None, "{ends:?}");
    }
}

fn wide_atom(stated: f64) -> [u8; 8] {
    let mut raw = stated.to_be_bytes();
    raw[0] -= 0x10;
    raw
}

#[test]
fn a_four_byte_atom_expands_repeated_middle_bytes_and_scales() {
    let atom = PatternNarrow::read(&[0x50, 0x54, 0x00, 0x00]).unwrap();
    assert_eq!(atom.value().get(), 20.0);
    let negative = PatternNarrow::read(&[0xd0, 0x54, 0x00, 0x00]).unwrap();
    assert_eq!(negative.value().get(), -20.0);
    let read = PatternAtom::read(&[0x50, 0x54, 0x00, 0x00]).unwrap();
    assert_eq!(read.encoding(), PatternScalarEncoding::Binary32);
    assert_eq!(read.raw(), [0x50, 0x54, 0x00, 0x00]);
    for (bytes, bits) in [
        ([0x50, 0x2a, 0xaa, 0xa3], 0x402a_aaaa_aaaa_aaa3_u64),
        ([0x50, 0x4c, 0xcc, 0xcd], 0x404c_cccc_cccc_cccd),
        ([0xcd, 0x1f, 0xff, 0xfe], 0xbd1f_ffff_ffff_fffe),
        ([0x50, 0x47, 0xff, 0xff], 0x4047_ffff_ffff_ffff),
    ] {
        assert_eq!(
            PatternNarrow::read(&bytes).unwrap().value().get(),
            f64::from_bits(bits) / 4.0
        );
    }
}

#[test]
fn rotation_rows_are_orthonormal_after_the_quarter_scale() {
    let angle = std::f64::consts::TAU / 22.0;
    let (sin, cos) = angle.sin_cos();
    let rows = [[cos, -sin], [sin, cos]].map(|row| {
        row.map(|entry| {
            PatternWide::read(&wide_atom(4.0 * entry))
                .unwrap()
                .value()
                .get()
        })
    });
    for (i, a) in rows.iter().enumerate() {
        for (j, b) in rows.iter().enumerate() {
            let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            let expected = if i == j { 1.0 } else { 0.0 };
            assert!((dot - expected).abs() < 1.0e-12, "rows {i} and {j}: {dot}");
        }
    }
}
