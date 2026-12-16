use super::super::{named, parameter};
use super::*;

#[test]
fn an_11000_header_without_a_string_and_a_60_byte_tail_reads_the_next_object() {
    let mut bytes = feature_bytes(9000);
    let expected = bytes.len();
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(11000), |reader| {
        let value = feature(reader, "moDocsFolder_c")?;
        assert!(!reader.layout_assumptions.is_empty());
        Ok(value)
    });
    assert!(result.is_ok());
    assert_eq!(end, expected);
}

#[test]
fn block_tail_lengths_follow_the_next_object_across_version_preferences() {
    for version in [9000, 10000, 11000] {
        for length in [60, 64, 68] {
            let mut bytes = feature_bytes(9000);
            bytes.extend_from_slice(&[0; 8][..length - 60]);
            let expected = bytes.len();
            bytes.extend(next_object());
            let (result, end) = read_object(&bytes, Some(version), |reader| {
                feature(reader, "moDocsFolder_c")
            });
            assert!(result.is_ok(), "{version} {length}");
            assert_eq!(end, expected, "{version} {length}");
        }
    }
}

/// A parameter object after its class tag: the name object (an object of `moNodeName_c`, class index 1) named `A`,
/// the named-object header (with its u32 at +12 when `word`), u16 `0`, the f64 `value`, a zero byte, a null tolerance
/// pointer and a 32-byte trailer with identifier `7` and no operand.
fn parameter_object(word: bool, value: f64) -> Vec<u8> {
    let mut bytes = vec![0x01, 0x80, 0xff, 0xfe, 0xff, 0x01, b'A', 0x00];
    bytes.extend([0, 0, 0, 0, 0, 0, 0, 0x40, 0xff, 0xff, 0xff, 0xff]);
    if word {
        bytes.extend([0; 4]);
    }
    bytes.extend([0, 0]);
    bytes.extend(value.to_le_bytes());
    bytes.extend([0; 3]);
    let mut trailer = [0_u8; 32];
    trailer[..4].copy_from_slice(&7_u32.to_le_bytes());
    bytes.extend(trailer);
    bytes
}

#[test]
fn a_named_object_header_below_6000_ends_at_12() {
    let bytes = parameter_object(true, 0.025);
    let name_end = 8;
    for (version, end) in [
        (4700, name_end + 12),
        (5000, name_end + 12),
        (6000, name_end + 16),
    ] {
        let (result, at) = read_object(&bytes, Some(version), named);
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
    }
}

#[test]
fn a_parameter_below_6000_writes_its_value_after_the_compact_scalar_header() {
    for (version, word) in [(4700, false), (5000, false), (6000, true), (7000, true)] {
        let bytes = parameter_object(word, 0.025);
        let (result, end) = read_object(&bytes, Some(version), |r| parameter(r, false));
        let value = result.expect("parameter");
        assert_eq!(value.get("value").as_f64(), Some(0.025), "{version}");
        assert_eq!(end, bytes.len(), "{version}");
    }
    let (result, _) = read_object(&parameter_object(false, 0.025), Some(6000), |r| {
        parameter(r, false)
    });
    assert!(result.is_err());
}
