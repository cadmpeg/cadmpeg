// SPDX-License-Identifier: Apache-2.0
//! The occurrence poses of the states between the features of a Fusion
//! timeline (§5.4).
//!
//! An operation table stores one entry for each timeline item that creates or
//! moves its occurrence. The pose of the occurrence in the state after an item
//! is that of its last entry whose operation is at or before the item, in the
//! frame of the scope's definition. An occurrence exists from its creating
//! feature on (§6.7), so no state before that feature has a pose of it.
//!
//! A table is read where its first entry is the `Place` feature that creates
//! an occurrence, every operation has a timeline position, and the entry at
//! its cursor equals the current placement. A nested occurrence is read where
//! each occurrence that contains it is read and is the one placement of its
//! definition.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::evaluation::{Evaluation, StateBase};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::records::Records;
use super::states::Scope;
use crate::design::components::neutral_transform;
use crate::xref::operation_pose::{agree, PoseHistory};

/// The poses of one occurrence through the timeline.
struct Track {
    occurrence: OccurrenceId,
    /// The occurrence that contains it, where the scope's definition does not.
    parent: Option<OccurrenceId>,
    /// The placement that its configuration resolves to.
    stored: Transform,
    /// The timeline position of each entry and the pose after it in the frame
    /// of the scope's definition, in timeline order.
    entries: Vec<(usize, Transform)>,
    /// The entry of the current state.
    current: usize,
}

impl Track {
    /// The pose in the state after the item at `position`, if the occurrence
    /// exists in it.
    fn at(&self, position: usize) -> Option<Transform> {
        let after = self.entries.partition_point(|(at, _)| *at <= position);
        Some(self.entries.get(after.checked_sub(1)?)?.1)
    }
}

/// The occurrence poses that the operation tables of a scope state.
#[derive(Default)]
pub(super) struct StatePoses {
    tracks: BTreeMap<OccurrenceId, Track>,
    positions: BTreeMap<FeatureId, usize>,
    /// The features whose changes of occurrence poses the tables state.
    read: BTreeSet<FeatureId>,
}

impl StatePoses {
    /// Whether the states before `feature` hold the occurrence poses before it.
    pub(super) fn reads(&self, feature: &FeatureId) -> bool {
        self.read.contains(feature)
    }

    pub(super) fn of_scope(ir: &CadIr, records: &Records, scope: &Scope) -> Self {
        let mut poses = Self {
            positions: scope
                .members
                .iter()
                .enumerate()
                .filter_map(|(position, member)| match member {
                    Member::Feature(feature) => Some((feature.clone(), position)),
                    Member::Container(_) => None,
                })
                .collect(),
            ..Self::default()
        };
        let operations = scope
            .items
            .iter()
            .filter_map(|(feature, (stream, record))| {
                Some((
                    (stream.as_str(), *record),
                    (feature, *poses.positions.get(feature)?),
                ))
            })
            .collect::<BTreeMap<_, _>>();
        let streams = operations
            .keys()
            .map(|(stream, _)| *stream)
            .collect::<BTreeSet<_>>();
        let created = created_occurrences(ir, &poses.positions);
        let owners = Owners::of(ir);
        let mut contested = BTreeSet::new();
        let mut named = BTreeMap::<&FeatureId, Vec<Option<&OccurrenceId>>>::new();
        let mut complete = true;
        for stream in streams {
            let Some(tables) = records.pose_histories.get(stream) else {
                complete = false;
                continue;
            };
            complete &= tables.unread == 0;
            for history in &tables.histories {
                let steps = history
                    .entries
                    .iter()
                    .map(|entry| {
                        operations
                            .get(&(stream, entry.operation_record_index))
                            .copied()
                    })
                    .collect::<Vec<_>>();
                let occurrence = steps
                    .first()
                    .copied()
                    .flatten()
                    .and_then(|(feature, _)| created.get(feature))
                    .copied();
                for (feature, _) in steps.iter().flatten() {
                    named.entry(*feature).or_default().push(occurrence);
                }
                let Some(track) = occurrence
                    .and_then(|occurrence| track(ir, scope, &owners, occurrence, history, &steps))
                else {
                    continue;
                };
                let occurrence = track.occurrence.clone();
                if poses.tracks.insert(occurrence.clone(), track).is_some() {
                    contested.insert(occurrence);
                }
            }
        }
        poses
            .tracks
            .retain(|occurrence, _| !contested.contains(occurrence));
        poses.drop_unproven();
        if complete {
            poses.read = named
                .into_iter()
                .filter(|(_, occurrences)| {
                    occurrences.iter().all(|occurrence| {
                        occurrence.is_some_and(|occurrence| poses.tracks.contains_key(occurrence))
                    })
                })
                .filter(|(feature, _)| {
                    created.contains_key(*feature) || !places_occurrence(ir, feature)
                })
                .map(|(feature, _)| feature.clone())
                .collect();
        }
        poses
    }

    /// Drops each track whose entry at the cursor is not the current
    /// placement, and each track inside a dropped one.
    fn drop_unproven(&mut self) {
        loop {
            let dropped = self
                .tracks
                .values()
                .filter(|track| {
                    let world = track
                        .entries
                        .get(track.current)
                        .map(|(_, transform)| *transform);
                    let expected = match &track.parent {
                        None => Some(track.stored),
                        Some(parent) => self
                            .tracks
                            .get(parent)
                            .and_then(|parent| parent.entries.get(parent.current))
                            .and_then(|(_, parent)| parent.compose(track.stored).ok()),
                    };
                    !world
                        .zip(expected)
                        .is_some_and(|(world, expected)| agree(world, expected))
                })
                .map(|track| track.occurrence.clone())
                .collect::<Vec<_>>();
            if dropped.is_empty() {
                return;
            }
            for occurrence in dropped {
                self.tracks.remove(&occurrence);
            }
        }
    }

    /// The poses of the state after the item at `position` that differ from
    /// the placements that the occurrences resolve to.
    fn at(&self, position: usize) -> BTreeMap<OccurrencePath, Transform> {
        self.tracks
            .values()
            .filter_map(|track| {
                let world = track.at(position)?;
                let local = match &track.parent {
                    None => world,
                    Some(parent) => self
                        .tracks
                        .get(parent)?
                        .at(position)?
                        .try_inverse_affine()
                        .ok()?
                        .compose(world)
                        .ok()?,
                };
                (!agree(local, track.stored)).then(|| (self.path(track), local))
            })
            .collect()
    }

    fn path(&self, track: &Track) -> OccurrencePath {
        let mut steps = vec![step(&track.occurrence)];
        let mut parent = track.parent.as_ref();
        while let Some(occurrence) = parent {
            steps.push(step(occurrence));
            parent = self
                .tracks
                .get(occurrence)
                .and_then(|track| track.parent.as_ref());
        }
        steps.reverse();
        OccurrencePath(steps)
    }

    /// States in the delta of each of `evaluations` the poses that differ
    /// from those of its base. A base precedes the evaluations it carries.
    pub(super) fn state(&self, evaluations: &mut [Evaluation]) {
        if self.tracks.is_empty() {
            return;
        }
        let mut stated = BTreeMap::<EvaluationId, BTreeMap<OccurrencePath, Transform>>::new();
        for evaluation in evaluations {
            let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of else {
                continue;
            };
            let (Some(position), Some(content)) =
                (self.positions.get(feature), evaluation.content.as_mut())
            else {
                continue;
            };
            let base = match &content.base {
                StateBase::Evaluation(base) => stated.get(base).cloned().unwrap_or_default(),
                StateBase::Empty | StateBase::Current(_) => BTreeMap::new(),
            };
            // The alias of the current state holds no difference (§5.4).
            let poses = if matches!(&content.base, StateBase::Current(at) if evaluation.of == Evaluated::State(at.clone()))
            {
                BTreeMap::new()
            } else {
                self.at(*position)
            };
            for path in base.keys().filter(|path| !poses.contains_key(path)) {
                content.delta.poses.insert(path.clone(), None);
            }
            for (path, pose) in &poses {
                if base.get(path) != Some(pose) {
                    content.delta.poses.insert(path.clone(), Some(*pose));
                }
            }
            stated.insert(evaluation.id.clone(), poses);
        }
    }
}

fn step(occurrence: &OccurrenceId) -> PathStep {
    PathStep {
        occurrence: StepRef::Occurrence(occurrence.clone()),
        configuration: None,
    }
}

fn placed(ir: &CadIr, feature: &FeatureId) -> Option<OccurrenceId> {
    let feature = ir
        .design
        .features
        .iter()
        .find(|candidate| candidate.id == *feature)?;
    match &feature.definition.operation {
        FeatureOperation::Place(place) => Some(place.occurrence.clone()),
        _ => None,
    }
}

fn places_occurrence(ir: &CadIr, feature: &FeatureId) -> bool {
    placed(ir, feature).is_some()
}

/// The occurrence that each creating `Place` feature of the timeline names:
/// the first of them that names it (§6.7).
fn created_occurrences<'a>(
    ir: &'a CadIr,
    positions: &BTreeMap<FeatureId, usize>,
) -> BTreeMap<&'a FeatureId, &'a OccurrenceId> {
    let mut first = BTreeMap::<&OccurrenceId, (usize, &FeatureId)>::new();
    for feature in &ir.design.features {
        let FeatureOperation::Place(place) = &feature.definition.operation else {
            continue;
        };
        let Some(position) = positions.get(&feature.id) else {
            continue;
        };
        let found = first
            .entry(&place.occurrence)
            .or_insert((*position, &feature.id));
        if *position < found.0 {
            *found = (*position, &feature.id);
        }
    }
    first
        .into_iter()
        .map(|(occurrence, (_, feature))| (feature, occurrence))
        .collect()
}

/// The definition that lists each occurrence, and the occurrences that place
/// each definition.
struct Owners<'a> {
    definitions: BTreeMap<&'a str, &'a str>,
    placements: BTreeMap<&'a str, Vec<&'a OccurrenceId>>,
}

impl<'a> Owners<'a> {
    fn of(ir: &'a CadIr) -> Self {
        let mut placements = BTreeMap::<_, Vec<_>>::new();
        for occurrence in &ir.model.occurrences {
            placements
                .entry(occurrence.prototype.as_str())
                .or_default()
                .push(&occurrence.id);
        }
        Self {
            definitions: ir
                .model
                .product_definitions
                .iter()
                .flat_map(|definition| {
                    definition
                        .occurrences
                        .iter()
                        .map(|occurrence| (occurrence.as_str(), definition.id.as_str()))
                })
                .collect(),
            placements,
        }
    }
}

/// The track of `occurrence` that `history` states, whose entries have the
/// timeline features and positions `steps`.
fn track(
    ir: &CadIr,
    scope: &Scope,
    owners: &Owners<'_>,
    occurrence: &OccurrenceId,
    history: &PoseHistory,
    steps: &[Option<(&FeatureId, usize)>],
) -> Option<Track> {
    // The frame of a path of several references is not settled (DR-1253).
    if history.path_record_indices.len() > 1 {
        return None;
    }
    let owner = *owners.definitions.get(occurrence.as_str())?;
    let parent = if owner == scope.definition.as_str() {
        None
    } else {
        match owners.placements.get(owner)?.as_slice() {
            [parent] => Some((*parent).clone()),
            _ => return None,
        }
    };
    let entries = history
        .entries
        .iter()
        .zip(steps)
        .map(|(entry, step)| {
            let (_, position) = (*step)?;
            (!entry.removed).then_some(())?;
            Some((position, neutral_transform(entry.matrix).ok()?))
        })
        .collect::<Option<Vec<_>>>()?;
    entries
        .windows(2)
        .all(|pair| pair[0].0 < pair[1].0)
        .then_some(())?;
    Some(Track {
        occurrence: occurrence.clone(),
        parent,
        stored: ir
            .model
            .occurrences
            .iter()
            .find(|candidate| candidate.id == *occurrence)?
            .transform
            .unwrap_or_default(),
        entries,
        current: history.cursor?,
    })
}
