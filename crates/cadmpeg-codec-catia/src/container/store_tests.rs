// SPDX-License-Identifier: Apache-2.0
//! The outer body start.

#![allow(clippy::doc_markdown)]

use super::OUTER_MAGIC;
use crate::test_support::test_container::outer_body_catpart;

const fn be_u32(value: u32) -> [u8; 4] {
    value.to_be_bytes()
}

fn filled_outer(fill_ff: bool, directory_length: usize, directory_offset: usize) -> Vec<u8> {
    let mut file = vec![0u8; directory_offset + directory_length];
    file[..8].copy_from_slice(OUTER_MAGIC);
    file[8..12].copy_from_slice(&be_u32(
        u32::try_from(directory_offset).expect("fixture offset fits u32"),
    ));
    file[12..16].copy_from_slice(&be_u32(
        u32::try_from(directory_length).expect("fixture length fits u32"),
    ));
    if fill_ff {
        file[16..24].fill(0xff);
    }
    file
}

#[test]
fn full_header_body_starts_at_byte_64_and_keeps_the_declared_preamble_end() {
    let mut file = filled_outer(true, 400, 900);
    file[80..88].copy_from_slice(b"FINJPL  ");
    file[500..508].copy_from_slice(b"FINJPL  ");
    let body = super::outer_body_range(&file).expect("body");
    assert_eq!(body.range(), 64..900);
    assert_eq!(super::outer_preamble_range(&file), Some(400..500));
    let segments = super::finjpl_segments(&body);
    assert!(segments.iter().any(|segment| segment.range.start == 80));
}

#[test]
fn zero_prefix_with_an_early_segment_starts_the_body_at_byte_64() {
    let mut file = filled_outer(false, 200, 500);
    file[80..88].copy_from_slice(b"FINJPL  ");
    assert_eq!(
        super::outer_body_range(&file).expect("body").range().start,
        64
    );
}

#[test]
fn short_declared_header_keeps_the_body_at_the_declared_length() {
    let file = outer_body_catpart(b"FINJPL  \x00\x00\x00\x01tail");
    assert_eq!(
        super::outer_preamble_range(&file).expect("preamble").start,
        16
    );
}

#[test]
fn dual_region_header_starts_the_body_at_byte_64() {
    let mut file = filled_outer(false, 100, 400);
    file[16..20].copy_from_slice(&be_u32(80));
    file[24] = 1;
    file[80..96].copy_from_slice(super::DIR_MAGIC);
    assert_eq!(
        super::outer_body_range(&file).expect("body").range().start,
        64
    );
}

#[test]
fn an_unmatched_early_word_does_not_move_the_body_start() {
    let mut file = filled_outer(false, 100, 400);
    file[16..20].copy_from_slice(&be_u32(80));
    file[24] = 1;
    assert_eq!(
        super::outer_body_range(&file).expect("body").range().start,
        100
    );
}

#[test]
fn streams_after_the_directory_do_not_change_the_body() {
    let mut file = filled_outer(true, 400, 900);
    file[900..916].copy_from_slice(super::DIR_MAGIC);
    file.extend([0; 64]);
    assert_eq!(
        super::outer_body_range(&file).expect("body").range(),
        64..900
    );
    file.truncate(1299);
    assert!(super::outer_body_range(&file).is_none());
}
