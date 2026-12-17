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
/// A class whose block writes the twelve bytes after its inputs in every version.
const FOLDER: &str = "moMeasurementFolder_c";
const HOLE: &str = "moHoleWzd_c";
/// A version before, and the first version of, the twelve bytes after the
/// inputs of a Hole Wizard block.
const BEFORE_HOLE_INPUT_WORD: u32 = 9000;
const HOLE_INPUT_WORD: u32 = 12000;

/// The bytes by which the block tail of a file of `swVersion` 12000 that the
/// walk reads is longer than the tail of [`outer_feature`].
const LATER_TAIL_EXTRA: usize = 8;

/// `bytes` of [`outer_feature`] with the longer block tail of a file of
/// `swVersion` 12000.
fn with_later_tail(mut bytes: Vec<u8>) -> Vec<u8> {
    let at = bytes.len() - AFTER_NAMED_OBJECT.len();
    bytes.splice(at..at, [0; LATER_TAIL_EXTRA]);
    bytes
}

/// A feature without a header string whose block holds one feature written
/// in place, then `between` (the bytes up to the fixed bytes), the 35 fixed
/// bytes and a 60-byte tail. Returns the bytes, the offset of the inner flag
/// field and the end of the outer feature's inputs.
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
    let inputs_end = bytes.len();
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
    (bytes, inner_flag, inputs_end)
}

/// The flag fields that the walk of the outer feature, of `class` in a file
/// of `version`, records.
fn walked_fields(bytes: &[u8], class: &str, version: u32) -> Vec<(u32, usize)> {
    let mut fields = None;
    let (result, end) = read_object(bytes, Some(version), |reader| {
        let value = feature(reader, class)?;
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
        let (bytes, inner, inputs_end) = outer_feature(&[0, 0, 0, 0, flag, 0, 0, 0, 0, 0, 0, 0]);
        let outer = inputs_end + FLAG_AT_INPUTS_END;
        assert_eq!(bytes[outer], flag);
        assert_eq!(
            walked_fields(&bytes, FOLDER, BEFORE_HOLE_INPUT_WORD),
            vec![(INNER, inner), (OUTER, outer)]
        );
    }
}

#[test]
fn eight_bytes_after_an_input_written_in_place_give_no_flag_of_the_block() {
    let (bytes, inner, _) = outer_feature(&[0; 8]);
    assert_eq!(
        walked_fields(&bytes, FOLDER, BEFORE_HOLE_INPUT_WORD),
        vec![(INNER, inner)]
    );
}

#[test]
fn a_flag_other_than_zero_or_one_after_an_input_written_in_place_is_not_recorded() {
    let (bytes, inner, _) = outer_feature(&[0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        walked_fields(&bytes, FOLDER, BEFORE_HOLE_INPUT_WORD),
        vec![(INNER, inner)]
    );
}

#[test]
fn a_hole_block_before_12000_opens_its_eight_bytes_with_the_flag() {
    for flag in [0_u8, 1] {
        let (bytes, inner, inputs_end) = outer_feature(&[flag, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            walked_fields(&bytes, HOLE, BEFORE_HOLE_INPUT_WORD),
            vec![(INNER, inner), (OUTER, inputs_end)]
        );
    }
}

#[test]
fn eight_bytes_after_the_inputs_of_a_hole_block_from_12000_give_no_flag_of_the_block() {
    let (bytes, inner, _) = outer_feature(&[0; 8]);
    assert_eq!(
        walked_fields(&with_later_tail(bytes), HOLE, HOLE_INPUT_WORD),
        vec![(INNER, inner)]
    );
}

#[test]
fn eight_zero_bytes_and_a_count_after_an_input_written_in_place_give_no_flag_of_the_block() {
    let (bytes, inner, _) = outer_feature(&[0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0]);
    assert_eq!(
        walked_fields(&bytes, FOLDER, BEFORE_HOLE_INPUT_WORD),
        vec![(INNER, inner)]
    );
}
