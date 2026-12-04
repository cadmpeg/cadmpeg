// SPDX-License-Identifier: Apache-2.0
//! VERTEX records whose pointers mix widths.

use super::*;

#[test]
fn vertex_mixed_width_pointers_preserve_tolerance_and_owner() {
    for first in [false, true] {
        for wide_slot in 0..7 {
            let mut fields = [211, 0, 1, 0, 1, 60, 900];
            fields[wide_slot] = 65_535;
            let mut bytes = vec![0, 0x12];
            if first {
                bytes.push(0xff);
            }
            crate::test_support::parasolid::wide::pointer(&mut bytes, fields[0]);
            bytes.extend(149_u32.to_be_bytes());
            for reference in &fields[1..6] {
                crate::test_support::parasolid::wide::pointer(&mut bytes, *reference);
            }
            bytes.extend(1.0e-8_f64.to_be_bytes());
            crate::test_support::parasolid::wide::pointer(&mut bytes, fields[6]);
            let readings = parse_vertex_candidates(&bytes, 0);
            let reading = readings
                .iter()
                .find(|reading| reading.record.attr == fields[0])
                .expect("complete mixed-width VERTEX");
            assert_eq!(reading.record.sequence, 149);
            assert_eq!(reading.record.refs, fields[1..6]);
            assert_eq!(reading.record.tolerance_m, Some(1.0e-8));
            assert_eq!(reading.record.owner, fields[6]);
            assert_eq!(reading.end, bytes.len());
            for missing in 1..=2 {
                assert!(parse_vertex_candidates(&bytes[..bytes.len() - missing], 0)
                    .iter()
                    .all(|reading| reading.record.attr != fields[0]));
            }
        }
    }
}
