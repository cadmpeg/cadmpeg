// SPDX-License-Identifier: Apache-2.0
use super::read;

const LABELLED: &[u8] = b"\xe0\x00edge_refs\0\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\x07\x01\xe1";
const ONE: &[u8] = b"\xe3\xe3\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\x0c\x01\xe1";
const TWO: &[u8] =
    b"\xf8\x02\xf7\x44\xfb\xe2\xf7\x45\x0c\x01\xf1\xf7\x44\xe2\x80\x90\x01\xf3\xf7\x46\xe1";

#[test]
fn labelled_class_binds_positional_input_references() {
    assert_eq!(read(LABELLED, ONE), Some(vec![12]));
    assert_eq!(read(LABELLED, TWO), Some(vec![12, 144]));
    assert_eq!(read(ONE, ONE), None);
    let other = b"\xe0\x00edge_refs\0\xf8\x01\xf7\x47\xfb";
    assert_eq!(read(&[LABELLED, other].concat(), ONE), None);
}

#[test]
fn array_requires_count_unique_ids_entry_flags_and_close() {
    for body in [
        b"\xf8\x02\xf7\x44\xfb\xe2\xf7\x45\x0c\x01\xe1".as_slice(),
        b"\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\x0c\x00\xe1",
        b"\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\x0c\x01\xf8",
        b"\xf8\x00\xf7\x44\xfb\xe2\xf7\x45\xe1",
        b"\xf8\x02\xf7\x44\xfb\xe2\xf7\x45\x0c\x01\xf1\xf7\x44\xe2\x0c\x01\xf3\xf7\x46\xe1",
    ] {
        assert_eq!(read(LABELLED, body), None);
    }
    assert_eq!(read(LABELLED, &[ONE, ONE].concat()), None);
    assert_eq!(
        read(LABELLED, &[ONE, b"\xf8\x01\xf7\x44\xfb\xe2"].concat()),
        None
    );
    for end in 0..ONE.len() {
        assert_eq!(read(LABELLED, ONE.get(..end).expect("prefix")), None);
    }
}

#[test]
fn canonical_packed_identifiers_keep_the_full_edge_number() {
    let packed = b"\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\xc0\x40\x00\x01\xe1";
    assert_eq!(read(LABELLED, packed), Some(vec![16_384]));
    for id in [b"\xc0\x00\x0c".as_slice(), b"\x80\x0c", b"\xe1"] {
        let body = [
            b"\xf8\x01\xf7\x44\xfb\xe2\xf7\x45".as_slice(),
            id,
            b"\x01\xe1",
        ]
        .concat();
        assert_eq!(read(LABELLED, &body), None);
    }
}
