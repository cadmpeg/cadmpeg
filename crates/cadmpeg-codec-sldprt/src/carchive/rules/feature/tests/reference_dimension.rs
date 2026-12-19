use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::dimension::refdimhandle;
use crate::carchive::rules::rule;
use crate::test_support::carchive::read_object;

/// A new-class declaration of `name`, whose object follows.
fn declaration(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The prefix of a dimension handle in a file of `version` from 13000: 42 bytes, sixteen `ff` bytes, 20 bytes, the
/// optional version word, 14 bytes, a zero byte, i32 `-1` and six zero bytes.
fn handle_prefix(with_version: Option<u32>) -> Vec<u8> {
    let mut bytes = vec![0x05; 42];
    bytes.extend([0xff; 16]);
    bytes.extend([0; 20]);
    if let Some(version) = with_version {
        bytes.extend(version.to_le_bytes());
    }
    bytes.extend([0; 14]);
    bytes.extend([0x00, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend([0; 6]);
    bytes
}

/// The body of a `moRefDim2E_c` object with `zeros` zero bytes before its first f64 `1`.
fn dimension_body(first: u32, second: u32, zeros: usize) -> Vec<u8> {
    let one = 1.0_f64.to_le_bytes();
    let mut bytes = Vec::new();
    for word in [2_u32, first, second] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(vec![0; zeros]);
    bytes.extend(one);
    bytes.extend([0, 1]);
    bytes.extend(one);
    bytes.extend([0; 17]);
    bytes.push(1);
    bytes.extend([0; 9]);
    bytes
}

/// A handle, the declaration of its dimension and the dimension's body.
fn handle_with_dimension(with_version: Option<u32>, body: &[u8]) -> Vec<u8> {
    let mut bytes = handle_prefix(with_version);
    bytes.extend(declaration("moRefDim2E_c"));
    bytes.extend_from_slice(body);
    bytes
}

#[test]
fn a_reference_dimension_handle_reads_its_dimension_with_41_zero_bytes_below_19000() {
    for version in [13000, 14000, 16000] {
        let bytes = handle_with_dimension(None, &dimension_body(0x31, 0x17, 41));
        let (result, end) = read_object(&bytes, Some(version), refdimhandle);
        assert!(result.is_ok(), "{version}: {result:?}");
        assert_eq!(end, bytes.len(), "{version}");
    }
}

#[test]
fn a_reference_dimension_handle_reads_its_dimension_with_42_zero_bytes_from_19000() {
    let bytes = handle_with_dimension(Some(19000), &dimension_body(0x29, 0x13, 42));
    let (result, end) = read_object(&bytes, Some(19000), refdimhandle);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

/// The handle reads the dimension at `bytes` to its end in a file of `version`.
fn reads_to_the_end(bytes: &[u8], version: u32) {
    let (result, end) = read_object(bytes, Some(version), refdimhandle);
    assert!(result.is_ok(), "{version}: {result:?}");
    assert_eq!(end, bytes.len(), "{version}");
}

#[test]
fn the_shorter_zero_run_reads_from_19000_and_the_longer_one_does_not_read_before_19000() {
    reads_to_the_end(
        &handle_with_dimension(None, &dimension_body(0x31, 0x17, 41)),
        19000,
    );
    let long = handle_with_dimension(None, &dimension_body(0x31, 0x17, 42));
    let (_, end) = read_object(&long, Some(16000), refdimhandle);
    assert!(end < long.len());
}

#[test]
fn a_reference_dimension_reads_a_first_word_that_is_not_two() {
    let mut body = dimension_body(0x31, 0x17, 41);
    body[0] = 3;
    reads_to_the_end(&handle_with_dimension(None, &body), 16000);
}

#[test]
fn a_reference_dimension_keeps_a_changed_tail_in_its_body() {
    let mut body = dimension_body(0x31, 0x17, 41);
    let last = body.len() - 1;
    body[last] = 1;
    reads_to_the_end(&handle_with_dimension(None, &body), 16000);
}

#[test]
fn both_reference_dimension_classes_have_rules() {
    assert!(rule("moRefDimHandle_c").is_some());
    assert!(rule("moRefDim2E_c").is_some());
}

fn framed_dimension(version: u32, flag: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [2_u32, 0x39, 0x21] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 16]);
    if version >= 19000 {
        bytes.push(0);
    }
    bytes.push(flag);
    for value in [
        0.0_f64, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0, 1]);
    for value in [0.0_f64, 1.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 1]);
    bytes.extend([0; 9]);
    bytes
}

#[test]
fn a_reference_dimension_retains_its_full_frame_and_direction() {
    use crate::carchive::rules::feature::dimension::refdim2e;

    for version in [14000, 16000, 19000] {
        let bytes = framed_dimension(version, 1);
        let (result, end) = read_object(&bytes, Some(version), refdim2e);
        let value = result.expect("full frame");
        assert_eq!(end, bytes.len());
        assert_eq!(value.get("a").as_int(), Some(0x39));
        assert_eq!(value.get("b").as_int(), Some(0x21));
        assert_eq!(value.get("frame_flag").as_int(), Some(1));
        let expected = [
            0.0_f64, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
        ]
        .map(crate::carchive::reader::V::from);
        assert_eq!(value.get("frame").as_list().expect("frame"), expected);
        assert_eq!(
            value.get("direction").as_list().expect("direction"),
            [0.0_f64, 1.0, 0.0].map(crate::carchive::reader::V::from)
        );
    }
}

#[test]
fn an_unknown_reference_dimension_frame_flag_stops() {
    use crate::carchive::rules::feature::dimension::refdim2e;

    let bytes = framed_dimension(16000, 2);
    let (result, _) = read_object(&bytes, Some(16000), refdim2e);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_truncated_reference_dimension_frame_stops() {
    use crate::carchive::rules::feature::dimension::refdim2e;

    let bytes = framed_dimension(19000, 1);
    let (result, _) = read_object(&bytes[..80], Some(19000), refdim2e);
    assert!(matches!(result, Err(Stop::End(_))));
}

#[test]
fn a_reference_dimension_handle_can_open_a_one_entity_dimension() {
    let mut bytes = handle_prefix(None);
    bytes.extend(declaration("moRefDim1E_c"));
    bytes.extend(dimension_body(0x1167, 0x2cd, 41));
    let (result, end) = read_object(&bytes, Some(16000), refdimhandle);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

/// A reference dimension body read by the general rule: u32 `2`, two words, seventeen zero
/// bytes, frame flag `1`, twelve f64, scale `1`, bytes `0`, `1`, a direction, then `tail`.
fn general_body(tail: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [2_u32, 0x1d5, 0x90] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 17]);
    bytes.push(1);
    for value in [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 1]);
    for value in [0.0_f64, 1.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend_from_slice(tail);
    bytes
}

#[test]
fn a_reference_dimension_can_write_a_second_direction() {
    let mut tail = vec![1];
    for value in [0.0_f64, 0.0, -1.0] {
        tail.extend(value.to_le_bytes());
    }
    tail.push(1);
    tail.extend([0; 9]);
    let mut bytes = general_body(&tail);
    let end = bytes.len();
    bytes.extend(declaration("moCompFace_c"));
    let (result, at) = read_object(&bytes, Some(18000), crate::carchive::rules::refdim::refdim);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(at, end);
}

#[test]
fn a_reference_dimension_without_a_second_direction_keeps_its_eleven_bytes() {
    let mut tail = vec![0, 1];
    tail.extend([0; 9]);
    let mut bytes = general_body(&tail);
    let end = bytes.len();
    bytes.extend(declaration("moCompFace_c"));
    let (result, at) = read_object(&bytes, Some(18000), crate::carchive::rules::refdim::refdim);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(at, end);
}
