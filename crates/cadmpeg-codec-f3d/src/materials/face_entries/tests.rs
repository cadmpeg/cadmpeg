// SPDX-License-Identifier: Apache-2.0

use super::{face_entries, PROTEIN_ASSET_MANAGER_TYPE_GUID};
use crate::test_support::appearance_fixture::{FaceEntry, FACE_GUID};

const VISUAL: &str = "11111111-2222-3333-4444-555555555555";
const TYPED: FaceEntry = FaceEntry {
    type_guid: Some(PROTEIN_ASSET_MANAGER_TYPE_GUID),
    ..FaceEntry::new(VISUAL)
};

/// The numbers of settled, assumed, and unread entries.
fn counts(bytes: &[u8]) -> (usize, usize, usize) {
    let entries = face_entries(bytes, Some(16));
    (
        entries.settled.len(),
        entries.assumed.len(),
        entries.unread.len(),
    )
}

#[test]
fn adjacent_entries_of_both_reference_forms_follow_their_count() {
    let second = "583c6b25-2bb2-4d29-9e5f-466f8ab6fa26";
    let mut bytes = 2_u32.to_le_bytes().to_vec();
    bytes.extend(TYPED.bytes());
    bytes.extend(
        FaceEntry {
            face_guid: second,
            type_guid: None,
            ..TYPED
        }
        .bytes(),
    );
    let faces = face_entries(&bytes, Some(16))
        .settled
        .into_iter()
        .map(|face| face.face_guid)
        .collect::<Vec<_>>();
    assert_eq!(faces, [FACE_GUID, second]);
}

/// A count of one reads as a UTF-16 string of one `$` with the length of the
/// face GUID.
#[test]
fn a_single_entry_follows_its_count() {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    bytes.extend(TYPED.bytes());
    assert_eq!(counts(&bytes), (1, 0, 0));
}

#[test]
fn an_entry_references_the_protein_asset_manager() {
    let other_type = FaceEntry {
        type_guid: Some("702B9CD2-537C-429E-8CC4-22BEEEB98C37"),
        ..TYPED
    };
    for entry in [other_type, FaceEntry { target: 0, ..TYPED }] {
        assert_eq!(counts(&entry.bytes()), (0, 0, 0));
    }
    for type_guid in [None, TYPED.type_guid] {
        let entry = FaceEntry {
            target: 5,
            type_guid,
            ..TYPED
        };
        assert_eq!(counts(&entry.bytes()), (1, 0, 0), "{type_guid:?}");
    }
}

/// A face GUID, bytes that are no colour, and a reference to any record can
/// stand in another structure.
#[test]
fn a_reference_without_a_type_or_a_colour_is_no_entry() {
    let entry = FaceEntry {
        type_guid: None,
        color: [2.0, 0.0, 0.0],
        target: 5,
        ..TYPED
    };
    let bytes = entry.bytes();
    assert_eq!(counts(&bytes), (0, 0, 1));
    assert_eq!(counts(&bytes[..bytes.len() - 1]), (0, 0, 0));
}

/// The face GUID, the colour, and the reference identify an entry.
#[test]
fn an_entry_that_ends_after_its_reference_is_unread() {
    let typed_head = 76 + 4 * 4 + 51;
    let bytes = TYPED.bytes();
    for len in 0..bytes.len() {
        let unread = usize::from(len >= typed_head);
        assert_eq!(counts(&bytes[..len]), (0, 0, unread), "{len} bytes");
    }
}

#[test]
fn an_entry_reads_a_visual_token_up_to_4096_code_units() {
    for (suffixes, expected) in [
        (24, (1, 0, 0)),
        (25, (1, 0, 0)),
        (451, (1, 0, 0)),
        (452, (0, 0, 1)),
    ] {
        let visual: &str = format!("{VISUAL}{}", "_Post2015".repeat(suffixes)).leak();
        let bytes = FaceEntry { visual, ..TYPED }.bytes();
        assert_eq!(counts(&bytes), expected, "{suffixes} suffixes");
    }
}

#[test]
fn an_unread_entry_leaves_the_entry_after_it() {
    let mut bytes = FaceEntry {
        end: [0.0, 2.0],
        ..TYPED
    }
    .bytes();
    bytes.extend(TYPED.bytes());
    assert_eq!(counts(&bytes), (1, 0, 1));
}
