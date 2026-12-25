// SPDX-License-Identifier: Apache-2.0
//! The order in which `FreeCAD` builds the members of a Body.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;

use crate::design::feature::ReadFeature;
use crate::design::operation::ReadOperation;

pub(super) struct BuildOrder<'a> {
    reads: HashMap<&'a FeatureId, &'a ReadFeature>,
    /// The Body that lists each object.
    owners: HashMap<&'a FeatureId, &'a FeatureId>,
}

struct Building<'m> {
    body: &'m FeatureId,
    tip: Option<&'m FeatureId>,
    /// Each member, and whether it waits for its place.
    waiting: HashMap<&'m FeatureId, bool>,
}

impl Building<'_> {
    fn waits(&self, feature: &FeatureId) -> bool {
        self.waiting.get(feature) == Some(&true)
    }

    fn is_built(&self, feature: &FeatureId) -> bool {
        self.waiting.get(feature) == Some(&false)
    }
}

fn is_reference(read: &ReadFeature) -> bool {
    matches!(
        read.operation,
        ReadOperation::Sketch(_) | ReadOperation::Datum(_)
    )
}

impl<'a> BuildOrder<'a> {
    pub(super) fn of(read: &'a [ReadFeature]) -> Self {
        let mut owners = HashMap::new();
        for body in read {
            if let ReadOperation::Body(tree) = &body.operation {
                for child in &tree.children {
                    owners.entry(child).or_insert(&body.id);
                }
            }
        }
        Self {
            reads: read.iter().map(|feature| (&feature.id, feature)).collect(),
            owners,
        }
    }

    pub(super) fn members(
        &self,
        body: &FeatureId,
        members: &[FeatureId],
        tip: Option<&FeatureId>,
    ) -> Vec<FeatureId> {
        let mut building = Building {
            body,
            tip,
            waiting: members.iter().map(|member| (member, true)).collect(),
        };
        let mut ordered = Vec::new();
        for member in members {
            if !building.waits(member) {
                continue;
            }
            let mut earlier = self
                .awaited(member, &building)
                .unwrap_or_default()
                .into_iter()
                .filter(|read| read.id != *member && self.can_precede(read, member, &building))
                .collect::<Vec<_>>();
            earlier.sort_by_key(|read| (read.ordinal, &read.id));
            for id in earlier.into_iter().map(|read| &read.id).chain([member]) {
                if let Some(waits) = building.waiting.get_mut(id) {
                    *waits = false;
                }
                ordered.push(id.clone());
            }
        }
        ordered
    }

    fn can_precede(
        &self,
        read: &'a ReadFeature,
        member: &FeatureId,
        building: &Building<'_>,
    ) -> bool {
        let moves = |read: &ReadFeature| {
            is_reference(read) && read.id != *member && Some(&read.id) != building.tip
        };
        moves(read)
            && self
                .awaited(&read.id, building)
                .is_some_and(|awaited| awaited.into_iter().all(moves))
    }

    fn awaited(&self, from: &FeatureId, building: &Building<'_>) -> Option<Vec<&'a ReadFeature>> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = self
            .reads
            .get(from)
            .copied()
            .into_iter()
            .collect::<Vec<_>>();
        while let Some(read) = stack.pop() {
            let home = self
                .owners
                .get(&read.id)
                .copied()
                .filter(|_| !is_reference(read));
            let children = match &read.operation {
                ReadOperation::Body(tree) => tree.children.as_slice(),
                _ => &[],
            };
            for next in read.dependencies.iter().chain(children) {
                if home == Some(next) || building.is_built(next) {
                    continue;
                }
                if next == building.body {
                    return None;
                }
                let Some(target) = self.reads.get(next).copied() else {
                    continue;
                };
                if !seen.insert(next) {
                    continue;
                }
                if building.waits(next) {
                    found.push(target);
                }
                stack.push(target);
            }
        }
        Some(found)
    }
}
