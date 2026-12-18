use super::{feature_bytes, next_object};
use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::detailcabinet;
use crate::test_support::carchive::read_object;

/// A detail cabinet before its own fields: `fields` is the bytes after the
/// block, `version` the file's.
fn detail_cabinet(version: u32, fields: &[u8]) -> Vec<u8> {
    let mut bytes = feature_bytes(version);
    bytes.extend(fields);
    bytes
}

/// The cabinet's u16 `0` and its two f64.
fn cabinet_scalars() -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend(0.0_f64.to_le_bytes());
    bytes.extend(1.0_f64.to_le_bytes());
    bytes
}

#[test]
fn a_detail_cabinet_before_10000_ends_in_two_zero_bytes_a_link_word_and_the_next_object() {
    for word in [0x0098_u16, 0x07f8, 0x7fff] {
        let mut fields = cabinet_scalars();
        fields.extend([0, 0]);
        fields.extend(word.to_le_bytes());
        let cabinet_end = detail_cabinet(9000, &fields).len();
        let mut bytes = detail_cabinet(9000, &fields);
        bytes.extend(next_object());
        let (result, end) = read_object(&bytes, Some(9000), detailcabinet);
        assert!(result.is_ok(), "{word:#x}");
        assert_eq!(end, cabinet_end, "{word:#x}");
    }
}

#[test]
fn a_detail_cabinet_before_10000_with_a_zero_or_class_word_stops() {
    for word in [0_u16, 0x8005] {
        let mut fields = cabinet_scalars();
        fields.extend([0, 0]);
        fields.extend(word.to_le_bytes());
        let mut bytes = detail_cabinet(9000, &fields);
        bytes.extend(next_object());
        let (result, _) = read_object(&bytes, Some(9000), detailcabinet);
        assert!(matches!(result, Err(Stop::Bad(_))), "{word:#x}");
    }
}

#[test]
fn a_detail_cabinet_before_10000_with_a_word_and_no_next_object_stops() {
    let mut fields = cabinet_scalars();
    fields.extend([0, 0, 0x98, 0]);
    let mut bytes = detail_cabinet(9000, &fields);
    bytes.extend([0x01, 0x00, 0x01, 0x00]);
    let (result, _) = read_object(&bytes, Some(9000), detailcabinet);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_detail_cabinet_from_10000_ends_in_two_zero_bytes_and_the_next_object() {
    let mut fields = cabinet_scalars();
    fields.extend([0, 0]);
    let cabinet_end = detail_cabinet(10000, &fields).len();
    let mut bytes = detail_cabinet(10000, &fields);
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(10000), detailcabinet);
    assert!(result.is_ok());
    assert_eq!(end, cabinet_end);
}

#[test]
fn a_detail_cabinet_from_11000_reads_a_link_word() {
    let mut fields = cabinet_scalars();
    fields.extend([0, 0, 0x98, 0]);
    let mut bytes = detail_cabinet(11000, &fields);
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(11000), detailcabinet);
    assert!(result.is_ok());
    assert_eq!(end, bytes.len() - next_object().len());
}

#[test]
fn a_detail_cabinet_at_10000_reads_a_bounded_link_tail() {
    for word in [1_u16, 634, 636, 0x7fff] {
        let mut fields = cabinet_scalars();
        fields.extend([0, 0]);
        fields.extend(word.to_le_bytes());
        let mut bytes = detail_cabinet(10000, &fields);
        let expected_end = bytes.len();
        bytes.extend(next_object());
        let (result, end) = read_object(&bytes, Some(10000), |reader| {
            let value = detailcabinet(reader)?;
            assert_eq!(reader.cabinet_tails.len(), 1);
            let tail = &reader.cabinet_tails[0];
            assert_eq!(tail.selector, 0);
            assert_eq!(tail.option, None);
            assert_eq!(tail.values, [0.0, 1.0]);
            assert_eq!(tail.word, word);
            Ok(value)
        });
        assert!(result.is_ok());
        assert_eq!(end, expected_end);
    }
    for tail in [[0, 0, 0, 0], [0, 0, 5, 0x80], [0, 0, 0x7a, 2]] {
        let mut fields = cabinet_scalars();
        fields.extend(tail);
        let bytes = detail_cabinet(10000, &fields);
        let (result, _) = read_object(&bytes, Some(10000), detailcabinet);
        assert!(result.is_err());
    }
}

#[test]
fn a_detail_cabinet_link_tail_keeps_the_selector_option() {
    let mut fields = vec![1, 0, 7, 0];
    fields.extend(1.0_f64.to_le_bytes());
    fields.extend(1.0_f64.to_le_bytes());
    fields.extend([0, 0, 1, 0]);
    let mut bytes = detail_cabinet(10000, &fields);
    let expected_end = bytes.len();
    bytes.extend(next_object());
    let (result, end) = read_object(&bytes, Some(10000), |reader| {
        let value = detailcabinet(reader)?;
        let tail = reader.cabinet_tails.first().unwrap();
        assert_eq!(tail.selector, 1);
        assert_eq!(tail.option, Some(7));
        assert_eq!(tail.values, [1.0, 1.0]);
        assert_eq!(tail.word, 1);
        Ok(value)
    });
    assert!(result.is_ok());
    assert_eq!(end, expected_end);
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
