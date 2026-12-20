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

/// Whether the bytes after a feature block confirm that its tail ends at `at`, for `class` and
/// `version` (§2.3).
fn confirmed(own: &[u8], version: u32, class: &str, at: usize) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(own, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    let mut reader = Reader::new(&ctx, own, at, known, 2, Some(version));
    super::super::own_bytes::own_tail_at(&mut reader, class, at)
}

/// A feature body head with no bodies: twelve zero bytes, five u32 `0` and u16 `1` (§2.3).
fn body_head() -> Vec<u8> {
    let mut head = vec![0_u8; 32];
    head.extend([1, 0]);
    head
}

/// An empty `CString`: `ff fe ff`, a count of zero (§2.2).
fn empty_cstring() -> Vec<u8> {
    vec![0xff, 0xfe, 0xff, 0x00]
}

/// The u32 `0` a folder writes after its block tail from `swVersion` 11000 (§2.3).
fn folder_own_word() -> Vec<u8> {
    vec![0_u8; 4]
}

#[test]
fn a_feature_body_block_tail_is_confirmed_by_its_body_head() {
    for class in [
        "moExtrusion_c",
        "moHoleWzd_c",
        "moLPattern_c",
        "moMirrorPattern_c",
    ] {
        for version in [9000, 10000] {
            let own = body_head();
            let bytes = feature_with_own(version, &own);
            let (result, _, assumptions) = read_block_tail(&bytes, Some(version), class);
            assert!(result.is_ok(), "{class} {version}");
            assert_eq!(assumptions, 0, "{class} {version}");
        }
    }
}

#[test]
fn a_feature_body_block_tail_without_its_body_head_charges_the_layout() {
    for class in ["moExtrusion_c", "moHoleWzd_c", "moLPattern_c"] {
        for version in [9000, 10000] {
            let own = vec![0_u8; 16];
            let bytes = feature_with_own(version, &own);
            let (result, _, assumptions) = read_block_tail(&bytes, Some(version), class);
            assert!(result.is_ok(), "{class} {version}");
            assert_eq!(assumptions, 1, "{class} {version}");
        }
    }
}

#[test]
fn a_material_folder_block_tail_is_confirmed_by_its_cstring_u32_and_object() {
    for version in [9000, 10000] {
        let mut own = empty_cstring();
        own.extend(0_u32.to_le_bytes());
        own.extend(next_object());
        assert!(
            confirmed(&own, version, "moMaterialFolder_c", 0),
            "{version}"
        );
    }
}

#[test]
fn a_material_folder_block_tail_from_11000_is_confirmed_after_its_u32_zero() {
    let mut own = folder_own_word();
    own.extend(empty_cstring());
    own.extend(0_u32.to_le_bytes());
    own.extend(next_object());
    assert!(confirmed(&own, 15000, "moMaterialFolder_c", 0));
    assert!(confirmed(&own, 10000, "moMaterialFolder_c", 4));
}

#[test]
fn a_material_folder_block_tail_without_its_object_charges_the_layout() {
    for version in [9000, 10000] {
        let mut own = empty_cstring();
        own.extend(0_u32.to_le_bytes());
        own.extend([0_u8; 8]);
        let bytes = feature_with_own(version, &own);
        let (result, _, assumptions) = read_block_tail(&bytes, Some(version), "moMaterialFolder_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(assumptions, 1, "{version}");
    }
}

#[test]
fn a_material_folder_block_tail_before_8000_is_confirmed_by_its_cstring_and_next_object() {
    let object = next_object();
    let mut own = empty_cstring();
    own.extend(object.clone());
    let bytes = feature_with_own(7000, &own);
    let end = bytes.len() - object.len();
    let (result, at, assumptions) = read_block_tail(&bytes, Some(7000), "moMaterialFolder_c");
    assert!(result.is_ok());
    assert_eq!(at, end);
    assert_eq!(assumptions, 0);
}

#[test]
fn a_material_folder_block_tail_from_8000_without_its_u32_charges_the_layout() {
    for version in [8000, 9000] {
        let object = next_object();
        let mut own = empty_cstring();
        own.extend(object.clone());
        let bytes = feature_with_own(version, &own);
        let object_at = bytes.len() - object.len();
        let (result, at, assumptions) =
            read_block_tail(&bytes, Some(version), "moMaterialFolder_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, object_at, "{version}");
        assert_eq!(assumptions, 1, "{version}");
    }
}

#[test]
fn a_folder_with_no_own_bytes_is_confirmed_behind_its_u32_zero() {
    for class in [
        "moConfigTableFolder_c",
        "moRefAxisFtrFolder_c",
        "moMateReferenceGroupFolder_c",
        "moFoldUpDownSketchFolder_c",
    ] {
        let mut own = folder_own_word();
        own.extend(next_object());
        assert!(confirmed(&own, 15000, class, 0), "{class}");
        assert!(!confirmed(&next_object(), 15000, class, 0), "{class}");
        assert!(!confirmed(&own, 10000, class, 0), "{class}");
    }
}

#[test]
fn a_material_folder_block_tail_whose_cstring_reaches_no_object_charges_the_layout() {
    let mut own = empty_cstring();
    own.extend([0_u8; 12]);
    let bytes = feature_with_own(9000, &own);
    let (result, _, assumptions) = read_block_tail(&bytes, Some(9000), "moMaterialFolder_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 1);
}

#[test]
fn a_favourite_folder_block_tail_before_11000_is_confirmed_by_its_two_words_and_object() {
    let object = next_object();
    let mut own = vec![0_u8; 4];
    own.extend(1_u32.to_le_bytes());
    own.extend(object.clone());
    let bytes = feature_with_own(9000, &own);
    let end = bytes.len() - object.len();
    let (result, at, assumptions) = read_block_tail(&bytes, Some(9000), "moFavoriteFolder_c");
    assert!(result.is_ok());
    assert_eq!(at, end);
    assert_eq!(assumptions, 0);
}

#[test]
fn a_body_folder_block_tail_from_11000_is_confirmed_by_its_zero_bytes_after_the_folder_word() {
    let object = next_object();
    let mut own = folder_own_word();
    own.extend([0_u8; 12]);
    own.extend(0x72_u16.to_le_bytes());
    own.extend(object);
    let bytes = feature_with_own(15000, &own);
    let (result, _, assumptions) = read_block_tail(&bytes, Some(15000), "moSolidBodyFolder_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 0);
}

#[test]
fn a_favourite_folder_block_tail_is_confirmed_by_its_two_words() {
    let mut own = vec![0_u8; 4];
    own.extend(1_u32.to_le_bytes());
    for version in [10000, 15000] {
        assert!(
            confirmed(&own, version, "moFavoriteFolder_c", 0),
            "{version}"
        );
    }
}

#[test]
fn a_favourite_folder_block_tail_is_confirmed_by_its_empty_count() {
    let mut own = vec![0_u8; 2];
    own.extend(next_object());
    let bytes = feature_with_own(9000, &own);
    let end = bytes.len() - own.len();
    let (result, at, assumptions) = read_block_tail(&bytes, Some(9000), "moFavoriteFolder_c");
    assert!(result.is_ok());
    assert_eq!(at, end);
    assert_eq!(assumptions, 0);
}

#[test]
fn a_favourite_folder_block_tail_with_one_word_charges_the_layout() {
    let own = vec![0_u8; 4];
    let bytes = feature_with_own(10000, &own);
    let (result, _, assumptions) = read_block_tail(&bytes, Some(10000), "moFavoriteFolder_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 1);
}

#[test]
fn a_history_folder_block_tail_is_confirmed_by_its_count_and_first_item() {
    let mut own = vec![1_u8, 0];
    own.extend(next_object());
    let bytes = feature_with_own(9000, &own);
    let end = bytes.len() - own.len();
    let (result, at, assumptions) = read_block_tail(&bytes, Some(9000), "moHistoryFolder_c");
    assert!(result.is_ok());
    assert_eq!(at, end);
    assert_eq!(assumptions, 0);
}

#[test]
fn a_history_folder_block_tail_from_11000_is_confirmed_after_its_u32_zero() {
    let mut own = folder_own_word();
    own.extend([1_u8, 0]);
    own.extend(next_object());
    assert!(confirmed(&own, 15000, "moHistoryFolder_c", 0));
}

#[test]
fn a_docs_folder_block_tail_is_confirmed_by_its_u32_and_next_object() {
    for class in [
        "moDocsFolder_c",
        "moCommentsFolder_c",
        "moEqnFolder_c",
        "moSensorFolder_c",
    ] {
        let mut own = folder_own_word();
        own.extend(next_object());
        assert!(confirmed(&own, 15000, class, 0), "{class}");
        assert!(confirmed(&own, 12000, class, 0), "{class}");
    }
}

#[test]
fn a_docs_folder_block_tail_without_the_next_object_charges_the_layout() {
    let mut own = folder_own_word();
    own.extend([0_u8; 8]);
    let bytes = feature_with_own(15000, &own);
    let (result, _, assumptions) = read_block_tail(&bytes, Some(15000), "moDocsFolder_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 1);
}

#[test]
fn a_folder_block_tail_before_11000_has_no_u32_zero_to_confirm_it() {
    let mut own = next_object();
    own.extend([0_u8; 4]);
    assert!(!confirmed(&own, 10000, "moDocsFolder_c", 0));
}

/// The own bytes of a fillet with *count* surface identity objects: two zero count words, the
/// fixed head, the u32 that a nonzero *count* adds, and the second table (§2.3).
fn fillet_own_bytes(count: u16) -> Vec<u8> {
    let mut own = vec![0_u8; 14];
    own.extend(count.to_le_bytes());
    own.extend([0_u8; 4]);
    own.extend(3_u32.to_le_bytes());
    own.extend([0_u8; 10]);
    own.extend(1_u32.to_le_bytes());
    own.extend([0_u8; 16]);
    own.extend(1_u32.to_le_bytes());
    if count != 0 {
        own.extend(0x3b_u32.to_le_bytes());
    }
    own.extend([0_u8; 2]);
    own.extend(5_u32.to_le_bytes());
    own.extend(1_u32.to_le_bytes());
    own.extend(6_u32.to_le_bytes());
    own.extend([0_u8; 16]);
    own.extend(7_u32.to_le_bytes());
    own.extend([0_u8; 30]);
    own.extend(8_u32.to_le_bytes());
    own
}

#[test]
fn a_fillet_block_tail_is_confirmed_by_its_own_bytes() {
    for version in [9000, 10000, 15000] {
        let own = fillet_own_bytes(0);
        let mut bytes = feature_with_own(version, &own);
        bytes.extend(next_object());
        let end = bytes.len() - own.len() - next_object().len();
        let (result, at, assumptions) = read_block_tail(&bytes, Some(version), "Fillet_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, end, "{version}");
        assert_eq!(assumptions, 0, "{version}");
    }
}

#[test]
fn a_fillet_block_tail_with_a_count_word_is_confirmed_by_its_own_bytes() {
    let own = fillet_own_bytes(6);
    let mut bytes = feature_with_own(15000, &own);
    bytes.extend(next_object());
    let (result, _, assumptions) = read_block_tail(&bytes, Some(15000), "Fillet_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 0);
}

#[test]
fn a_fillet_block_tail_without_its_next_object_charges_the_layout() {
    let own = fillet_own_bytes(0);
    let mut bytes = feature_with_own(15000, &own);
    bytes.extend([0_u8; 8]);
    let (result, _, assumptions) = read_block_tail(&bytes, Some(15000), "Fillet_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 1);
}

#[test]
fn a_selection_set_folder_block_tail_is_confirmed_by_its_own_bytes() {
    let mut own = vec![0_u8; 2];
    own.extend(1_u32.to_le_bytes());
    own.extend(next_object());
    assert!(confirmed(&own, 9000, "moSelectionSetFolder_c", 0));
    let mut worded = folder_own_word();
    worded.extend(own);
    assert!(confirmed(&worded, 15000, "moSelectionSetFolder_c", 0));
}

#[test]
fn a_selection_set_folder_block_tail_without_its_object_is_not_confirmed() {
    let mut own = vec![0_u8; 2];
    own.extend(1_u32.to_le_bytes());
    own.extend([0_u8; 8]);
    assert!(!confirmed(&own, 9000, "moSelectionSetFolder_c", 0));
    let mut worded = folder_own_word();
    worded.extend(&own);
    assert!(!confirmed(&worded, 15000, "moSelectionSetFolder_c", 0));
}

#[test]
fn a_notes_area_folder_block_tail_is_confirmed_by_its_u32_zero_and_next_object() {
    let own = next_object();
    let bytes = feature_with_own(15000, &own);
    let end = bytes.len() - own.len();
    let (result, at, assumptions) = read_block_tail(&bytes, Some(15000), "moNotesAreaFtrFolder_c");
    assert!(result.is_ok());
    assert_eq!(at, end);
    assert_eq!(assumptions, 0);
}

#[test]
fn a_notes_area_folder_block_tail_before_11000_charges_the_layout() {
    let mut own = vec![0_u8; 8];
    own.extend(next_object());
    let bytes = feature_with_own(10000, &own);
    let (result, _, assumptions) = read_block_tail(&bytes, Some(10000), "moNotesAreaFtrFolder_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 1);
}

#[test]
fn a_cosmetic_thread_block_tail_is_confirmed_by_its_frame_object() {
    let mut own = vec![0_u8; 2];
    own.extend(next_object());
    let bytes = feature_with_own(15000, &own);
    let end = bytes.len() - own.len();
    let (result, at, assumptions) = read_block_tail(&bytes, Some(15000), "moCosmeticThread_c");
    assert!(result.is_ok());
    assert_eq!(at, end);
    assert_eq!(assumptions, 0);
}

#[test]
fn a_cosmetic_thread_block_tail_without_its_frame_object_charges_the_layout() {
    let own = vec![0_u8; 10];
    let bytes = feature_with_own(15000, &own);
    let (result, _, assumptions) = read_block_tail(&bytes, Some(15000), "moCosmeticThread_c");
    assert!(result.is_ok());
    assert_eq!(assumptions, 1);
}

#[test]
fn a_cosmetic_thread_block_tail_before_11000_is_confirmed_by_an_edge_object() {
    for version in [9000, 10000] {
        let mut own = vec![0_u8; 2];
        own.extend(b"\xff\xff\x01\x00\x0c\x00moCompEdge_c".to_vec());
        let bytes = feature_with_own(version, &own);
        let object = bytes.len() - own.len() + 2;
        let (result, at, assumptions) =
            read_block_tail(&bytes, Some(version), "moCosmeticThread_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(at, object, "{version}");
        assert_eq!(assumptions, 0, "{version}");
    }
}

#[test]
fn a_cosmetic_thread_block_tail_before_11000_with_another_object_charges_the_layout() {
    for version in [9000, 10000] {
        let mut own = vec![0_u8; 2];
        own.extend(next_object());
        let bytes = feature_with_own(version, &own);
        let (result, _, assumptions) = read_block_tail(&bytes, Some(version), "moCosmeticThread_c");
        assert!(result.is_ok(), "{version}");
        assert_eq!(assumptions, 1, "{version}");
    }
}

/// The byte before a block tail's `ff ff 00 00` can be `1` in place of `0`;
/// another value is no tail.
#[test]
fn a_block_tail_string_can_be_followed_by_byte_one() {
    use super::super::tailat;
    let tail = |flag: u8| {
        let mut bytes = vec![0xff, 0xfe, 0xff, 0x00, flag, 0xff, 0xff, 0x00, 0x00];
        bytes.resize(4 + 54, 0);
        bytes.extend([0x02, 0x00]);
        bytes
    };
    for (flag, read) in [(0, true), (1, true), (2, false)] {
        let bytes = tail(flag);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        assert_eq!(tailat(&reader, 0), Ok(read.then_some(4)), "{flag}");
    }
}

/// A named feature object up to its block's child count (`0`), as `named_feature_object` writes it.
fn feature_through_child_count() -> Vec<u8> {
    let mut bytes = crate::test_support::carchive::named_feature_object(true, true);
    bytes.truncate(36);
    bytes
}

#[test]
fn an_ink_markup_folder_block_ends_with_its_image_before_the_next_object() {
    let image = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
    let mut bytes = feature_through_child_count();
    bytes.extend([0x93, 0]);
    bytes.extend(
        u16::try_from(image.len())
            .expect("short image")
            .to_le_bytes(),
    );
    bytes.extend(image);
    let end = bytes.len();
    bytes.extend(next_object());
    let (result, at, _) = read_block_tail(&bytes, Some(16000), "moInkMarkupFolder_c");
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(at, end);
}
