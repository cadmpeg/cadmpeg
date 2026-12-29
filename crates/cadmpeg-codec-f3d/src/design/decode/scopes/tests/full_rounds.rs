// SPDX-License-Identifier: Apache-2.0
use super::super::fillet_set::{
    fillet_scope_prefix, fillet_set_list, SCOPE_TYPE_GUID, SET_TYPE_GUID,
};
use super::super::full_round::full_round_list;
use crate::design::decode::meta::StreamTypes;
use cadmpeg_f3d_native::records::feature::full_round::DesignFullRoundList;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const SCOPE: u32 = 282;
const UNLISTED_GROUP: u32 = 290;
const IDENTITIES: [u32; 2] = [701, 702];
const ASSET: &str = "00000000-0000-0000-0000-00000000000a";
const CONTEXT: &str = "00000000-0000-0000-0000-00000000000b";

/// The set record of round `ordinal`. Its group follows it.
fn set_index(ordinal: u32) -> u32 {
    300 + 20 * ordinal
}

fn group_index(ordinal: u32) -> u32 {
    set_index(ordinal) + 1
}

fn member_index(ordinal: u32) -> u32 {
    set_index(ordinal) + 4
}

fn header(class: &[u8; 3], record_index: u32) -> Vec<u8> {
    let mut out = 3_u32.to_le_bytes().to_vec();
    out.extend_from_slice(class);
    out.extend_from_slice(&record_index.to_le_bytes());
    out
}

fn reference(record_index: u32) -> Vec<u8> {
    let mut out = vec![1];
    out.extend_from_slice(&record_index.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
    out
}

fn typed_reference(record_index: u32) -> Vec<u8> {
    let mut out = vec![1];
    out.extend_from_slice(&u64::from(record_index).to_le_bytes());
    out.extend_from_slice(&36_u32.to_le_bytes());
    out.extend_from_slice(SET_TYPE_GUID.as_bytes());
    out.extend_from_slice(&[0; 2]);
    out
}

fn uuid(text: &str) -> Vec<u8> {
    let mut out = 36_u32.to_le_bytes().to_vec();
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

fn face_pick(record_index: u32, point: [f64; 3]) -> Vec<u8> {
    let mut out = header(b"353", record_index);
    out.extend_from_slice(&[0; 10]);
    for value in [0.25, 0.5].into_iter().chain(point) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend(reference(record_index - 1));
    assert_eq!(out.len(), 72);
    out.extend(header(b"257", record_index));
    out
}

fn selection(member: u32) -> Vec<u8> {
    let mut out = header(b"351", member);
    out.extend_from_slice(&[0; 10]);
    out.extend(reference(member + 9));
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend(uuid(ASSET));
    out.extend(uuid(CONTEXT));
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&2_u32.to_le_bytes());
    assert_eq!(out.len(), 200);
    for identity in IDENTITIES {
        out.extend(reference(identity));
    }
    let tail = out.len();
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend(reference(77));
    out.extend_from_slice(&8_u64.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
    out.extend_from_slice(&5_u32.to_le_bytes());
    out.extend_from_slice(&0.125_f64.to_le_bytes());
    out.extend_from_slice(&5_u32.to_le_bytes());
    out.extend(reference(member + 2));
    out.extend_from_slice(&[1, 0, 0]);
    out.extend(reference(member + 1));
    out.push(0);
    out.extend(reference(SCOPE));
    assert_eq!(out.len() - tail, 82);
    out.extend(header(b"257", member));
    out
}

fn face_list(member: u32) -> Vec<u8> {
    let mut out = header(b"354", member + 9);
    out.extend_from_slice(&[0; 10]);
    out.push(1);
    for pick in [member + 6, member + 8, member + 4] {
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend(reference(pick));
    }
    assert_eq!(out.len(), 67);
    out.extend(header(b"257", member + 9));
    out
}

/// A Fillet scope whose prefix names one or more full rounds, and the byte
/// offset of each record that a refusal test edits.
struct Fixture {
    bytes: Vec<u8>,
    scope: DesignParameterScope,
    compatibility: usize,
    flag_run: usize,
    set: usize,
    group: usize,
    member: usize,
    center: usize,
    faces: usize,
}

fn fixture(count: u32) -> Fixture {
    fixture_with(count, reference, reference)
}

/// A fixture whose two lists of the prefix store `set` and `group` references.
fn fixture_with(count: u32, set: fn(u32) -> Vec<u8>, group: fn(u32) -> Vec<u8>) -> Fixture {
    let mut bytes = header(b"336", SCOPE);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&count.to_le_bytes());
    for ordinal in 0..count {
        bytes.extend(set(set_index(ordinal)));
    }
    let compatibility = bytes.len();
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    let flag_run = bytes.len();
    bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend_from_slice(&count.to_le_bytes());
    for ordinal in 0..count {
        bytes.extend(group(group_index(ordinal)));
    }
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Fillet,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                    (0..count)
                        .map(group_index)
                        .chain([UNLISTED_GROUP])
                        .collect(),
                );
            draft.paired_byte_offset = 400;
            draft.layout_fixture_frame();
        })
        .unwrap();
    let frame_length = usize::try_from(scope.frame_length()).unwrap();
    assert!(frame_length > bytes.len());
    bytes.resize(frame_length, 0);
    bytes.extend(header(b"257", SCOPE));
    let mut starts = Vec::new();
    for ordinal in 0..count {
        let member = member_index(ordinal);
        let set = bytes.len();
        bytes.extend(header(b"350", set_index(ordinal)));
        bytes.extend_from_slice(&[0; 40]);
        bytes.extend(reference(group_index(ordinal)));
        bytes.extend_from_slice(&[0; 15]);
        assert_eq!(bytes.len() - set, 77);
        let group = bytes.len();
        bytes.extend(header(b"343", group_index(ordinal)));
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend(reference(member));
        bytes.extend(header(b"257", group_index(ordinal)));
        let selected = bytes.len();
        bytes.extend(selection(member));
        let center = bytes.len();
        let x = f64::from(ordinal);
        bytes.extend(face_pick(member + 4, [x, 0.0, 1.0]));
        bytes.extend(face_pick(member + 6, [x, 1.0, 0.5]));
        bytes.extend(face_pick(member + 8, [x, -1.0, 0.5]));
        let faces = bytes.len();
        bytes.extend(face_list(member));
        starts.push((set, group, selected, center, faces));
    }
    let (set, group, member, center, faces) = starts[0];
    Fixture {
        bytes,
        scope,
        compatibility,
        flag_run,
        set,
        group,
        member,
        center,
        faces,
    }
}

fn read(bytes: &[u8], scope: &DesignParameterScope) -> Option<DesignFullRoundList> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    full_round_list(bytes, &records, scope, &StreamTypes::default())
}

#[test]
fn a_prefix_with_compatibility_word_two_names_its_full_rounds_in_list_order() {
    let stored = fixture(2);
    let list = read(&stored.bytes, &stored.scope).unwrap();
    assert_eq!(list.rounds.len(), 2);
    for (ordinal, round) in (0..2).zip(&list.rounds) {
        let member = member_index(ordinal);
        assert_eq!(round.record_index, set_index(ordinal));
        assert_eq!(round.group_record_index, group_index(ordinal));
        assert_eq!(round.selection.record_index, member);
        assert_eq!(round.selection.identity_record_indices, IDENTITIES);
        assert_eq!(round.selection.tail_record_index, 77);
        assert_eq!(round.selection.tail_word, 5);
        assert_eq!(round.selection.tail_scalar.get(), 0.125);
        assert_eq!(round.selection.center.record_index, member + 4);
        assert_eq!(round.selection.center.recipe_record_index, member + 3);
        assert_eq!(
            round
                .selection
                .center
                .point
                .map(cadmpeg_ir::scalar::FiniteReal::get),
            [f64::from(ordinal), 0.0, 1.0]
        );
        assert_eq!(
            round
                .selection
                .sides
                .each_ref()
                .map(|face| face.record_index),
            [member + 6, member + 8]
        );
    }
    assert!(list.round(UNLISTED_GROUP).is_none());
}

#[test]
fn a_list_of_full_rounds_is_no_list_of_edge_sets() {
    let stored = fixture(1);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&stored.bytes);
    assert!(fillet_set_list(
        &stored.bytes,
        &records,
        &stored.scope,
        &[],
        &[],
        &StreamTypes::default()
    )
    .is_none());
}

#[test]
fn a_prefix_that_is_not_a_full_round_list_is_refused() {
    let stored = fixture(1);
    for (at, value, what) in [
        (stored.compatibility, 0, "compatibility word 0"),
        (stored.compatibility, 1, "compatibility word 1"),
        (stored.compatibility, 3, "compatibility word 3"),
        (stored.flag_run + 2, 1, "third byte of the flag run"),
    ] {
        let mut bytes = stored.bytes.clone();
        bytes[at] = value;
        assert!(read(&bytes, &stored.scope).is_none(), "{what}");
    }
}

/// A list of full rounds has no assumed reading, so a prefix that only an
/// assumption reads gives none.
#[test]
fn a_full_round_list_with_an_assumed_prefix_is_refused() {
    let compact = [(u64::from(SCOPE), (SCOPE_TYPE_GUID, 2))];
    let compact = compact.into_iter().collect::<StreamTypes<'_>>();
    let untyped = StreamTypes::default();
    let reads = |stored: &Fixture, types: &StreamTypes<'_>| {
        assert!(fillet_scope_prefix(&stored.bytes, &stored.scope, types).is_some());
        let records = crate::design::test_support::indexed_record_offsets_for_test(&stored.bytes);
        full_round_list(&stored.bytes, &records, &stored.scope, types).is_some()
    };
    for (run, expected) in [([1, 1], true), ([0, 1], false), ([1, 0], false)] {
        let mut stored = fixture(1);
        stored.bytes[stored.flag_run..stored.flag_run + 2].copy_from_slice(&run);
        assert_eq!(reads(&stored, &compact), expected, "{run:?}");
    }
    assert!(!reads(
        &fixture_with(1, typed_reference, reference),
        &untyped
    ));
    assert!(!reads(
        &fixture_with(1, reference, typed_reference),
        &untyped
    ));
}

/// Each byte of `offsets`, relative to `start`, is part of the form.
fn assert_every_byte_is_checked(
    stored: &Fixture,
    start: usize,
    offsets: impl IntoIterator<Item = usize>,
) {
    for at in offsets {
        let mut bytes = stored.bytes.clone();
        bytes[start + at] ^= 0x40;
        assert!(read(&bytes, &stored.scope).is_none(), "byte {at}");
    }
}

#[test]
fn a_set_or_group_that_differs_from_its_form_is_refused() {
    let stored = fixture(1);
    assert_every_byte_is_checked(&stored, stored.set, 11..77);
    assert_every_byte_is_checked(&stored, stored.group, 11..36);
}

#[test]
fn a_selection_keeps_its_open_fields_and_is_refused_when_another_field_differs() {
    let stored = fixture(1);
    let tail = 200 + 11 * IDENTITIES.len();
    assert_every_byte_is_checked(
        &stored,
        stored.member,
        (11..40)
            .chain(112..116)
            .chain(188..200)
            .chain(tail..tail + 5)
            .chain(tail + 9..tail + 33)
            .chain(tail + 41..tail + 82),
    );
    let mut bytes = stored.bytes.clone();
    bytes[stored.member + tail + 29] = 9;
    bytes[stored.member + tail + 41] = 9;
    let list = read(&bytes, &stored.scope).unwrap();
    assert_eq!(list.rounds[0].selection.tail_word, 9);
}

#[test]
fn a_face_pick_or_a_face_list_that_differs_from_its_form_is_refused() {
    let stored = fixture(1);
    assert_every_byte_is_checked(&stored, stored.center, (11..21).chain(61..72));
    assert_every_byte_is_checked(&stored, stored.faces, 11..67);
    let mut bytes = stored.bytes.clone();
    bytes[stored.center + 37..stored.center + 45].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(
        read(&bytes, &stored.scope).is_none(),
        "a point that is not finite"
    );
}

#[test]
fn a_list_with_one_unread_set_is_refused_whole() {
    let mut stored = fixture(2);
    stored.bytes[stored.set + 11] = 1;
    assert!(read(&stored.bytes, &stored.scope).is_none());
}

#[test]
fn a_listed_group_that_the_scope_does_not_reference_is_refused() {
    let mut stored = fixture(1);
    stored
        .scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                    UNLISTED_GROUP,
                ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    assert!(read(&stored.bytes, &stored.scope).is_none());
}
