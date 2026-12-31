// SPDX-License-Identifier: Apache-2.0
//! The features of a design scope in the order of its containers (§5.2).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;

use crate::design::container::Container;
use crate::design::ids::{ContainerId, FeatureId};
use crate::design::refs::Member;
use crate::design::scope::DesignScope;
use crate::document::Design;
use crate::identity_hash::FastBuildHasher;

/// The containers of a design, by their ids, from which the timeline of each
/// scope is read.
#[derive(Debug)]
pub struct Timelines<'a>(HashMap<&'a ContainerId, &'a Container, FastBuildHasher>);

/// The containers and the features of one scope, in the order of its roots,
/// each container with its members before the next member of the container
/// that holds it. Unordered members keep their stored order.
///
/// The timeline states what the containers state and decides nothing: a
/// reader that needs an order asks the containers around each feature for it.
#[derive(Debug, Default, cadmpeg_derive::New)]
pub struct ScopeTimeline<'a> {
    /// The containers, each before its members.
    pub containers: Vec<TimelineContainer<'a>>,
    /// The features.
    pub features: Vec<TimelineFeature<'a>>,
    /// The members that the timeline leaves out.
    pub problems: Vec<TimelineProblem<'a>>,
}

/// A container at its place in the timeline of a scope.
#[derive(Debug, Clone, cadmpeg_derive::New)]
pub struct TimelineContainer<'a> {
    /// The container.
    pub container: &'a Container,
    /// The container that lists it, by its place in
    /// [`ScopeTimeline::containers`], and its index among the members there.
    /// `None` for a root of the scope.
    pub parent: Option<(usize, usize)>,
    /// The places in [`ScopeTimeline::features`] of the features under it.
    pub features: Range<usize>,
}

/// A feature at its place in the timeline of a scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineFeature<'a> {
    /// The feature that a container lists, whether or not the design holds it.
    pub feature: &'a FeatureId,
    /// The container that lists it, by its place in
    /// [`ScopeTimeline::containers`].
    pub container: usize,
    /// Its index among the members of that container.
    pub ordinal: usize,
    /// Whether the stated rollback of a container around it excludes it.
    pub rolled_back: bool,
}

/// A member that the containers of a scope list and its timeline leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineProblem<'a> {
    /// The design holds no container of this id.
    MissingContainer(&'a ContainerId),
    /// The timeline holds this container at an earlier place.
    RepeatedContainer(&'a ContainerId),
    /// The timeline holds this feature at an earlier place.
    RepeatedFeature(&'a FeatureId),
}

impl fmt::Display for TimelineProblem<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingContainer(id) => write!(f, "container {id} is missing"),
            Self::RepeatedContainer(id) => write!(f, "container {id} is repeated or cyclic"),
            Self::RepeatedFeature(id) => write!(f, "feature {id} is repeated"),
        }
    }
}

struct Open<'a> {
    at: usize,
    members: std::iter::Enumerate<std::vec::IntoIter<&'a Member>>,
    bar: Option<usize>,
    rolled_back: bool,
}

impl<'a> Timelines<'a> {
    /// The timelines of the scopes of `design`. Where a container id is
    /// repeated, the first container is kept.
    #[must_use]
    pub fn new(design: &'a Design) -> Self {
        let mut by_id =
            HashMap::with_capacity_and_hasher(design.containers.len(), FastBuildHasher::default());
        for container in &design.containers {
            by_id.entry(container.id()).or_insert(container);
        }
        Self(by_id)
    }

    /// The timeline of `scope`.
    #[must_use]
    pub fn of(&self, scope: &'a DesignScope) -> ScopeTimeline<'a> {
        let mut timeline = ScopeTimeline::default();
        let mut seen_containers = HashSet::<_, FastBuildHasher>::default();
        let mut seen_features = HashSet::<_, FastBuildHasher>::default();
        let mut open = Vec::<Open<'a>>::new();
        let mut enter = |timeline: &mut ScopeTimeline<'a>, id, parent, rolled_back| {
            let Some(&container) = self.0.get(id) else {
                timeline
                    .problems
                    .push(TimelineProblem::MissingContainer(id));
                return None;
            };
            if !seen_containers.insert(id) {
                timeline
                    .problems
                    .push(TimelineProblem::RepeatedContainer(id));
                return None;
            }
            let start = timeline.features.len();
            timeline.containers.push(TimelineContainer {
                parent,
                ..TimelineContainer::new(container, start..start)
            });
            Some(Open {
                at: timeline.containers.len() - 1,
                members: container.members().into_iter().enumerate(),
                bar: container.built().map(<[Member]>::len),
                rolled_back,
            })
        };
        for root in &scope.roots {
            open.extend(enter(&mut timeline, root, None, false));
            while let Some(holder) = open.last_mut() {
                let Some((ordinal, member)) = holder.members.next() else {
                    timeline.containers[holder.at].features.end = timeline.features.len();
                    open.pop();
                    continue;
                };
                let (container, rolled_back) = (
                    holder.at,
                    holder.rolled_back || holder.bar.is_some_and(|bar| ordinal >= bar),
                );
                match member {
                    Member::Container(id) => {
                        let parent = Some((container, ordinal));
                        open.extend(enter(&mut timeline, id, parent, rolled_back));
                    }
                    Member::Feature(feature) if seen_features.insert(feature) => {
                        timeline.features.push(TimelineFeature {
                            feature,
                            container,
                            ordinal,
                            rolled_back,
                        });
                    }
                    Member::Feature(feature) => timeline
                        .problems
                        .push(TimelineProblem::RepeatedFeature(feature)),
                }
            }
        }
        timeline
    }
}

/// The places from `first` up through `above`. The containers of a cycle do
/// not end, so the climb ends after one place more than the `containers` of the
/// design.
pub fn climb<T>(
    first: Option<T>,
    containers: usize,
    above: impl FnMut(&T) -> Option<T>,
) -> impl Iterator<Item = T> {
    std::iter::successors(first, above)
        .zip(0..=containers)
        .map(|(place, _)| place)
}

/// The innermost container that two chains share. A chain lists the containers
/// around a member from the one that holds it to the root, each with the index
/// of its member that is or holds it. The result is the depth of the container
/// in `first`, then the index there of each chain.
#[must_use]
pub fn innermost_common<C: PartialEq>(
    first: &[(C, usize)],
    second: &[(C, usize)],
) -> Option<(usize, usize, usize)> {
    first
        .iter()
        .enumerate()
        .find_map(|(depth, (container, index))| {
            let (_, other) = second.iter().find(|(other, _)| other == container)?;
            Some((depth, *index, *other))
        })
}

impl<'a> ScopeTimeline<'a> {
    /// The containers around `feature`, from the one that lists it to the
    /// root, each with the index of its member that is or holds the feature.
    pub fn around(
        &self,
        feature: &TimelineFeature<'a>,
    ) -> impl Iterator<Item = (&'a Container, usize)> + '_ {
        let mut next = Some((feature.container, feature.ordinal));
        std::iter::from_fn(move || {
            let (at, ordinal) = next?;
            let TimelineContainer {
                container, parent, ..
            } = &self.containers[at];
            next = *parent;
            Some((*container, ordinal))
        })
    }

    /// The features that `container` holds, directly and in the containers in
    /// it.
    #[must_use]
    pub fn under(&self, container: &ContainerId) -> &[TimelineFeature<'a>] {
        self.containers
            .iter()
            .find(|held| held.container.id() == container)
            .map_or(&[], |held| &self.features[held.features.clone()])
    }
}

#[cfg(test)]
mod tests;
