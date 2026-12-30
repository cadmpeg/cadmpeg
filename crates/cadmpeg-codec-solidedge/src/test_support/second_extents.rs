// SPDX-License-Identifier: Apache-2.0
//! Synthetic features with a second extent (`docs/formats/solidedge.md` §6.2).

use super::{
    feature_with_groups, number_profile_classes, part_body_with_profile, profile_group,
    run_profile, slot_object, square, ProfileFrame, Slot, EXTENT_CLASSES, SLOT_OBJECT,
};

pub(crate) fn two_extent_document(
    function: &str,
    frame: &ProfileFrame,
    extents: &[(Slot, Slot, Slot); 2],
    count: usize,
) -> Vec<u8> {
    two_extent_document_with_header(function, frame, extents, count, false)
}

/// As [`two_extent_document`]; `header` writes the slot header before the
/// second extent kind.
pub(crate) fn two_extent_document_with_header(
    function: &str,
    frame: &ProfileFrame,
    extents: &[(Slot, Slot, Slot); 2],
    count: usize,
    header: bool,
) -> Vec<u8> {
    let mut body = part_body_with_profile(function, 72, run_profile(0));
    let end = body.len() - 76;
    let shift = 20 * (count - 1);
    body.resize(end + shift + 412, 0);
    if header {
        let at = end + shift + 344;
        body[at..at + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        body[at + 4..at + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    }
    let mut extra = Vec::new();
    for index in 0..count {
        let set = run_profile(index) - 1;
        let at = end + 72 + 20 * index;
        body[at..at + 4].copy_from_slice(&(set + 1).to_le_bytes());
        extra.extend(profile_group(set, frame, 1, set + 100, &square()));
    }
    let mut classes = EXTENT_CLASSES.to_vec();
    number_profile_classes(&mut extra, &mut classes);
    let [first, second] = *extents;
    for (index, (after, value)) in [
        (100, first.0),
        (128, first.1),
        (184, first.2),
        (352, second.0),
        (380, second.1),
        (408, second.2),
    ]
    .into_iter()
    .enumerate()
    {
        let id = SLOT_OBJECT + u32::try_from(index).unwrap();
        if let Some(object) = slot_object(id, value) {
            let at = end + shift + after;
            body[at..at + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(object);
        }
    }
    feature_with_groups(body, extra, &classes)
}
