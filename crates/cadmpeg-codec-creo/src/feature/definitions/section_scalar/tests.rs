// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::super::{labeled_dimension, positional_dimension};
use super::section_scalar;
use crate::scalar::ScalarCache;

fn read(bytes: &[u8]) -> (Option<f64>, usize) {
    section_scalar(bytes, 0, bytes.len(), &ScalarCache::default())
}

#[test]
fn one_byte_constants_have_one_value_in_every_slot() {
    for (token, value) in [
        (0x04, f64::from_bits(0x3fef_ffff_ffff_ffff)),
        (0x0d, 0.25),
        (0x0e, 0.5),
        (0x0f, 1.0),
        (0x10, -1.0),
        (0x11, PI),
        (0x12, FRAC_PI_2),
        (0x13, TAU),
        (0x14, 3.0 * FRAC_PI_2),
        (0x15, -PI),
        (0x16, -FRAC_PI_2),
        (0x17, -TAU),
        (0x18, 0.0),
    ] {
        assert_eq!(read(&[token]), (Some(value), 1), "{token:02x}");
    }
}

#[test]
fn a_zero_takes_one_byte_before_every_opener() {
    for next in 0..=u8::MAX {
        assert_eq!(read(&[0x18, next, 1, 2, 3]), (Some(0.0), 1), "{next:02x}");
    }
}

#[test]
fn the_leading_byte_fixes_the_sign_of_a_full_width_value() {
    for (token, lead) in [
        (0x28, 0x3f),
        (0x2d, 0x40),
        (0x41, 0xbf),
        (0x46, 0xc0),
        (0x19, 0x3c),
        (0x32, 0xbc),
        (0x37, 0xbd),
    ] {
        assert_eq!(
            read(&[token, 1, 2, 3, 4, 5, 6, 7]),
            (Some(f64::from_be_bytes([lead, 1, 2, 3, 4, 5, 6, 7])), 8),
            "{token:02x}"
        );
    }
}

#[test]
fn a_six_byte_tail_ends_in_a_zero_byte() {
    for (token, lead) in [(0x2c, 0x3f), (0x31, 0x40), (0x45, 0xbf), (0x4a, 0xc0)] {
        assert_eq!(
            read(&[token, 1, 2, 3, 4, 5, 6]),
            (Some(f64::from_be_bytes([lead, 1, 2, 3, 4, 5, 6, 0])), 7),
            "{token:02x}"
        );
    }
}

#[test]
fn a_dictionary_token_supplies_two_leading_bytes() {
    for (token, head) in [
        (0x4e, 0x3fc0_u16),
        (0x4f, 0x3fc1),
        (0x53, 0x3fc5),
        (0x54, 0x3fc7),
        (0x5e, 0x3fd3),
        (0x71, 0x3fe6),
        (0x90, 0x4005),
        (0x97, 0x400c),
        (0x99, 0x400e),
        (0xa3, 0x4018),
        (0xad, 0xbfd9),
        (0xb3, 0xbfe0),
        (0xcb, 0xbff8),
        (0xd5, 0xc003),
        (0xd7, 0xc005),
        (0xdd, 0xc00c),
        (0xde, 0xc010),
    ] {
        let [first, second] = head.to_be_bytes();
        assert_eq!(
            read(&[token, 1, 2, 3, 4, 5, 6]),
            (
                Some(f64::from_be_bytes([first, second, 1, 2, 3, 4, 5, 6])),
                7
            ),
            "{token:02x}"
        );
    }
}

#[test]
fn a_replaced_constant_changes_only_its_low_bytes() {
    let replaced = |value: f64, low: &[u8]| {
        let mut raw = value.to_be_bytes();
        raw[8 - low.len()..].copy_from_slice(low);
        Some(f64::from_be_bytes(raw))
    };
    assert_eq!(read(&[0x00, 0x11, 0x17]), (replaced(PI, &[0x17]), 3));
    assert_eq!(
        read(&[0x00, 0x04, 0xa3]),
        (Some(f64::from_bits(0x3fef_ffff_ffff_ffa3)), 3)
    );
    assert_eq!(
        read(&[0x01, 0x04, 0xfe, 0xf2]),
        (Some(f64::from_bits(0x3fef_ffff_ffff_fef2)), 4)
    );
}

#[test]
fn a_token_without_a_value_keeps_its_width() {
    // An unknown selector, the fourth lattice form, and the unassigned prefix.
    assert_eq!(read(&[0x00, 0x08, 0xa3, 0x18]), (None, 3));
    assert_eq!(read(&[0x01, 0x08, 0xa3, 0xa4, 0x18]), (None, 4));
    assert_eq!(read(&[0x2b, 1, 2, 3, 0x18]), (None, 4));
    assert_eq!(read(&[0xa4, 1, 2, 3, 4, 5, 6, 0x18]), (None, 7));
}

#[test]
fn a_cut_token_states_no_value() {
    let bytes = [0x2d, 0x24, 0, 0, 0, 0, 0, 0];
    let cache = ScalarCache::default();
    for end in 1..bytes.len() {
        assert_eq!(section_scalar(&bytes, 0, end, &cache), (None, 1));
    }
    assert_eq!(section_scalar(&bytes, 8, 8, &cache), (None, 8));
    assert_eq!(section_scalar(&bytes, 0, 9, &cache), (None, 0));
}

#[test]
fn an_angle_constant_states_no_value_in_a_dimension_row_of_another_type() {
    let labeled = |kind: u8, value: u8, auxiliary: u8| {
        let mut row = b"type\0".to_vec();
        row.push(kind);
        row.extend_from_slice(b"value\0");
        row.push(value);
        row.extend_from_slice(b"direct\0\x01aux_value\0");
        row.push(auxiliary);
        row.extend_from_slice(b"ext_id\0\x07");
        row
    };
    let cache = ScalarCache::default();
    for constant in 0x11..=0x17 {
        let (angle, _) = read(&[constant]);
        for (kind, stated) in [(0x0a, angle), (0x02, None), (0x06, None)] {
            for (value, auxiliary) in [(constant, 0x18), (0x18, constant)] {
                let named = labeled(kind, value, auxiliary);
                let positional = [kind, value, 0x01, auxiliary, 0x07];
                for row in [
                    labeled_dimension(&named, 0, named.len(), &cache),
                    positional_dimension(&positional, 0, positional.len(), &cache),
                ] {
                    let row = row.expect("complete dimension row");
                    let expected = |slot| if slot == constant { stated } else { Some(0.0) };
                    assert_eq!(row.value.resolved(), expected(value), "{kind:02x}");
                    assert_eq!(row.auxiliary_value, expected(auxiliary), "{kind:02x}");
                    assert_eq!(row.value_body, [value]);
                    assert_eq!(row.auxiliary_body, [auxiliary]);
                    assert_eq!(row.external_id, 7);
                }
            }
        }
    }
}
