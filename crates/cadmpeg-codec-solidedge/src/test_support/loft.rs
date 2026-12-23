// SPDX-License-Identifier: Apache-2.0
//! Synthetic loft documents (`docs/formats/solidedge.md` §5.3).

use super::{
    feature_with_groups, part_body, profile_group, slot_object, Member2d, ProfileFrame, Slot,
};

/// The first profile set of [`loft_document`]: section `k` is the group
/// `LOFT_SET + 10 * k`.
pub(crate) const LOFT_SET: u32 = 100;

/// A document with one `JMLoftedProtrusionFunction` feature, object 10, whose
/// section profiles are the groups given, in loft order. Section `k` is
/// stored 72 + 20 `k` bytes after the name; the list ends with a word that
/// names no profile.
pub(crate) fn loft_document(sections: &[(ProfileFrame, Vec<Member2d>)]) -> Vec<u8> {
    loft_document_with(sections, &[], None)
}

/// The class names of [`loft_document_with`], by form.
pub(super) const LOFT_CLASSES: [&str; 15] = [
    "ReferencePlaneObject",
    "CLSID_JMPart",
    "CLSID_JMGroup",
    "CLSID_JMPartOwner",
    "FeatureNavigatorObject",
    "CLSID_JProfileSet",
    "CLSID_JProfile",
    "CLSID_JProfile2d",
    "CLSID_JLine2d",
    "CLSID_JCircle2d",
    "CLSID_JArc2d",
    "CLSID_JKeyPoint2d",
    "CLSID_JConstraint2d",
    "CLSID_JPatternProfile",
    "Double Value Object",
];

/// Bytes after the function name to the guide count of a loft with `n`
/// sections, and to its two extent slots (§5.3).
fn loft_guide_count_after(n: usize) -> usize {
    440 + 20 * n
}
fn loft_extent_after(n: usize) -> [usize; 2] {
    [140 + 20 * n, 224 + 20 * n]
}

/// The first extent slot object of [`loft_document_with`].
const LOFT_EXTENT_OBJECT: u32 = 400;

/// As [`loft_document`], with the guide profiles `guides` (stored as the
/// guide list of §5.3) and, when `extent` is `Some`, both extent slots
/// holding that value.
pub(crate) fn loft_document_with(
    sections: &[(ProfileFrame, Vec<Member2d>)],
    guides: &[(ProfileFrame, Vec<Member2d>)],
    extent: Option<f64>,
) -> Vec<u8> {
    loft_document_with_classes(sections, guides, extent, &LOFT_CLASSES)
}

pub(super) fn loft_document_with_classes(
    sections: &[(ProfileFrame, Vec<Member2d>)],
    guides: &[(ProfileFrame, Vec<Member2d>)],
    extent: Option<f64>,
    classes: &[&str],
) -> Vec<u8> {
    let n = sections.len();
    let mut body = part_body("JMLoftedProtrusionFunction");
    let end = body.len();
    let size = 72 + 20 * n + 4;
    let size = size.max(loft_guide_count_after(n) + 8 + 20 * guides.len() + 4);
    body.resize(end + size.max(loft_extent_after(n)[1] + 4), 0);
    let mut extra = Vec::new();
    for (index, (frame, members)) in sections.iter().enumerate() {
        let step = u32::try_from(index).unwrap();
        let set = LOFT_SET + 10 * step;
        let at = end + 72 + 20 * index;
        body[at..at + 4].copy_from_slice(&(set + 1).to_le_bytes());
        extra.extend(profile_group(set, frame, 1, 500 + 10 * step, members));
    }
    let after = end + 72 + 20 * n;
    body[after..after + 4].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
    if !guides.is_empty() {
        let count = end + loft_guide_count_after(n);
        body[count..count + 4].copy_from_slice(&u32::try_from(guides.len()).unwrap().to_le_bytes());
        body[count + 4..count + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    }
    for (index, (frame, members)) in guides.iter().enumerate() {
        let step = u32::try_from(n + index).unwrap();
        let set = LOFT_SET + 10 * step;
        let at = end + loft_guide_count_after(n) + 8 + 20 * index;
        body[at..at + 4].copy_from_slice(&(set + 1).to_le_bytes());
        extra.extend(profile_group(set, frame, 1, 500 + 10 * step, members));
    }
    if let Some(value) = extent {
        for (index, after) in loft_extent_after(n).into_iter().enumerate() {
            let id = LOFT_EXTENT_OBJECT + u32::try_from(index).unwrap();
            let at = end + after;
            body[at..at + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(slot_object(id, Slot::Double(value)).unwrap());
        }
    }
    feature_with_groups(body, extra, classes)
}
