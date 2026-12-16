use super::{flags, Flag};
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
    flags(&lane(&[(9, object(form, 9, inputs, flag))]), &[])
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
fn an_input_written_in_place_leaves_the_flag_unread() {
    let inputs: &[u8] = &[0x05, 0x80, 0x00, 0x00];
    assert_eq!(flag_of(Form::String, (1, inputs), 1), Some(Flag::Unread));
}

#[test]
fn a_flag_other_than_zero_or_one_is_unread() {
    assert_eq!(flag_of(Form::String, (0, &[]), 2), Some(Flag::Unread));
}

#[test]
fn a_header_of_another_identifier_states_no_flag() {
    let lane = lane(&[(9, object(Form::String, 10, (0, &[]), 1))]);
    assert!(flags(&lane, &[]).is_empty());
}

#[test]
fn a_later_read_flag_replaces_an_unread_one() {
    let unread = object(Form::String, 9, (0, &[]), 2);
    let read = object(Form::String, 9, (0, &[]), 1);
    let lane = lane(&[(9, unread), (9, read)]);
    assert_eq!(flags(&lane, &[]).get(&9), Some(&Flag::Suppressed));
}

#[test]
fn a_walked_flag_gives_the_flag_that_an_input_written_in_place_leaves_unread() {
    let lane = lane(&[(9, object(Form::String, 9, (1, &[0x01, 0x80]), 0))]);
    assert_eq!(flags(&lane, &[]).get(&9), Some(&Flag::Unread));
    assert_eq!(flags(&lane, &[(9, true)]).get(&9), Some(&Flag::Suppressed));
    assert_eq!(
        flags(&lane, &[(9, false), (9, true)]).get(&9),
        Some(&Flag::Built)
    );
    assert_eq!(flags(&lane, &[(7, true)]).get(&7), Some(&Flag::Suppressed));
}

#[test]
fn a_walked_flag_keeps_the_flag_the_bytes_read() {
    let lane = lane(&[(9, object(Form::String, 9, (0, &[]), 0))]);
    assert_eq!(flags(&lane, &[(9, true)]).get(&9), Some(&Flag::Built));
}
