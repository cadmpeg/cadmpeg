// SPDX-License-Identifier: Apache-2.0

use super::{Description, PartHeader};
use crate::layout::part_header_record as record;

fn header(words: &[(usize, u16)], text: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; record::LEN];
    let words = [(record::WORD_COUNT, record::WORD_COUNT_VALUE)]
        .iter()
        .chain(words);
    for (at, value) in words {
        bytes[*at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    bytes[record::DESCRIPTION..][..text.len()].copy_from_slice(text);
    bytes
}

fn described(length: u16, text: &[u8]) -> Description {
    let bytes = header(&[(record::DESCRIPTION_LENGTH, length)], text);
    PartHeader::read(&bytes).unwrap().description
}

#[test]
fn the_record_states_the_marks_and_the_status() {
    for (marks, member, holds) in [
        (0x0006, false, false),
        (0x0086, false, true),
        (0x0106, true, false),
    ] {
        let bytes = header(&[(record::MARKS, marks), (record::STATUS, 2)], b"");
        let read = PartHeader::read(&bytes).unwrap();
        assert_eq!(
            (read.made_from_family(), read.holds_family()),
            (member, holds)
        );
        assert_eq!((read.status, read.description), (2, Description::None));
    }
}

#[test]
fn the_length_bounds_the_description() {
    assert_eq!(
        described(4, b"Lid of it"),
        Description::Ascii("Lid ".into())
    );
    assert_eq!(described(0, b"left"), Description::None);
    let full = [b'x'; 132];
    assert_eq!(described(132, &full), Description::Ascii("x".repeat(132)));
    assert_eq!(described(133, &full), Description::Unread);
    assert_eq!(described(u16::MAX, &full), Description::Unread);
    assert_eq!(described(3, b"a\0b"), Description::Unread);
    // A letter behind ASCII, and a byte that Windows-1252 does not assign.
    assert_eq!(
        described(2, b"\xc4l"),
        Description::Windows1252("\u{c4}l".into())
    );
    assert_eq!(described(1, &[0x81]), Description::Unread);
}

#[test]
fn a_record_of_another_length_has_no_reading() {
    let bytes = header(&[], b"");
    assert!(PartHeader::read(&bytes[..record::LEN - 1]).is_none());
    assert!(PartHeader::read(&[]).is_none());
    let mut other = bytes;
    other[0] ^= 1;
    let read = PartHeader::read(&other).unwrap();
    assert_eq!(
        (read.marks, read.status, read.description),
        (0, 0, Description::Unread)
    );
    assert!(PartHeader::read(&[0; record::LEN]).is_none());
}
