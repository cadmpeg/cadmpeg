use super::super::{end_point_handle_len, M12345};
use super::with_known_reader;

/// The class tag of `moNodeName_c` in the test class map: an object that follows a handle block.
const OBJECT: [u8; 2] = 0x8004_u16.to_le_bytes();

/// The length of the block before its optional i32 `-1`.
const BLOCK_LEN: usize = 58;

/// The versions whose files write the block.
const VERSIONS: [u32; 3] = [14000, 16000, 19000];

/// A handle block with `identifier` and `version`, the optional i32 `-1`, 16 zero bytes, `last` and `after`.
fn handle(identifier: u32, version: u32, minus_one: bool, last: f64, after: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(identifier.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(M12345);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(version.to_le_bytes());
    bytes.extend([0; 12]);
    assert_eq!(bytes.len(), BLOCK_LEN);
    if minus_one {
        bytes.extend((-1_i32).to_le_bytes());
    }
    bytes.extend([0; 16]);
    bytes.extend(last.to_le_bytes());
    bytes.extend(after);
    bytes
}

/// The length that `end_point_handle_len` reads at the start of `bytes`.
fn block_len(bytes: &[u8]) -> Option<usize> {
    with_known_reader(bytes, |r| end_point_handle_len(r, 0)).expect("a position inside the bytes")
}

#[test]
fn a_handle_block_before_an_object_reads_with_and_without_its_i32_minus_one() {
    for version in VERSIONS {
        for (identifier, last) in [(41, 0.37), (1209, 2.5), (7, -8.0)] {
            for minus_one in [false, true] {
                let bytes = handle(identifier, version, minus_one, last, &OBJECT);
                let expected = bytes.len() - OBJECT.len();
                assert_eq!(block_len(&bytes), Some(expected));
                assert_eq!(expected, BLOCK_LEN + 24 + 4 * usize::from(minus_one));
            }
        }
    }
}

#[test]
fn a_handle_block_with_one_changed_field_is_refused() {
    for minus_one in [false, true] {
        let good = handle(41, 16000, minus_one, 0.37, &OBJECT);
        assert!(block_len(&good).is_some());
        // The lead u16, the u32 `1`, the u32 `0`, a byte of each zero run, a sentinel, the u32 `0` and the
        // first byte of the zero bytes before the last f64.
        let tail_zero = BLOCK_LEN + 4 * usize::from(minus_one);
        for at in [
            0,
            1,
            2,
            6,
            14,
            25,
            26,
            34,
            38,
            46,
            57,
            tail_zero,
            tail_zero + 15,
        ] {
            let mut bytes = good.clone();
            bytes[at] ^= 0x01;
            assert_eq!(block_len(&bytes), None, "{minus_one} {at}");
        }
    }
}

#[test]
fn a_handle_block_needs_a_version_word_and_an_object_behind_it() {
    for word in [0_u32, 4399, 16001, 40100] {
        let bytes = handle(41, word, false, 0.37, &OBJECT);
        assert_eq!(block_len(&bytes), None, "{word}");
    }
    let no_object = handle(41, 16000, true, 0.37, &[0, 0]);
    assert_eq!(block_len(&no_object), None);
    let at_end = handle(41, 16000, true, 0.37, &[]);
    assert_eq!(block_len(&at_end), None);
    let cut = handle(41, 16000, false, 0.37, &OBJECT);
    assert_eq!(block_len(&cut[..BLOCK_LEN + 10]), None);
}

#[test]
fn the_i32_minus_one_stands_only_in_the_four_bytes_after_the_block() {
    let mut bytes = handle(41, 16000, false, 0.37, &OBJECT);
    bytes[BLOCK_LEN..BLOCK_LEN + 4].copy_from_slice(&1_i32.to_le_bytes());
    assert_eq!(block_len(&bytes), None);
    let mut minus_two = handle(41, 16000, true, 0.37, &OBJECT);
    minus_two[BLOCK_LEN..BLOCK_LEN + 4].copy_from_slice(&(-2_i32).to_le_bytes());
    assert_eq!(block_len(&minus_two), None);
}
