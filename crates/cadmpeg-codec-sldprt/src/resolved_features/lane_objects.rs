// SPDX-License-Identifier: Apache-2.0
//! The named objects of a lane in stream order, by their identifiers.

use std::collections::HashMap;

use crate::records::{FeatureInputLane, ObjectId};

/// The offset of the first name of the object `source` in `lane`, and the
/// offset and identifier of the first name of each object after it, in stream
/// order. `None` where the lane holds no such object.
pub(super) fn from_object(
    lane: &FeatureInputLane,
    source: u32,
) -> Option<(usize, Vec<(usize, u32)>)> {
    let first = first_names(lane);
    let start = *first.get(&source)?;
    let mut after = first
        .into_iter()
        .filter(|(_, offset)| *offset > start)
        .map(|(id, offset)| (offset, id))
        .collect::<Vec<_>>();
    after.sort_unstable();
    Some((start, after))
}

/// The identifiers of the objects of `lane` whose first name is before the
/// offset `start`, the nearest first.
pub(super) fn before(lane: &FeatureInputLane, start: usize) -> Vec<u32> {
    let mut before = first_names(lane)
        .into_iter()
        .filter(|(_, offset)| *offset < start)
        .map(|(id, offset)| (offset, id))
        .collect::<Vec<_>>();
    before.sort_unstable_by(|left, right| right.cmp(left));
    before.into_iter().map(|(_, id)| id).collect()
}

/// The offset of the first name of each object of `lane`, by its identifier.
fn first_names(lane: &FeatureInputLane) -> HashMap<u32, usize> {
    let mut first = HashMap::<u32, usize>::new();
    for name in &lane.names {
        let id = name.object_id.and_then(ObjectId::value);
        if let (Some(id), Ok(offset)) = (id, usize::try_from(name.offset)) {
            first
                .entry(id)
                .and_modify(|first| *first = (*first).min(offset))
                .or_insert(offset);
        }
    }
    first
}
