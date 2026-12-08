// SPDX-License-Identifier: Apache-2.0
use super::read;
use crate::records::{MetaSection, MetaSectionNumber};
use crate::test_support::test_fixtures::push_utf16;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

fn entry(path: &str, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for identifier in [2_u8, 7, 13] {
        bytes.extend_from_slice(&[identifier; 16]);
    }
    push_utf16(&mut bytes, path);
    bytes.extend_from_slice(&[0; 8]);
    push_utf16(&mut bytes, name);
    for value in [3_u32, 5, 11] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn long_references_keep_variable_entries_and_empty_text() {
    let mut bytes = entry("synthetic/path", "synthetic");
    bytes.extend(entry("", ""));
    with_section(&bytes, 2, |ctx, section| {
        let entries = read(ctx, section, 10).expect("two entries");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "synthetic/path");
        assert_eq!(entries[0].name, "synthetic");
        assert_eq!(entries[0].values, [3, 5, 11]);
        assert_eq!(entries[0].identifiers[0].into_inner(), [2; 16]);
        assert_eq!(entries[0].identifiers[2].into_inner(), [13; 16]);
        assert!(entries[1].path.is_empty());
        assert!(entries[1].name.is_empty());
    });
}

#[test]
fn long_references_refuse_short_counts_and_trailing_bytes() {
    let bytes = entry("synthetic", "text");
    for length in 0..bytes.len() {
        with_section(&bytes[..length], 1, |ctx, section| {
            assert!(read(ctx, section, 10).is_err());
        });
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    with_section(&trailing, 1, |ctx, section| {
        assert!(read(ctx, section, 10).is_err());
    });
    with_section(&bytes, 2, |ctx, section| {
        assert!(read(ctx, section, 10).is_err());
    });
}

fn with_section(bytes: &[u8], count: u32, test: impl FnOnce(&DecodeContext<'_>, &MetaSection<'_>)) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) =
        DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("synthetic bytes");
    test(
        &ctx,
        &MetaSection {
            number: MetaSectionNumber::Seven,
            discriminator: count,
            payload: view,
        },
    );
}

#[test]
fn long_references_keep_other_segment_versions_outside_the_gate() {
    let bytes = entry("", "");
    with_section(&bytes, 1, |ctx, section| {
        for major in [9, 11, 13, 16, 31] {
            assert!(read(ctx, section, major).is_err());
        }
    });
}
