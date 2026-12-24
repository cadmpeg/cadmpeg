// SPDX-License-Identifier: Apache-2.0
//! Bodies that class-`5b` groups own through their `65`, `60`, and `61`
//! rosters.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::topology::Sense;

use cadmpeg_core::decode::WorkBudget;

use super::leading_references;
use crate::families::object_frames::ObjectFrame;

/// References that the body groups of a stream of any size can read.
const GROUP_READS_FLOOR: usize = 1 << 12;
/// Further references for each byte of the stream.
// resource-cap: MAX_GROUP_READS_PER_INPUT_BYTE = 4
const MAX_GROUP_READS_PER_INPUT_BYTE: usize = 4;

/// One body of an object population.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::families) struct B5BodyGroup {
    /// Object id of the class-`5b` frame.
    pub(in crate::families) object_id: u32,
    /// Class-`5f` faces of the group, without the faces of datum planes.
    pub(in crate::families) faces: Vec<u32>,
    /// The population holds every roster and face that the group names.
    pub(in crate::families) complete: bool,
    /// The visible-body list names the group.
    pub(in crate::families) shown: bool,
    /// A class-`65` roster is between the group and its faces.
    pub(in crate::families) solid: bool,
    /// Face senses stated by the class-`61` rosters that this group owns.
    pub(in crate::families) chart_senses: BTreeMap<u32, Sense>,
}

struct Members<'a> {
    faces: Vec<u32>,
    rosters: Vec<&'a ObjectFrame>,
    complete: bool,
    solid: bool,
}

/// Return whether `frames` hold a class-`5b` group of `shown`.
pub(in crate::families) fn holds_group(frames: &[ObjectFrame], shown: &HashSet<u32>) -> bool {
    groups(frames).any(|frame| shown.contains(&frame.object_id))
}

fn groups(frames: &[ObjectFrame]) -> impl Iterator<Item = &ObjectFrame> {
    frames
        .iter()
        .filter(|frame| frame.family == 0xb5 && frame.class == 0x5b)
}

/// Body groups selected from an object stream and the count of closed groups
/// omitted because the visible-body list does not name them.
pub(super) struct BodyGroups {
    pub(super) groups: Vec<B5BodyGroup>,
    pub(super) excluded: usize,
}

/// The groups of `shown` that own result faces. When `shown` names groups of
/// `frames` and none of them owns a result face, the one group whose faces a
/// class-`65` roster owns is the body, and it is hidden.
pub(super) fn body_groups(
    stream: &[u8],
    frames: &[ObjectFrame],
    datum_faces: &HashSet<u32>,
    shown: &HashSet<u32>,
) -> BodyGroups {
    if !holds_group(frames, shown) {
        return BodyGroups {
            groups: Vec::new(),
            excluded: 0,
        };
    }
    let mut by_id = HashMap::<u32, Option<&ObjectFrame>>::new();
    for frame in frames {
        match by_id.get_mut(&frame.object_id) {
            Some(slot) => {
                if slot
                    .as_ref()
                    .is_some_and(|existing| !super::same_object_frame(stream, existing, frame))
                {
                    *slot = None;
                }
            }
            None => {
                by_id.insert(frame.object_id, Some(frame));
            }
        }
    }
    let mut named = HashSet::new();
    let (shown_groups, other_groups): (Vec<_>, Vec<_>) = groups(frames)
        .filter(|group| named.insert(group.object_id))
        .partition(|group| shown.contains(&group.object_id));
    let reads = WorkBudget::new(
        stream
            .len()
            .checked_mul(MAX_GROUP_READS_PER_INPUT_BYTE)
            .and_then(|reads| reads.checked_add(GROUP_READS_FLOOR))
            .unwrap_or(GROUP_READS_FLOOR),
    );
    let mut bodies = Vec::new();
    let mut hidden = Vec::new();
    for group in shown_groups.into_iter().chain(other_groups) {
        let members = members(stream, &by_id, datum_faces, group, &reads);
        let shown = shown.contains(&group.object_id);
        if members.faces.is_empty() || !(shown || members.solid) {
            if reads.exhausted() {
                break;
            }
            continue;
        }
        let chart_senses =
            super::shell_orientation::chart_senses_of_frames(stream, members.rosters.into_iter());
        let body = B5BodyGroup {
            object_id: group.object_id,
            faces: members.faces,
            complete: members.complete,
            shown,
            solid: members.solid,
            chart_senses,
        };
        if shown {
            bodies.push(body);
        } else {
            hidden.push(body);
        }
        if reads.exhausted() {
            break;
        }
    }
    if bodies.is_empty() && hidden.len() == 1 {
        return BodyGroups {
            groups: hidden,
            excluded: 0,
        };
    }
    BodyGroups {
        groups: bodies,
        excluded: hidden.len(),
    }
}

fn members<'a>(
    stream: &[u8],
    by_id: &HashMap<u32, Option<&'a ObjectFrame>>,
    datum_faces: &HashSet<u32>,
    group: &'a ObjectFrame,
    reads: &WorkBudget,
) -> Members<'a> {
    let mut members = Members {
        faces: Vec::new(),
        rosters: Vec::new(),
        complete: true,
        solid: false,
    };
    if matches!(by_id.get(&group.object_id), Some(None)) {
        members.complete = false;
        return members;
    }
    let mut reached = HashSet::from([group.object_id]);
    let mut open = vec![group];
    while let Some(roster) = open.pop() {
        if !reads.charge() {
            members.complete = false;
            break;
        }
        members.solid |= roster.class == 0x65;
        if roster.class == 0x61 {
            members.rosters.push(roster);
        }
        let Some(references) = roster.payload(stream).and_then(leading_references) else {
            members.complete = false;
            continue;
        };
        for reference in references {
            if !reads.charge() {
                members.complete = false;
                return members;
            }
            if datum_faces.contains(&reference) || !reached.insert(reference) {
                continue;
            }
            match by_id.get(&reference) {
                Some(Some(member)) if member.family == 0xb5 && member.class == 0x5f => {
                    members.faces.push(reference);
                }
                Some(Some(member))
                    if matches!(member.family, 0xb5 | 0xa8)
                        && matches!(member.class, 0x60 | 0x61 | 0x65) =>
                {
                    open.push(*member);
                }
                Some(Some(_)) => {}
                Some(None) | None => members.complete = false,
            }
        }
    }
    members
}

#[cfg(test)]
mod tests;
