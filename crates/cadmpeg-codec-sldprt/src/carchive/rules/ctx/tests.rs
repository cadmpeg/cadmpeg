//! Byte-level tests of the context rules.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::super::reader::{ComponentPath, Reader, V};
use crate::test_support::carchive::{
    inline_declaration, old_context_component, put_empty_cstring, put_u32, reader_over,
};

/// A Unicode `CString` of `text`.
fn put_cstring(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, u8::try_from(text.len()).expect("short")]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
}

#[test]
fn a_nested_external_feature_ends_with_its_minus_one() {
    let mut bytes = inline_declaration("moCStringHandle_c");
    put_cstring(&mut bytes, "path");
    bytes.extend_from_slice(&0x8000_u16.to_le_bytes());
    put_cstring(&mut bytes, "title");
    bytes.extend_from_slice(&[3, 0, 0]);
    put_u32(&mut bytes, 0x6a5e_4725);
    for _ in 0..3 {
        put_empty_cstring(&mut bytes);
    }
    bytes.push(0);
    put_empty_cstring(&mut bytes);
    put_u32(&mut bytes, u32::MAX);
    bytes.push(0);
    put_u32(&mut bytes, 0x18);
    bytes.extend_from_slice(&0x8000_u16.to_le_bytes());
    put_cstring(&mut bytes, "instance");
    put_u32(&mut bytes, u32::MAX);
    let end = bytes.len();
    put_u32(&mut bytes, 0xa6);
    put_cstring(&mut bytes, "Default");
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let value = super::extfeature(&mut reader).expect("external feature");
    assert_eq!(value.get("b0"), &V::from(u32::MAX));
    assert_eq!(reader.p, end);
}
/// An inline class declaration: the new-class tag, the schema word and the
/// framed class name.
fn declare(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The empty Unicode `CString`.
const EMPTY_STRING: [u8; 4] = [0xff, 0xfe, 0xff, 0];

/// A history item of `class` whose pointer opens a `moChainComponent_c` that
/// names a `moReferenceChain_c` holding an empty `moExtFeatureList_c`,
/// followed by `number`.
fn chain_item(class: &str, number: u32) -> Vec<u8> {
    let mut bytes = declare(class);
    bytes.extend_from_slice(&[0, 0]);
    for value in [1_u32, 0x4000_0000, 0xffff_ffff, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&EMPTY_STRING);
    bytes.extend(declare("moChainComponent_c"));
    bytes.extend_from_slice(&[2, 0]);
    bytes.extend(declare("moReferenceChain_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declare("moExtFeatureList_c"));
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&EMPTY_STRING);
    bytes.extend_from_slice(&0xffff_ffff_u32.to_le_bytes());
    bytes.extend_from_slice(&number.to_le_bytes());
    bytes
}

/// The reader position after the object `class` at the start of `bytes`, or
/// the reader's error.
fn read_object(bytes: &[u8], class: &str) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(10000));
    reader
        .ptr(Some(&[class]))
        .map_err(|stop| format!("{stop:?}"))?;
    Ok(reader.p)
}

#[test]
fn a_history_component_item_reads_through_its_chain_component() {
    let bytes = chain_item("moHistoryCompItemData_c", 203);
    assert_eq!(
        read_object(&bytes, "moHistoryCompItemData_c"),
        Ok(bytes.len())
    );
}

#[test]
fn a_history_component_item_followed_by_another_object_stops_at_its_end() {
    let mut bytes = chain_item("moHistoryCompItemData_c", 260);
    let end = bytes.len();
    bytes.extend_from_slice(&[0xaa; 6]);
    assert_eq!(read_object(&bytes, "moHistoryCompItemData_c"), Ok(end));
}

#[test]
fn a_chain_component_that_does_not_open_with_u16_two_is_refused() {
    let mut bytes = chain_item("moHistoryCompItemData_c", 203);
    let at = declare("moHistoryCompItemData_c").len()
        + 2
        + 16
        + EMPTY_STRING.len()
        + declare("moChainComponent_c").len();
    bytes[at] = 3;
    assert!(read_object(&bytes, "moHistoryCompItemData_c").is_err());
}

#[test]
fn the_component_and_feature_items_share_one_layout() {
    let component = chain_item("moHistoryCompItemData_c", 1);
    let feature = chain_item("moHistoryFeatItemData_c", 1);
    assert_eq!(component.len(), feature.len());
    assert_eq!(
        read_object(&feature, "moHistoryFeatItemData_c"),
        Ok(feature.len())
    );
}

use super::extfeature;
use crate::carchive::reader::Stop;

/// A framed UTF-16 `CString` of `text`.
fn cstring(text: &str) -> Vec<u8> {
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(text.len()).expect("short text"),
    ];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// A `moExtFeature_c` object with null path and title pointers: the three
/// bytes, the time stamp, three strings, `byte_and_string` (the zero byte and
/// the `CString` before the i32 `-1`, when a file writes them), i32 `-1`, a
/// zero byte, a u32, a null instance pointer, u16 `0` and `last`.
fn ext_feature_bytes(byte_and_string: bool, last: u32) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[3, 0, 0]);
    bytes.extend_from_slice(&0x1234_5678_u32.to_le_bytes());
    for text in ["a", "", "b"] {
        bytes.extend(cstring(text));
    }
    if byte_and_string {
        bytes.push(0);
        bytes.extend(cstring("c"));
    }
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.push(0);
    bytes.extend_from_slice(&24_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&last.to_le_bytes());
    bytes
}

/// Reads the `moExtFeature_c` object at the start of `bytes`; returns its
/// last word and where the read ended.
fn read_ext_feature(bytes: &[u8]) -> Result<(i64, usize), Stop> {
    read_ext_feature_of(bytes, 11000)
}

/// [`read_ext_feature`] in a file of swVersion `version`.
fn read_ext_feature_of(bytes: &[u8], version: u32) -> Result<(i64, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let object = extfeature(&mut reader)?;
    let last = object.get("b0").as_int().expect("a word");
    Ok((last, reader.p))
}

#[test]
fn an_ext_feature_holds_a_byte_and_a_string_before_its_minus_one() {
    let bytes = ext_feature_bytes(true, 7);
    assert_eq!(read_ext_feature(&bytes), Ok((7, bytes.len())));
}

#[test]
fn an_ext_feature_may_write_its_minus_one_after_the_three_strings() {
    let bytes = ext_feature_bytes(false, 7);
    assert_eq!(read_ext_feature(&bytes), Ok((7, bytes.len())));
}

#[test]
fn an_ext_feature_with_another_word_where_the_minus_one_stands_stops() {
    let mut bytes = ext_feature_bytes(false, 7);
    let at = bytes.len() - (4 + 1 + 4 + 2 + 2 + 4);
    bytes[at..at + 4].copy_from_slice(&5_u32.to_le_bytes());
    assert!(matches!(read_ext_feature(&bytes), Err(Stop::Bad(_))));
}

fn two_string_ext_feature(last: u32) -> Vec<u8> {
    let mut bytes = ext_feature_bytes(false, last);
    let third = 4 + 3 + 4 + cstring("a").len() + cstring("").len();
    drop(bytes.drain(third..third + cstring("b").len()));
    bytes
}

#[test]
fn an_ext_feature_can_end_its_string_fields_at_the_second_value() {
    let bytes = two_string_ext_feature(19);
    assert_eq!(read_ext_feature(&bytes), Ok((19, bytes.len())));
}

#[test]
fn a_two_string_ext_feature_requires_the_minus_one_sentinel() {
    let mut bytes = two_string_ext_feature(19);
    let sentinel = 4 + 3 + 4 + cstring("a").len() + cstring("").len();
    bytes[sentinel..sentinel + 4].copy_from_slice(&5_u32.to_le_bytes());
    assert!(matches!(read_ext_feature(&bytes), Err(Stop::Bad(_))));
}

/// [`two_string_ext_feature`] without its second, empty string.
fn one_string_ext_feature(last: u32) -> Vec<u8> {
    let mut bytes = two_string_ext_feature(last);
    let second = 4 + 3 + 4 + cstring("a").len();
    drop(bytes.drain(second..second + cstring("").len()));
    bytes
}

#[test]
fn an_ext_feature_below_9000_can_end_its_string_fields_at_the_first_value() {
    let bytes = one_string_ext_feature(19);
    for version in [4700, 5000, 6000, 7000, 8000] {
        assert_eq!(
            read_ext_feature_of(&bytes, version),
            Ok((19, bytes.len())),
            "{version}"
        );
    }
}

#[test]
fn a_one_string_ext_feature_from_9000_stops() {
    let bytes = one_string_ext_feature(19);
    assert!(matches!(
        read_ext_feature_of(&bytes, 9000),
        Err(Stop::Bad(_))
    ));
}

/// The head of a `moContextChainComponent_c` body: u16 `2`, null chain and component pointers, u16
/// `0`, kind `4`, u32 `1`, flag `0`, identifier `0x6a` twice and the u32 after it.
fn context_head() -> Vec<u8> {
    let mut bytes = vec![2, 0, 0, 0, 0, 0, 0, 0, 4, 0];
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x6a);
    put_u32(&mut bytes, 0x6a);
    put_u32(&mut bytes, 0x2712);
    bytes
}

/// A form A body: the head, 24 bytes (u32 `1` at +4), sixteen `ff` bytes and `tail` zero bytes.
fn form_a_context(tail: usize) -> Vec<u8> {
    let mut bytes = context_head();
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0; 16]);
    bytes.extend_from_slice(&[0xff; 16]);
    bytes.resize(bytes.len() + tail, 0);
    bytes
}

/// An old-form context component body with `flag` in its lead that holds a `moCStringHandle_c`
/// in place.
fn old_form_context(flag: u32) -> Vec<u8> {
    let mut entity = inline_declaration("moCStringHandle_c");
    put_cstring(&mut entity, "e");
    old_context_component(4, flag, &entity)
}

/// Reads the context component body at the start of `bytes` in a file of `swVersion` `version`;
/// returns its value and where the read ended.
fn read_context(bytes: &[u8], version: u32) -> Result<(V, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let value = super::contextcomp(&mut reader)?;
    Ok((value, reader.p))
}

#[test]
fn form_a_ends_eight_zero_bytes_after_its_ff_run_at_11000_and_sixteen_at_12000() {
    for (version, tail) in [(11000, 8), (12000, 16)] {
        let mut bytes = form_a_context(tail);
        let end = bytes.len();
        // The owner's zero byte and a class declaration.
        bytes.extend_from_slice(&[0, 0xff, 0xff]);
        assert_eq!(
            read_context(&bytes, version).map(|(_, end)| end),
            Ok(end),
            "{version}"
        );
    }
}

#[test]
fn form_a_keeps_twenty_bytes_after_its_ff_run_in_other_versions() {
    for version in [10000, 13000] {
        let bytes = form_a_context(20);
        assert_eq!(
            read_context(&bytes, version).map(|(_, end)| end),
            Ok(bytes.len()),
            "{version}"
        );
    }
}

#[test]
fn a_form_a_tail_that_is_not_zero_or_is_the_shorter_tail_of_11000_at_12000_is_refused() {
    let mut bytes = form_a_context(8);
    let last = bytes.len() - 1;
    bytes[last] = 1;
    bytes.extend_from_slice(&[0; 4]);
    assert!(matches!(read_context(&bytes, 11000), Err(Stop::Bad(_))));
    let mut bytes = form_a_context(8);
    bytes.extend_from_slice(&[0, 0xff, 0xff, 1, 0]);
    bytes.extend_from_slice(&[0; 8]);
    assert!(matches!(read_context(&bytes, 12000), Err(Stop::Bad(_))));
}

#[test]
fn an_old_form_lead_can_write_u32_one_where_zero_bytes_stand() {
    for (version, flag) in [(10000, 0), (10000, 1), (9000, 1)] {
        let bytes = old_form_context(flag);
        let (value, end) = read_context(&bytes, version).expect("a context component");
        assert_eq!(end, bytes.len(), "{version} {flag}");
        assert!(
            matches!(value.get("entity"), V::Ptr(entity) if entity.obj_class() == Some("moCStringHandle_c")),
            "{version} {flag}"
        );
    }
}

#[test]
fn an_old_form_lead_with_another_word_or_from_11000_is_refused() {
    for (version, flag) in [(10000, 2), (11000, 0)] {
        let bytes = old_form_context(flag);
        assert!(
            matches!(read_context(&bytes, version), Err(Stop::Bad(_))),
            "{version} {flag}"
        );
    }
}

#[test]
fn an_ext_feature_can_write_a_fourth_string_before_its_minus_one() {
    let bytes = four_string_ext_feature(false);
    assert_eq!(read_ext_feature(&bytes), Ok((9, bytes.len())));
}

#[test]
fn an_ext_feature_with_a_byte_and_a_string_after_a_fourth_string_is_refused() {
    let bytes = four_string_ext_feature(true);
    assert!(matches!(read_ext_feature(&bytes), Err(Stop::Bad(_))));
}

/// An external feature with a fourth `CString` after its three strings, then, when `extra`, a zero
/// byte and a further `CString` before its i32 `-1`.
fn four_string_ext_feature(extra: bool) -> Vec<u8> {
    let mut bytes = ext_feature_bytes(extra, 9);
    let fourth = 4 + 3 + 4 + cstring("a").len() + cstring("").len() + cstring("b").len();
    let tail = bytes.split_off(fourth);
    bytes.extend(cstring(""));
    bytes.extend(tail);
    bytes
}

/// A component of `class` whose context component (class tag `0x8002` once declared) holds
/// `entity` in place, then `after`; and where the context component ends.
fn component_with_entity_in_place(class: &str, entity: &[u8], after: &[u8]) -> (Vec<u8>, usize) {
    let mut bytes = declare(class);
    bytes.extend(declare("moContextChainComponent_c"));
    bytes.extend(old_context_component(4, 0, entity));
    let end = bytes.len();
    bytes.extend_from_slice(after);
    (bytes, end)
}

/// `lead` and the tag of a further context component.
fn next_context(lead: &[u8]) -> Vec<u8> {
    let mut bytes = lead.to_vec();
    bytes.extend_from_slice(&0x8002_u16.to_le_bytes());
    bytes
}

/// A declared `moCStringHandle_c`.
fn string_handle() -> Vec<u8> {
    let mut bytes = declare("moCStringHandle_c");
    put_cstring(&mut bytes, "e");
    bytes
}

/// A declared `moEdgeRef_c` with no hops and its eight-byte trailer.
fn edge_reference() -> Vec<u8> {
    let mut bytes = declare("moEdgeRef_c");
    for value in [1, 0, 0, 0x200, 7] {
        put_u32(&mut bytes, value);
    }
    bytes.extend_from_slice(&[
        0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2,
        0x54,
    ]);
    bytes.extend_from_slice(&[0; 2 + 8]);
    bytes
}

/// Where the read of the object of `class` at the start of `bytes` ends in a file of `version`.
fn read_object_at(bytes: &[u8], class: &str, version: u32) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    reader.ptr(Some(&[class]))?;
    Ok(reader.p)
}

#[test]
fn a_face_whose_context_component_holds_it_ends_before_the_next_context_component() {
    for lead in [[0, 0, 1, 0], [0, 0, 0, 0]] {
        let (bytes, end) =
            component_with_entity_in_place("moCompFace_c", &string_handle(), &next_context(&lead));
        assert_eq!(
            read_object_at(&bytes, "moCompFace_c", 10000),
            Ok(end),
            "{lead:?}"
        );
    }
}

#[test]
fn a_face_whose_context_component_holds_it_keeps_its_byte_and_null_pointer_before_other_bytes() {
    let (bytes, end) =
        component_with_entity_in_place("moCompFace_c", &string_handle(), &[0, 0, 0, 0xaa, 0xaa]);
    assert_eq!(read_object_at(&bytes, "moCompFace_c", 10000), Ok(end + 3));
}

#[test]
fn an_edge_whose_context_component_holds_it_ends_before_the_edge_context_lead() {
    for (version, lead) in [(10000, 64), (9000, 60)] {
        let (bytes, end) = component_with_entity_in_place(
            "moCompEdge_c",
            &edge_reference(),
            &next_context(&[0; 64][..lead]),
        );
        assert_eq!(
            read_object_at(&bytes, "moCompEdge_c", version),
            Ok(end),
            "{version}"
        );
    }
}

#[test]
fn an_edge_with_the_narrow_lead_from_10000_keeps_its_byte_and_null_pointer() {
    let (bytes, end) =
        component_with_entity_in_place("moCompEdge_c", &edge_reference(), &next_context(&[0; 60]));
    assert_eq!(read_object_at(&bytes, "moCompEdge_c", 10000), Ok(end + 3));
}

#[test]
fn a_loop_whose_context_component_holds_its_entity_keeps_its_byte_and_null_pointer() {
    let (bytes, end) = component_with_entity_in_place(
        "moCompLoop_c",
        &string_handle(),
        &next_context(&[0, 0, 0, 0]),
    );
    assert_eq!(read_object_at(&bytes, "moCompLoop_c", 10000), Ok(end + 3));
}

/// A `moReferenceChain_c` object of one level: the document pointer `document`, the instance name
/// `instance` and the configuration name `configuration`.
fn reference_chain(document: &[u8], instance: &str, configuration: &str) -> Vec<u8> {
    let mut bytes = declare("moReferenceChain_c");
    bytes.extend([0, 0]);
    bytes.extend(declare("moExtFeatureList_c"));
    put_u32(&mut bytes, 1);
    bytes.extend(declare("moExtFeature_c"));
    bytes.extend(document);
    bytes.extend([0, 0, 3, 0, 0, 1, 2, 3, 4]);
    for _ in 0..3 {
        put_empty_cstring(&mut bytes);
    }
    bytes.push(0);
    put_empty_cstring(&mut bytes);
    put_u32(&mut bytes, u32::MAX);
    bytes.push(0);
    put_u32(&mut bytes, 24);
    bytes.extend(declare("moCStringHandle_c"));
    put_cstring(&mut bytes, instance);
    bytes.extend([0, 0]);
    put_u32(&mut bytes, u32::MAX);
    put_u32(&mut bytes, 0x3f4);
    put_cstring(&mut bytes, configuration);
    put_u32(&mut bytes, u32::MAX);
    bytes
}

/// A `moContextChainComponent_c` object with `chain`: of form A, or of form B where `own`.
fn context_component(chain: &[u8], own: bool) -> Vec<u8> {
    let mut bytes = declare("moContextChainComponent_c");
    bytes.extend([2, 0]);
    bytes.extend(chain);
    // The component is a back-reference; u16 0 and the kind 4 follow it.
    bytes.extend([1, 0, 0, 0, 4, 0]);
    for word in [1, 0, 157] {
        put_u32(&mut bytes, word);
    }
    if own {
        for _ in 0..2 {
            bytes.extend([1, 0, 0]);
            bytes.extend([0; 24]);
            bytes.extend(1.0_f64.to_le_bytes());
            bytes.push(0);
        }
        bytes.extend([0; 24]);
    } else {
        put_u32(&mut bytes, 157);
        bytes.extend([0; 28]);
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
    }
    bytes
}

#[test]
fn a_context_component_gives_the_place_of_its_entity_or_of_the_part() {
    let mut document = declare("moCStringHandle_c");
    put_cstring(&mut document, "C:\\work\\Rig.SLDASM");
    let mut bytes = context_component(&reference_chain(&document, "Plate-2", "Default"), false);
    // The five declarations before the document's object take two indices each.
    let shared = 9_u16;
    bytes.extend(context_component(
        &reference_chain(&shared.to_le_bytes(), "Belt-1", ""),
        true,
    ));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(17000));
    for _ in 0..2 {
        reader
            .ptr(Some(&["moContextChainComponent_c"]))
            .expect("a component");
    }
    assert_eq!(reader.p, bytes.len());
    let places = reader
        .contexts
        .iter()
        .map(|context| (context.own, (*context.path).clone()))
        .collect::<Vec<_>>();
    let place = |instance: &str, configuration: Option<&str>| ComponentPath {
        assembly: "C:\\work\\Rig.SLDASM".into(),
        instances: vec![instance.into()],
        configuration: configuration.map(str::to_owned),
    };
    assert_eq!(
        places,
        [
            (false, place("Plate-2", Some("Default"))),
            (true, place("Belt-1", None)),
        ]
    );
}

#[test]
fn a_component_path_takes_a_level_that_an_earlier_path_wrote() {
    let mut document = declare("moCStringHandle_c");
    put_cstring(&mut document, "C:\\work\\Rig.SLDASM");
    let mut bytes = context_component(&reference_chain(&document, "Frame-1", "Default"), true);
    // The external feature is the object of the fourth declaration, the document of the fifth.
    let (upper, shared) = (7_u16, 9_u16);
    let mut chain = reference_chain(&shared.to_le_bytes(), "Plate-2", "Default");
    let count = declare("moReferenceChain_c").len() + 2 + declare("moExtFeatureList_c").len();
    chain[count] = 2;
    chain.splice(count + 4..count + 4, upper.to_le_bytes());
    bytes.extend(context_component(&chain, false));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(17000));
    for _ in 0..2 {
        reader
            .ptr(Some(&["moContextChainComponent_c"]))
            .expect("a component");
    }
    let place = reader.contexts.last().expect("a place");
    assert!(!place.own);
    assert_eq!(
        *place.path,
        ComponentPath {
            assembly: "C:\\work\\Rig.SLDASM".into(),
            instances: vec!["Frame-1".into(), "Plate-2".into()],
            configuration: Some("Default".into()),
        }
    );
}
