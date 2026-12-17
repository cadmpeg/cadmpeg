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
fn a_parameter_below_6000_writes_its_value_after_a_14_byte_scalar_header() {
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

/// A sketch dimension's parameter in a file of swVersion 6000 to 8999: [`parameter_object`] with
/// two operands, role `1` and `at_28` and `at_30` as the u16 at trailer +28 and +30, then
/// fifteen f64 when `placed`, then two point handles of six bytes (a declaration and a tag).
fn dimension_parameter(at_28: u16, at_30: u16, placed: bool) -> Vec<u8> {
    let mut bytes = parameter_object(true, 0.025);
    let trailer = bytes.len() - 32;
    bytes[trailer + 22..trailer + 24].copy_from_slice(&2_u16.to_le_bytes());
    bytes[trailer + 24..trailer + 28].copy_from_slice(&1_u32.to_le_bytes());
    bytes[trailer + 28..trailer + 30].copy_from_slice(&at_28.to_le_bytes());
    bytes[trailer + 30..trailer + 32].copy_from_slice(&at_30.to_le_bytes());
    if placed {
        put_f64s(&mut bytes, &[0.5; 15]);
    }
    bytes.extend(inline_declaration("sgPointHandle"));
    bytes.extend(2_u16.to_le_bytes());
    put_u32(&mut bytes, 0xffff_ffff);
    // The name object takes index 2 and the declaration class index 3.
    bytes.extend(0x8003_u16.to_le_bytes());
    bytes.extend(3_u16.to_le_bytes());
    put_u32(&mut bytes, 0xffff_ffff);
    bytes
}

#[test]
fn a_compound_parameter_reads_its_operand_handles_after_a_one_at_trailer_28() {
    let bytes = dimension_parameter(1, 0, false);
    let (result, end) = read_object(&bytes, Some(6000), |r| parameter(r, false));
    let value = result.expect("parameter");
    assert_eq!(end, bytes.len());
    assert_eq!(value.get("ops").as_list().map(<[V]>::len), Some(2));
    assert_eq!(value.get("placement"), &V::None);
}

#[test]
fn a_compound_parameter_reads_fifteen_values_after_a_one_at_trailer_30() {
    let bytes = dimension_parameter(0, 1, true);
    let (result, end) = read_object(&bytes, Some(6000), |r| parameter(r, false));
    let value = result.expect("parameter");
    assert_eq!(end, bytes.len());
    assert_eq!(value.get("placement").as_list().map(<[V]>::len), Some(15));
    assert_eq!(value.get("ops").as_list().map(<[V]>::len), Some(2));
}

/// A parameter below 10000 with two back-references. `at_28` and `at_30` are the u16 at trailer
/// +28 and +30. `values` f64 follow the trailer, then the two references. Below 9000 the
/// placement flag is `at_30`; from 9000 to 9999 the decoder reads `at_28`.
fn parameter_with_operands(at_28: u16, at_30: u16, values: usize) -> Vec<u8> {
    let mut bytes = parameter_object(true, 0.025);
    let trailer = bytes.len() - 32;
    bytes[trailer + 22..trailer + 24].copy_from_slice(&2_u16.to_le_bytes());
    bytes[trailer + 28..trailer + 30].copy_from_slice(&at_28.to_le_bytes());
    bytes[trailer + 30..trailer + 32].copy_from_slice(&at_30.to_le_bytes());
    for _ in 0..values {
        bytes.extend(0.5_f64.to_le_bytes());
    }
    bytes.extend(5_u16.to_le_bytes());
    bytes.extend(6_u16.to_le_bytes());
    bytes
}

#[test]
fn an_8000_parameter_reads_its_placement_flag_at_trailer_30() {
    let bytes = parameter_with_operands(1, 0, 0);
    let (result, end) = read_object(&bytes, Some(8000), |r| parameter(r, false));
    let value = result.expect("parameter");
    assert_eq!(end, bytes.len());
    assert_eq!(value.get("placement"), &V::None);
    assert_eq!(value.get("ops").as_list().map(<[_]>::len), Some(2));

    let bytes = parameter_with_operands(0, 1, 15);
    let (result, end) = read_object(&bytes, Some(8000), |r| parameter(r, false));
    let value = result.expect("parameter");
    assert_eq!(end, bytes.len());
    assert_eq!(value.get("placement").as_list().map(<[_]>::len), Some(15));
    assert_eq!(value.get("ops").as_list().map(<[_]>::len), Some(2));
}

#[test]
fn a_placement_flag_below_9000_needs_its_fifteen_values() {
    let bytes = parameter_with_operands(0, 1, 0);
    let (result, _) = read_object(&bytes, Some(8000), |r| parameter(r, false));
    assert!(result.is_err());
    let bytes = dimension_parameter(0, 1, false);
    let (result, _) = read_object(&bytes, Some(6000), |r| parameter(r, false));
    assert!(result.is_err());
}

#[test]
fn a_parameter_from_9000_reads_the_placement_flag_at_trailer_28() {
    let bytes = parameter_with_operands(1, 0, 0);
    let (result, _) = read_object(&bytes, Some(9000), |r| parameter(r, false));
    assert!(result.is_err());

    let bytes = parameter_with_operands(1, 0, 15);
    let (result, end) = read_object(&bytes, Some(9000), |r| parameter(r, false));
    let value = result.expect("parameter");
    assert_eq!(end, bytes.len());
    assert_eq!(value.get("placement").as_list().map(<[_]>::len), Some(15));
    assert_eq!(value.get("ops").as_list().map(<[_]>::len), Some(2));

    let bare = parameter_with_operands(0, 1, 0);
    let (result, end) = read_object(&bare, Some(9000), |r| parameter(r, false));
    let value = result.expect("parameter");
    assert_eq!(end, bare.len());
    assert_eq!(value.get("placement"), &V::None);
    assert_eq!(value.get("ops").as_list().map(<[_]>::len), Some(2));

    let bytes = parameter_with_operands(0, 1, 15);
    let (result, end) = read_object(&bytes, Some(9000), |r| parameter(r, false));
    let value = result.expect("parameter");
    assert_eq!(value.get("placement"), &V::None);
    assert_eq!(value.get("ops").as_list().map(<[_]>::len), Some(2));
    assert_eq!(end, bare.len());
}
