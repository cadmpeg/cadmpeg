// SPDX-License-Identifier: Apache-2.0
//! Synthetic sweep documents (`docs/formats/solidedge.md` §5.3).

use super::{
    feature_with_groups, part_body, profile_group, Member2d, ProfileFrame, SKETCH_CLASSES,
};

/// The profile set of trace curve `index` of [`sweep_document`].
pub(crate) const fn sweep_trace_set(index: u32) -> u32 {
    100 + 10 * index
}

/// The profile set of section `index` of [`sweep_document`].
pub(crate) const fn sweep_section_set(index: u32) -> u32 {
    200 + 10 * index
}

/// The profile groups of one list of [`sweep_document`].
pub(crate) type SweepGroup<'a> = (&'a ProfileFrame, &'a [Member2d]);

/// A document with one `JMMultiSweepProtrusionFunction` feature, object 10,
/// whose profile lists are the trace curve groups and the section groups
/// given (§5.3). Each list starts 12 bytes before its first entry with a
/// header of the count; the section list follows the trace list.
pub(crate) fn sweep_document(traces: &[SweepGroup<'_>], sections: &[SweepGroup<'_>]) -> Vec<u8> {
    scaled_sweep_document(traces, sections, Some([1.0, 1.0]))
}

pub(crate) fn scaled_sweep_document(
    traces: &[SweepGroup<'_>],
    sections: &[SweepGroup<'_>],
    scales: Option<[f64; 2]>,
) -> Vec<u8> {
    let mut body = part_body("JMMultiSweepProtrusionFunction");
    let mut extra = Vec::new();
    let mut list = |body: &mut Vec<u8>, groups: &[SweepGroup<'_>], set: fn(u32) -> u32| {
        body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
        body.extend_from_slice(&u32::try_from(groups.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
        for (index, (frame, members)) in groups.iter().enumerate() {
            let base = set(u32::try_from(index).unwrap());
            body.extend_from_slice(&(base + 1).to_le_bytes());
            body.extend_from_slice(&[0xab; 16]);
            extra.extend(profile_group(base, frame, 1, base + 5, members));
        }
    };
    body.resize(body.len() + 60, 0);
    list(&mut body, traces, sweep_trace_set);
    list(&mut body, sections, sweep_section_set);
    let end = body.len();
    body.resize(end + 632, 0);
    let mut classes = SKETCH_CLASSES.to_vec();
    let double_form = u16::try_from(classes.len()).unwrap();
    classes.push("Double Value Object");
    if let Some(scales) = scales {
        for (index, (offset, value)) in [600, 628].into_iter().zip(scales).enumerate() {
            let id = 4000 + u32::try_from(index).unwrap();
            body[end + offset..end + offset + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(super::Object {
                id,
                form: double_form,
                flags: 0,
                body: value.to_le_bytes().to_vec(),
            });
        }
    }
    feature_with_groups(body, extra, &classes)
}
