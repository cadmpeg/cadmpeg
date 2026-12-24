use super::{fields, flags, Flag, WalkedFields};
use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};

/// The header forms of `sldprt.md` §2.3.
#[derive(Clone, Copy)]
enum Form {
    /// The header ends with its string.
    String,
    /// The header ends at +16 and the block opens with its u32 `0`.
    Bare,
    /// The header ends at +16 and the block opens with its type word.
    Short,
}

/// A named object `id` with the header `form` and a block whose input list
/// is `inputs` (count and bytes) and whose suppression field is `flag`.
fn object(form: Form, id: u32, inputs: (u16, &[u8]), flag: u16) -> Vec<u8> {
    let mut bytes = vec![0x04, 0x80, 0xff, 0xfe, 0xff, 2];
    for unit in "F1".encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes.extend([0; 8]);
    bytes.extend(id.to_le_bytes());
    bytes.extend([0; 4]);
    match form {
        Form::String => bytes.extend([0xff, 0xfe, 0xff, 0, 0, 0, 0, 0]),
        Form::Bare => bytes.extend([0; 4]),
        Form::Short => {}
    }
    bytes.extend([0; 2]);
    bytes.extend(inputs.0.to_le_bytes());
    bytes.extend(inputs.1);
    bytes.extend([0; 4]);
    bytes.extend(flag.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend([0; 35]);
    bytes.extend([0xff, 0xfe, 0xff, 1, b'A', 0]);
    bytes.extend([0x00, 0xff, 0xff, 0x00, 0x00, 0x01]);
    bytes
}

/// A lane of `objects`, each a named object with its identifier.
fn lane(objects: &[(u32, Vec<u8>)]) -> FeatureInputLane {
    let mut payload = vec![7; 10];
    let mut names = Vec::new();
    for (id, bytes) in objects {
        names.push(FeatureInputName {
            id: format!("name:{id}"),
            parent: "lane".into(),
            ordinal: 0,
            offset: u64::try_from(payload.len()).unwrap(),
            object_id: ObjectId::from_value(*id),
            value: "F1".into(),
        });
        payload.extend(bytes);
    }
    FeatureInputLane {
        id: "lane".into(),
        configuration: Some("0".into()),
        native_payload: payload.into(),
        classes: Vec::new(),
        names,
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

fn flag_of(form: Form, inputs: (u16, &[u8]), flag: u16) -> Option<Flag> {
    flags(&lane(&[(9, object(form, 9, inputs, flag))]), None)
        .get(&9)
        .copied()
}

#[test]
fn flag_one_is_suppressed_and_flag_zero_is_built_in_every_header_form() {
    for form in [Form::String, Form::Bare, Form::Short] {
        assert_eq!(flag_of(form, (0, &[]), 1), Some(Flag::Suppressed));
        assert_eq!(flag_of(form, (0, &[]), 0), Some(Flag::Built));
    }
}

#[test]
fn references_move_the_flag_by_their_length() {
    let inputs: &[u8] = &[0x03, 0x00, 0xff, 0x7f, 0x10, 0x80, 0x00, 0x00];
    assert_eq!(
        flag_of(Form::String, (2, inputs), 1),
        Some(Flag::Suppressed)
    );
    assert_eq!(flag_of(Form::Short, (2, inputs), 0), Some(Flag::Built));
}

#[test]
fn an_input_written_in_place_leaves_the_place_of_a_zero_unsettled() {
    let inputs: &[u8] = &[0x05, 0x80, 0x00, 0x00];
    for (flag, expected) in [
        (0, Flag::Unsettled),
        (1, Flag::Suppressed),
        (2, Flag::Unread),
    ] {
        assert_eq!(flag_of(Form::String, (1, inputs), flag), Some(expected));
    }
}

#[test]
fn a_tail_marker_that_opens_with_byte_one_frames_the_block() {
    for (marker, flag) in [(1, Some(Flag::Suppressed)), (2, Some(Flag::Unread))] {
        let mut bytes = object(Form::String, 9, (0, &[]), 1);
        let at = bytes.len() - 6;
        bytes[at] = marker;
        assert_eq!(
            flags(&lane(&[(9, bytes)]), None).get(&9).copied(),
            flag,
            "{marker}"
        );
    }
}

#[test]
fn a_flag_other_than_zero_or_one_is_unread() {
    assert_eq!(flag_of(Form::String, (0, &[]), 2), Some(Flag::Unread));
}

#[test]
fn a_header_of_another_identifier_states_no_flag() {
    let lane = lane(&[(9, object(Form::String, 10, (0, &[]), 1))]);
    assert!(flags(&lane, None).is_empty());
}

#[test]
fn the_other_words_of_the_header_do_not_hide_the_flag() {
    for (at, value) in [(0, 1_u32), (12, 0x6000_0000)] {
        let mut bytes = object(Form::String, 9, (0, &[]), 1);
        let header = 6 + "F1".len() * 2;
        bytes[header + at..header + at + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(
            flags(&lane(&[(9, bytes)]), None).get(&9),
            Some(&Flag::Suppressed),
            "{at}"
        );
    }
}

#[test]
fn a_later_read_flag_replaces_an_unread_one() {
    let unread = object(Form::String, 9, (0, &[]), 2);
    let read = object(Form::String, 9, (0, &[]), 1);
    let lane = lane(&[(9, unread), (9, read)]);
    assert_eq!(flags(&lane, None).get(&9), Some(&Flag::Suppressed));
}

/// The bytes from a block's flag field to the end of `object`'s bytes.
const FLAG_TO_END: usize = 55;

/// A lane of one object `9` whose input `0x8005` is written in place, with
/// the flag `flag`, and the offset of its flag field.
fn in_place(flag: u16) -> (FeatureInputLane, usize) {
    let bytes = object(Form::String, 9, (1, &[0x05, 0x80, 0x00, 0x00]), flag);
    let lane = lane(&[(9, bytes)]);
    let at = lane.native_payload.len() - FLAG_TO_END;
    (lane, at)
}

#[test]
fn a_walked_field_gives_the_flag_of_a_block_with_an_input_written_in_place() {
    for (flag, expected) in [(1, Flag::Suppressed), (0, Flag::Built)] {
        let (lane, at) = in_place(flag);
        let walked = WalkedFields::from([(9, at)]);
        assert_eq!(flags(&lane, Some(&walked)).get(&9), Some(&expected));
        assert_eq!(fields(&lane, Some(&walked)).get(&9), Some(&Some(at)));
    }
}

#[test]
fn a_walked_field_of_another_value_is_unread() {
    let (lane, at) = in_place(2);
    let walked = WalkedFields::from([(9, at)]);
    assert_eq!(flags(&lane, Some(&walked)).get(&9), Some(&Flag::Unread));
}

#[test]
fn the_bytes_give_the_flag_of_a_block_whose_inputs_are_references() {
    let lane = lane(&[(9, object(Form::String, 9, (0, &[]), 1))]);
    let walked = WalkedFields::from([(9, 0)]);
    assert_eq!(flags(&lane, Some(&walked)).get(&9), Some(&Flag::Suppressed));
}

#[test]
fn a_walked_field_names_an_object_whose_header_the_bytes_do_not_read() {
    let (lane, at) = in_place(1);
    let walked = WalkedFields::from([(9, at), (12, at)]);
    assert_eq!(
        flags(&lane, Some(&walked)).get(&12),
        Some(&Flag::Suppressed)
    );
}
