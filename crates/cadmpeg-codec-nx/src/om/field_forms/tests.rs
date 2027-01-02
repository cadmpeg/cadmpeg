// SPDX-License-Identifier: Apache-2.0

use super::{read_link, read_list, read_string, FieldString, Link};

#[test]
fn a_link_names_an_object_or_a_row() {
    for (bytes, link) in [
        (&[0xff][..], Link::Null),
        (&[0x42], Link::Record(12)),
        (&[0x81, 0x02], Link::Record(0x102)),
        (&[0xf0, 0x05], Link::Row),
        (&[0xf1, 0x01, 0x05], Link::Row),
    ] {
        let mut at = 0;
        assert_eq!(read_link(bytes, &mut at, 10), Some(link), "{bytes:02x?}");
        assert_eq!(at, bytes.len());
        assert_eq!(read_link(&bytes[..bytes.len() - 1], &mut 0, 10), None);
    }
}

#[test]
fn a_list_states_its_length() {
    for (bytes, length) in [
        (&[0x00][..], 0),
        (&[0x01, 0x03], 2),
        (&[0x01, 0x81, 0x00], 0x100),
    ] {
        let mut at = 0;
        assert_eq!(read_list(bytes, &mut at), Some(length), "{bytes:02x?}");
        assert_eq!(at, bytes.len());
    }
    assert_eq!(read_list(&[0x01], &mut 0), None);
    assert_eq!(read_list(&[0x02, 0x03], &mut 0), None);
}

#[test]
fn a_string_is_empty_or_its_own_or_one_of_the_class() {
    let long = [&[0x03, 0x80, 0xc9][..], &[b'x'; 200], &[0]].concat();
    for (bytes, string) in [
        (&[0x00][..], FieldString::Empty),
        (&[0x03, 0x04, b'T', b'o', 0], FieldString::Own(b"To")),
        (&long, FieldString::Own(&[b'x'; 200])),
        (&[0x05, 0x02], FieldString::Listed),
        (&[0x05, 0x80, 0x90], FieldString::Listed),
    ] {
        let mut at = 0;
        assert_eq!(read_string(bytes, &mut at), Some(string), "{bytes:02x?}");
        assert_eq!(at, bytes.len());
    }
    for bytes in [
        // No closing zero, no byte at all, too short, and an unknown form.
        &[0x03, 0x04, b'T', b'o', b'p'][..],
        &[0x03, 0x01],
        &[0x03, 0x04, b'T'],
        &[0x04, 0x02],
    ] {
        assert_eq!(read_string(bytes, &mut 0), None, "{bytes:02x?}");
    }
}
