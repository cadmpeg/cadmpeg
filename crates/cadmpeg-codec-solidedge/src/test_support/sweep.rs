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
    body.resize(body.len() + 8, 0);
    feature_with_groups(body, extra, &SKETCH_CLASSES)
}
