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
//! every operation after the first has a timeline position, and the table of
//! each instance that contains it is read. Where the entry at its cursor is
//! not the current placement, no item holds the last move of the instance: the
//! states hold the poses of the table, and a loss names them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::design::ops::assembly::creating_features;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::design::state_chain::ArenaChains;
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
    /// The timeline position from which every occurrence of the path exists and
    /// has its current owner.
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

    /// Whether the table states a pose before the item at `position`.
    fn states_before(&self, position: usize) -> bool {
        position
            .checked_sub(1)
            .is_none_or(|before| self.at(before).is_some())
    }

    fn current(&self) -> Option<Transform> {
        self.entries
            .get(self.current)
            .map(|(_, transform)| *transform)
    }
}

/// How the entry at the cursor of a track stands to the current placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cursor {
    /// The entry is the current placement.
    Current,
    /// The entry states another pose in the same container.
    Moved,
    /// No track of a containing occurrence gives the frame to compare in.
    Unchecked,
}

/// The words of the loss of [`Cursor::Unchecked`] after "each occurrence".
const UNCHECKED: &str = "whose operation table is not compared with that pose, because the decoder reads no poses of an occurrence that contains it from a table";

/// The occurrence poses that the operation tables of a scope state.
#[derive(Default)]
pub(super) struct StatePoses {
    tracks: BTreeMap<Instance, Track>,
    positions: BTreeMap<FeatureId, usize>,
    /// The features that change poses or create an occurrence, and nothing
    /// else of the membership, where the tables state the poses before them.
    read: BTreeSet<FeatureId>,
    /// The first position with an occurrence of a dropped track.
    unchecked_from: Option<usize>,
    /// The first position with an occurrence that no item moved to its current
    /// placement.
    moved_from: Option<usize>,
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
    if poses.unchecked_from.is_some() || poses.moved_from.is_some() {
        let current = ir
            .design
            .evaluations
            .iter()
            .filter_map(current_feature)
            .collect::<BTreeSet<_>>();
        losses.extend(poses.unchecked_from.and_then(|from| {
            gap.unproven((from, UNCHECKED), &current, |feature| poses.reads(feature))
        }));
        losses.extend(
            poses
                .moved_from
                .and_then(|from| gap.uncaptured(from, &current)),
        );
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
        poses.drop_unchecked();
        if complete {
            poses.read = moved
                .into_iter()
                .filter(|(feature, instances)| {
                    let Some(position) = poses.positions.get(*feature) else {
                        return false;
                    };
                    model.moves.contains(*feature)
                        && instances.iter().all(|instance| {
                            instance
                                .as_ref()
                                .and_then(|instance| poses.tracks.get(instance))
                                .is_some_and(|track| track.states_before(*position))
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

    /// Drops each track inside an instance without one, and finds the first
    /// position with an instance that no item moved to its current placement.
    fn drop_unchecked(&mut self) {
        loop {
            let dropped = self
                .tracks
                .iter()
                .filter(|(instance, track)| self.cursor(instance, track) == Cursor::Unchecked)
                .map(|(instance, _)| instance.clone())
                .collect::<Vec<_>>();
            if dropped.is_empty() {
                break;
            }
            for instance in dropped {
                if let Some(track) = self.tracks.remove(&instance) {
                    let from = self.unchecked_from.unwrap_or(track.exists_from);
                    self.unchecked_from = Some(track.exists_from.min(from));
                }
            }
        }
        self.moved_from = self
            .tracks
            .iter()
            .filter(|(instance, track)| self.cursor(instance, track) == Cursor::Moved)
            .map(|(_, track)| track.exists_from)
            .min();
    }

    /// How the entry at the cursor of `track` stands to the current placement
    /// of `instance` in the instance that contains it.
    fn cursor(&self, instance: &[OccurrenceId], track: &Track) -> Cursor {
        let expected = match instance.split_last() {
            Some((_, [])) => Some(track.stored),
            Some((_, outer)) => self
                .tracks
                .get(outer)
                .and_then(Track::current)
                .and_then(|container| container.compose(track.stored).ok()),
            None => None,
        };
        match track.current().zip(expected) {
            Some((world, expected)) if agree(world, expected) => Cursor::Current,
            Some(_) => Cursor::Moved,
            None => Cursor::Unchecked,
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
        let order = ArenaChains::of_evaluations(evaluations).bases_first();
        for index in order {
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
    matches!(
        place
            .source_settings
            .get("f3d:item_kind")
            .and_then(NativeOption::literal_text),
        Some("NewComponent" | "CopyPaste")
    )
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
    /// The occurrences that a feature creates and no `Place` of the timeline
    /// names.
    otherwise_created: BTreeSet<&'a OccurrenceId>,
    /// The occurrence to which each cut-and-paste gives another owner.
    pasted: BTreeMap<&'a FeatureId, &'a OccurrenceId>,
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
        let otherwise_created = creating_features(&ir.design.features)
            .into_keys()
            .filter(|occurrence| !created.contains_key(occurrence))
            .collect();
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
            otherwise_created,
            pasted: ir
                .design
                .features
                .iter()
                .filter_map(|feature| match &feature.definition.operation {
                    FeatureOperation::Place(place) if place.is_cut_paste() => {
                        Some((&feature.id, &place.occurrence))
                    }
                    _ => None,
                })
                .collect(),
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
            records => records.to_vec(),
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

    /// The position from which `occurrence` exists. One that no feature creates
    /// exists in every state (§6.7), and its table gives no pose before `first`.
    /// `None` where a feature other than a `Place` creates it.
    fn exists_from(&self, occurrence: &OccurrenceId, first: usize) -> Option<usize> {
        match self.created.get(occurrence) {
            Some((position, _)) => Some(*position),
            None => (!self.otherwise_created.contains(occurrence)).then_some(first),
        }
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
        // A component that another item makes has a creating operation that is
        // no timeline item. Its entry is the first and gives the pose until
        // the next one.
        let first = steps.first()?.map_or(0, |(_, position)| position);
        let exists_from = instance
            .iter()
            .map(|occurrence| self.exists_from(occurrence, first))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .max()?;
        // The table of a path that a cut-and-paste makes starts at that item.
        // The item is not read, so a loss names the states before it.
        let starts_at_paste = steps
            .first()?
            .and_then(|(feature, _)| self.pasted.get(feature))
            .is_some_and(|occurrence| instance.contains(occurrence));
        let exists_from = if starts_at_paste {
            exists_from.max(first)
        } else {
            exists_from
        };
        let entries = history
            .entries
            .iter()
            .zip(steps)
            .enumerate()
            .map(|(index, (entry, step))| {
                let position = match step {
                    Some((_, position)) => *position,
                    None if index == 0 => first,
                    None => return None,
                };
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
