// SPDX-License-Identifier: Apache-2.0
//! The named objects of a lane in stream order, by their identifiers.

use std::collections::HashMap;

use crate::records::{Feature, FeatureInputLane, ObjectId};

/// The bytes of a class declaration before the class name: the class marker
/// and the u16 length of the name.
pub(super) const DECLARATION_PREFIX: usize = 6;

/// The offset of the first name of the object `source` in `lane`, and the
/// offset and identifier of the first name of each object after it, in stream
/// order. `None` where the lane holds no such object.
pub(super) fn from_object(
    lane: &FeatureInputLane,
    source: u32,
) -> Option<(usize, Vec<(usize, u32)>)> {
    let first = first_names(lane);
    let start = usize::try_from(*first.get(&source)?).ok()?;
    let mut after = first
        .into_iter()
        .filter_map(|(id, offset)| Some((usize::try_from(offset).ok()?, id)))
        .filter(|&(offset, _)| offset > start)
        .collect::<Vec<_>>();
    after.sort_unstable();
    Some((start, after))
}

/// The object of `lane` whose first name is the last one before the offset
/// `start`.
pub(super) fn object_before(lane: &FeatureInputLane, start: usize) -> Option<u32> {
    first_names(lane)
        .into_iter()
        .filter(|(_, offset)| usize::try_from(*offset).is_ok_and(|offset| offset < start))
        .max_by_key(|(_, offset)| *offset)
        .map(|(id, _)| id)
}

/// The offset of the first name of each object of `lane`, by its identifier.
fn first_names(lane: &FeatureInputLane) -> HashMap<u32, u64> {
    let mut first = HashMap::<u32, u64>::new();
    for name in &lane.names {
        if let Some(id) = name.object_id.and_then(ObjectId::value) {
            first
                .entry(id)
                .and_modify(|offset| *offset = (*offset).min(name.offset))
                .or_insert(name.offset);
        }
    }
    first
}

/// The value of the one scalar named `name` that `lane` holds for `feature`.
/// Two such scalars with different values state none.
pub(super) fn scalar(lane: &FeatureInputLane, feature: &Feature, name: &str) -> Option<f64> {
    let names = lane
        .names
        .iter()
        .map(|entry| (entry.id.as_str(), entry.value.as_str()))
        .collect::<HashMap<_, _>>();
    let mut found: Option<u64> = None;
    for record in &lane.scalars {
        if record.feature_ref.as_deref() != Some(feature.id.as_str())
            || names.get(record.name.as_str()) != Some(&name)
        {
            continue;
        }
        let bits = record.value?.get().to_bits();
        match found {
            None => found = Some(bits),
            Some(prior) if prior == bits => {}
            Some(_) => return None,
        }
    }
    found.map(f64::from_bits)
}

/// The end of the class name of the one declaration of `class` in `window` of
/// `lane`. `None` where the window declares it more than once or never.
pub(super) fn declared(
    lane: &FeatureInputLane,
    window: std::ops::Range<usize>,
    class: &str,
) -> Option<usize> {
    let mut ends = lane.classes.iter().filter_map(|declared| {
        let at = usize::try_from(declared.offset).ok()?;
        (declared.name == class && window.contains(&at))
            .then(|| at.checked_add(DECLARATION_PREFIX + class.len()))?
    });
    let end = ends.next()?;
    ends.next().is_none().then_some(end)
}
