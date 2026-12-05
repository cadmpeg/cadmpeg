use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::{core, linpatt};
use crate::carchive::reader::{Reader, Res};
use crate::test_support::sketch_records::linear_sketch_pattern;

fn with_reader<T>(bytes: &[u8], version: u32, f: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, "sgLineHandle".into())]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 10, Some(version));
    f(&mut reader)
}

fn read_group(reader: &mut Reader<'_>) -> Res<usize> {
    linpatt(reader, 5)?;
    let count = reader.u16()?;
    for _ in 0..count {
        core(reader, 5)?;
        reader.skip(20);
    }
    Ok(reader.p)
}

#[test]
fn a_counted_member_list_can_follow_the_spacing_directly() {
    for version in [9000, 10000] {
        for members in [1, 2, 5] {
            let (bytes, pattern_end) = linear_sketch_pattern(version, false, members);
            assert_eq!(with_reader(&bytes, version, read_group), Ok(bytes.len()));
            let end = with_reader(&bytes, version, |r| {
                linpatt(r, 5).expect("pattern");
                r.p
            });
            assert_eq!(end, pattern_end);
        }
    }
}

#[test]
fn a_fixed_word_keeps_the_existing_pattern_boundary() {
    for version in [9000, 10000] {
        for members in [0, 1, 3] {
            let (bytes, pattern_end) = linear_sketch_pattern(version, true, members);
            let end = with_reader(&bytes, version, |r| {
                linpatt(r, 5).expect("pattern");
                r.p
            });
            assert_eq!(end, pattern_end);
            assert_eq!(with_reader(&bytes, version, read_group), Ok(bytes.len()));
        }
    }
}

#[test]
fn an_incomplete_or_different_relation_list_keeps_the_refusal() {
    let (bytes, pattern_end) = linear_sketch_pattern(9000, false, 2);
    for offset in [
        pattern_end + 2 + 8,
        pattern_end + 2 + 26,
        pattern_end + 2 + 42,
        bytes.len() - 1,
    ] {
        let mut changed = bytes.clone();
        if offset == bytes.len() - 1 {
            changed.truncate(offset);
        } else {
            changed[offset] ^= 1;
        }
        assert!(with_reader(&changed, 9000, read_group).is_err());
    }
}

#[test]
fn an_incomplete_single_member_keeps_the_fixed_word_reading() {
    let (mut bytes, at) = linear_sketch_pattern(9000, false, 1);
    bytes.truncate(bytes.len() - 1);
    let end = with_reader(&bytes, 9000, |r| {
        linpatt(r, 5).expect("pattern");
        r.p
    });
    assert_eq!(end, at + 2);
}

#[test]
fn the_short_form_requires_an_older_version() {
    let (bytes, _) = linear_sketch_pattern(10000, false, 2);
    assert!(with_reader(&bytes, 11000, read_group).is_err());
}
