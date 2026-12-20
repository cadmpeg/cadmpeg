// SPDX-License-Identifier: Apache-2.0
//! Cut-list sort options, sort heads, and cut-list item leads and property lists.

use super::*;
use crate::carchive::rules::feature::{
    at_cut_list_tail, cut_item_lead, cut_item_lead_words, cut_item_properties, cut_list_sort_head,
    cut_list_tail_of_count, cutlistsort, solidfolder, CutItemLead,
};

/// A cut-list sort-options body of `words` u16 after its u32 `1`, then a declared `suObList`.
fn sort_options(words: &[u16]) -> Vec<u8> {
    let mut bytes = 1u32.to_le_bytes().to_vec();
    for word in words {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(LIST);
    bytes
}

fn read_sort_options(bytes: &[u8]) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    cutlistsort(&mut reader)?;
    Ok(reader.p)
}

#[test]
fn cut_list_sort_options_hold_two_or_three_u16_before_the_next_object() {
    assert_eq!(read_sort_options(&sort_options(&[0, 0x31])), Ok(8));
    assert_eq!(read_sort_options(&sort_options(&[0, 0x91, 0x31])), Ok(10));
    assert_eq!(read_sort_options(&sort_options(&[0, 0, 0])), Ok(10));
}

#[test]
fn cut_list_sort_options_cut_short_by_the_stream_end_are_refused() {
    let bytes = sort_options(&[0, 0x31]);
    assert!(read_sort_options(&bytes[..7]).is_err());
    assert!(read_sort_options(&[1, 0, 0, 0, 0, 0, 0x31, 0, 0xaa]).is_err());
}

/// A cut-list item lead: `zeros` zero bytes, `words` as u32 and `after` zero bytes.
fn item_lead(zeros: usize, words: &[u32], after: usize) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    for word in words {
        bytes.extend(word.to_le_bytes());
    }
    bytes.resize(bytes.len() + after, 0);
    bytes
}

fn item_lead_is_read(bytes: &[u8]) -> Result<bool, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    cut_item_lead(&reader, bytes.len())
}

#[test]
fn a_cut_list_item_lead_holds_a_count_identifiers_three_words_and_u32_one() {
    let cases: [&[u32]; 5] = [
        &[1, 0x65, u32::MAX, 0, 0, 1],
        &[1, 0x67, 0x5e, 0x67, 0x5a, 1],
        &[2, 0x68, 0x67, 0x5e, 0x68, 0x9a, 1],
        &[3, 0x69, 0x68, 0x67, 0x5e, 0x69, 0x98, 1],
        &[4, 0x6a, 0x69, 0x68, 0x67, 0x5e, 0x6a, 0x5a, 1],
    ];
    for words in cases {
        for (zeros, after) in [(0, 0), (8, 12)] {
            assert_eq!(
                item_lead_is_read(&item_lead(zeros, words, after)),
                Ok(true),
                "{words:?}"
            );
        }
    }
}

fn lead_words(bytes: &[u8]) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    cut_item_lead_words(&reader, bytes.len())
}

#[test]
fn a_cut_list_item_lead_of_small_u32_words_holds_no_object() {
    // The bytes `00 81` stand at odd offsets in these words, where they hold no class tag.
    assert!(lead_words(&item_lead(
        0,
        &[1, 0x181, 0x385, 0x181, 0x38],
        0
    )));
    assert!(lead_words(&item_lead(0, &[u32::MAX, 0, 0], 0)));
    assert!(!lead_words(&item_lead(0, &[1, 0x0001_8100], 0)));
    assert!(!lead_words(&item_lead(0, &[1, 2], 2)));
    assert!(!lead_words(&[]));
}

#[test]
fn a_cut_list_item_lead_with_an_i32_minus_one_anywhere_is_accepted() {
    let mut bytes = vec![0x11; 9];
    bytes.extend([0xff; 4]);
    bytes.extend([0x22; 3]);
    assert_eq!(item_lead_is_read(&bytes), Ok(true));
}

#[test]
fn a_cut_list_item_lead_of_another_shape_is_refused() {
    let cases: [&[u32]; 5] = [
        &[0, 0x65, 1],
        &[65, 0x65, 1],
        &[1, 0x65, 0x5e, 0x66, 0x5a, 2],
        &[2, 0x68, 0x67, 0x5e, 0x68, 0x9a],
        &[2, 0x68, 0x67, 0x5e, 0x68],
    ];
    for words in cases {
        assert_eq!(
            item_lead_is_read(&item_lead(8, words, 4)),
            Ok(false),
            "{words:?}"
        );
    }
    let mut bytes = item_lead(8, &[1, 0x65, 0x5e, 0x66, 0x5a, 1], 4);
    let last = bytes.len() - 1;
    bytes[last] = 1;
    assert_eq!(item_lead_is_read(&bytes), Ok(false));
    assert_eq!(item_lead_is_read(&item_lead(12, &[], 0)), Ok(false));
}

/// A framed UTF-16 `CString` of `text`.
fn cut_string(text: &str) -> Vec<u8> {
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(text.len()).expect("short text"),
    ];
    for unit in text.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes
}

/// A cut-list item with a property list: a lead of one identifier, ten zero bytes, the property count,
/// `properties` properties and a component declaration.
fn cut_item_with_properties(properties: u32) -> Vec<u8> {
    let mut bytes = item_lead(4, &[1, 0x65, u32::MAX, 0, 0, 1], 10);
    bytes.extend(properties.to_le_bytes());
    for index in 0..properties {
        bytes.extend(cut_string(&format!("n{index}")));
        bytes.extend(cut_string("t"));
        bytes.extend(cut_string("e"));
        bytes.extend([0; 8]);
        bytes.extend(cut_string("v"));
        for word in [1_u32, 1, 0] {
            bytes.extend(word.to_le_bytes());
        }
    }
    bytes.extend(COMPONENT);
    bytes
}

fn read_item_properties(bytes: &[u8]) -> (Result<CutItemLead, Stop>, usize) {
    let mut padded = bytes.to_vec();
    padded.extend([0; 64]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&padded, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &padded, 0, HashMap::new(), 0, None);
    let result = cut_item_properties(&mut reader);
    (result, reader.p)
}

/// A cut-list item whose lead is u32 `1` and `zeros` zero bytes alone, then `properties`
/// properties and a component declaration.
fn cut_item_with_last_word_lead(zeros: usize, properties: u32) -> Vec<u8> {
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.resize(4 + zeros, 0);
    bytes.extend(properties.to_le_bytes());
    for index in 0..properties {
        bytes.extend(cut_string(&format!("n{index}")));
        bytes.extend(cut_string("t"));
        bytes.extend(cut_string("e"));
        bytes.extend([0; 8]);
        bytes.extend(cut_string("v"));
        for word in [1_u32, 1, 0] {
            bytes.extend(word.to_le_bytes());
        }
    }
    bytes.extend(COMPONENT);
    bytes
}

const COMPONENT: &[u8] = b"\xff\xff\x01\x00\x0f\x00moCompFeature_c";

#[test]
fn a_cut_list_item_property_list_ends_at_the_component() {
    for properties in [1_u32, 3, 17] {
        let bytes = cut_item_with_properties(properties);
        let component = bytes.len() - b"\xff\xff\x01\x00\x0f\x00moCompFeature_c".len();
        assert_eq!(
            read_item_properties(&bytes),
            (Ok(CutItemLead::Counted), component),
            "{properties}"
        );
    }
}

#[test]
fn a_cut_list_item_property_list_without_a_component_is_absent() {
    let mut bytes = cut_item_with_properties(2);
    let cut = bytes.len() - COMPONENT.len();
    bytes.truncate(cut);
    bytes.extend([0x11; 8]);
    assert_eq!(read_item_properties(&bytes).0, Ok(CutItemLead::Absent));
}

#[test]
fn a_cut_list_item_property_list_reads_after_u32_one_and_its_zero_bytes_alone() {
    for properties in [1_u32, 4, 17] {
        let bytes = cut_item_with_last_word_lead(10, properties);
        let component = bytes.len() - COMPONENT.len();
        assert_eq!(
            read_item_properties(&bytes),
            (Ok(CutItemLead::LastWord), component),
            "{properties}"
        );
    }
}

#[test]
fn a_cut_list_item_property_probe_retains_no_property_text() {
    // The probe reads the list of both lead forms from one position. Each of the forty properties
    // writes five strings of at least one unit, more text than the retained-byte ceiling of this
    // session, and the probe keeps none of it.
    let bytes = cut_item_with_last_word_lead(10, 40);
    let component = bytes.len() - COMPONENT.len();
    let mut padded = bytes.clone();
    padded.extend([0; 64]);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_retained_bytes = 64;
    let (ctx, _root) = DecodeContext::from_root_bytes(&padded, &arena, &policy).expect("context");
    let mut reader = Reader::new(&ctx, &padded, 0, HashMap::new(), 0, None);
    assert_eq!(cut_item_properties(&mut reader), Ok(CutItemLead::LastWord));
    assert_eq!(reader.p, component);
}

#[test]
fn a_cut_list_item_property_list_of_the_last_word_lead_without_a_component_is_absent() {
    let mut bytes = cut_item_with_last_word_lead(10, 2);
    let cut = bytes.len() - COMPONENT.len();
    bytes.truncate(cut);
    bytes.extend([0x11; 8]);
    assert_eq!(read_item_properties(&bytes).0, Ok(CutItemLead::Absent));
}

#[test]
fn a_cut_list_item_property_list_after_another_word_than_u32_one_is_absent() {
    let mut bytes = cut_item_with_last_word_lead(10, 2);
    bytes[0] = 2;
    assert_eq!(read_item_properties(&bytes).0, Ok(CutItemLead::Absent));
}

#[test]
fn a_cut_list_item_without_a_property_count_or_with_another_lead_is_not_a_property_list() {
    let mut no_count = item_lead(4, &[1, 0x65, u32::MAX, 0, 0, 1], 10);
    no_count.extend(cut_string("a"));
    assert_eq!(read_item_properties(&no_count).0, Ok(CutItemLead::Absent));
    let mut other_lead = item_lead(4, &[1, 0x65, u32::MAX, 0, 0, 2], 10);
    other_lead.extend(1_u32.to_le_bytes());
    other_lead.extend(cut_string("a"));
    assert_eq!(read_item_properties(&other_lead).0, Ok(CutItemLead::Absent));
}

#[test]
fn a_cut_list_tail_word_counts_the_folders_entries() {
    for word in [0, 1, 4, 64] {
        assert!(
            with_reader(&cut_list_tail(word), cut_list_tail_of_count),
            "word {word}"
        );
    }
    for word in [65, u32::MAX] {
        assert!(
            !with_reader(&cut_list_tail(word), cut_list_tail_of_count),
            "word {word}"
        );
    }
}

#[test]
fn a_cut_list_tail_of_another_word_than_two_or_three_needs_no_object_after_it() {
    for word in [0, 1, 4] {
        assert!(
            !with_reader(&cut_list_tail(word), at_cut_list_tail),
            "word {word}"
        );
    }
    for word in [2, 3] {
        assert!(
            with_reader(&cut_list_tail(word), at_cut_list_tail),
            "word {word}"
        );
    }
}

/// Reads a cut-list folder of a file of `version`: its read result, the offset it ended at and the
/// layout assumptions it charged.
fn read_cut_list_folder(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize, Vec<String>) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(version));
    let result = cutlist(&mut reader).map(|_| ());
    let end = reader.p;
    let assumptions = reader.layout_assumptions.clone();
    (result, end, assumptions)
}

#[test]
fn a_cut_list_folder_whose_tail_word_is_one_ends_and_assumes_a_count() {
    let mut bytes = feature_bytes(10000);
    bytes.extend([0; 12]);
    bytes.extend(LIST);
    bytes.extend([0, 0]);
    bytes.extend(cut_list_tail(1));
    let end = bytes.len();
    let (result, at, assumptions) = read_cut_list_folder(&bytes, 10000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(at, end);
    assert!(
        assumptions
            .iter()
            .any(|assumption| assumption.contains("counts the folder's entries")),
        "{assumptions:?}"
    );
}

#[test]
fn a_cut_list_folder_whose_tail_word_is_two_charges_no_assumption() {
    let mut bytes = feature_bytes(10000);
    bytes.extend([0; 12]);
    bytes.extend(LIST);
    bytes.extend([0, 0]);
    bytes.extend(cut_list_tail(2));
    let end = bytes.len();
    let (result, at, assumptions) = read_cut_list_folder(&bytes, 10000);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(at, end);
    assert!(
        !assumptions
            .iter()
            .any(|assumption| assumption.contains("counts the folder's entries")),
        "{assumptions:?}"
    );
}

const SORT_OPTIONS: &[u8] = b"\xff\xff\x01\x00\x16\x00moCutListSortOptions_c";
/// A cut-list sort head with `word` and `six` as its six bytes, then `next`.
fn sort_head(word: u32, six: [u8; 6], next: &[u8]) -> Vec<u8> {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend(six);
    bytes.extend(next);
    bytes
}

#[test]
fn a_solid_body_folder_reads_its_cut_list_sort_head_and_sort_options() {
    for word in [0, 1] {
        let mut bytes = solid_body_folder_feature();
        bytes.extend(sort_head(word, [0; 6], SORT_OPTIONS));
        bytes.extend([0; 10]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let folder = solidfolder(&mut reader).expect("folder");
        assert_eq!(folder.get("sort_word").as_int(), Some(i64::from(word)));
        assert_eq!(reader.p, bytes.len());
    }
}

#[test]
fn a_cut_list_sort_head_holds_word_zero_or_one() {
    for word in [0, 1] {
        let bytes = sort_head(word, [0; 6], SORT_OPTIONS);
        assert_eq!(with_reader(&bytes, cut_list_sort_head), Some(word));
    }
}

#[test]
fn a_cut_list_sort_head_with_another_word_is_not_a_head() {
    let bytes = sort_head(2, [0; 6], SORT_OPTIONS);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
}

#[test]
fn a_cut_list_sort_head_with_a_nonzero_byte_is_not_a_head() {
    let bytes = sort_head(0, [0, 0, 0, 1, 0, 0], SORT_OPTIONS);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
}

#[test]
fn twelve_zero_bytes_are_not_a_cut_list_sort_head() {
    let bytes = sort_head(0, [0; 6], &[0, 0, 0x01, 0x80]);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
}

#[test]
fn a_cut_list_sort_head_cut_short_by_the_stream_end_is_not_a_head() {
    let bytes = sort_head(0, [0; 6], &[0xff]);
    assert_eq!(with_reader(&bytes, cut_list_sort_head), None);
}
