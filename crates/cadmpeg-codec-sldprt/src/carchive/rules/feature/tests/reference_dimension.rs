use super::read_object;
use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::refdimhandle;
use crate::carchive::rules::rule;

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

#[test]
fn a_reference_dimension_of_the_other_zero_run_stops() {
    let short = handle_with_dimension(None, &dimension_body(0x31, 0x17, 41));
    let (late, _) = read_object(&short, Some(19000), refdimhandle);
    assert!(matches!(late, Err(Stop::Bad(_))));
    let long = handle_with_dimension(None, &dimension_body(0x31, 0x17, 42));
    let (early, _) = read_object(&long, Some(16000), refdimhandle);
    assert!(matches!(early, Err(Stop::Bad(_))));
}

#[test]
fn a_reference_dimension_whose_first_word_is_not_two_stops() {
    let mut body = dimension_body(0x31, 0x17, 41);
    body[0] = 3;
    let bytes = handle_with_dimension(None, &body);
    let (result, _) = read_object(&bytes, Some(16000), refdimhandle);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_reference_dimension_with_a_changed_tail_stops() {
    let mut body = dimension_body(0x31, 0x17, 41);
    let last = body.len() - 1;
    body[last] = 1;
    let bytes = handle_with_dimension(None, &body);
    let (result, _) = read_object(&bytes, Some(16000), refdimhandle);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn both_reference_dimension_classes_have_rules() {
    assert!(rule("moRefDimHandle_c").is_some());
    assert!(rule("moRefDim2E_c").is_some());
}
