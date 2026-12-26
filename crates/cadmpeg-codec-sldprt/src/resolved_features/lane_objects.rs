// SPDX-License-Identifier: Apache-2.0
//! The named objects of a lane in stream order, by their identifiers.

use std::collections::HashMap;

use crate::records::{FeatureInputLane, ObjectId};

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

pub(super) fn before(lane: &FeatureInputLane, start: usize) -> Vec<u32> {
    let mut before = first_names(lane)
        .into_iter()
        .filter(|(_, offset)| *offset < start)
        .map(|(id, offset)| (offset, id))
        .collect::<Vec<_>>();
    before.sort_unstable_by(|left, right| right.cmp(left));
    before.into_iter().map(|(_, id)| id).collect()
}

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
