// SPDX-License-Identifier: Apache-2.0
//! Synthetic pattern profiles with inline members
//! (`docs/formats/solidedge.md` §5.4).

use super::{
    legacy, profile_2d_body, profile_group, second_member_table, slotted_document, Dress, Member2d,
    Object, ProfileFrame, DRESSUP_CLASSES,
};

/// The identifier of the first pattern profile of [`document`]; each later
/// one has the next identifier.
pub(crate) const PATTERN: u32 = 310;

/// The size of the curve entry with tag `tag`; an unknown tag has a line size.
fn entry_size(tag: u8) -> usize {
    match tag {
        b't' => 58,
        b's' => 42,
        _ => 49,
    }
}

/// A pattern profile: its frame and, for each member, the identifier and the
/// tag of its curve entry.
pub(crate) struct Pattern<'a> {
    pub(crate) frame: ProfileFrame,
    pub(crate) members: &'a [(u32, u8)],
    /// The difference between the two stored member counts.
    pub(crate) count_error: u32,
}

impl Pattern<'_> {
    fn object(&self, id: u32) -> Object {
        let count = u32::try_from(self.members.len()).unwrap();
        let mut body = vec![0_u8; 4];
        body.extend_from_slice(&count.to_le_bytes());
        for (member, _) in self.members {
            body.extend_from_slice(&member.to_le_bytes());
        }
        body.extend_from_slice(&(count + self.count_error).to_le_bytes());
        body.extend_from_slice(&[1, 1]);
        for (_, tag) in self.members {
            body.push(*tag);
            body.resize(body.len() + entry_size(*tag) - 1, 0x3f);
        }
        let frame = [self.frame.origin, self.frame.normal, self.frame.x_axis];
        for value in frame.iter().flatten() {
            body.extend_from_slice(&value.to_le_bytes());
        }
        Object {
            id,
            form: 13,
            flags: 0,
            body,
        }
    }
}

/// A document with one feature of `function`, object 10. `words` and `slots`
/// give the values after the function name. Source `k` is the profile group
/// `100 + 1000 k` on the XY plane, with members from `200 + 1000 k`.
pub(crate) fn document(
    function: &str,
    words: &[(usize, u32)],
    sources: &[&[Member2d]],
    patterns: &[Pattern<'_>],
    slots: &[(usize, Dress)],
) -> Vec<u8> {
    document_of(function, words, source_groups(sources), patterns, slots)
}

/// As [`document`], but the last entry of the member list of the first source
/// holds `stale`, and the second member table (§5.1) names its curve.
pub(crate) fn document_with_replaced_member(
    function: &str,
    words: &[(usize, u32)],
    sources: &[&[Member2d]],
    patterns: &[Pattern<'_>],
    stale: u32,
) -> Vec<u8> {
    let count = u32::try_from(sources[0].len()).unwrap();
    let current: Vec<u32> = (200..200 + count).collect();
    let mut first = current.clone();
    *first.last_mut().unwrap() = stale;
    let mut extra = source_groups(sources);
    let list = extra.iter_mut().find(|object| object.id == 102).unwrap();
    list.body = profile_2d_body(&first);
    list.body.extend(second_member_table(&current, 1));
    document_of(function, words, extra, patterns, &[])
}

/// As [`document`], but the first source profile stores only its first member
/// table containing `first`.
pub(crate) fn document_with_single_table_source(
    function: &str,
    words: &[(usize, u32)],
    sources: &[&[Member2d]],
    patterns: &[Pattern<'_>],
    first: &[u32],
) -> Vec<u8> {
    let mut extra = source_groups(sources);
    let list = extra.iter_mut().find(|object| object.id == 102).unwrap();
    list.body = profile_2d_body(first);
    document_of(function, words, extra, patterns, &[])
}

/// The profile groups of `sources`.
fn source_groups(sources: &[&[Member2d]]) -> Vec<Object> {
    let xy = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let mut extra = Vec::new();
    for (source, members) in (0_u32..).zip(sources) {
        let base = 1000 * source;
        extra.extend(profile_group(100 + base, &xy, 1, 200 + base, members));
    }
    extra
}

fn document_of(
    function: &str,
    words: &[(usize, u32)],
    mut extra: Vec<Object>,
    patterns: &[Pattern<'_>],
    slots: &[(usize, Dress)],
) -> Vec<u8> {
    for (id, pattern) in (PATTERN..).zip(patterns) {
        extra.push(pattern.object(id));
    }
    let classes = legacy::classes(&DRESSUP_CLASSES);
    slotted_document(function, words, extra, slots, &classes)
}

/// A document with one feature of `function`, object 10, and the objects
/// `extra`. `words` gives the values after the function name.
pub(crate) fn feature_document(
    function: &str,
    words: &[(usize, u32)],
    extra: Vec<Object>,
) -> Vec<u8> {
    document_of(function, words, extra, &[], &[])
}
