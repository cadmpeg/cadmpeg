// SPDX-License-Identifier: Apache-2.0

use std::io::{self, Cursor, Read, Seek, SeekFrom};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View, WholeInput};
use cadmpeg_ir::codec::{Codec, Confidence};

use crate::test_support::test_cards::{card, CARD_COLUMNS};
use crate::test_support::test_curves_and_surfaces::point_file;
use crate::IgesCodec;

#[derive(Debug)]
struct ShortReader {
    inner: Cursor<Vec<u8>>,
    maximum_read: usize,
}

impl Read for ShortReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = buffer.len().min(self.maximum_read);
        self.inner.read(&mut buffer[..length])
    }
}

impl Seek for ShortReader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

#[test]
fn fixed_ascii_detection_requires_two_consistent_cards() {
    let mut valid = card(b"generated fixture", b'S', 1);
    valid.extend(card(b"", b'G', 1));
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&IgesCodec, &valid),
        Confidence::High
    );

    assert_eq!(
        cadmpeg_test_support::detection::confidence(&IgesCodec, &valid[..81]),
        Confidence::No
    );

    let mut arbitrary = vec![b'x'; 72];
    arbitrary.extend_from_slice(b"S      1\nsecond line\n");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&IgesCodec, &arbitrary),
        Confidence::No
    );
}

#[test]
fn whole_input_detection_admits_one_start_card() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let confidence_of = |bytes: &[u8]| {
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
        let input = WholeInput::of_source(View::over_retained(bytes), &mut Cursor::new(bytes))
            .unwrap()
            .unwrap();
        IgesCodec.detect_whole(&ctx, input).unwrap()
    };

    let start = card(b"generated fixture", b'S', 1);
    assert_eq!(confidence_of(&start), Confidence::Medium);
    assert_eq!(confidence_of(&start[..CARD_COLUMNS]), Confidence::Medium);
    assert_eq!(
        confidence_of(&card(b"generated fixture", b'G', 1)),
        Confidence::No
    );

    let mut two_cards = card(b"generated fixture", b'S', 1);
    two_cards.extend(card(b"", b'G', 1));
    assert_eq!(confidence_of(&two_cards), Confidence::High);
}

#[test]
fn fixed_ascii_detection_allows_eight_bit_data_fields() {
    let mut valid = card(b"generated fixture", b'S', 1);
    valid.extend(card(&[0x80, 0xff], b'G', 1));

    assert_eq!(
        cadmpeg_test_support::detection::confidence(&IgesCodec, &valid),
        Confidence::High
    );
}

#[test]
fn representation_classification_fills_its_prefix_across_short_reads() {
    let bytes = point_file();
    let mut reader = ShortReader {
        inner: Cursor::new(bytes),
        maximum_read: 7,
    };

    assert_eq!(
        crate::representation::classify(&mut reader).unwrap(),
        Some(crate::representation::Representation::FixedAscii)
    );
    assert_eq!(reader.stream_position().unwrap(), 0);
}

#[test]
fn representation_detection_rejects_malformed_flag_constants() {
    let mut compressed = vec![b' '; 80];
    compressed[72] = b'C';
    compressed[4] = b'\n';
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&IgesCodec, &compressed),
        Confidence::No
    );

    let mut binary = vec![0_u8; 80];
    binary[0] = b'B';
    binary[1..5].copy_from_slice(&75_u32.to_be_bytes());
    for (offset, identifier) in [
        (11, b'B'),
        (16, b'S'),
        (21, b'G'),
        (26, b'D'),
        (31, b'P'),
        (36, b'T'),
    ] {
        binary[offset] = identifier;
    }
    binary[72] = b'B';
    binary[73..79].fill(b' ');
    binary[79] = b'1';

    for offset in [11, 16, 21, 26, 31, 36, 72, 79] {
        let mut malformed = binary.clone();
        malformed[offset] ^= 1;
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&IgesCodec, &malformed),
            Confidence::No,
            "offset {offset}"
        );
    }

    let mut little_endian_count = binary.clone();
    little_endian_count[1..5].copy_from_slice(&75_u32.to_le_bytes());
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&IgesCodec, &little_endian_count),
        Confidence::No
    );

    let mut malformed_tail = binary;
    malformed_tail[75] = b'X';
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&IgesCodec, &malformed_tail),
        Confidence::No
    );
}

#[test]
fn truncated_binary_and_compressed_prefixes_are_rejected_without_panicking() {
    let mut binary = [b' '; 81];
    binary[0] = b'B';
    binary[1..5].copy_from_slice(&75_u32.to_be_bytes());
    binary[15] = b'B';
    binary[16] = b'S';
    binary[21] = b'G';
    binary[26] = b'D';
    binary[31] = b'P';
    binary[36] = b'T';
    binary[72] = b'B';
    binary[79] = b'1';
    binary[80] = b'\n';
    for end in 0..binary.len() {
        assert_eq!(super::classify_prefix(&binary[..end]), None);
    }

    let mut compressed = [b' '; 80];
    compressed[72] = b'C';
    for end in 0..compressed.len() {
        assert_eq!(super::classify_prefix(&compressed[..end]), None);
    }
}
