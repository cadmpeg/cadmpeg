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
