//! Byte-level tests of the feature block tail.

use super::super::feature;
use super::{feature_bytes, next_object};
use crate::carchive::reader::{Reader, Stop};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// A feature object of `version` as its class writes it, with `own` bytes after its block. The
/// block tail holds as many trailing words as the save version writes.
fn feature_with_own(version: u32, own: &[u8]) -> Vec<u8> {
    let mut bytes = feature_bytes(version);
    if version >= 11000 {
        bytes.extend([0; 4]);
    }
    bytes.extend_from_slice(own);
    bytes
}

/// Reads the feature object of `class` in `bytes` and returns the offset the read ended at and
/// the layout assumptions it charged.
fn read_block_tail(
    bytes: &[u8],
    version: Option<u32>,
    class: &str,
) -> (Result<(), Stop>, usize, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, version);
    let result = feature(&mut reader, class).map(|_| ());
    (result, reader.p, reader.layout_assumptions.len())
}

#[test]
fn a_sketch_feature_block_tail_is_confirmed_by_its_ten_zero_bytes_and_sketch_object() {
    for version in [9000, 10000, 15000] {
        let mut own = vec![0_u8; 10];
        own.extend(next_object());
        let bytes = feature_with_own(version, &own);
        let end = bytes.len() - own.len();
        let (result, at, assumptions) =
            read_block_tail(&bytes, Some(version), "moProfileFeature_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
        assert_eq!(assumptions, 0, "{version}");
    }
}

#[test]
fn a_sketch_feature_block_tail_without_the_sketch_object_charges_the_layout() {
    for version in [9000, 10000, 15000] {
        let own = vec![0_u8; 14];
        let bytes = feature_with_own(version, &own);
        let end = bytes.len() - own.len();
        let (result, at, assumptions) =
            read_block_tail(&bytes, Some(version), "moProfileFeature_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
        assert_eq!(assumptions, 1, "{version}");
    }
}

#[test]
fn a_reference_plane_block_tail_is_confirmed_by_its_own_bytes() {
    for version in [9000, 10000, 15000] {
        let own = reference_plane_own_bytes(1);
        let bytes = feature_with_own(version, &own);
        let end = bytes.len() - own.len();
        let (result, at, assumptions) = read_block_tail(&bytes, Some(version), "moRefPlane_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
        assert_eq!(assumptions, 0, "{version}");
    }
}

#[test]
fn a_reference_plane_block_tail_without_its_second_one_word_charges_the_layout() {
    for version in [9000, 10000, 15000] {
        let own = reference_plane_own_bytes(2);
        let bytes = feature_with_own(version, &own);
        let end = bytes.len() - own.len();
        let (result, at, assumptions) = read_block_tail(&bytes, Some(version), "moRefPlane_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
        assert_eq!(assumptions, 1, "{version}");
    }
}

/// A reference plane's own bytes: 34 zero bytes, u32 `1`, sixteen zero bytes, `second`, and six
/// zero bytes.
fn reference_plane_own_bytes(second: u32) -> Vec<u8> {
    let mut own = vec![0_u8; 34];
    own.extend(1_u32.to_le_bytes());
    own.extend([0_u8; 16]);
    own.extend(second.to_le_bytes());
    own.extend([0_u8; 6]);
    own
}

#[test]
fn a_body_folder_block_tail_is_confirmed_by_its_own_zero_bytes() {
    for (version, lead, consumed) in [(9000, 10, 0), (10000, 12, 0), (15000, 12, 4)] {
        let mut own = vec![0_u8; lead];
        own.extend(next_object());
        let bytes = feature_with_own(version, &own);
        let end = bytes.len() - own.len();
        let (result, at, assumptions) =
            read_block_tail(&bytes, Some(version), "moSolidBodyFolder_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end + consumed, "{version}");
        assert_eq!(assumptions, 0, "{version}");
    }
}

#[test]
fn a_body_folder_block_tail_without_an_object_after_its_zero_bytes_charges_the_layout() {
    for (version, lead, consumed) in [(9000, 10, 0), (10000, 12, 0), (15000, 12, 4)] {
        let mut own = vec![0_u8; lead];
        own.extend([0x01, 0x00, 0xff, 0xff]);
        let bytes = feature_with_own(version, &own);
        let end = bytes.len() - own.len();
        let (result, at, assumptions) =
            read_block_tail(&bytes, Some(version), "moSolidBodyFolder_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end + consumed, "{version}");
        assert_eq!(assumptions, 1, "{version}");
    }
}
