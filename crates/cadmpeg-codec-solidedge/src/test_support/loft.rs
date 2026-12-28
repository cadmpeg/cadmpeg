// SPDX-License-Identifier: Apache-2.0
//! Synthetic loft documents (`docs/formats/solidedge.md` §5.3).

use super::{
    feature_with_groups, part_body, profile_group, slot_object, Member2d, ProfileFrame, Slot,
};

pub(crate) const LOFT_SET: u32 = 100;

pub(crate) fn loft_document(sections: &[(ProfileFrame, Vec<Member2d>)]) -> Vec<u8> {
    loft_document_with(sections, &[], None)
}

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

/// Where a loft stores its guide list (§5.3).
#[derive(Clone, Copy)]
pub(crate) enum GuideForm {
    Counted,
    Operands,
    Unended,
}

/// Bytes after the function name to the guide count of a loft with `n`
/// sections, and to its two extent slots (§5.3).
fn loft_guide_count_after(n: usize) -> usize {
    440 + 20 * n
}
fn loft_extent_after(n: usize) -> [usize; 2] {
    [140 + 20 * n, 224 + 20 * n]
}

const LOFT_EXTENT_OBJECT: u32 = 400;

/// As [`loft_document`], with the guide profiles `guides` (stored as the
/// guide list of §5.3) and, when `extent` is `Some`, both extent slots
/// holding that value.
pub(crate) fn loft_document_with(
    sections: &[(ProfileFrame, Vec<Member2d>)],
    guides: &[(ProfileFrame, Vec<Member2d>)],
    extent: Option<f64>,
) -> Vec<u8> {
    loft_document_with_classes(sections, guides, extent, GuideForm::Counted, &LOFT_CLASSES)
}

fn operand_region(guides: usize, ended: bool) -> (Vec<u8>, usize) {
    fn list(region: &mut Vec<u8>, entries: usize) {
        region.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
        region.extend_from_slice(&u32::try_from(entries).unwrap().to_le_bytes());
        if entries > 0 {
            region.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
            region.resize(region.len() + 20 * entries, 0);
        }
    }
    fn slots(region: &mut Vec<u8>, count: usize) {
        for _ in 0..count {
            region.extend_from_slice(&0x10_u32.to_le_bytes());
            region.resize(region.len() + 24, 0);
        }
    }
    let mut region = Vec::new();
    list(&mut region, 1);
    slots(&mut region, 8);
    let first_guide = region.len() + 12;
    list(&mut region, guides);
    list(&mut region, 1);
    slots(&mut region, 1);
    list(&mut region, 0);
    list(&mut region, 1);
    region.extend_from_slice(&[0; 4]);
    region.extend_from_slice(&u32::from(ended).to_le_bytes());
    (region, first_guide)
}

pub(super) fn loft_document_with_classes(
    sections: &[(ProfileFrame, Vec<Member2d>)],
    guides: &[(ProfileFrame, Vec<Member2d>)],
    extent: Option<f64>,
    form: GuideForm,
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
    let first_guide = match form {
        GuideForm::Counted => {
            body[after..after + 4].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
            let count = end + loft_guide_count_after(n);
            let stored = u32::try_from(guides.len()).unwrap();
            for (at, word) in [
                (count - 4, 0x8000_0010),
                (count, stored),
                (count + 4, 0x8000_0000),
            ] {
                body[at..at + 4].copy_from_slice(&u32::to_le_bytes(word));
            }
            count + 8
        }
        GuideForm::Operands | GuideForm::Unended => {
            let ended = matches!(form, GuideForm::Operands);
            let (region, first_guide) = operand_region(guides.len(), ended);
            body.resize(body.len().max(after + region.len()), 0);
            body[after..after + region.len()].copy_from_slice(&region);
            after + first_guide
        }
    };
    for (index, (frame, members)) in guides.iter().enumerate() {
        let step = u32::try_from(n + index).unwrap();
        let set = LOFT_SET + 10 * step;
        let at = first_guide + 20 * index;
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

/// The first slot object of [`lofted_flange_document`].
const FLANGE_SLOT_OBJECT: u32 = 400;

/// A document with one `JMLoftedFlangeAssocFunc` feature, object 10, whose
/// section profiles are the groups given, in loft order. `slots` holds each
/// `Double Value Object` slot by its offset after the name without the section
/// list (§15.8).
pub(crate) fn lofted_flange_document(
    sections: &[(ProfileFrame, Vec<Member2d>)],
    slots: &[(usize, f64)],
    legacy: bool,
) -> Vec<u8> {
    let span = 20 * sections.len();
    let mut body = part_body("JMLoftedFlangeAssocFunc");
    let end = body.len();
    body.resize(end + span + 400, 0);
    let mut put = |after: usize, word: u32| {
        body[end + after..end + after + 4].copy_from_slice(&word.to_le_bytes());
    };
    put(60, 0x8000_0010);
    put(64, u32::try_from(sections.len()).unwrap());
    put(68, 0x8000_0000);
    put(72 + span, 0x8000_0010);
    let mut extra = Vec::new();
    for (index, (frame, members)) in sections.iter().enumerate() {
        let step = u32::try_from(index).unwrap();
        let set = LOFT_SET + 10 * step;
        put(72 + 20 * index, set + 1);
        extra.extend(profile_group(set, frame, 1, 500 + 10 * step, members));
    }
    for (index, (after, value)) in slots.iter().enumerate() {
        let id = FLANGE_SLOT_OBJECT + u32::try_from(index).unwrap();
        put(after + span, id);
        extra.push(slot_object(id, Slot::Double(*value)).unwrap());
    }
    if legacy {
        feature_with_groups(body, extra, &super::legacy::classes(&LOFT_CLASSES))
    } else {
        feature_with_groups(body, extra, &LOFT_CLASSES)
    }
}
