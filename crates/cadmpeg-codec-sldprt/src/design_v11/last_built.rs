// SPDX-License-Identifier: Apache-2.0
//! The end position of the rollback bar from the stored bodies
//! (`docs/formats/sldprt.md` §3.4): a current body whose last modifying
//! feature is followed by suppressed features only.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use super::tree::Timeline;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};

/// The stored facts that name the feature a body was last modified by.
#[derive(Clone, Copy)]
pub(super) struct Bodies<'a> {
    pub(super) histories: &'a [FeatureHistory],
    pub(super) lanes: &'a [FeatureInputLane],
    /// The bodies of the current state.
    pub(super) current: &'a [BodyId],
    /// The source id of the last feature that modified each body.
    pub(super) modifiers: &'a [(String, u32)],
}

/// Whether a current body names, as the last feature that modified it, a
/// member of `timeline` that only suppressed members follow, in the timeline
/// and in the feature streams. A body that names a suppressed member states
/// no position: the suppression changed after the body was stored, and the bar
/// can have moved after it too.
pub(super) fn builds_the_last_feature(timeline: &Timeline, bodies: Bodies<'_>) -> bool {
    let records = records_by_source(bodies.histories);
    let member = |source: u32| {
        let record = (*records.get(&source)?)?;
        Some((record, timeline.features_by_record.get(&record.id)?))
    };
    bodies
        .modifiers
        .iter()
        .filter(|(body, _)| bodies.current.iter().any(|own| own.as_str() == body))
        .filter_map(|(_, source)| Some(member(*source)?.1))
        .any(|modifier| {
            timeline
                .features
                .iter()
                .rev()
                .find(|feature| !is_suppressed(feature))
                .is_some_and(|feature| feature.id == *modifier)
                && ends_the_lanes(modifier, timeline, bodies, member)
        })
}

fn is_suppressed(feature: &cadmpeg_ir::design::feature::Feature) -> bool {
    matches!(feature.suppressed, Some(Dimension::Literal(true)))
}

/// The history record of each source id, `None` where several records carry it.
fn records_by_source(histories: &[FeatureHistory]) -> HashMap<u32, Option<&Feature>> {
    let mut records = HashMap::new();
    for record in histories.iter().flat_map(|history| &history.features) {
        if let Some(source) = record.source_value() {
            records
                .entry(source)
                .and_modify(|held| *held = None)
                .or_insert(Some(record));
        }
    }
    records
}

/// Whether a lane names `last`, and each lane that does names after it only
/// suppressed members and the members nested under it.
fn ends_the_lanes<'a>(
    last: &FeatureId,
    timeline: &'a Timeline,
    bodies: Bodies<'a>,
    member: impl Fn(u32) -> Option<(&'a Feature, &'a FeatureId)>,
) -> bool {
    let parents = bodies
        .histories
        .iter()
        .flat_map(|history| &history.features)
        .filter_map(|record| Some((record.id.as_str(), record.tree_parent_record_id()?)))
        .collect::<HashMap<_, _>>();
    let suppressed = timeline
        .features
        .iter()
        .filter(|feature| is_suppressed(feature))
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    let nested = |record: &'a Feature| {
        let mut visited = HashSet::new();
        let mut at = record.id.as_str();
        while visited.insert(at) {
            if timeline.features_by_record.get(at) == Some(last) {
                return true;
            }
            let Some(parent) = parents.get(at) else {
                return false;
            };
            at = parent;
        }
        false
    };
    let mut named = false;
    for lane in bodies.lanes {
        let mut members = lane
            .names
            .iter()
            .filter_map(|name| member(name.object_id?.value()?))
            .skip_while(|(_, feature)| *feature != last)
            .peekable();
        if members.peek().is_none() {
            continue;
        }
        named = true;
        if members.any(|(record, feature)| !suppressed.contains(feature) && !nested(record)) {
            return false;
        }
    }
    named
}
