use crate::carchive::rules::feature::feature;
use crate::test_support::carchive::read_object;
use crate::test_support::carchive::{inline_declaration, named_feature_object, AFTER_NAMED_OBJECT};

/// The object identifier of the outer feature.
const OUTER: u32 = 41;
/// The object identifier of `named_feature_object`, the inner feature.
const INNER: u32 = 77;
/// The bytes from the start of a named feature object without a header string
/// to its block.
const BLOCK_AT: usize = 24;
/// The bytes from the start of a feature-object block, or from the end of its
/// inputs, to its suppression flag (`sldprt.md` §2.3).
const FLAG_AT_BLOCK: usize = 12;
const FLAG_AT_INPUTS_END: usize = 4;

/// A feature without a header string whose block holds one feature written
/// in place, then `between` (the bytes up to the fixed bytes), the 35 fixed
/// bytes and a 60-byte tail. Returns the bytes and the offsets of the inner
/// and the outer flag fields.
fn outer_feature(between: &[u8]) -> (Vec<u8>, usize, usize) {
    let mut bytes = vec![0x01, 0x80, 0xff, 0xfe, 0xff, 0x01, b'B', 0x00];
    bytes.extend([0; 6]);
    bytes.extend([0, 0x40]);
    bytes.extend(OUTER.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0, 0, 0, 0, 0, 0, 1, 0]);
    bytes.extend(inline_declaration("moStock_c"));
    let inner_flag = bytes.len() + BLOCK_AT + FLAG_AT_BLOCK;
    let mut inner = named_feature_object(false, false);
    inner.truncate(inner.len() - AFTER_NAMED_OBJECT.len());
    bytes.extend(inner);
    let outer_flag = bytes.len() + FLAG_AT_INPUTS_END;
    bytes.extend(between);
    bytes.extend([0; 35]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0, 0xff, 0xff, 0, 0, 1]);
    bytes.extend([0xff; 8]);
    bytes.extend([0, 0, 0x80, 0xbf]);
    bytes.extend([0; 36]);
    bytes.extend([2, 0]);
    bytes.extend([0; 4]);
    bytes.extend(AFTER_NAMED_OBJECT);
    (bytes, inner_flag, outer_flag)
}

/// The flag fields that the walk of the outer feature records.
fn walked_fields(bytes: &[u8]) -> Vec<(u32, usize)> {
    let mut fields = None;
    let (result, end) = read_object(bytes, Some(9000), |reader| {
        let value = feature(reader, "moMeasurementFolder_c")?;
        fields = Some(reader.block_flags.clone());
        Ok(value)
    });
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len() - AFTER_NAMED_OBJECT.len());
    fields.unwrap()
}

#[test]
fn the_flag_of_a_block_with_an_input_written_in_place_follows_the_input() {
    for flag in [0_u8, 1] {
        let (bytes, inner, outer) = outer_feature(&[0, 0, 0, 0, flag, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(bytes[outer], flag);
        assert_eq!(walked_fields(&bytes), vec![(INNER, inner), (OUTER, outer)]);
    }
}

#[test]
fn eight_bytes_after_an_input_written_in_place_give_no_flag_of_the_block() {
    let (bytes, inner, _) = outer_feature(&[0; 8]);
    assert_eq!(walked_fields(&bytes), vec![(INNER, inner)]);
}

#[test]
fn a_flag_other_than_zero_or_one_after_an_input_written_in_place_is_not_recorded() {
    let (bytes, inner, _) = outer_feature(&[0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(walked_fields(&bytes), vec![(INNER, inner)]);
}
