use super::*;
use crate::carchive::reader::Stop;
use crate::test_support::carchive::{inline_declaration, read_with};

const INSTANCE_TAIL_LEN: usize = instance_tail::FLAG + 4;

/// The end of a record that writes `sentinel` after `lead` zero bytes, and `zeros` zero bytes.
fn sentinel_end_bytes(lead: usize, sentinel: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0; lead];
    bytes.extend(sentinel.to_le_bytes());
    bytes.resize(bytes.len().checked_add(zeros).unwrap(), 0);
    bytes
}

#[test]
fn a_hole_record_ends_at_its_sentinel_and_the_zero_bytes_after_it() {
    for zeros in [0, 8, 23] {
        let mut bytes = sentinel_end_bytes(16, u32::MAX, zeros);
        let end = bytes.len();
        bytes.extend(inline_declaration("moCosmeticThread_c"));
        read_with(&bytes, Some(18000), |reader| {
            read_record_end(reader).expect("the end reads");
            assert_eq!(reader.p, end, "{zeros}");
            assert_eq!(reader.layout_assumptions, Vec::<String>::new());
        });
    }
}

#[test]
fn a_hole_record_that_ends_the_stream_ends_at_its_sentinel() {
    let bytes = sentinel_end_bytes(16, u32::MAX, 27);
    read_with(&bytes, Some(18000), |reader| {
        read_record_end(reader).expect("the end reads");
        assert_eq!(reader.p, bytes.len());
    });
}

#[test]
fn another_word_or_place_is_no_sentinel_of_a_hole_record() {
    for (lead, sentinel) in [(16, u32::MAX - 1), (15, u32::MAX), (17, u32::MAX)] {
        let mut bytes = sentinel_end_bytes(lead, sentinel, 8);
        bytes.extend(inline_declaration("moCosmeticThread_c"));
        read_with(&bytes, Some(18000), |reader| {
            assert!(
                matches!(read_record_end(reader), Err(Stop::Bad(_))),
                "{lead} {sentinel}"
            );
        });
    }
    // A byte other than zero after the sentinel is no part of the record.
    let mut bytes = sentinel_end_bytes(16, u32::MAX, 4);
    bytes.push(7);
    read_with(&bytes, Some(18000), |reader| {
        assert!(matches!(read_record_end(reader), Err(Stop::Bad(_))));
    });
}

#[test]
fn the_word_before_the_instances_of_a_hole_can_be_unset() {
    for (word, reads) in [
        (0, true),
        (2, true),
        (u32::MAX, true),
        (1, false),
        (3, false),
    ] {
        let mut bytes = word.to_le_bytes().to_vec();
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(6_u32.to_le_bytes());
        bytes.extend(0.25_f64.to_le_bytes());
        bytes.resize(bytes.len().checked_add(INSTANCE_TAIL_LEN).unwrap(), 0);
        read_with(&bytes, Some(18000), |reader| {
            let instances = read_instances(reader);
            if reads {
                let expected = V::List(vec![V::from(6_u32), V::from(0.25)]);
                assert_eq!(instances.expect("the list reads"), [expected], "{word}");
                assert_eq!(reader.p, bytes.len());
            } else {
                assert!(matches!(instances, Err(Stop::Bad(_))), "{word}");
            }
        });
    }
}

#[test]
fn a_face_reference_opens_the_face_form_after_each_end_condition_word() {
    // The reference itself is cut off: the form is entered, and its object ends the bytes.
    for (word, entered) in [(0_u32, true), (1, true), (4, true), (9, true), (10, false)] {
        let mut bytes = word.to_le_bytes().to_vec();
        bytes.extend(inline_declaration("moSingleFaceRef_w"));
        read_with(&bytes, Some(18000), |reader| {
            let form = read_face_form(reader);
            if entered {
                assert!(form.is_err(), "{word}");
                assert!(reader.p > face_lead::LEN, "{word}");
            } else {
                assert!(matches!(form, Ok(false)), "{word}");
                assert_eq!(reader.p, 0);
            }
        });
    }
}
