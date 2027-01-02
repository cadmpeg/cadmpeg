use super::super::FILLET_END;
use super::*;
use crate::carchive::reader::Stop;
use crate::test_support::carchive::{inline_declaration, read_with_classes};
use std::collections::HashMap;

/// The class tag of a `suObList` and its count `0`.
const EMPTY_LIST: [u8; 4] = [0x01, 0x80, 0, 0];

fn read<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let classes = HashMap::from([(1, "suObList".into())]);
    read_with_classes(bytes, classes, 2, Some(19000), read)
}

fn lead_bytes(flag: u8, word: u8) -> [u8; 7] {
    [0, flag, word, 0, 0, 0, 0]
}

/// Two empty lists, `gap` zero bytes, the head of the end block and a third empty list.
fn end_bytes(gap: usize) -> Vec<u8> {
    [
        &EMPTY_LIST[..],
        &EMPTY_LIST,
        &vec![0; gap],
        &FILLET_END[..FILLET_END_HEAD],
        &[0, 0, 0, 0, 0],
        &EMPTY_LIST,
    ]
    .concat()
}

#[test]
fn the_flag_and_the_word_before_the_lists_of_a_variable_fillet_are_each_zero_or_one() {
    for (flag, word) in [(0, 1), (1, 1), (1, 0), (0, 0)] {
        let bytes = [&lead_bytes(flag, word)[..], &end_bytes(4)].concat();
        read(&bytes, |r| {
            assert_eq!(lists_at(r), Ok(true), "{flag} {word}");
            r.skip(LEAD_LEN);
            assert_eq!(read_end(r), Ok(()));
            assert_eq!(r.p, bytes.len());
        });
    }
    for (flag, word) in [(2, 1), (0, 2)] {
        let bytes = [&lead_bytes(flag, word)[..], &end_bytes(4)].concat();
        read(&bytes, |r| {
            assert_eq!(lists_at(r), Ok(false), "{flag} {word}");
        });
    }
}

#[test]
fn zero_bytes_before_empty_lists_without_the_end_block_are_no_variable_fillet() {
    let face_fillet = [
        &lead_bytes(0, 0)[..],
        &EMPTY_LIST,
        &EMPTY_LIST,
        &[0xff; 8],
        &[0; 8],
        &FILLET_END,
    ]
    .concat();
    read(&face_fillet, |r| assert_eq!(lists_at(r), Ok(false)));
}

#[test]
fn a_variable_fillet_ends_before_the_next_object_or_at_the_end_of_the_stream() {
    for zeros in [0, 5, 6] {
        let mut bytes = end_bytes(4);
        bytes.resize(bytes.len().checked_add(zeros).unwrap(), 0);
        let end = bytes.len();
        read(&bytes, |r| {
            assert_eq!(read_end(r), Ok(()));
            assert_eq!(r.p, end, "{zeros}");
        });
        bytes.extend(inline_declaration("moFavoriteFolder_c"));
        read(&bytes, |r| {
            assert_eq!(read_end(r), Ok(()));
            assert_eq!(r.p, end, "{zeros}");
        });
    }
    let mut other = end_bytes(4);
    other.extend([0, 0, 7]);
    read(&other, |r| {
        assert!(matches!(read_end(r), Err(Stop::Bad(_))));
    });
    // The lists alone, without the head of the end block, are no end.
    let lists = [&EMPTY_LIST[..], &EMPTY_LIST, &[0; 6]].concat();
    read(&lists, |r| {
        assert!(matches!(read_end(r), Err(Stop::Bad(_))));
    });
}
