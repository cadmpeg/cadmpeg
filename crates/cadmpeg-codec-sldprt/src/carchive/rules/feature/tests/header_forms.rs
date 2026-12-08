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
fn a_cabinet_before_10000_reads_a_link_directly_after_two_f64() {
    let mut fields = cabinet_scalars();
    fields.extend(634_u16.to_le_bytes());
    let mut bytes = detail_cabinet(9000, &fields);
    let expected = bytes.len();
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(9000), |reader| {
        let value = detailcabinet(reader)?;
        assert_eq!(reader.cabinet_tails[0].word, 634);
        assert_eq!(reader.cabinet_tails[0].values, [0.0, 1.0]);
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
