// SPDX-License-Identifier: Apache-2.0
//! Base Features whose bodies a later timeline item consumes (§5.10).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::super::state_picks::refresh_native_loss;
use super::super::states::Scope;
use super::UNREAD_BODIES;
use crate::history_records::fast_map::{FastBuildHasher, FastMap, FastSet};
use crate::loss::F3dLossCode;

/// The body that the body-map pairs of each `(stream, entity suffix)` select,
/// or `None` where they select several.
pub(in crate::design_v11) type PairBodies = BTreeMap<(String, u64), Option<BodyId>>;

/// The features whose operation [`restate`] states, each with the native
/// options that it keeps.
#[derive(Default)]
pub(crate) struct Restated(BTreeMap<FeatureId, BTreeSet<String>>);

impl Restated {
    /// Removes from `losses` what no longer holds for the restated features,
    /// removes these features from `incomplete`, and adds those that keep no
    /// native option to `cleared`.
    pub(crate) fn note(
        &self,
        losses: &mut Vec<LossNote>,
        incomplete: &mut BTreeSet<FeatureId>,
        cleared: &mut BTreeSet<FeatureId>,
    ) {
        let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
        for (id, remaining) in &self.0 {
            refresh_native_loss(losses, id, remaining);
            let message =
                format!("feature {id}: the design operation does not state {UNREAD_BODIES}.");
            losses.retain(|loss| loss.code != omitted || loss.message != message);
            incomplete.remove(id);
            if remaining.is_empty() {
                cleared.insert(id.clone());
            }
        }
    }
}

/// Records that a pair of `suffix` in `stream` selects `body`.
pub(in crate::design_v11) fn pair(
    pairs: &mut PairBodies,
    stream: &str,
    suffix: u64,
    body: &BodyId,
) {
    pairs
        .entry((stream.to_owned(), suffix))
        .and_modify(|held| {
            if held.as_ref() != Some(body) {
                *held = None;
            }
        })
        .or_insert_with(|| Some(body.clone()));
}

/// States the bodies of each native Base Feature of `scope` whose body entity
/// suffixes all select one body in `pairs`, or whose one suffix no pair names
/// and whose state adds one body, where the state directly after
/// the feature holds each of these bodies and the latest stored state before
/// it holds none. Any other feature stays native and keeps its losses.
pub(in crate::design_v11) fn restate(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scope: &Scope,
    pairs: &PairBodies,
    losses: &mut Vec<LossNote>,
) -> Result<Restated, CodecError> {
    let mut restated = Restated::default();
    let found = consumed_results(ctx, ir, scope, pairs)?;
    for Found {
        index,
        id,
        bodies,
        assumed,
    } in found.into_iter().rev()
    {
        let operation = &mut ir.design.features[index].definition.operation;
        let FeatureOperation::Native {
            native_options,
            source_settings,
            ..
        } = operation
        else {
            continue;
        };
        let mut native_options = std::mem::take(native_options);
        native_options.remove(&suffix_option());
        let remaining: BTreeSet<String> = native_options
            .keys()
            .map(|name| name.as_str().to_owned())
            .collect();
        *operation = FeatureOperation::Stored {
            bodies: Some(bodies),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            source_settings: std::mem::take(source_settings),
            native_options,
        };
        if assumed {
            losses.push(F3dLossCode::FeatureBaseFeatureStateBodyAssumed.note(format!(
                "feature {id}: no body-map pair names the body entity suffix; the one body that the state after the feature adds is read as its result (DR-4190)"
            )));
        }
        restated.0.insert(id, remaining);
    }
    Ok(restated)
}

/// A native Base Feature whose stored states give its bodies.
struct Found {
    /// The position of the feature in the design.
    index: usize,
    id: FeatureId,
    bodies: Vec<BodyId>,
    /// No body-map pair names the body.
    assumed: bool,
}

/// The features that [`restate`] states, last first.
fn consumed_results(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope,
    pairs: &PairBodies,
) -> Result<Vec<Found>, CodecError> {
    let mut found = Vec::new();
    let native = ir
        .design
        .features
        .iter()
        .enumerate()
        .filter_map(|(index, feature)| {
            let suffixes = suffixes(&feature.definition.operation)?;
            Some((&feature.id, (index, suffixes)))
        })
        .collect::<BTreeMap<_, _>>();
    if native.is_empty() {
        return Ok(found);
    }
    let mut states = None;
    // Each stored state is based on the state after it, so the walk from the
    // last member finds that base in the cache of the resolver.
    for (at, member) in scope.members.iter().enumerate().rev() {
        let Member::Feature(id) = member else {
            continue;
        };
        let (Some((stream, _)), Some((index, suffixes))) = (scope.items.get(id), native.get(id))
        else {
            continue;
        };
        let states = states.get_or_insert_with(|| BodyStates::new(ctx, ir, scope));
        let selected = suffixes
            .iter()
            .map(|suffix| pairs.get(&(stream.clone(), *suffix)))
            .collect::<Vec<_>>();
        let assumed = matches!(selected.as_slice(), [None]);
        let bodies = if assumed {
            inserted_body(states, at).map(|body| vec![body])
        } else {
            selected
                .into_iter()
                .map(|body| body.cloned().flatten())
                .collect::<Option<Vec<_>>>()
        };
        let Some(bodies) = bodies else {
            continue;
        };
        let distinct = bodies.iter().collect::<BTreeSet<_>>();
        if bodies.is_empty() || distinct.len() != bodies.len() {
            continue;
        }
        ctx.charge_entities(1, "state F3D consumed Base Feature bodies")?;
        if contributes(states, at, &distinct) {
            found.push(Found {
                index: *index,
                id: id.clone(),
                bodies,
                assumed,
            });
        }
    }
    Ok(found)
}

pub(super) fn suffix_option() -> CodecName {
    cadmpeg_ir::codec_name!("f3d:body_entity_suffixes")
}

/// The body entity suffixes of a native Base Feature.
fn suffixes(operation: &FeatureOperation) -> Option<Vec<u64>> {
    let FeatureOperation::Native { native_options, .. } = operation else {
        return None;
    };
    let NativeOption::List(values) = native_options.get(&suffix_option())? else {
        return None;
    };
    values
        .iter()
        .map(|value| match value {
            NativeOption::Integer(Dimension::Literal(value)) => u64::try_from(*value).ok(),
            NativeOption::Text(Dimension::Literal(value)) => value.as_str().parse().ok(),
            _ => None,
        })
        .collect()
}

/// Whether the state directly after the member at `at`, in each configuration
/// that stores one, holds every one of `bodies`,
/// and the latest stated state before it holds none.
fn contributes(states: &mut BodyStates<'_, '_>, at: usize, bodies: &BTreeSet<&BodyId>) -> bool {
    let held = |state: &FastSet<&str>| {
        bodies
            .iter()
            .filter(|body| state.contains(body.as_str()))
            .count()
    };
    let after = states.after_indices(at);
    if after.is_empty() {
        return false;
    }
    for eval_idx in after {
        let Some(state) = states.resolve(eval_idx) else {
            return false;
        };
        if held(state) != bodies.len() {
            return false;
        }
    }
    for before in (0..at).rev() {
        let earlier = states.after_indices(before);
        if earlier.is_empty() {
            continue;
        }
        for eval_idx in earlier {
            let Some(state) = states.resolve(eval_idx) else {
                return false;
            };
            if held(state) != 0 {
                return false;
            }
        }
        return true;
    }
    true
}

/// The one body that the state directly after the member at `at` holds and
/// the latest stated state before it does not: the result of a Base Feature
/// with one body entity suffix that no body-map pair names.
fn inserted_body(states: &mut BodyStates<'_, '_>, at: usize) -> Option<BodyId> {
    let after = states.after_indices(at);
    let [after_idx] = after.as_slice() else {
        return None;
    };
    let mut inserted: BTreeSet<&str> = states.resolve(*after_idx)?.iter().copied().collect();
    for before in (0..at).rev() {
        let earlier = states.after_indices(before);
        if let [before_idx] = earlier.as_slice() {
            let state = states.resolve(*before_idx)?;
            for body in state {
                inserted.remove(*body);
            }
            break;
        }
        if !earlier.is_empty() {
            return None;
        }
    }
    let mut inserted = inserted.into_iter();
    let only = inserted.next().filter(|_| inserted.next().is_none())?;
    BodyId::mint(only.to_owned()).ok()
}

const BODY_STATE_CACHE_LIMIT: usize = 64;

#[derive(Clone, Copy)]
enum ChainRoot {
    Empty,
    Current {
        scope_idx: usize,
        current_idx: usize,
    },
}

#[derive(Clone, Copy)]
enum ChainOutcome {
    Ready {
        depth: Option<u64>,
        root: ChainRoot,
        parent: Option<usize>,
    },
    Error,
}

#[derive(Clone, Copy)]
enum MetaSlot {
    Unvisited,
    Visiting(usize),
    Done(ChainOutcome),
}

/// Body-only resolver for a scope's stored states.
///
/// Mirrors `EvaluationResolver`'s chain, cycle, missing-target, and depth
/// checks while tracking only live body identities across `StateDelta`s.
struct BodyStates<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    ir: &'a CadIr,
    scope: &'a Scope,
    /// Evaluation indices with content of the state after each feature.
    evaluations: BTreeMap<&'a FeatureId, Vec<usize>>,
    eval_by_id: FastMap<&'a str, usize>,
    scope_by_id: FastMap<&'a str, usize>,
    meta: Vec<MetaSlot>,
    geom_bodies: FastSet<&'a str>,
    cached: FastMap<usize, FastSet<&'a str>>,
    cache_order: VecDeque<usize>,
}

impl<'a, 'c> BodyStates<'a, 'c> {
    fn new(ctx: &'a DecodeContext<'c>, ir: &'a CadIr, scope: &'a Scope) -> Self {
        let mut evaluations = BTreeMap::<_, Vec<_>>::new();
        let mut eval_by_id = FastMap::with_capacity_and_hasher(
            ir.design.evaluations.len(),
            FastBuildHasher::default(),
        );
        for (index, evaluation) in ir.design.evaluations.iter().enumerate() {
            eval_by_id.entry(evaluation.id.as_str()).or_insert(index);
            if evaluation.scope != scope.definition || evaluation.content.is_none() {
                continue;
            }
            if let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of {
                evaluations.entry(feature).or_default().push(index);
            }
        }
        let mut scope_by_id =
            FastMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        for (index, s) in ir.design.scopes.iter().enumerate() {
            scope_by_id.entry(s.definition.as_str()).or_insert(index);
        }
        let mut geom_bodies =
            FastSet::with_capacity_and_hasher(ir.geometry.bodies.len(), FastBuildHasher::default());
        for body in &ir.geometry.bodies {
            geom_bodies.insert(body.id.as_str());
        }
        let meta = vec![MetaSlot::Unvisited; ir.design.evaluations.len()];
        Self {
            ctx,
            ir,
            scope,
            evaluations,
            eval_by_id,
            scope_by_id,
            meta,
            geom_bodies,
            cached: FastMap::with_hasher(FastBuildHasher::default()),
            cache_order: VecDeque::new(),
        }
    }

    /// Indices of stored-state evaluations after the member at `at`.
    fn after_indices(&self, at: usize) -> Vec<usize> {
        let Member::Feature(feature) = &self.scope.members[at] else {
            return Vec::new();
        };
        self.evaluations.get(feature).cloned().unwrap_or_default()
    }

    fn ensure_meta(&mut self, start_idx: usize) {
        enum Propagate {
            Root(ChainRoot),
            TailError,
            Cycle(usize),
            FromDone(ChainOutcome),
        }
        if matches!(self.meta[start_idx], MetaSlot::Done(_)) {
            return;
        }
        let mut path = Vec::new();
        let mut cur = start_idx;
        let outcome = loop {
            match self.meta[cur] {
                MetaSlot::Done(done) => break Propagate::FromDone(done),
                MetaSlot::Visiting(cycle_pos) => break Propagate::Cycle(cycle_pos),
                MetaSlot::Unvisited => {}
            }
            let evaluation = &self.ir.design.evaluations[cur];
            let Some(content) = &evaluation.content else {
                self.meta[cur] = MetaSlot::Done(ChainOutcome::Error);
                break Propagate::TailError;
            };
            let pos = path.len();
            self.meta[cur] = MetaSlot::Visiting(pos);
            path.push(cur);
            match &content.base {
                StateBase::Empty => break Propagate::Root(ChainRoot::Empty),
                StateBase::Current(at) => {
                    if let Some((scope_idx, current_idx)) =
                        self.find_current_state(&evaluation.scope, at)
                    {
                        break Propagate::Root(ChainRoot::Current {
                            scope_idx,
                            current_idx,
                        });
                    }
                    break Propagate::TailError;
                }
                StateBase::Evaluation(base) => {
                    if let Some(&base_idx) = self.eval_by_id.get(base.as_str()) {
                        cur = base_idx;
                    } else {
                        break Propagate::TailError;
                    }
                }
            }
        };

        let n = path.len();
        match outcome {
            Propagate::Root(root) => {
                for (i, &idx) in path.iter().enumerate() {
                    let depth = u64::try_from(n - i).ok();
                    let parent = path.get(i + 1).copied();
                    self.meta[idx] = MetaSlot::Done(ChainOutcome::Ready {
                        depth,
                        root,
                        parent,
                    });
                }
            }
            Propagate::TailError => {
                for &idx in &path {
                    self.meta[idx] = MetaSlot::Done(ChainOutcome::Error);
                }
            }
            Propagate::Cycle(cycle_pos) => {
                for &idx in &path[cycle_pos..n] {
                    self.meta[idx] = MetaSlot::Done(ChainOutcome::Error);
                }
                for &idx in &path[..cycle_pos] {
                    self.meta[idx] = MetaSlot::Done(ChainOutcome::Error);
                }
            }
            Propagate::FromDone(done) => {
                for (i, &idx) in path.iter().enumerate() {
                    let dist = u64::try_from(n - i).ok();
                    self.meta[idx] = MetaSlot::Done(match done {
                        ChainOutcome::Ready { depth, root, .. } => ChainOutcome::Ready {
                            depth: dist.zip(depth).and_then(|(a, b)| a.checked_add(b)),
                            root,
                            parent: Some(path.get(i + 1).copied().unwrap_or(cur)),
                        },
                        ChainOutcome::Error => ChainOutcome::Error,
                    });
                }
            }
        }
    }

    fn find_current_state(
        &self,
        scope: &cadmpeg_ir::ids::ProductDefinitionId,
        at: &Position,
    ) -> Option<(usize, usize)> {
        let &scope_idx = self.scope_by_id.get(scope.as_str())?;
        let current_idx = self.ir.design.scopes[scope_idx]
            .current
            .iter()
            .position(|entry| &entry.at == at)?;
        Some((scope_idx, current_idx))
    }

    fn load_root(&self, root: ChainRoot) -> FastSet<&'a str> {
        match root {
            ChainRoot::Empty => FastSet::with_hasher(FastBuildHasher::default()),
            ChainRoot::Current {
                scope_idx,
                current_idx,
            } => {
                let current = &self.ir.design.scopes[scope_idx].current[current_idx];
                let mut bodies = FastSet::with_capacity_and_hasher(
                    current.bodies.len(),
                    FastBuildHasher::default(),
                );
                for id in &current.bodies {
                    let key = id.as_str();
                    if self.geom_bodies.contains(key) {
                        bodies.insert(key);
                    }
                }
                bodies
            }
        }
    }

    fn resolve(&mut self, target_idx: usize) -> Option<&FastSet<&'a str>> {
        self.ensure_meta(target_idx);
        let limit = self.ctx.policy().limits.max_state_chain_depth;
        let root = match self.meta[target_idx] {
            MetaSlot::Done(ChainOutcome::Ready {
                depth: Some(depth),
                root,
                ..
            }) if depth <= limit => root,
            _ => return None,
        };
        if self.cached.contains_key(&target_idx) {
            return self.cached.get(&target_idx);
        }

        let mut suffix = Vec::new();
        let mut cur = Some(target_idx);
        let mut bodies = loop {
            let Some(idx) = cur else {
                break self.load_root(root);
            };
            if let Some(hit) = self.cached.get(&idx) {
                break hit.clone();
            }
            let MetaSlot::Done(ChainOutcome::Ready { parent, .. }) = self.meta[idx] else {
                return None;
            };
            suffix.push(idx);
            cur = parent;
        };

        for eval_idx in suffix.into_iter().rev() {
            let content = self.ir.design.evaluations[eval_idx].content.as_ref()?;
            if !bodies.is_empty() {
                for removed in &content.delta.removed {
                    bodies.remove(record_ref_id(removed));
                }
            }
            for body in &content.delta.records.bodies {
                bodies.insert(body.id.as_str());
            }
        }

        if self.cached.len() >= BODY_STATE_CACHE_LIMIT {
            if let Some(oldest) = self.cache_order.pop_front() {
                self.cached.remove(&oldest);
            }
        }
        self.cache_order.push_back(target_idx);
        Some(self.cached.entry(target_idx).or_insert(bodies))
    }
}

fn record_ref_id(reference: &cadmpeg_ir::design::refs::RecordRef) -> &str {
    use cadmpeg_ir::design::refs::RecordRef;
    match reference {
        RecordRef::Body(id) => id.as_str(),
        RecordRef::Region(id) => id.as_str(),
        RecordRef::Shell(id) => id.as_str(),
        RecordRef::Face(id) => id.as_str(),
        RecordRef::Loop(id) => id.as_str(),
        RecordRef::Coedge(id) => id.as_str(),
        RecordRef::Edge(id) => id.as_str(),
        RecordRef::Vertex(id) => id.as_str(),
        RecordRef::Point(id) => id.as_str(),
        RecordRef::Surface(id) => id.as_str(),
        RecordRef::Curve(id) => id.as_str(),
        RecordRef::Subd(id) => id.as_str(),
        RecordRef::Pcurve(id) => id.as_str(),
        RecordRef::ProceduralSurface(id) => id.as_str(),
        RecordRef::ProceduralCurve(id) => id.as_str(),
    }
}

#[cfg(test)]
mod tests;
