// SPDX-License-Identifier: Apache-2.0
//! The order in which `FreeCAD` builds the members of a Body.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;

use crate::design::feature::ReadFeature;
use crate::design::operation::ReadOperation;

/// The dependencies between the design objects of a document.
pub(super) struct BuildOrder<'a> {
    reads: HashMap<&'a FeatureId, &'a ReadFeature>,
    /// The Body that lists each object.
    owners: HashMap<&'a FeatureId, &'a FeatureId>,
}

/// A Body while its members are put in order.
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

/// Whether `read` adds nothing to the shape of its Body.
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

    /// The `members` of `body` in list order, with each sketch and datum that
    /// the list puts after a member that depends on it moved to before that
    /// member. The `Tip` stays in its place, and so does a sketch or a datum
    /// that depends on a member that is not built before it.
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

    /// Whether `read` can be built before `member`: it and each waiting member
    /// that it depends on are sketches and datums other than `member` and the
    /// `Tip`.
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

    /// The waiting members that `from` depends on, directly or through other
    /// objects. `None` where it depends on the result of the Body itself.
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
            // A solid feature links the Body that lists it, whose result it
            // does not read.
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
