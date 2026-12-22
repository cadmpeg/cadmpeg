// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

fn header_bytes(end_condition: u32, depth: f64) -> Vec<u8> {
    let mut bytes = end_condition.to_le_bytes().to_vec();
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&depth.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes
}

fn header_from(bytes: &[u8]) -> Res<()> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    read_header(&mut reader)?;
    assert_eq!(reader.p, 18);
    Ok(())
}

fn tail_from(words: [u32; 3], native: [u8; 8]) -> Res<[u8; 8]> {
    let mut bytes = words
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    bytes.extend_from_slice(&native);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let value = read_catalog_tail(&mut reader)?;
    assert_eq!(reader.p, 20);
    Ok(value)
}

#[test]
fn header_steps_over_any_end_condition_and_depth() {
    for (end_condition, depth) in [(0, 0.005), (1, 0.0), (2, 0.007)] {
        header_from(&header_bytes(end_condition, depth)).unwrap();
    }
}

#[test]
fn header_checks_guard_and_truncation() {
    let bytes = header_bytes(1, 0.0);
    for end in 0..bytes.len() {
        assert!(header_from(&bytes[..end]).is_err());
    }
    let mut bad = bytes;
    bad[14] = 2;
    assert!(header_from(&bad).is_err());
}

#[test]
fn catalogue_tail_keeps_every_native_cell_byte() {
    for native in [[0; 8], [1; 8], [255; 8], [1, 2, 3, 4, 5, 6, 7, 8]] {
        assert_eq!(tail_from([1, 1, u32::MAX], native).unwrap(), native);
    }
}

#[test]
fn catalogue_tail_checks_its_fixed_words() {
    for index in 0..3 {
        let mut words = [1, 1, u32::MAX];
        words[index] = 2;
        assert!(tail_from(words, [1; 8]).is_err());
    }
}

#[test]
fn suffix_padding_ends_at_the_next_archive_object_or_stream_end() {
    for count in [0, 12, 24, 40, 128] {
        let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
        for next in [&[][..], &[1, 128][..], &[0, 129][..], &declaration[..]] {
            let mut bytes = RECORD_END.to_vec();
            bytes.resize(RECORD_END.len() + count, 0);
            bytes.extend_from_slice(next);
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
            let known = HashMap::from([
                (1, std::sync::Arc::from("moNodeName_c")),
                (256, std::sync::Arc::from("moNodeName_c")),
            ]);
            let mut reader = Reader::new(&ctx, &bytes, 0, known, 1000, None);
            read_record_end(&mut reader).unwrap();
            assert_eq!(reader.p, RECORD_END.len() + count);
        }
    }
}

#[test]
fn suffix_preserves_nonzero_unframed_data_as_a_stopped_record() {
    let bytes = [&RECORD_END[..], &[0, 0, 2, 0]].concat();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 1000, None);
    assert!(read_record_end(&mut reader).is_err());
    assert_eq!(reader.p, RECORD_END.len() + 2);
}

/// A reader over `bytes` that knows `moNodeName_c` at class index 1.
fn with_reader<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    with_version_reader(bytes, None, read)
}

/// [`with_reader`] over a file of `version`.
fn with_version_reader<T>(
    bytes: &[u8],
    version: Option<u32>,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let known = HashMap::from([(1, std::sync::Arc::from("moNodeName_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 1000, version);
    read(&mut reader)
}

fn words(values: [u32; 3]) -> Vec<u8> {
    values.into_iter().flat_map(u32::to_le_bytes).collect()
}

#[test]
fn catalogue_flags_hold_a_flag_and_two_words() {
    for values in [
        [0, 0, 0],
        [1, 1, 1],
        [0, 0x0086_8686, 0x0096_9696],
        [1, u32::MAX, 2],
    ] {
        let bytes = words(values);
        assert_eq!(
            with_reader(&bytes, |r| read_catalog_words(r).map(|()| r.p)),
            Ok(12),
            "{values:?}"
        );
    }
}

/// Whether `ends_after_catalogue_names` took the form over `bytes`, where it leaves the reader and
/// the layout assumptions it recorded.
fn close_absent_from(bytes: &[u8]) -> (bool, usize, Vec<String>) {
    with_reader(bytes, |r| {
        let took = ends_after_catalogue_names(r);
        let at = r.p;
        (took, at, std::mem::take(&mut r.layout_assumptions))
    })
}

/// A named object: two node words of class index 1 and an empty `CString`.
fn named_object(first: u16, second: u16) -> Vec<u8> {
    let mut bytes = first.to_le_bytes().to_vec();
    bytes.extend(second.to_le_bytes());
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn a_catalogue_record_ends_after_its_two_strings_before_an_object_or_the_stream_end() {
    let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
    let mut tagged = 0x8001_u16.to_le_bytes().to_vec();
    tagged.extend([0; 4]);
    for next in [
        &declaration[..],
        &tagged[..],
        &named_object(0x8001, 0x8001)[..],
        &[][..],
    ] {
        assert_eq!(
            close_absent_from(next),
            (true, 0, [CLOSE_ABSENT_ASSUMED.to_owned()].to_vec()),
            "{next:?}"
        );
    }
}

#[test]
fn a_catalogue_record_that_writes_its_close_does_not_end_after_its_two_strings() {
    let mut closed = 0_u32.to_le_bytes().to_vec();
    closed.extend(0.01_f64.to_le_bytes());
    closed.extend([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    closed.extend([255, 255, 1, 0, 12, 0]);
    closed.extend(b"moNodeName_c");
    let mut zeros = vec![0; 12];
    zeros.extend([1, 128]);
    for bytes in [closed, zeros, vec![0; 12], vec![1, 0]] {
        assert_eq!(
            close_absent_from(&bytes),
            (false, 0, Vec::new()),
            "{bytes:?}"
        );
    }
}

#[test]
fn a_named_object_ends_a_record_after_its_two_strings() {
    // The first node word names no class, and the second names the name object.
    assert!(close_absent_from(&named_object(0x8002, 0x8001)).0);
    // Neither node word names the name object.
    assert!(!close_absent_from(&named_object(0x8002, 0x8003)).0);
    // The first node word carries no class tag.
    assert!(!close_absent_from(&named_object(0x0002, 0x8001)).0);
}

/// Where `take_short_catalog_prefix` leaves the reader in a file of `version`, whether it took the
/// prefix, and the layout assumptions it recorded.
fn short_prefix_at(bytes: &[u8], version: u32) -> (bool, usize, Vec<String>) {
    with_version_reader(bytes, Some(version), |r| {
        let took = take_short_catalog_prefix(r);
        let at = r.p;
        (took, at, std::mem::take(&mut r.layout_assumptions))
    })
}

#[test]
fn a_catalogue_prefix_ends_at_the_sentinel_before_an_object_or_the_stream_end() {
    let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
    let mut tagged = words([1, 1, u32::MAX]);
    tagged.extend(0x8001_u16.to_le_bytes());
    tagged.extend([0, 0, 0, 0]);
    for bytes in [
        words([1, 1, u32::MAX]),
        [&words([1, 1, u32::MAX])[..], &declaration[..]].concat(),
        tagged,
    ] {
        assert_eq!(
            short_prefix_at(&bytes, 9000),
            (true, 12, [SHORT_PREFIX_ASSUMED.to_owned()].to_vec()),
            "{bytes:?}"
        );
    }
}

#[test]
fn a_catalogue_prefix_keeps_its_native_bytes_when_a_cstring_follows_or_no_object_does() {
    let mut native_then_cstring = words([1, 1, u32::MAX]);
    native_then_cstring.extend(0x8001_u16.to_le_bytes());
    native_then_cstring.extend([0; 6]);
    native_then_cstring.extend([0xff, 0xfe, 0xff, 0x00]);
    let mut other_bytes = words([1, 1, u32::MAX]);
    other_bytes.extend([0x11, 0x22, 0x33, 0x44]);
    for bytes in [native_then_cstring, other_bytes, words([1, 1, 0])] {
        assert_eq!(
            short_prefix_at(&bytes, 9000),
            (false, 0, Vec::new()),
            "{bytes:?}"
        );
    }
}

#[test]
fn a_catalogue_prefix_ends_at_its_sentinel_only_below_swversion_10000() {
    let bytes = words([1, 1, u32::MAX]);
    for version in [10000, 11000, 16000] {
        assert_eq!(
            short_prefix_at(&bytes, version),
            (false, 0, Vec::new()),
            "{version}"
        );
    }
}

#[test]
fn catalogue_flags_with_a_flag_above_one_stop() {
    let bytes = words([2, 0, 0]);
    assert!(with_reader(&bytes, read_catalog_words).is_err());
    assert!(with_reader(&bytes[..8], read_catalog_words).is_err());
}

/// `word`, `zeros` zero bytes and `next` after a record's f64.
fn record_end(word: u32, zeros: usize, next: &[u8]) -> Vec<u8> {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.resize(4 + zeros, 0);
    bytes.extend_from_slice(next);
    bytes
}

/// The reader position after `read_record_end` reads `bytes`.
fn record_end_from(bytes: &[u8]) -> Res<usize> {
    with_reader(bytes, |r| read_record_end(r).map(|()| r.p))
}

#[test]
fn a_record_ends_with_u32_one_and_eight_zero_bytes_before_an_object_or_the_stream_end() {
    let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
    for next in [&[][..], &[1, 128][..], &declaration[..]] {
        let bytes = record_end(1, 8, next);
        assert_eq!(record_end_from(&bytes), Ok(12), "{next:?}");
    }
}

#[test]
fn zero_bytes_after_a_record_end_reach_the_next_object_or_the_stream_end() {
    assert_eq!(record_end_from(&record_end(1, 12, &[1, 128])), Ok(16));
    assert_eq!(record_end_from(&record_end(1, 16, &[])), Ok(20));
}

#[test]
fn a_record_end_needs_u32_one_its_zero_bytes_and_an_object_after_them() {
    for bytes in [
        record_end(1, 7, &[1, 128]),
        record_end(2, 8, &[1, 128]),
        record_end(1, 8, &[0xab, 0x00, 0x00]),
    ] {
        assert!(record_end_from(&bytes).is_err(), "{bytes:?}");
    }
}

/// `lead` bytes and `next` after a record's f64, where the record writes no u32 `1`.
fn record_lead(lead: &[u8], next: &[u8]) -> Vec<u8> {
    let mut bytes = lead.to_vec();
    bytes.extend_from_slice(next);
    bytes
}

#[test]
fn a_record_end_without_its_word_is_bytes_of_zero_and_one_before_the_next_object() {
    for lead in [&[0][..], &[1][..], &[0; 16][..], &[0; 39][..], &[0; 63][..]] {
        let bytes = record_lead(lead, &[1, 128]);
        assert_eq!(record_end_from(&bytes), Ok(lead.len()), "{lead:?}");
    }
    let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
    assert_eq!(
        record_end_from(&record_lead(&[0; 39], &declaration)),
        Ok(39)
    );
    assert_eq!(
        record_end_from(&record_lead(&[0, 1, 0, 1], &[1, 128])),
        Ok(4)
    );
}

#[test]
fn a_record_end_without_its_word_refuses_a_far_object_another_byte_and_a_missing_object() {
    // The next object stands farther than the record's lead can reach.
    let far = record_lead(&[0; 64], &[1, 128]);
    assert!(record_end_from(&far).is_err());
    // A byte above one does not end a record.
    let other = record_lead(&[0, 0, 2, 0], &[1, 128]);
    assert!(record_end_from(&other).is_err());
    // Nothing follows the record's f64.
    assert!(record_end_from(&[]).is_err());
}

#[test]
fn a_record_end_without_its_word_can_run_to_the_stream_end() {
    assert_eq!(record_end_from(&[0; 8]), Ok(8));
    assert_eq!(record_end_from(&[0; 47]), Ok(47));
    assert!(record_end_from(&[0; 65]).is_err());
}

#[test]
fn a_thread_pitch_can_stand_after_twenty_zero_bytes_of_a_record_end() {
    let mut lead = vec![0; 20];
    lead.extend_from_slice(&0.00125_f64.to_le_bytes());
    lead.extend_from_slice(&1_u32.to_le_bytes());
    lead.extend_from_slice(&[0; 11]);
    assert_eq!(
        record_end_from(&record_lead(&lead, &[1, 128])),
        Ok(lead.len())
    );
    let mut farther = vec![0; 24];
    farther.extend_from_slice(&lead[20..]);
    assert!(record_end_from(&record_lead(&farther, &[1, 128])).is_err());
}

#[test]
fn a_record_end_without_its_word_states_its_reading_as_an_assumption() {
    let read = |bytes: &[u8]| {
        with_reader(bytes, |r| {
            let result = read_record_end(r);
            (result.is_ok(), r.layout_assumptions.len())
        })
    };
    assert_eq!(read(&record_end(1, 8, &[1, 128])), (true, 0));
    assert_eq!(read(&record_lead(&[0; 16], &[1, 128])), (true, 1));
}

/// Reads `bytes` as the bytes after an instance table; returns where the reader stands.
fn instance_tail_from(bytes: &[u8]) -> Res<usize> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    read_instance_tail(&mut reader)?;
    Ok(reader.p)
}

/// `zeros` zero bytes, the little-endian u32 `flag` and an empty `CString`.
fn instance_tail_bytes(zeros: usize, flag: u32) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    bytes.extend(flag.to_le_bytes());
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn an_instance_tail_reads_a_flag_after_forty_eight_zero_bytes() {
    for flag in [0, 1] {
        assert_eq!(instance_tail_from(&instance_tail_bytes(48, flag)), Ok(52));
    }
}

#[test]
fn an_instance_tail_refuses_another_flag_or_a_short_zero_run() {
    assert!(matches!(
        instance_tail_from(&instance_tail_bytes(48, 2)),
        Err(crate::carchive::reader::Stop::Bad(_))
    ));
    assert!(matches!(
        instance_tail_from(&instance_tail_bytes(44, 1)),
        Err(crate::carchive::reader::Stop::Bad(_))
    ));
}

/// Four zero bytes, the little-endian u32 `first`, 40 zero bytes, the little-endian u32 `flag` and
/// an empty `CString`.
fn instance_tail_words(first: u32, flag: u32) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend(first.to_le_bytes());
    bytes.resize(48, 0);
    bytes.extend(flag.to_le_bytes());
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn an_instance_tail_reads_a_flag_word_among_its_zero_bytes() {
    for (first, flag) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert_eq!(
            instance_tail_from(&instance_tail_words(first, flag)),
            Ok(52),
            "{first} {flag}"
        );
    }
}

#[test]
fn a_flag_word_among_the_instance_tail_zero_bytes_states_its_reading_as_an_assumption() {
    let read = |first: u32| {
        with_reader(&instance_tail_words(first, 0), |r| {
            let result = read_instance_tail(r);
            (result.is_ok(), r.layout_assumptions.len())
        })
    };
    assert_eq!(read(0), (true, 0));
    assert_eq!(read(1), (true, 1));
}

#[test]
fn an_instance_tail_refuses_a_first_flag_above_one() {
    assert!(matches!(
        instance_tail_from(&instance_tail_words(2, 0)),
        Err(crate::carchive::reader::Stop::Bad(_))
    ));
}

/// A face form after a mark record: the u32 `word`, a `moSingleFaceRef_w` object (class index 1)
/// holding a back-reference, its support when `support`, two identifiers, the f64 `depth` and the
/// u32 `one`, then an empty `CString`. Returns the bytes and the offset of the `CString`.
fn face_form_bytes(word: u32, support: bool, depth: f64, one: u32) -> (Vec<u8>, usize) {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend(5_u16.to_le_bytes());
    if support {
        bytes.extend(crate::test_support::carchive::face_support_9000());
    }
    bytes.extend(0x17c_u32.to_le_bytes());
    bytes.extend(0x240_u32.to_le_bytes());
    bytes.extend(depth.to_le_bytes());
    bytes.extend(one.to_le_bytes());
    let end = bytes.len();
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    (bytes, end)
}

/// Runs `read_face_form` over `bytes` in a file of `swVersion` 9000 with `class` at class index 1.
fn face_form_from(bytes: &[u8], class: &str) -> (Res<bool>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let known = HashMap::from([(1, std::sync::Arc::<str>::from(class))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(9000));
    let result = read_face_form(&mut reader);
    (result, reader.p)
}

#[test]
fn a_face_form_reads_its_face_support_identifiers_and_header_end() {
    for word in [0, 1] {
        let (bytes, end) = face_form_bytes(word, true, 0.0, 1);
        assert_eq!(
            face_form_from(&bytes, "moSingleFaceRef_w"),
            (Ok(true), end),
            "{word}"
        );
    }
}

#[test]
fn a_face_form_needs_its_word_face_reference_support_and_header_end() {
    let (bytes, _) = face_form_bytes(2, true, 0.0, 1);
    assert_eq!(face_form_from(&bytes, "moSingleFaceRef_w"), (Ok(false), 0));
    let (bytes, _) = face_form_bytes(1, true, 0.0, 1);
    assert_eq!(face_form_from(&bytes, "moSingleEdgeRef_w"), (Ok(false), 0));
    for (support, depth, one) in [(false, 0.0, 1), (true, 0.5, 1), (true, 0.0, 0)] {
        let (bytes, _) = face_form_bytes(1, support, depth, one);
        let (result, _) = face_form_from(&bytes, "moSingleFaceRef_w");
        assert!(
            matches!(result, Err(crate::carchive::reader::Stop::Bad(_))),
            "{support} {depth} {one}: {result:?}"
        );
    }
}

/// Reads `bytes` as the close after a record's two `CString` values: whether it read, where the
/// reader stands and the layout assumptions it recorded.
fn close_from(bytes: &[u8]) -> (bool, usize, Vec<String>) {
    with_reader(bytes, |r| {
        let result = read_close(r);
        let at = r.p;
        (
            result.is_ok(),
            at,
            std::mem::take(&mut r.layout_assumptions),
        )
    })
}

#[test]
fn a_close_cut_short_by_the_end_of_the_stream_ends_the_record_there() {
    for zeros in 4..CLOSE_LEN {
        let bytes = vec![0; zeros];
        assert_eq!(
            close_from(&bytes),
            (true, zeros, [CLOSE_TRUNCATED_ASSUMED.to_owned()].to_vec()),
            "{zeros}"
        );
    }
}

#[test]
fn a_close_that_writes_its_words_is_read_whole() {
    let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
    let mut bytes = 0_u32.to_le_bytes().to_vec();
    bytes.extend(0.01_f64.to_le_bytes());
    bytes.extend(RECORD_END);
    let end = bytes.len();
    bytes.extend(declaration);
    assert_eq!(close_from(&bytes), (true, end, Vec::new()));
}

#[test]
fn a_close_whose_remaining_bytes_are_not_zero_is_no_cut_close() {
    let mut bytes = vec![0; 4];
    bytes.extend([0, 0, 2, 0]);
    let (read, _, assumptions) = close_from(&bytes);
    assert!(!read);
    assert!(assumptions.is_empty());
}

#[test]
fn body_scope_keeps_pointer_and_identifier_only_forms() {
    use crate::test_support::carchive::declaration;

    for explicit in [false, true] {
        let mut bytes = Vec::new();
        if explicit {
            bytes.extend(1_u16.to_le_bytes());
            bytes.extend(declaration("moCompSolidBody_c"));
            bytes.extend(declaration("moUnitComponent_c"));
            bytes.extend([2, 0, 0, 0]);
            bytes.extend([0; 39]);
            bytes.extend([0xff; 16]);
            bytes.extend([0; 22]);
        }
        bytes.extend(2_u32.to_le_bytes());
        for word in [103_u32, 107, 27, 109, 53, 1] {
            bytes.extend(word.to_le_bytes());
        }
        let end = bytes.len();
        bytes.extend(declaration("moPMarkRecord_c"));
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(16000));
        let scope = read_body_scope(&mut reader).unwrap();
        assert_eq!(reader.p, end);
        assert_eq!(scope.get("ids"), &V::List(vec![V::Int(103), V::Int(107)]));
        assert_eq!(
            scope.get("words"),
            &V::List(vec![V::Int(27), V::Int(109), V::Int(53), V::Int(1)])
        );
        if explicit {
            assert!(matches!(scope.get("bodies"), V::List(bodies) if bodies.len() == 1));
        } else {
            assert_eq!(scope.get("bodies"), &V::None);
        }
    }
}

#[test]
fn catalogue_tail_flags_can_be_zero() {
    for words in [[0, 0, u32::MAX], [0, 1, u32::MAX], [1, 0, u32::MAX]] {
        assert_eq!(tail_from(words, [3; 8]).unwrap(), [3; 8], "{words:?}");
    }
}

/// An instance list that opens with `word`, then its `keys` each with f64
/// 0.022, then `zeros`.
fn instance_list(word: u32, keys: &[u32], zeros: &[u8]) -> Vec<u8> {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend_from_slice(&u32::try_from(keys.len()).unwrap().to_le_bytes());
    for key in keys {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&0.022_f64.to_le_bytes());
    }
    bytes.extend_from_slice(zeros);
    bytes
}

fn instances_from(bytes: &[u8]) -> (Res<Vec<V>>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    let value = read_instances(&mut reader);
    (value, reader.p)
}

#[test]
fn an_instance_list_can_hold_u32_one_in_its_zero_bytes_after_either_word() {
    let mut flagged = vec![0; 52];
    flagged[4] = 1;
    for (word, zeros) in [
        (0, vec![0; 52]),
        (2, vec![0; 52]),
        (2, flagged.clone()),
        (0, flagged.clone()),
    ] {
        let bytes = instance_list(word, &[9, 6, 3, 0], &zeros);
        let (read, end) = instances_from(&bytes);
        assert_eq!(read.map(|keys| keys.len()).ok(), Some(4), "{word}");
        assert_eq!(end, bytes.len());
    }
    // Only words `0` and `2` open a list.
    assert!(instances_from(&instance_list(1, &[9], &[0; 52])).0.is_err());
}

fn pitch_end(bytes: &[u8]) -> usize {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    skip_pitch(&mut reader).unwrap();
    reader.p
}

#[test]
fn a_thread_pitch_and_u32_one_can_close_the_record() {
    for lead in [0, 4, 8] {
        for word in [0_u32, 1] {
            let mut bytes = vec![0; lead];
            bytes.extend_from_slice(&0.001_25_f64.to_le_bytes());
            bytes.extend_from_slice(&word.to_le_bytes());
            bytes.extend_from_slice(&[0; 8]);
            assert_eq!(pitch_end(&bytes), lead + 12, "{lead} {word}");
        }
    }
    // No pitch: a value of a metre or more, or another word after it.
    let mut long = 1.5_f64.to_le_bytes().to_vec();
    long.extend_from_slice(&1_u32.to_le_bytes());
    assert_eq!(pitch_end(&long), 0);
    let mut other = 0.001_25_f64.to_le_bytes().to_vec();
    other.extend_from_slice(&2_u32.to_le_bytes());
    assert_eq!(pitch_end(&other), 0);
}

#[test]
fn a_thread_pitch_can_end_the_record_at_the_next_object() {
    for lead in [0, 8] {
        let mut bytes = vec![0; lead];
        bytes.extend_from_slice(&0.001_f64.to_le_bytes());
        bytes.extend_from_slice(&[1, 128, 0, 0]);
        let end = with_reader(&bytes, |r| skip_pitch(r).map(|()| r.p));
        assert_eq!(end, Ok(lead + 8), "{lead}");
    }
}

#[test]
fn bytes_of_zero_and_one_after_a_pitch_need_no_word_alignment() {
    let mut lead = vec![0; 20];
    lead.extend_from_slice(&0.001_27_f64.to_le_bytes());
    lead.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0, 0]);
    let bytes = record_lead(&lead, &[1, 128]);
    assert_eq!(record_end_from(&bytes), Ok(lead.len()));
}

#[test]
fn a_zero_suffix_ends_before_the_tag_that_a_nested_object_follows() {
    // `00 8c` reads as a tag of class 0xc00; `8c 81` is the sketch feature and `04 80` its name.
    let mut bytes = vec![0; 8];
    bytes.extend_from_slice(&[0x8c, 0x81, 0x04, 0x80, 0xff, 0xfe, 0xff, 0]);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let known = HashMap::from([
        (0xc00, "sgSkOffsetDim".into()),
        (0x18c, "moProfileFeature_c".into()),
        (4, "moNodeName_c".into()),
    ]);
    let mut reader = Reader::new(&ctx, &bytes, 0, known, 0x2000, Some(14000));
    super::read_zero_suffix(&mut reader, "hole suffix").expect("the suffix reads");
    assert_eq!(reader.p, 8);
}
