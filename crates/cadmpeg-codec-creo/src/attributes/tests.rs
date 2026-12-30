// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::View;

use cadmpeg_ir::unknown::part::Cause;

use super::{attributes, Value};

#[test]
fn logical_values_preserve_true_false_and_unknown() {
    for (bytes, expected) in [
        (&[0][..], Some(false)),
        (&[1][..], Some(true)),
        (&[2][..], None),
        (&[0xf6][..], None),
    ] {
        let mut view = View::over_retained(bytes);
        assert!(matches!(super::typed_value(&mut view, 0x35, false),
            Some(Value::Logical(actual)) if actual == expected));
        assert!(view.unread().is_empty());
    }
    for bytes in [&[][..], &[0xeb, 0, 0, 0][..]] {
        assert!(super::typed_value(&mut View::over_retained(bytes), 0x35, false).is_none());
    }
}

fn fixture() -> Vec<u8> {
    let prototype = b"\xe3\xe0\x0aname\0PART_NUMBER\0\xe0\x00value\0\xe2\xe0\x01type\0\x33\xe0\x0avalue(s_val)\0PART\0\xe0\x01ref_id\0\xf1\xf6\xe0\x01ref_type\0\x02\xe0\x0aref_name\0\xe1\xe0\x0aunit\0\xe1\xe0\x01designated\0\x01\xf1\xf7\x1b";
    let kind = b"\xe3PTC_GTOL_TYPE\0\xe2\x33\xf7\x1fPOSITION\0\x2a\x03\xe1\xe1\x00";
    let display = b"\xe3PTC_GTOL_1_TOL_STRING\0\xe2\x33\xe8\xe2\x8c\x800.75\0\x2a\x03\xe1\xe1\x00";
    let magnitude = b"\xe3PTC_GTOL_PRIMARY_TOL\0\xe2\x32\xe0\x02value(d_val)\0\x2a\xe8\x00\xf1\xf7\x20\x2a\x03\xe1\xe1\x00";
    let rows: [&[u8]; 4] = [prototype, kind, display, magnitude];
    let mut data = b"\xe0\x00attributes\0\xf4\x05\xf8".to_vec();
    data.push(u8::try_from(rows.len()).expect("small fixture"));
    data.extend_from_slice(b"\xf7\x1b\xfb");
    for row in rows {
        data.extend_from_slice(row);
    }
    data
}

#[test]
fn a_negative_owner_number_keeps_its_sign() {
    let mut data = fixture();
    let kind = b"POSITION\0\x2a";
    let owner = data
        .windows(kind.len())
        .position(|window| window == kind)
        .expect("the owner of the second row")
        + kind.len()
        - 1;
    data.insert(owner, 0xf5);
    crate::decode::with_service_context(|ctx| {
        let rows = attributes(ctx, View::over_retained(&data))
            .expect("allocation")
            .unwrap_or_else(|_| panic!("a complete table"));
        let owners: Vec<_> = rows
            .iter()
            .flatten()
            .map(|row| (row.owner, row.negative_owner))
            .collect();
        assert_eq!(
            owners,
            [
                (None, false),
                (Some(0x2a), true),
                (Some(0x2a), false),
                (Some(0x2a), false)
            ]
        );
    });
}

#[test]
fn a_truncated_last_row_does_not_form_a_complete_table() {
    let mut data = fixture();
    data.pop();
    crate::decode::with_service_context(|ctx| {
        let unread = attributes(ctx, View::over_retained(&data))
            .expect("allocation")
            .expect_err("no complete table");
        assert_eq!(unread.cause, Cause::Undecoded);
    });
}

#[test]
fn a_row_count_past_the_section_breaks_the_array_framing() {
    let data = fixture();
    let count = data
        .windows(3)
        .position(|window| window == b"\xf4\x05\xf8")
        .expect("the array header")
        + 3;
    assert_eq!(data[count], 4, "a one-byte count of four rows");
    crate::decode::with_service_context(|ctx| {
        let unread = attributes(ctx, View::over_retained(&data[..count + 3]))
            .expect("allocation")
            .expect_err("no complete table");
        assert_eq!(unread.cause, Cause::Unreadable);
    });
}

#[test]
fn a_repeated_attributes_field_is_a_form_without_a_reading() {
    let mut data = fixture();
    data.extend_from_slice(b"\xe0\x00attributes\0");
    crate::decode::with_service_context(|ctx| {
        let unread = attributes(ctx, View::over_retained(&data))
            .expect("allocation")
            .expect_err("no single field");
        assert_eq!(unread.cause, Cause::Undecoded);
    });
}

#[test]
fn the_array_opener_can_follow_closes_or_the_label() {
    let read = |framing: &[u8], opener: u8| {
        let mut bytes = b"\xe0\x00attributes\0".to_vec();
        bytes.extend_from_slice(framing);
        bytes.extend_from_slice(&[opener, 0x00, 0xf7, 0x01, 0xfb]);
        crate::decode::with_service_context(|ctx| {
            attributes(ctx, View::over_retained(&bytes))
                .expect("allocation")
                .map(|rows| rows.len())
                .map_err(|unread| unread.cause)
        })
    };
    for framing in [&b""[..], b"\xf1", b"\xf4\x05", b"\xf4\x06"] {
        assert_eq!(read(framing, 0xf8), Ok(0));
        assert_eq!(read(framing, 0xe3), Err(Cause::Undecoded));
    }
    assert_eq!(read(b"\xf4\xf6", 0xf8), Err(Cause::Undecoded));
}

#[test]
fn grouped_form_three_and_four_byte_ieee_prefixes_keep_the_next_field_boundary() {
    for bytes in [&b"\x2b\xf0\0\0"[..], &b"\xeb\x3f\xf0\0\0"[..]] {
        let mut view = View::over_retained(bytes);
        assert!(matches!(super::real(&mut view), Some(Value::Real(Some(value))) if value == 1.0));
        assert!(view.unread().is_empty());
        assert!(super::real(&mut View::over_retained(
            bytes.get(..bytes.len().checked_sub(1).unwrap()).unwrap()
        ))
        .is_none());
    }
}

#[test]
fn signed_integers_preserve_null_sign_and_literal_boundaries() {
    for (bytes, expected) in [
        (&b"\xf6"[..], None),
        (b"\x01", Some(1)),
        (b"\xf5\x01", Some(-1)),
        (b"\xea\x01\x02\x03", Some(0x01_02_03)),
        (b"\xeb\x01\x02\x03\x04", Some(0x01_02_03_04)),
    ] {
        let mut view = View::over_retained(bytes);
        assert_eq!(
            super::signed_integer(&mut view),
            Some(super::StoredInteger(expected))
        );
        assert!(view.unread().is_empty());
        let end = bytes.len().checked_sub(1).unwrap();
        assert!(
            super::signed_integer(&mut View::over_retained(bytes.get(..end).unwrap())).is_none()
        );
    }
}

#[test]
fn signed_integer_values_keep_their_sign_and_refuse_truncation() {
    for (bytes, expected) in [
        (b"\xf6".as_slice(), None),
        (b"\x07", Some(7)),
        (b"\xf5\x07", Some(-7)),
        (b"\xf5\xea\x01\x00\x00", Some(-65_536)),
        (b"\xeb\x00\x01\x00\x00", Some(65_536)),
    ] {
        let mut view = View::over_retained(bytes);
        assert!(matches!(super::typed_value(&mut view, 0x34, false),
            Some(Value::Integer(actual)) if actual == expected));
        assert!(view.unread().is_empty());
    }
    for bytes in [b"\xf5".as_slice(), b"\xea\x01\x00", b"\xeb\x00\x01\x00"] {
        assert!(super::typed_value(&mut View::over_retained(bytes), 0x34, false).is_none());
    }
}

#[test]
fn real_constant_08_and_half_pi_tail_override_decode() {
    let mut view = View::over_retained(b"\x08");
    assert!(matches!(super::real(&mut view), Some(Value::Real(Some(value))) if value == 0.003));
    assert!(view.unread().is_empty());

    let mut view = View::over_retained(b"\x01\x12\x2c\xfd");
    let expected = f64::from_bits((std::f64::consts::FRAC_PI_2.to_bits() & !0xffff) | 0x2cfd);
    assert!(
        matches!(super::real(&mut view), Some(Value::Real(Some(value))) if value.to_bits() == expected.to_bits())
    );
    assert!(view.unread().is_empty());
    assert!(super::real(&mut View::over_retained(b"\x01\x12\x2c")).is_none());
}
