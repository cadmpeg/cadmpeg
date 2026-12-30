// SPDX-License-Identifier: Apache-2.0
//! The occurrence poses of the states between the features of a Fusion
//! timeline (§5.4).
//!
//! An operation table stores the poses of one placed instance in the frame of
//! the scope's definition: one entry for its creation and one for each
//! timeline item that moves it. The pose in the state after an item is that
//! of the last entry whose operation is at or before the item. An occurrence
//! exists from its creating feature on (§6.7), which can be later than the
//! first entry, and no state before that feature has a pose of it.
//!
//! The table of an instance is read where its path resolves to occurrences,
//! every operation has a timeline position, the entry at its cursor equals
//! the current placement, and the table of each instance that contains it is
//! read.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::records::Records;
use super::states::{PoseGap, Scope};
use crate::design::components::neutral_transform;
use crate::loss::F3dLossCode;
use crate::xref::operation_pose::{agree, PoseHistory, StreamPoseHistories};

#[cfg(test)]
mod tests;

/// The occurrences of a placed instance, outermost first.
type Instance = Vec<OccurrenceId>;

/// The poses of one placed instance through the timeline.
struct Track {
    /// The placement that its last occurrence resolves to.
    stored: Transform,
    /// The timeline position from which every occurrence of the path exists.
    exists_from: usize,
    /// The timeline position of each entry and the pose after it in the frame
    /// of the scope's definition, in timeline order.
    entries: Vec<(usize, Transform)>,
    /// The entry of the current state.
    current: usize,
    /// The indices of the entries with the flag pair `00 00`.
    unsettled: BTreeSet<usize>,
}

impl Track {
    /// The index of the entry that holds the pose in the state after the item
    /// at `position`, if the instance exists in it.
    fn entry_at(&self, position: usize) -> Option<usize> {
        if position < self.exists_from {
            return None;
        }
        self.entries
            .partition_point(|(at, _)| *at <= position)
            .checked_sub(1)
    }

    /// The pose in the state after the item at `position`, if the instance
    /// exists in it.
    fn at(&self, position: usize) -> Option<Transform> {
        Some(self.entries.get(self.entry_at(position)?)?.1)
    }

    fn current(&self) -> Option<Transform> {
        self.entries
            .get(self.current)
            .map(|(_, transform)| *transform)
    }
}

/// Why the states do not take the poses of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unproven {
    /// The entry at the cursor of the table, or of the table of a containing
    /// occurrence, is not the current placement.
    Differs,
    /// No track of a containing occurrence gives the frame to compare in.
    Unchecked,
}

impl Unproven {
    /// The words of the loss after "each occurrence".
    const fn reason(self) -> &'static str {
        match self {
            Self::Differs => "whose operation table, or that of an occurrence that contains it, states another pose at the saved timeline position",
            Self::Unchecked => "whose operation table is not compared with that pose, because the decoder reads no poses of an occurrence that contains it from a table",
        }
    }
}

/// The occurrence poses that the operation tables of a scope state.
#[derive(Default)]
pub(super) struct StatePoses {
    tracks: BTreeMap<Instance, Track>,
    positions: BTreeMap<FeatureId, usize>,
    /// The features that change poses or create an occurrence, and nothing
    /// else of the membership, where the tables state the poses before them.
    read: BTreeSet<FeatureId>,
    /// The first position with an occurrence of a dropped track, by cause.
    unproven_from: BTreeMap<Unproven, usize>,
}

/// States in the evaluations of `scope` the poses that the operation tables
/// of `records` give, and restates in `losses` the loss of `gap`. Where the
/// limits that the decode has left do not admit the tables, the evaluations
/// keep the current poses and the loss names every item of `gap`.
pub(crate) fn state(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: &Records,
    (scope, gap): (&Scope, &PoseGap),
    losses: &mut Vec<LossNote>,
) {
    let Some(entries) = records
        .pose_histories
        .values()
        .flat_map(|tables| &tables.histories)
        .try_fold(0_u64, |acc, history| {
            acc.checked_add(u64_from_index(history.entries.len()))
        })
    else {
        return;
    };
    if entries == 0
        || ctx
            .admit_optional(0, entries, "state F3D operation-table poses")
            .is_err()
    {
        return;
    }
    let poses = StatePoses::of_scope(ir, records, scope);
    if let Some(charged) = gap.loss(|_| false) {
        if let Some(at) = losses.iter().position(|loss| *loss == charged) {
            match gap.loss(|feature| poses.reads(feature)) {
                Some(left) => losses[at] = left,
                None => {
                    losses.remove(at);
                }
            }
        }
    }
    if !poses.unproven_from.is_empty() {
        let current = ir
            .design
            .evaluations
            .iter()
            .filter_map(current_feature)
            .collect::<BTreeSet<_>>();
        losses.extend(poses.unproven_from.iter().filter_map(|(cause, from)| {
            gap.unproven((*from, cause.reason()), &current, |feature| {
                poses.reads(feature)
            })
        }));
    }
    losses.extend(poses.flags_assumed(&ir.design.evaluations));
    poses.state(&mut ir.design.evaluations);
}

/// The feature after which `evaluation` holds the current state.
fn current_feature(evaluation: &Evaluation) -> Option<&FeatureId> {
    let Evaluated::State(at) = &evaluation.of else {
        return None;
    };
    let Position::After(Member::Feature(feature)) = at else {
        return None;
    };
    matches!(&evaluation.content.as_ref()?.base, StateBase::Current(current) if current == at)
        .then_some(feature)
}

/// The indices of `evaluations` with each base before the evaluations that
/// build on it.
fn base_first(evaluations: &[Evaluation]) -> Vec<usize> {
    let index = evaluations
        .iter()
        .enumerate()
        .map(|(at, evaluation)| (&evaluation.id, at))
        .collect::<BTreeMap<_, _>>();
    let mut placed = vec![false; evaluations.len()];
    let mut order = Vec::with_capacity(evaluations.len());
    for start in 0..evaluations.len() {
        let mut chain = Vec::new();
        let mut next = Some(start);
        while let Some(at) = next.filter(|at| !placed[*at]) {
            placed[at] = true;
            chain.push(at);
            next = match evaluations[at]
                .content
                .as_ref()
                .map(|content| &content.base)
            {
                Some(StateBase::Evaluation(base)) => index.get(base).copied(),
                _ => None,
            };
        }
        order.extend(chain.into_iter().rev());
    }
    order
}

impl StatePoses {
    /// Whether the states before `feature` hold the occurrence poses and the
    /// membership before it. A feature that gives an occurrence or a body
    /// another owner is not read.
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
        let model = Model::of(ir, scope, &poses.positions);
        let mut named = BTreeSet::new();
        let mut contested = BTreeSet::new();
        let mut moved = BTreeMap::<&FeatureId, Vec<Option<Instance>>>::new();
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
                let instance = model.instance(tables, history);
                for (feature, _) in steps.iter().flatten() {
                    moved.entry(*feature).or_default().push(instance.clone());
                }
                let Some(instance) = instance else {
                    complete = false;
                    continue;
                };
                if !named.insert(instance.clone()) {
                    contested.insert(instance.clone());
                }
                if let Some(track) = model.track(&instance, history, &steps) {
                    poses.tracks.insert(instance, track);
                }
            }
        }
        poses
            .tracks
            .retain(|instance, _| !contested.contains(instance));
        poses.drop_unproven();
        if complete {
            poses.read = moved
                .into_iter()
                .filter(|(feature, instances)| {
                    model.moves.contains(*feature)
                        && instances.iter().all(|instance| {
                            instance
                                .as_ref()
                                .is_some_and(|instance| poses.tracks.contains_key(instance))
                        })
                })
                .map(|(feature, _)| feature.clone())
                .collect();
            // Existence follows from the creating feature (§6.7), which
            // changes no pose of another occurrence.
            poses.read.extend(
                model
                    .created
                    .iter()
                    .filter(|(_, (_, feature))| model.creates.contains(*feature))
                    .filter(|(occurrence, _)| {
                        poses
                            .tracks
                            .keys()
                            .any(|instance| instance.last() == Some(**occurrence))
                    })
                    .map(|(_, (_, feature))| (*feature).clone()),
            );
        }
        poses
    }

    /// The loss of the entries with the flag pair `00 00` that give a state of
    /// `evaluations`, other than the current state, a pose.
    fn flags_assumed(&self, evaluations: &[Evaluation]) -> Option<LossNote> {
        let positions = evaluations
            .iter()
            .filter(|evaluation| {
                evaluation.content.is_some() && current_feature(evaluation).is_none()
            })
            .filter_map(|evaluation| match &evaluation.of {
                Evaluated::State(Position::After(Member::Feature(feature))) => {
                    self.positions.get(feature).copied()
                }
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let Some(entries) = self
            .tracks
            .values()
            .filter(|track| !track.unsettled.is_empty())
            .try_fold(0_usize, |acc, track| {
                let taken = positions
                    .iter()
                    .filter_map(|position| track.entry_at(*position))
                    .collect::<BTreeSet<_>>();
                acc.checked_add(taken.intersection(&track.unsettled).count())
            })
        else {
            return Some(F3dLossCode::OperationPoseFlagsAssumed.note(
                "operation-table entries that give the states between timeline items their poses store the flag pair 00 00 (count overflowed usize); the meaning of this pair is not settled, and the pose of each such entry is applied like that of the pair 01 00."
                    .to_owned(),
            ));
        };
        (entries > 0).then(|| {
            F3dLossCode::OperationPoseFlagsAssumed.note(format!(
                "{entries} of the operation-table entries that give the states between timeline items their poses store the flag pair 00 00; the meaning of this pair is not settled, and the pose of each such entry is applied like that of the pair 01 00."
            ))
        })
    }

    /// Drops each track whose entry at the cursor is not shown to be the
    /// current placement, and each track inside a dropped one.
    fn drop_unproven(&mut self) {
        let mut causes = BTreeMap::<Instance, Unproven>::new();
        loop {
            let dropped = self
                .tracks
                .iter()
                .filter_map(|(instance, track)| {
                    Some((instance.clone(), self.unproven(instance, track, &causes)?))
                })
                .collect::<Vec<_>>();
            if dropped.is_empty() {
                return;
            }
            for (instance, cause) in dropped {
                if let Some(track) = self.tracks.remove(&instance) {
                    self.unproven_from
                        .entry(cause)
                        .and_modify(|from| *from = track.exists_from.min(*from))
                        .or_insert(track.exists_from);
                }
                causes.insert(instance, cause);
            }
        }
    }

    /// Why the entry at the cursor of `track` is not shown to be the current
    /// placement of `instance`, if so. `causes` has the dropped instances.
    fn unproven(
        &self,
        instance: &[OccurrenceId],
        track: &Track,
        causes: &BTreeMap<Instance, Unproven>,
    ) -> Option<Unproven> {
        let (_, outer) = instance.split_last()?;
        let expected = if outer.is_empty() {
            Some(track.stored)
        } else if let Some(container) = self.tracks.get(outer) {
            container
                .current()
                .and_then(|container| container.compose(track.stored).ok())
        } else {
            return Some(causes.get(outer).copied().unwrap_or(Unproven::Unchecked));
        };
        match track.current().zip(expected) {
            Some((world, expected)) if agree(world, expected) => None,
            Some(_) => Some(Unproven::Differs),
            None => Some(Unproven::Unchecked),
        }
    }

    /// The poses of the state after the item at `position` that differ from
    /// the placements that the occurrences resolve to.
    fn at(&self, position: usize) -> BTreeMap<OccurrencePath, Transform> {
        self.tracks
            .iter()
            .filter_map(|(instance, track)| {
                let world = track.at(position)?;
                let local = match instance.split_last()? {
                    (_, []) => world,
                    (_, outer) => self
                        .tracks
                        .get(outer)?
                        .at(position)?
                        .try_inverse_affine()
                        .ok()?
                        .compose(world)
                        .ok()?,
                };
                (!agree(local, track.stored)).then(|| (path(instance), local))
            })
            .collect()
    }

    /// States in the delta of each of `evaluations` the poses that differ
    /// from those of its base.
    pub(super) fn state(&self, evaluations: &mut [Evaluation]) {
        if self.tracks.is_empty() {
            return;
        }
        let mut stated = BTreeMap::<EvaluationId, BTreeMap<OccurrencePath, Transform>>::new();
        for index in base_first(evaluations) {
            let evaluation = &mut evaluations[index];
            let Evaluated::State(at) = &evaluation.of else {
                continue;
            };
            let Position::After(Member::Feature(feature)) = at else {
                continue;
            };
            let (Some(position), Some(content)) =
                (self.positions.get(feature), evaluation.content.as_mut())
            else {
                continue;
            };
            let (base, alias) = match &content.base {
                StateBase::Evaluation(base) => {
                    (stated.get(base).cloned().unwrap_or_default(), false)
                }
                // The alias of the current state holds no difference (§5.4).
                StateBase::Current(current) => (BTreeMap::new(), current == at),
                StateBase::Empty => (BTreeMap::new(), false),
            };
            let poses = if alias {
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

fn path(instance: &[OccurrenceId]) -> OccurrencePath {
    OccurrencePath(
        instance
            .iter()
            .map(|occurrence| PathStep::new(StepRef::Occurrence(occurrence.clone())))
            .collect(),
    )
}

/// Whether an item of `operation` moves occurrences and gives no body or
/// occurrence another owner: a joint, a geometric relationship, or a capture
/// position.
fn moves_only(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Joint(_)
        | FeatureOperation::Unresolved {
            family: OperationFamily::Joint,
            ..
        } => true,
        FeatureOperation::Native { kind, .. } => {
            matches!(kind.as_str(), "f3d:Position" | "f3d:GeometricRelationship")
        }
        _ => false,
    }
}

/// Whether `operation` places a new component or a pasted instance.
fn creates_only(operation: &FeatureOperation) -> bool {
    let FeatureOperation::Place(place) = operation else {
        return false;
    };
    place.source_settings.iter().any(|(name, value)| {
        name.as_str() == "f3d:item_kind"
            && matches!(value, NativeOption::Text(Dimension::Literal(kind))
                if matches!(kind.as_str(), "NewComponent" | "CopyPaste"))
    })
}

/// The occurrences of the document that the tables of a scope can name.
struct Model<'a> {
    scope: &'a str,
    /// The definition that lists each occurrence.
    owners: BTreeMap<&'a str, &'a str>,
    /// The occurrence, its definition, and its placement, by native id.
    natives: BTreeMap<&'a str, (&'a OccurrenceId, &'a str, Transform)>,
    /// The features that move occurrences and change no owner.
    moves: BTreeSet<&'a FeatureId>,
    /// The `Place` features whose item creates an occurrence and gives no
    /// existing body or occurrence another owner.
    creates: BTreeSet<&'a FeatureId>,
    /// The first timeline position and feature that names each occurrence.
    created: BTreeMap<&'a OccurrenceId, (usize, &'a FeatureId)>,
}

impl<'a> Model<'a> {
    fn of(ir: &'a CadIr, scope: &'a Scope, positions: &BTreeMap<FeatureId, usize>) -> Self {
        let places = ir
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Place(place) => Some((&feature.id, &place.occurrence)),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        let of_kind = |test: fn(&FeatureOperation) -> bool| {
            ir.design
                .features
                .iter()
                .filter(|feature| test(&feature.definition.operation))
                .map(|feature| &feature.id)
                .collect::<BTreeSet<_>>()
        };
        let mut created = BTreeMap::<_, (usize, &FeatureId)>::new();
        for (feature, occurrence) in &places {
            let Some(position) = positions.get(*feature) else {
                continue;
            };
            let first = created.entry(*occurrence).or_insert((*position, *feature));
            if *position < first.0 {
                *first = (*position, *feature);
            }
        }
        Self {
            scope: scope.definition.as_str(),
            owners: ir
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
            natives: ir
                .model
                .occurrences
                .iter()
                .filter_map(|occurrence| {
                    Some((
                        occurrence.native_ref.as_ref()?.as_str(),
                        (
                            &occurrence.id,
                            occurrence.prototype.as_str(),
                            occurrence.transform.unwrap_or_default(),
                        ),
                    ))
                })
                .collect(),
            moves: of_kind(moves_only),
            creates: of_kind(creates_only),
            created,
        }
    }

    /// The instance that the path of `history` names, where it leads from the
    /// scope's definition through the definition of each occurrence.
    fn instance(&self, tables: &StreamPoseHistories, history: &PoseHistory) -> Option<Instance> {
        let records = match history.path_record_indices.as_slice() {
            [] => history
                .path_numbers
                .iter()
                .map(|number| tables.numbers.get(number).copied())
                .collect::<Option<Vec<_>>>()?,
            [record] => vec![*record],
            // The frame of a path of several references is not settled (DR-1253).
            _ => return None,
        };
        let mut owner = self.scope;
        let mut instance = Vec::with_capacity(records.len());
        for record in records {
            let native = tables.occurrences.get(&record)?;
            let (occurrence, definition, _) = self.natives.get(native.as_str())?;
            if self.owners.get(occurrence.as_str()) != Some(&owner) {
                return None;
            }
            owner = definition;
            instance.push((*occurrence).clone());
        }
        (!instance.is_empty()).then_some(instance)
    }

    /// The track of `instance` that `history` states, whose entries have the
    /// timeline features and positions `steps`.
    fn track(
        &self,
        instance: &[OccurrenceId],
        history: &PoseHistory,
        steps: &[Option<(&FeatureId, usize)>],
    ) -> Option<Track> {
        let last = instance.last()?;
        let stored = self
            .natives
            .values()
            .find(|(occurrence, _, _)| *occurrence == last)?
            .2;
        let exists_from = instance
            .iter()
            .map(|occurrence| Some(self.created.get(occurrence)?.0))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .max()?;
        let entries = history
            .entries
            .iter()
            .zip(steps)
            .map(|(entry, step)| {
                let (_, position) = (*step)?;
                if entry.removed() {
                    return None;
                }
                Some((position, neutral_transform(entry.matrix).ok()?))
            })
            .collect::<Option<Vec<_>>>()?;
        let ordered = entries.windows(2).all(|pair| pair[0].0 < pair[1].0);
        // Every state that holds the instance has an entry.
        if !ordered || entries.first()?.0 > exists_from {
            return None;
        }
        Some(Track {
            stored,
            exists_from,
            entries,
            current: history.cursor?,
            unsettled: history
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.unsettled())
                .map(|(index, _)| index)
                .collect(),
        })
    }
}
