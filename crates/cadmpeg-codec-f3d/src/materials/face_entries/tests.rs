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
    for entry in [other_type, FaceEntry { target: 2, ..TYPED }] {
        assert_eq!(counts(&entry.bytes()), (0, 0, 0));
    }
}

#[test]
fn a_truncated_entry_is_no_entry() {
    let bytes = TYPED.bytes();
    for len in 0..bytes.len() {
        assert_eq!(counts(&bytes[..len]), (0, 0, 0), "{len} bytes");
    }
}
