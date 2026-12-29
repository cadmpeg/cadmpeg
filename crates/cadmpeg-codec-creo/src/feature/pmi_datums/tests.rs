// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{datum_tags, DatumAttachment, DatumTagIdentity, DatumTagOutcome};

fn field(name: &[u8], value: &[u8]) -> Vec<u8> {
    let mut field = Vec::with_capacity(name.len() + value.len() + 2);
    field.extend_from_slice(b"\xe0");
    field.extend_from_slice(name);
    field.push(0);
    field.extend_from_slice(value);
    field
}

fn array(name: &[u8], count: u8, class_id: u8, nulls: usize, prototype: &[u8]) -> Vec<u8> {
    let mut bytes = field(name, &[0xf2, 0xf8, count, 0xf7, class_id, 0xfb]);
    bytes.extend(std::iter::repeat_n(0xe1, nulls));
    bytes.extend_from_slice(prototype);
    bytes
}

fn definition_array(count: u8, nulls: usize, attachment: Option<(u8, u8)>) -> Vec<u8> {
    let mut bytes = array(
            b"\x00gtol_datum_def_xar",
            count,
            10,
            nulls,
            b"\xe3\xe0\x01datum_type\0\x01\xe0\x01datum_id\0\xf6\xe0\x01feat_id\0\xf6\xe0\x01gtol_id\0\xf6\xe0\x00p_ldr\0\xe3\xe0\x01ldr_attrib\0\x00",
        );
    if let Some((reference_type, id)) = attachment {
        bytes.extend_from_slice(b"\xe0\x00note_att\0\xe3\xe0\x01type\0");
        bytes.push(reference_type);
        bytes.extend_from_slice(b"\xe0\x01attach_id\0");
        bytes.push(id);
    }
    bytes.extend_from_slice(
            b"\xe0\x00att_offsets\0\xf8\x00\xf1\xf7\x14\xe3\xe0\x00p_tgt_info\0\xe1\xe0\x01disp_dtm_geom\0\x01\xf1\xf7\x0a\xe3",
        );
    for _ in nulls..usize::from(count).saturating_sub(1) {
        bytes.extend_from_slice(b"\x01\xf6\xf6\xf6\xe3");
    }
    bytes
}

fn tag_array(
    count: u8,
    nulls: usize,
    definition_id: Option<u8>,
    label: &[u8],
    include_positionals: bool,
) -> Vec<u8> {
    let mut bytes = array(
        b"\x00set_datum_tag_xar",
        count,
        30,
        nulls,
        &tag_prototype(definition_id, label),
    );
    if include_positionals {
        bytes.extend_from_slice(&positional_tag(14, b"B", true));
        bytes.extend_from_slice(&positional_tag(15, b"C", false));
    }
    bytes
}

fn tag_prototype(definition_id: Option<u8>, label: &[u8]) -> Vec<u8> {
    let mut tag = b"\xe3\xe0\x09attributes\0\x01\xe0\x01dtm_def_id\0".to_vec();
    tag.push(definition_id.unwrap_or(0xf6));
    tag.extend_from_slice(b"\xe0\x00p_sld_info\0\xe3\xe0\x01ref_type\0\x01\xe0\x01ref_id\0\x01\xe0\x00p_cosm\0\xf1\xe3\xe0\x09attributes\0\x01\xe0\x00gen_info\0\xe2\xe0\x00p_text\0\xf1\xe3\xe0\x01db_type\0\x3e\xe0\x01text_type\0\x12\xe0\x0atext_value\0X\0\xe0\x00p_addl_text\0\xf1\xe3\xe0\x00p_attach\0\xf1\xe1\xe0\x0ap_datum_tag_name\0");
    tag.extend_from_slice(label);
    tag.extend_from_slice(b"\0\xf1\xf7\x1e\xe3");
    tag
}

fn positional_tag(definition_id: u8, label: &[u8], first: bool) -> Vec<u8> {
    positional_tag_with_prefix(&[0xa0, 0x01, definition_id], label, first)
}

fn positional_tag_with_prefix(prefix: &[u8], label: &[u8], first: bool) -> Vec<u8> {
    let mut tag = Vec::new();
    if !first {
        tag.push(0xe3);
    }
    tag.extend_from_slice(prefix);
    tag.extend_from_slice(b"\xe3\x80\xdb");
    tag.extend_from_slice(b"\xe3\x3e\x12");
    tag.extend_from_slice(label);
    tag.push(0);
    tag.extend_from_slice(b"\xe3\x3e\x12\0");
    tag
}

fn full_fixture(definition_id: Option<u8>, label: &[u8], attachment: Option<(u8, u8)>) -> Vec<u8> {
    let mut payload = definition_array(16, 13, attachment);
    payload.extend_from_slice(&tag_array(16, 13, definition_id, label, true));
    payload.extend_from_slice(&field(b"\x00drf_data_xar", &[0xe1]));
    payload
}

fn decode(payload: &[u8]) -> DatumTagOutcome {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(payload, &arena, &policy)
        .expect("test input fits decode limits");
    datum_tags(&ctx, root).expect("datum array allocation fits decode limits")
}

fn decoded(payload: &[u8]) -> (Vec<DatumTagIdentity>, usize) {
    match decode(payload) {
        DatumTagOutcome::Decoded {
            tags,
            unresolved_populated_slots,
            ..
        } => (tags, unresolved_populated_slots),
        outcome => panic!("expected decoded datum tags, got {outcome:?}"),
    }
}

#[test]
fn joins_step_datum_labels_to_definition_slots_and_keeps_a_typed_plane_reference() {
    let payload = full_fixture(Some(13), b"A", Some((0x25, 106)));
    let a_source_offset = payload
        .windows(b"\xe0\x0ap_datum_tag_name\0".len())
        .position(|window| window == b"\xe0\x0ap_datum_tag_name\0")
        .expect("datum label field");
    let b_source_offset = payload
        .windows(b"\xe3\x3e\x12B\0".len())
        .position(|window| window == b"\xe3\x3e\x12B\0")
        .expect("datum B text value");
    let (tags, unresolved) = decoded(&payload);
    assert_eq!(unresolved, 0);
    assert_eq!(
        tags.iter()
            .map(|tag| (
                tag.identification.as_str(),
                tag.definition_id,
                tag.definition_slot
            ))
            .collect::<Vec<_>>(),
        [
            ("A", Some(13), Some(13)),
            ("B", Some(14), Some(14)),
            ("C", Some(15), Some(15))
        ]
    );
    assert_eq!(tags[0].source_offset, a_source_offset);
    assert_eq!(
        tags[0].attachment,
        Some(DatumAttachment {
            reference_type: 0x25,
            id: 106
        })
    );
    assert_eq!(tags[1].source_offset, b_source_offset);
    assert_eq!(tags[1].attachment, None);
    assert_eq!(tags[2].attachment, None);
}

#[test]
fn refuses_duplicate_array_owners() {
    let item = full_fixture(Some(13), b"A", Some((0x25, 106)));
    let payload = [item.as_slice(), item.as_slice()].concat();
    assert_eq!(
        decode(&payload),
        DatumTagOutcome::Unresolved {
            populated_slots: None
        }
    );
}

#[test]
fn does_not_label_join_when_an_unparsed_row_could_repeat_a_known_label() {
    let mut payload = definition_array(16, 13, Some((0x25, 106)));
    let mut tags = tag_array(16, 13, Some(13), b"A", false);
    let mut broken_b = positional_tag(14, b"B", true);
    broken_b.truncate(broken_b.len() - b"\xe3\x3e\x12\0".len());
    tags.extend_from_slice(&broken_b);
    tags.extend_from_slice(&positional_tag(15, b"A", false));
    payload.extend_from_slice(&tags);
    payload.extend_from_slice(&field(b"\x00drf_data_xar", &[0xe1]));

    let outcome = decode(&payload);
    assert!(!outcome.label_roster_complete());
    let DatumTagOutcome::Decoded {
        tags,
        unparsed_label_slots,
        ..
    } = outcome
    else {
        panic!("expected a decoded first datum label");
    };
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[0].identification, "A");
    assert_eq!(tags[1].identification, "A");
    assert_eq!(unparsed_label_slots, 1);
}

fn definition_array_with_leaders(count: u8, nulls: usize, leaders: &[u8]) -> Vec<u8> {
    let mut bytes = array(
            b"\x00gtol_datum_def_xar",
            count,
            10,
            nulls,
            b"\xe3\xe0\x01datum_type\0\x01\xe0\x01datum_id\0\xf6\xe0\x01feat_id\0\xf6\xe0\x01gtol_id\0\xf6\xe0\x00p_ldr\0\xe3\xe0\x01ldr_attrib\0\x00\xe0\x00note_att\0\xe3\xe0\x01type\0\x25\xe0\x01attach_id\0\x6a",
        );
    bytes.extend_from_slice(
            b"\xe0\x00att_offsets\0\xf8\x00\xf1\xf7\x14\xe3\xe0\x00p_tgt_info\0\xe1\xe0\x01disp_dtm_geom\0\x01\xf1\xf7\x0a\xe3",
        );
    for (index, id) in leaders.iter().enumerate() {
        if index > 0 {
            bytes.push(0xe3);
        }
        bytes.extend_from_slice(b"\x01\xf6\xf6\xf6\xe3\x00\xe3\x25");
        bytes.push(*id);
        bytes.extend_from_slice(b"\xf8\x00\xe4\x00\xe1\x01");
    }
    bytes
}

fn leader_fixture(leaders: &[u8]) -> Vec<u8> {
    let mut payload = definition_array_with_leaders(16, 13, leaders);
    payload.extend_from_slice(&tag_array(16, 13, Some(13), b"A", true));
    payload.extend_from_slice(&field(b"\x00drf_data_xar", &[0xe1]));
    payload
}

#[test]
fn later_definition_leaders_fill_the_slots_after_the_prototype() {
    let (tags, unresolved) = decoded(&leader_fixture(&[0x52, 0x5e]));
    assert_eq!(unresolved, 0);
    assert_eq!(
        tags.iter()
            .map(|tag| (
                tag.identification.as_str(),
                tag.definition_slot,
                tag.attachment
            ))
            .collect::<Vec<_>>(),
        [
            (
                "A",
                Some(13),
                Some(DatumAttachment {
                    reference_type: 0x25,
                    id: 0x6a
                })
            ),
            (
                "B",
                Some(14),
                Some(DatumAttachment {
                    reference_type: 0x25,
                    id: 0x52
                })
            ),
            (
                "C",
                Some(15),
                Some(DatumAttachment {
                    reference_type: 0x25,
                    id: 0x5e
                })
            ),
        ]
    );
}

#[test]
fn definition_and_tag_slots_include_gaps_and_trailing_nulls() {
    let mut definitions = definition_array_with_leaders(18, 13, &[0x52, 0x5e]);
    let close = b"\xf1\xf7\x0a";
    let at = definitions
        .windows(close.len())
        .position(|w| w == close)
        .expect("prototype close")
        + close.len();
    definitions.insert(at, 0xe1);
    definitions.push(0xe1);
    let mut tags = tag_array(18, 13, Some(13), b"A", false);
    tags.pop();
    tags.push(0xe1);
    tags.extend_from_slice(&positional_tag(15, b"B", false));
    tags.extend_from_slice(&positional_tag(16, b"C", false));
    tags.push(0xe1);
    definitions.extend_from_slice(&tags);
    definitions.extend_from_slice(&field(b"\x00drf_data_xar", &[0xe1]));
    let (tags, unresolved) = decoded(&definitions);
    assert_eq!(unresolved, 0);
    assert_eq!(
        tags.iter()
            .map(|tag| tag.definition_slot)
            .collect::<Vec<_>>(),
        [Some(13), Some(15), Some(16)]
    );
    let mut bad = definitions.clone();
    let at = bad
        .windows(b"\xe0\x00gtol_datum_def_xar\0\xf2\xf8".len())
        .position(|w| w == b"\xe0\x00gtol_datum_def_xar\0\xf2\xf8")
        .expect("array header")
        + b"\xe0\x00gtol_datum_def_xar\0\xf2\xf8".len();
    *bad.get_mut(at).expect("count") = 19;
    let (tags, unresolved) = decoded(&bad);
    assert!(unresolved > 0);
    assert!(tags.iter().skip(1).all(|tag| tag.definition_slot.is_none()));
}

#[test]
fn additional_text_is_independent_of_the_datum_label() {
    for (text, expected) in [
        (b"\xf1\xe3\xf7\x2e\x3e\x12SIDE\0".as_slice(), Some("SIDE")),
        (b"\xf1\xe3\xf7\x2e\x3e\x12\0", Some("")),
        (b"\xf1\xe3\x3e\x11SIDE\0", None),
    ] {
        let value = super::additional_text_value(cadmpeg_core::decode::View::over_retained(text));
        assert_eq!(value.as_deref(), expected);
    }
    let text = b"\xe3\x80\xdb\x03\xe3\x3e\x12B\0\xe3\x3e\x12SIDE\0";
    let texts = super::positional_tag_texts(cadmpeg_core::decode::View::over_retained(text))
        .expect("two texts");
    assert_eq!(texts.identification, "B");
    assert_eq!(
        texts.additional.as_ref().map(|(text, _)| text.as_str()),
        Some("SIDE")
    );
    assert!(
        super::positional_tag_texts(cadmpeg_core::decode::View::over_retained(
            b"\xe3\x3e\x12B\0"
        ))
        .is_none()
    );
}

#[test]
fn null_slot_runs_skip_complete_class_references() {
    let bytes = b"\x10\xe1\xf7\x02\xe1\xf7\x80\xe1";
    assert_eq!(
        super::empty_slots_before(
            cadmpeg_core::decode::View::over_retained(bytes),
            bytes.len()
        ),
        2
    );
    let bytes = b"\xe1\xf7\x80";
    assert_eq!(
        super::empty_slots_before(
            cadmpeg_core::decode::View::over_retained(bytes),
            bytes.len()
        ),
        0
    );
}

#[test]
fn a_single_tag_selects_its_stored_definition_id_independently_of_array_order() {
    for (id, expected) in [(14, Some((14, 0x52))), (16, None)] {
        let mut bytes = definition_array_with_leaders(16, 13, &[0x52, 0x5e]);
        bytes.extend_from_slice(&tag_array(1, 0, Some(id), b"A", false));
        bytes.extend_from_slice(&field(b"\x00drf_data_xar", &[0xe1]));
        let (tags, unresolved) = decoded(&bytes);
        let [tag] = tags.as_slice() else {
            panic!("one tag");
        };
        assert_eq!(tag.identification, "A");
        assert_eq!(tag.definition_slot, expected.map(|(slot, _)| slot));
        assert_eq!(
            tag.attachment,
            expected.map(|(_, id)| DatumAttachment {
                reference_type: 0x25,
                id
            })
        );
        assert_eq!(unresolved, usize::from(expected.is_none()));
    }
}

#[test]
fn positional_tag_integer_payloads_can_contain_control_byte_values() {
    for (prefix, expected) in [
        (b"\xa0\xe1\x80\xe1".as_slice(), Some(225)),
        (b"\xf6\x80\xe1".as_slice(), None),
    ] {
        let mut bytes = definition_array(16, 13, None);
        bytes.extend_from_slice(&tag_array(15, 13, Some(13), b"A", false));
        bytes.extend_from_slice(&positional_tag_with_prefix(prefix, b"B", true));
        bytes.extend_from_slice(&field(b"\x00drf_data_xar", &[0xe1]));
        let (tags, unresolved) = decoded(&bytes);
        let [_, tag] = tags.as_slice() else {
            panic!("two tags");
        };
        assert_eq!(tag.identification, "B");
        assert_eq!(tag.definition_id, expected);
        assert_eq!(tag.definition_slot, None);
        assert_eq!(unresolved, 1);
    }
}
