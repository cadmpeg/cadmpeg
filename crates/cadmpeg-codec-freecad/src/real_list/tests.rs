// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::View;

use super::{read, RealListFault};

fn entry(count: u32, values: &[f64], double: bool) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    for value in values {
        if double {
            bytes.extend_from_slice(&value.to_le_bytes());
        } else {
            let single = cadmpeg_core::convert::f32_from_f64(*value).unwrap();
            bytes.extend_from_slice(&single.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn both_precisions_read_within_the_bounds_of_the_view() {
    for double in [false, true] {
        let mut bytes = vec![0xff; 9];
        bytes.extend(entry(2, &[2.0, -3.0, 4.0, 0.5, 0.0, 8.0], double));
        let end = bytes.len();
        bytes.push(0xff);
        let view = |end| View::over_retained(&bytes).child(9, end).unwrap();
        let rows = read::<3>(view(end)).unwrap();
        let rows = rows.iter().map(|row| *row.as_raw()).collect::<Vec<_>>();
        assert_eq!(rows, [[2.0, -3.0, 4.0], [0.5, 0.0, 8.0]]);
        for end in [end - 1, end + 1] {
            assert!(matches!(
                read::<3>(view(end)),
                Err(RealListFault::Size { count: 2, .. })
            ));
        }
    }
}

#[test]
fn an_empty_list_reads_and_a_damaged_one_names_its_fault() {
    let over = |bytes: &[u8]| read::<1>(View::over_retained(bytes));
    assert_eq!(over(&[0; 4]), Ok(Vec::new()));
    assert_eq!(over(&[0; 3]), Err(RealListFault::Truncated));
    assert_eq!(
        over(&entry(1, &[f64::NAN], true)),
        Err(RealListFault::NotFinite)
    );
    assert_eq!(
        over(&entry(u32::MAX, &[1.0], true)),
        Err(RealListFault::Size {
            count: u32::MAX,
            bytes: 12
        })
    );
}
