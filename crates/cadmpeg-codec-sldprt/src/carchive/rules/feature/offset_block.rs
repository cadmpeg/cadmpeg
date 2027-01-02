//! The extrusion end blocks that write an offset in place of their zero bytes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::Reader;
use super::{before_named_string, objat};

/// The block's head: `00 00 01 00 00 01 00 00`.
const HEAD: [u8; 8] = [0, 0, 1, 0, 0, 1, 0, 0];
const ZEROS: usize = 48;
/// The three u32 `1` that end the 76-byte block.
const WORDS: [u8; 12] = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
/// The u32 `1` and u32 `0` that end the 72-byte block of a `swVersion` below 10000.
const SHORT_WORDS: [u8; 8] = [1, 0, 0, 0, 0, 0, 0, 0];

/// The length of the block at the reader's position that holds an offset: its head, a normal f64
/// and 48 zero bytes, then three u32 `1`, or u32 `1` and u32 `0` below `swVersion` 10000. The next
/// object stands after it.
pub(super) fn offset_block_len(r: &Reader<'_>) -> Option<usize> {
    const F64_AT: usize = HEAD.len();
    const ZEROS_AT: usize = HEAD.len() + 8;
    const WORDS_AT: usize = HEAD.len() + 8 + ZEROS;
    let f64_at = r.p.checked_add(F64_AT)?;
    let zeros_at = r.p.checked_add(ZEROS_AT)?;
    let words_at = r.p.checked_add(WORDS_AT)?;
    let words = if r.eq(words_at, &WORDS) {
        WORDS.len()
    } else if before_named_string(r) && r.eq(words_at, &SHORT_WORDS) {
        SHORT_WORDS.len()
    } else {
        return None;
    };
    let len = WORDS_AT.checked_add(words)?;
    (r.eq(r.p, &HEAD)
        && r.pf64(f64_at).is_ok_and(f64::is_normal)
        && r.zeros(zeros_at, ZEROS)
        && objat(r, r.p.checked_add(len)?))
    .then_some(len)
}

#[cfg(test)]
mod tests {
    use super::offset_block_len;
    use crate::test_support::carchive::read_with_classes;
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;

    fn len(block: &str, version: u32) -> Option<usize> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, block);
        let classes = HashMap::from([(1, "moFromEndSpec_c".into())]);
        read_with_classes(&bytes, classes, 9, Some(version), |reader| {
            offset_block_len(reader)
        })
    }

    #[test]
    fn an_offset_block_ends_with_its_words_before_the_next_object() {
        let head = "00 00 01 00 00 01 00 00 f64:0.005 00*48";
        let short = format!("{head} u32:1 u32:0 01 80");
        assert_eq!(
            len(&format!("{head} u32:1 u32:1 u32:1 01 80"), 14_000),
            Some(76)
        );
        assert_eq!(len(&short, 9000), Some(72));
        assert_eq!(len(&short, 10_000), None);
        for refused in [
            format!("{head} u32:1 u32:0 u32:0"),
            format!("{head} u32:2 u32:0 01 80"),
            "00 00 01 00 00 01 00 00 00*8 00*48 u32:1 u32:0 01 80".to_owned(),
        ] {
            assert_eq!(len(&refused, 9000), None, "{refused}");
        }
    }
}
