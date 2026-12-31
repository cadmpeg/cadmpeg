// SPDX-License-Identifier: Apache-2.0
//! Synthetic features between two limit planes with a stated profile side
//! (`docs/formats/solidedge.md` §6.2).

use super::{
    feature_with_groups, number_profile_classes, part_body_with_profile, profile_group, put_reals,
    run_profile, slot_object, Member2d, Object, ProfileFrame, Slot, EXTENT_CLASSES, SLOT_OBJECT,
};

/// A feature of extent kind `15` with one group of members for each profile.
/// Each limit plane is a point and a unit normal, the start plane first.
pub(crate) fn open_limit_document(
    function: &str,
    frame: &ProfileFrame,
    profiles: &[Vec<Member2d>],
    planes: [([f64; 3], [f64; 3]); 2],
    profile_side: Slot,
) -> Vec<u8> {
    let mut body = part_body_with_profile(function, 72, run_profile(0));
    let base = body.len() - 76;
    let end = base + 20 * (profiles.len() - 1);
    body.resize(end + 304, 0);
    let mut extra = Vec::new();
    for (index, members) in profiles.iter().enumerate() {
        let profile = run_profile(index);
        let at = base + 72 + 20 * index;
        body[at..at + 4].copy_from_slice(&profile.to_le_bytes());
        extra.extend(profile_group(profile - 1, frame, 1, profile + 99, members));
    }
    let mut classes = EXTENT_CLASSES.to_vec();
    number_profile_classes(&mut extra, &mut classes);
    let mut put = |after: usize, object: Option<Object>| {
        if let Some(object) = object {
            body[end + after..end + after + 4].copy_from_slice(&object.id.to_le_bytes());
            extra.push(object);
        }
    };
    let plane = |id, (point, normal): ([f64; 3], [f64; 3])| {
        let mut body = vec![0_u8; 61 - 8];
        put_reals(&mut body, 13, &point);
        put_reals(&mut body, 37, &normal);
        Some(Object {
            id,
            form: 0,
            flags: 0,
            body,
        })
    };
    put(100, slot_object(SLOT_OBJECT, Slot::Double(15.0)));
    put(128, slot_object(SLOT_OBJECT + 1, Slot::Double(2.0)));
    put(156, slot_object(SLOT_OBJECT + 2, profile_side));
    put(268, plane(SLOT_OBJECT + 3, planes[0]));
    put(296, plane(SLOT_OBJECT + 4, planes[1]));
    feature_with_groups(body, extra, &classes)
}
