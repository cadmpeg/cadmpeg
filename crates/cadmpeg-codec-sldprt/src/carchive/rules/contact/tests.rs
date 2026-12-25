//! Byte-level tests of the contact rules.

use crate::test_support::carchive::read_with;

use crate::test_support::carchive::{put_f64s, put_u32};

#[test]
fn a_face_selection_with_three_runs_can_hold_a_minus_one_before_its_box() {
    let mut bytes = vec![0; 10];
    put_u32(&mut bytes, 0x65);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, u32::MAX);
    put_u32(&mut bytes, 0);
    for _ in 0..3 {
        put_u32(&mut bytes, 0xffff_cfc7);
    }
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 16000);
    bytes.extend_from_slice(&[0; 12]);
    put_u32(&mut bytes, u32::MAX);
    put_f64s(&mut bytes, &[-1.0, 1.0, 1.0, -1.0]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x11d8);
    put_u32(&mut bytes, 0x31);
    read_with(&bytes, None, |reader| {
        let tail = super::face_selection_tail(reader).expect("selection tail");
        assert_eq!(
            tail.get("id"),
            &super::super::super::reader::V::from(0x65_u32)
        );
        assert_eq!(reader.p, bytes.len());
    });
}

#[test]
fn a_curve_contact_value_block_ends_at_the_next_object() {
    let mut bytes = vec![0; 20];
    put_f64s(&mut bytes, &[1.0]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, u32::MAX);
    put_u32(&mut bytes, 2);
    put_f64s(&mut bytes, &[-1.0]);
    let end = bytes.len();
    bytes.extend_from_slice(&crate::test_support::carchive::inline_declaration("moX_c"));
    read_with(&bytes, None, |reader| {
        assert_eq!(super::curve_contact_block(reader), Some((20, end)));
    });
}

#[test]
fn a_long_face_selection_tail_is_found_by_its_zero_bytes_and_minus_12345_run() {
    let tail = |zeros: usize| {
        let mut bytes = vec![0; zeros];
        put_u32(&mut bytes, 0x65);
        put_u32(&mut bytes, 0);
        put_u32(&mut bytes, u32::MAX);
        put_u32(&mut bytes, 0);
        for _ in 0..3 {
            put_u32(&mut bytes, 0xffff_cfc7);
        }
        bytes.extend_from_slice(&[0; 24]);
        bytes
    };
    let follows =
        |bytes: &[u8]| read_with(bytes, None, |reader| super::selection_tail_follows(reader));
    assert!(follows(&tail(10)));
    assert!(!follows(&tail(8)));
    assert!(!follows(&[0; 64]));
}

/// The closing u32 of a contact is its condition, also where the values of the feature follow it.
#[test]
fn a_curve_contact_keeps_the_condition_that_ends_it() {
    let contact = |condition: u32, closing: bool| {
        let mut bytes = crate::test_support::carchive::inline_declaration("moCurveContactData_c");
        let start = bytes.len();
        // A null curve reference.
        bytes.extend_from_slice(&[0, 0]);
        if closing {
            bytes.extend_from_slice(&[0; 8]);
        } else {
            bytes.push(0);
            bytes.extend_from_slice(&[0xff; 8]);
            bytes.extend_from_slice(&[0; 8]);
        }
        put_u32(&mut bytes, condition);
        if closing {
            bytes.extend_from_slice(&[0; 14]);
            put_f64s(&mut bytes, &[1.0]);
            bytes.extend_from_slice(&[0; 4]);
        }
        bytes.extend_from_slice(&crate::test_support::carchive::inline_declaration("moX_c"));
        read_with(&bytes, None, |reader| {
            reader.p = start;
            super::curvecontactdata(reader).expect("the contact reads");
            let [walked] = &reader.curve_contacts[..] else {
                panic!("one contact")
            };
            assert_eq!(walked.curve, None);
            walked.condition
        })
    };
    assert_eq!(contact(0x12, false), Some(0x12));
    assert_eq!(contact(2, true), Some(2));
}

/// The condition is unread where the bytes before the f64 `1` of the values are not zero, or are
/// too few to hold it. The contact stays.
#[test]
fn a_curve_contact_without_its_closing_word_has_no_condition() {
    let contact = |own: &[u8]| {
        let mut bytes = vec![0; 20];
        let start = bytes.len();
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(own);
        put_f64s(&mut bytes, &[1.0]);
        bytes.extend_from_slice(&crate::test_support::carchive::inline_declaration("moX_c"));
        read_with(&bytes, None, |reader| {
            reader.p = start;
            super::curvecontactdata(reader).expect("the contact reads");
            let [walked] = &reader.curve_contacts[..] else {
                panic!("one contact")
            };
            walked.condition
        })
    };
    let mut own = [0; 20];
    own[2] = 1;
    assert_eq!(contact(&own), Some(1));
    own[8] = 7;
    assert_eq!(contact(&own), None);
    assert_eq!(contact(&[2, 0, 0, 0]), None);
}
