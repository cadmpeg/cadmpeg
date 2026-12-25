// SPDX-License-Identifier: Apache-2.0

use super::{PatternAtom, PatternNarrow, PatternScalarEncoding, PatternWide};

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
