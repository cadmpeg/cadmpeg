// SPDX-License-Identifier: Apache-2.0

use super::{read_index, read_number, read_short};

#[test]
fn the_first_byte_states_the_width_and_the_sign() {
    for (bytes, number) in [
        (&[0x00][..], -1),
        (&[0x01], 0),
        (&[0x7f], 126),
        (&[0x80, 0x90], 144),
        (&[0x82, 0xc8], 712),
        (&[0x9f, 0xfe], -2),
        (&[0x91, 0x00], -0xf00),
        (&[0xa0, 0x10, 0x00], 0x1000),
        (&[0xbf, 0xf0, 0xff], -0xf01),
        (&[0xb0, 0x00, 0x00], -0x10_0000),
        (&[0xc1, 0x00, 0x00, 0x02], 0x0100_0002),
        (&[0xdf, 0xef, 0xff, 0xff], -0x10_0001),
        (&[0xd0, 0x00, 0x00, 0x00], -0x1000_0000),
        (&[0xe0, 0x7f, 0xff, 0xff, 0xff], 0x7fff_ffff),
        (&[0xff, 0x80, 0x00, 0x00, 0x00], -0x8000_0000),
    ] {
        let mut at = 0;
        assert_eq!(read_number(bytes, &mut at), Some(number), "{bytes:02x?}");
        assert_eq!(at, bytes.len());
        let mut at = 0;
        assert_eq!(read_number(&bytes[..bytes.len() - 1], &mut at), None);
    }
    for first in [0x90, 0xe1, 0xf0, 0xfe] {
        assert_eq!(read_number(&[first, 1, 1, 1, 1], &mut 0), None);
    }
    assert_eq!(read_index(&[0x80, 0x90], &mut 0), Some(144));
    assert_eq!(read_index(&[0xdf, 0xff, 0xff, 0xff], &mut 0), None);
}

#[test]
fn a_short_from_4096_on_has_two_bytes_behind_the_first() {
    for (bytes, number) in [
        (&[0x00][..], -1),
        (&[0x13], 18),
        (&[0x8f, 0xff], 0xfff),
        (&[0xc0, 0x10, 0x00], 0x1000),
        (&[0xc0, 0x20, 0x03], 0x2003),
    ] {
        let mut at = 0;
        assert_eq!(read_short(bytes, &mut at), Some(number), "{bytes:02x?}");
        assert_eq!(at, bytes.len());
    }
    for first in [0x90, 0xa0, 0xc1, 0xe0, 0xff] {
        assert_eq!(read_short(&[first, 1, 1, 1, 1], &mut 0), None);
    }
}
