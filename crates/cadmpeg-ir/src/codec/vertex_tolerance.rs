// SPDX-License-Identifier: Apache-2.0
//! Vertex tolerances widened to the positions part 10 compares a vertex with
//! (§2.3).
//!
//! The pass reads the comparisons the validator makes: an edge's curve ends,
//! a coedge's use-curve ends, and a coedge's pcurve image on its face's
//! surface. A vertex that a compared position misses beyond the coincidence
//! allowance states its `tolerance` as its largest distance from the
//! positions compared with it. Only records the decoder read are measured: a
//! record whose annotations mark it computed (any exactness but byte-exact,
//! other than its `tolerance`) is not. A derived unit direction of a solved
//! carrier's frame, a derived edge parameter range, or a derived fit tolerance
//! of a pcurve leaves its record measured: the record still states the
//! carrier. A vertex is left as stored where a missing position lies more than
//! twice as far from it as the carrier itself does, or where that carrier
//! distance can be neither measured nor bounded: there a range is off, not the
//! vertex.
//!
//! The pass measures each geometry again, at the tolerances it has widened,
//! until a measure widens no tolerance: a widened vertex raises the allowance
//! of the comparisons it ends. It measures the current geometry, then the
//! resolved state of each evaluation and process state with content: its base
//! with its delta applied, as validation resolves it. A vertex that only a
//! resolved state compares with a moved position states its widened tolerance
//! in that state's delta: the delta's own record, or a copy of the base's
//! record, annotated as the base's record is, that the delta then restates.
//! Each state is measured after the states its chain of bases passes, with the
//! tolerances they widen, at the vertices of each edge whose comparisons read
//! a record its delta changes, and at the vertices of the edges at each vertex
//! a measure there widens: every other vertex is compared as in the base,
//! where a measure widened nothing further. A state whose base is the current
//! state or empty, or whose base the pass did not measure until a measure
//! widened nothing, is measured whole. A state whose chain of bases the pass
//! does not resolve, or that it does not measure before a resource ceiling,
//! keeps its stored tolerances, and the pass charges
//! `geometry.vertex-tolerance-unmeasured` naming it. A geometry that still
//! widens after one measure more than it holds vertices keeps the tolerances
//! widened so far, and the pass charges that loss naming it. A record inside a
//! witness body has no annotation key of its own, so its
//! widened tolerance could not be marked derived; it keeps its stored
//! tolerance, and validation reports its gaps.

use crate::eval::EvaluationFailure;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, ResourceLimit, WorkBudget,
};
use cadmpeg_core::parallelism::Schedule;

use crate::annotations::{
    AnnotationBuilder, AnnotationKey, Annotations, ExactnessNote, FieldName, Qualifier,
};
use crate::brep::Topology;
use crate::eval::admission::{EvaluationAdmission, ModelEvaluationPass};
use crate::eval::carrier_ends::{
    compared_chunks, pcurve_image_comparisons, ComparedCarrier, CurveEndComparisons,
    VertexComparison,
};
use crate::eval::decode::{curve_point, surface_point};
use crate::eval::finite_or_refusal;
use crate::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::identity_hash::FastBuildHasher;
use crate::index::ModelIndex;
use crate::math::Point3;
use crate::numeric::minimum;
use crate::provenance::Exactness;
use crate::queries::states::visit::{visit_resolved_branches, visit_resolved_states, StateView};
use crate::report::loss::decode::DecodeLossCode;
use crate::report::loss::LossNote;
use crate::scalar::IncreasingParameterInterval;
use crate::scalar::PositiveLength;
use crate::topology::Vertex;
use crate::CadIr;

const CARRIER_DISTANCE_FACTOR: f64 = 2.0;

const CARRIER_SAMPLES: u32 = 64;

const CARRIER_REFINEMENTS: u32 = 48;

const SURFACE_PROJECTION_WORK: usize = 1_000_000;

const SURFACE_CLEARANCE_WORK: usize = 100_000;

pub fn widen(
    ir: &mut CadIr,
    annotations: &mut Annotations,
    policy: &DecodePolicy,
) -> Vec<LossNote> {
    widen_measuring(ir, annotations, policy, Measured::Region)
}

#[derive(Clone, Copy)]
enum Measured {
    Region,
    #[cfg(test)]
    Whole,
}

fn widen_measuring(
    ir: &mut CadIr,
    annotations: &mut Annotations,
    policy: &DecodePolicy,
    measured: Measured,
) -> Vec<LossNote> {
    widen_on(
        ir,
        annotations,
        policy,
        measured,
        cadmpeg_core::parallelism(),
    )
}

fn widen_on(
    ir: &mut CadIr,
    annotations: &mut Annotations,
    policy: &DecodePolicy,
    measured: Measured,
    workers: usize,
) -> Vec<LossNote> {
    let arena = DecodeArena::new();
    let computed_keys = build_computed_keys(annotations, workers);
    let read = |key: &str| !computed_keys.contains(key);
    let measured =
        DecodeContext::from_root_bytes_at(&[], &arena, policy, DecodeDemand::everything())
            .and_then(|(ctx, _)| {
                let current = settle_whole(&ctx, ir, &read, workers)?;
                let mut states = StateWidening::new(&current.widened, measured);
                let parallel = workers > 1
                    && !cfg!(target_arch = "wasm32")
                    && ir.design.evaluations.len() + ir.process.states.len() > 1;
                let stopped = if parallel
                    && ctx
                        .try_transaction(&DecodeArena::new(), |local| {
                            states.measure_batches(local, ir, &computed_keys, workers)
                        })
                        .is_ok()
                {
                    None
                } else {
                    states = StateWidening::new(&current.widened, measured);
                    visit_resolved_states(&ctx, ir, &mut |state| {
                        states.measure(&ctx, ir, &read, &state, workers)
                    })
                    .err()
                };
                let unresolved = unresolved(ir, |id| {
                    states.measured_states.contains(id) || states.unsettled.contains(id)
                });
                let mut unsettled: Vec<String> = states.unsettled.into_iter().collect();
                if !current.settled {
                    unsettled.insert(0, "the current geometry".to_owned());
                }
                let deltas = states.widened;
                Ok((current.widened, deltas, stopped, unresolved, unsettled))
            });
    let (current, deltas, stopped, unresolved, unsettled) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            return vec![DecodeLossCode::VertexToleranceUnmeasured.note(format!(
                "the decode wrapper's vertex tolerance pass stopped ({error}), so it widened no \
                 vertex tolerance"
            ))];
        }
    };
    let mut written = Vec::new();
    for delta in deltas {
        write_into_delta(ir, annotations, delta, &mut written);
    }
    let linear = ir.tolerances.linear;
    let mut largest = 0.0_f64;
    let mut widened = Vec::new();
    let has_current_widening = !current.is_empty()
        && ir.geometry.vertices.iter().any(|v| {
            current
                .get(v.id.as_str())
                .copied()
                .and_then(PositiveLength::new)
                .is_some()
        });
    if has_current_widening || !written.is_empty() {
        let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
        for vertex in &mut ir.geometry.vertices {
            let Some(tolerance) = current
                .get(vertex.id.as_str())
                .copied()
                .and_then(PositiveLength::new)
            else {
                continue;
            };
            builder.derived_field(&vertex.id, TOLERANCE);
            let before = vertex.tolerance.unwrap_or(linear).get();
            vertex.tolerance = Some(tolerance);
            largest = largest.max(tolerance.get() - before);
            widened.push(vertex.id.as_str().to_owned());
        }
        for (key, increase) in written {
            builder.derived_field(&key, TOLERANCE);
            largest = largest.max(increase);
            widened.push(key.as_str().to_owned());
        }
        *annotations = builder.build();
    }
    let mut losses = Vec::new();
    if !widened.is_empty() {
        widened.sort_unstable();
        losses.push(DecodeLossCode::VertexToleranceWidened.note(format!(
            "widened {} vertex tolerance(s) to each vertex's largest distance from the \
             positions compared with it; the largest widening is {largest} mm: {}",
            widened.len(),
            widened.join(", ")
        )));
    }
    if let Some(stopped) = stopped {
        let named = if unresolved.is_empty() {
            String::new()
        } else {
            format!(": {}", unresolved.join(", "))
        };
        losses.push(DecodeLossCode::VertexToleranceUnmeasured.note(format!(
            "the decode wrapper's vertex tolerance pass stopped ({stopped}), so it widened no \
             vertex tolerance of the resolved states of evaluations and process states it had not \
             measured{named}"
        )));
    } else if !unresolved.is_empty() {
        losses.push(DecodeLossCode::VertexToleranceUnmeasured.note(format!(
            "the decode wrapper's vertex tolerance pass resolved no state of {} evaluation(s) \
             and process state(s) with content, so it widened no vertex tolerance of them: {}",
            unresolved.len(),
            unresolved.join(", ")
        )));
    }
    if !unsettled.is_empty() {
        losses.push(DecodeLossCode::VertexToleranceUnmeasured.note(format!(
            "the decode wrapper's vertex tolerance pass still widened a vertex tolerance after \
             one measure more than a geometry holds vertices, so it kept the tolerances widened \
             so far and a vertex there may still miss a compared position: {}",
            unsettled.join(", ")
        )));
    }
    losses
}

fn unresolved(ir: &CadIr, measured: impl Fn(&str) -> bool) -> Vec<String> {
    let mut unresolved: Vec<String> = ir
        .design
        .evaluations
        .iter()
        .filter(|evaluation| evaluation.content.is_some())
        .map(|evaluation| evaluation.id.as_str())
        .chain(
            ir.process
                .states
                .iter()
                .filter(|state| state.content.is_some())
                .map(|state| state.id.as_str()),
        )
        .filter(|id| !measured(id))
        .map(str::to_owned)
        .collect();
    unresolved.sort_unstable();
    unresolved.dedup();
    unresolved
}

struct DeltaWidening {
    holder: String,
    vertices: Vec<WidenedVertex>,
}

struct WidenedVertex {
    vertex: Vertex,
    source: String,
    increase: f64,
}

struct StateWidening<'w> {
    current: &'w BTreeMap<String, f64>,
    measured: Measured,
    by_state: HashMap<String, HashMap<String, PositiveLength>>,
    measured_states: HashSet<String>,
    unsettled: BTreeSet<String>,
    widened: Vec<DeltaWidening>,
}

struct PendingState {
    alone: CadIr,
    excluded: HashSet<String, FastBuildHasher>,
    sources: HashMap<String, String, FastBuildHasher>,
    bases: Vec<usize>,
    changed: Option<BTreeSet<String>>,
    /// True when the delta touched zero comparison-relevant vertices relative
    /// to a settled base, so `alone` is empty and no measure work is needed.
    skipped: bool,
}

impl PendingState {
    fn skipped(bases: Vec<usize>) -> Self {
        Self {
            alone: CadIr::empty(),
            excluded: HashSet::default(),
            sources: HashMap::default(),
            bases,
            changed: None,
            skipped: true,
        }
    }

    fn run(&self, ctx: &DecodeContext<'_>, workers: usize) -> Result<Settled, ResourceLimit> {
        if self.skipped {
            return Ok(Settled {
                settled: true,
                widened: BTreeMap::new(),
            });
        }
        let read = |id: &str| !self.excluded.contains(id);
        let Some(changed) = &self.changed else {
            return settle_whole(ctx, &self.alone, &read, workers);
        };
        let mut widened = measure(
            ctx,
            &ModelIndex::new_model_only(&self.alone),
            &BTreeMap::new(),
            &read,
            &mut CarrierDistances::default(),
            workers,
        )?;
        widened.retain(|id, _| changed.contains(id));
        Ok(Settled {
            settled: widened.is_empty(),
            widened,
        })
    }
}

impl<'w> StateWidening<'w> {
    fn new(current: &'w BTreeMap<String, f64>, measured: Measured) -> Self {
        Self {
            current,
            measured,
            by_state: HashMap::new(),
            measured_states: HashSet::new(),
            unsettled: BTreeSet::new(),
            widened: Vec::new(),
        }
    }

    fn build_pending(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        computed_keys: &HashSet<&str, FastBuildHasher>,
        state: &StateView<'_, '_>,
        pending: &[String],
        key_buf: &mut String,
    ) -> Result<(PendingState, usize), ResourceLimit> {
        let base = state.bases().next().is_some_and(|base| {
            self.measured_states.contains(base) || pending.iter().any(|id| id == base)
        });
        let changed = match (self.measured, base) {
            (Measured::Region, true) => state.changed_vertices(ctx)?,
            _ => None,
        };
        if matches!(&changed, Some(ids) if ids.is_empty()) {
            return Ok((PendingState::skipped(state.pending_bases(pending)), 0));
        }
        let (topology, changed) = match changed {
            Some(ids) => match state.compared(ctx, &ids)? {
                Some(region) => (region, Some(ids.into_iter().map(str::to_owned).collect())),
                None => (state.whole(), None),
            },
            None => (state.whole(), None),
        };
        let alone = self.alone(ir, state, topology);
        let mut excluded = HashSet::default();
        let mut sources = HashMap::default();
        let geometry = &alone.geometry;
        if !computed_keys.is_empty() {
            for id in geometry.identities() {
                let blocked = match state.source(id) {
                    Some(holder) => {
                        key_buf.clear();
                        key_buf.push_str(holder);
                        key_buf.push(' ');
                        key_buf.push_str(id);
                        computed_keys.contains(key_buf.as_str())
                    }
                    None => computed_keys.contains(id),
                };
                if blocked {
                    excluded.insert(id.to_owned());
                }
            }
        }
        for vertex in &geometry.vertices {
            let id = vertex.id.as_str();
            if let Some(holder) = state.source(id) {
                sources.insert(id.to_owned(), holder.to_owned());
            }
        }
        let weight = geometry.edges.len() + geometry.coedges.len() + geometry.vertices.len();
        Ok((
            PendingState {
                alone,
                excluded,
                sources,
                bases: state.pending_bases(pending),
                changed,
                skipped: false,
            },
            weight,
        ))
    }

    fn measure_batches(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        computed_keys: &HashSet<&str, FastBuildHasher>,
        workers: usize,
    ) -> Result<(), ()> {
        #[derive(Default)]
        struct BranchLocal {
            pending: Vec<String>,
            key_buf: String,
        }
        let handled_multi = visit_resolved_branches::<Self, BranchLocal, _>(
            ctx,
            ir,
            workers,
            self,
            &|widening, local, branch, state| {
                let (job, _) = widening.build_pending(
                    local,
                    ir,
                    computed_keys,
                    &state,
                    &branch.pending,
                    &mut branch.key_buf,
                )?;
                let holder = state.holder.to_owned();
                branch.pending.push(holder.clone());
                if job.skipped {
                    return Ok(Some((holder, job, None)));
                }
                let result = if job.bases.is_empty() {
                    Some(job.run(local, 1)?)
                } else {
                    None
                };
                Ok(Some((holder, job, result)))
            },
            &mut |widening, branches| {
                for items in branches {
                    let mut pending = Vec::new();
                    let mut jobs = Vec::new();
                    for (holder, job, result) in items {
                        if job.skipped {
                            widening.measured_states.insert(holder.clone());
                            pending.push(holder);
                            jobs.push(job);
                            continue;
                        }
                        if let Some(settled) = result {
                            if !settled.settled {
                                return Err(());
                            }
                            widening.record(
                                &holder,
                                &job.alone.tolerances,
                                job.alone.geometry,
                                &settled,
                                |id| {
                                    job.sources.get(id).map_or_else(
                                        || id.to_owned(),
                                        |source| format!("{source} {id}"),
                                    )
                                },
                            );
                            pending.push(holder);
                            jobs.push(PendingState::skipped(Vec::new()));
                            continue;
                        }
                        pending.push(holder);
                        jobs.push(job);
                    }
                    if jobs.iter().any(|job| !job.skipped)
                        && !widening
                            .commit_batch(ctx, workers, &pending, &mut jobs)
                            .map_err(|_| ())?
                    {
                        return Err(());
                    }
                }
                Ok(())
            },
        )?;
        if handled_multi {
            return Ok(());
        }
        let mut jobs = Vec::new();
        let mut pending = Vec::new();
        let mut active = 0usize;
        let mut records = 0usize;
        let mut retry = false;
        let mut key_buf = String::new();
        visit_resolved_states(ctx, ir, &mut |state| {
            if retry {
                return Ok(());
            }
            let (job, weight) =
                self.build_pending(ctx, ir, computed_keys, &state, &pending, &mut key_buf)?;
            if !job.skipped {
                active += 1;
            }
            records += weight;
            jobs.push(job);
            pending.push(state.holder.to_owned());
            if active >= workers
                || records >= 32768
                || workers
                    .checked_mul(16)
                    .is_some_and(|cap| pending.len() >= cap)
            {
                retry = !self.commit_batch(ctx, workers, &pending, &mut jobs)?;
                pending.clear();
                active = 0;
                records = 0;
            }
            Ok(())
        })
        .map_err(|_| ())?;
        if retry
            || !self
                .commit_batch(ctx, workers, &pending, &mut jobs)
                .map_err(|_| ())?
        {
            return Err(());
        }
        Ok(())
    }

    fn commit_batch(
        &mut self,
        ctx: &DecodeContext<'_>,
        workers: usize,
        pending: &[String],
        jobs: &mut Vec<PendingState>,
    ) -> Result<bool, ResourceLimit> {
        let active_jobs = jobs.iter().filter(|job| !job.skipped).count();
        let mut forks = if active_jobs > 1 {
            ctx.fork_each(workers, jobs, |local, job| {
                if job.skipped {
                    Some(None)
                } else {
                    job.run(local, 1).ok().map(Some)
                }
            })
        } else {
            Vec::new()
        }
        .into_iter();
        let mut serial = false;
        for (holder, mut job) in pending.iter().zip(jobs.drain(..)) {
            if job.skipped {
                self.measured_states.insert(holder.clone());
                drop(forks.next());
                continue;
            }
            let mut stale = false;
            if !job.bases.is_empty() && !self.by_state.is_empty() {
                for vertex in &mut job.alone.geometry.vertices {
                    let id = vertex.id.as_str();
                    let source = job.sources.get(id);
                    if source == Some(holder) {
                        continue;
                    }
                    let Some(raised) = self.by_state.get(id) else {
                        continue;
                    };
                    for &at in &job.bases {
                        if let Some(tolerance) = raised.get(&pending[at]) {
                            stale |= vertex.tolerance != Some(*tolerance);
                            vertex.tolerance = Some(*tolerance);
                            break;
                        }
                        if source == Some(&pending[at]) {
                            break;
                        }
                    }
                }
            }
            let settled = match forks.next() {
                Some(fork) if !serial && !stale && ctx.commit_fork(&fork) => match fork.value {
                    Some(settled) => settled,
                    None => {
                        serial = true;
                        job.run(ctx, workers)?
                    }
                },
                _ => {
                    serial |= !stale;
                    job.run(ctx, workers)?
                }
            };
            if !settled.settled {
                return Ok(false);
            }
            self.record(
                holder,
                &job.alone.tolerances,
                job.alone.geometry,
                &settled,
                |id| {
                    job.sources
                        .get(id)
                        .map_or_else(|| id.to_owned(), |source| format!("{source} {id}"))
                },
            );
        }
        Ok(true)
    }

    fn widened_below(
        &self,
        state: &StateView<'_, '_>,
        id: &str,
        source: Option<&str>,
    ) -> Option<PositiveLength> {
        if source == Some(state.holder) {
            return None;
        }
        if let Some(widened) = self.by_state.get(id) {
            for base in state.bases() {
                if let Some(tolerance) = widened.get(base) {
                    return Some(*tolerance);
                }
                if source == Some(base) {
                    return None;
                }
            }
        }
        if source.is_some() {
            return None;
        }
        self.current.get(id).copied().and_then(PositiveLength::new)
    }

    fn measure(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        read: &dyn Fn(&str) -> bool,
        state: &StateView<'_, '_>,
        workers: usize,
    ) -> Result<(), ResourceLimit> {
        let key = |id: &str| match state.source(id) {
            Some(holder) => format!("{holder} {id}"),
            None => id.to_owned(),
        };
        let read = |id: &str| read(&key(id));
        let base = state
            .bases()
            .next()
            .filter(|base| self.measured_states.contains(*base));
        let changed = match (self.measured, base) {
            (Measured::Region, Some(_)) => state.changed_vertices(ctx)?,
            _ => None,
        };
        let measured = match changed {
            Some(vertices) => self.measure_changed(ctx, ir, &read, state, vertices, workers)?,
            None => None,
        };
        let Some((geometry, settled)) = (match measured {
            Some(measured) => Some(measured),
            None => self.measure_whole(ctx, ir, &read, state, workers)?,
        }) else {
            self.measured_states.insert(state.holder.to_owned());
            return Ok(());
        };
        self.record(state.holder, &ir.tolerances, geometry, &settled, key);
        Ok(())
    }

    fn record(
        &mut self,
        holder: &str,
        tolerances: &crate::units::Tolerances,
        geometry: Topology,
        settled: &Settled,
        key: impl Fn(&str) -> String,
    ) {
        if settled.settled {
            self.measured_states.insert(holder.to_owned());
        } else {
            self.unsettled.insert(holder.to_owned());
        }
        let mut vertices = Vec::new();
        for vertex in geometry.vertices {
            let Some(tolerance) = settled
                .widened
                .get(vertex.id.as_str())
                .copied()
                .and_then(PositiveLength::new)
            else {
                continue;
            };
            let before = vertex.tolerance.unwrap_or(tolerances.linear).get();
            self.by_state
                .entry(vertex.id.as_str().to_owned())
                .or_default()
                .entry(holder.to_owned())
                .or_insert(tolerance);
            vertices.push(WidenedVertex {
                source: key(vertex.id.as_str()),
                vertex: Vertex {
                    tolerance: Some(tolerance),
                    ..vertex
                },
                increase: tolerance.get() - before,
            });
        }
        if !vertices.is_empty() {
            self.widened.push(DeltaWidening {
                holder: holder.to_owned(),
                vertices,
            });
        }
    }

    fn measure_whole(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        read: &dyn Fn(&str) -> bool,
        state: &StateView<'_, '_>,
        workers: usize,
    ) -> Result<Option<StateMeasure>, ResourceLimit> {
        let alone = self.alone(ir, state, state.whole());
        if alone.geometry.vertices.is_empty() {
            return Ok(None);
        }
        let settled = settle_whole(ctx, &alone, read, workers)?;
        Ok(Some((alone.geometry, settled)))
    }

    fn measure_changed<'a>(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        read: &dyn Fn(&str) -> bool,
        state: &StateView<'_, 'a>,
        mut vertices: BTreeSet<&'a str>,
        workers: usize,
    ) -> Result<Option<StateMeasure>, ResourceLimit> {
        if vertices.is_empty() {
            let settled = Settled {
                widened: BTreeMap::new(),
                settled: true,
            };
            return Ok(Some((Topology::default(), settled)));
        }
        let mut geometry = Topology::default();
        let mut distances = CarrierDistances::default();
        let mut measure_at = |vertices: &BTreeSet<&'a str>,
                              widened: &BTreeMap<String, f64>|
         -> Result<Option<BTreeMap<String, f64>>, ResourceLimit> {
            let Some(topology) = state.compared(ctx, vertices)? else {
                return Ok(None);
            };
            let alone = self.alone(ir, state, topology);
            let index = ModelIndex::new_model_only(&alone);
            let mut measured = measure(ctx, &index, widened, read, &mut distances, workers)?;
            measured.retain(|vertex, _| vertices.contains(vertex.as_str()));
            geometry = alone.geometry;
            Ok(Some(measured))
        };
        let Some(first) = measure_at(&vertices, &BTreeMap::new())? else {
            return Ok(None);
        };
        let mut unreadable = false;
        let settled = settle(state.vertex_count(), first, |widened| {
            for vertex in widened.keys() {
                let Some(adjacent) = state.adjacent_vertices(ctx, vertex)? else {
                    unreadable = true;
                    return Ok(BTreeMap::new());
                };
                vertices.extend(adjacent);
            }
            let measured = measure_at(&vertices, widened)?;
            unreadable = measured.is_none();
            Ok(measured.unwrap_or_default())
        })?;
        Ok((!unreadable).then_some((geometry, settled)))
    }

    fn alone(&self, ir: &CadIr, state: &StateView<'_, '_>, mut topology: Topology) -> CadIr {
        for vertex in &mut topology.vertices {
            let source = state.source(vertex.id.as_str());
            if let Some(tolerance) = self.widened_below(state, vertex.id.as_str(), source) {
                vertex.tolerance = Some(tolerance);
            }
        }
        let mut alone = CadIr::empty();
        alone.fragment = ir.fragment;
        alone.tolerances = ir.tolerances;
        alone.geometry = topology;
        alone
    }
}

type StateMeasure = (Topology, Settled);

struct Settled {
    widened: BTreeMap<String, f64>,
    settled: bool,
}

fn settle(
    vertices: usize,
    first: BTreeMap<String, f64>,
    mut again: impl FnMut(&BTreeMap<String, f64>) -> Result<BTreeMap<String, f64>, ResourceLimit>,
) -> Result<Settled, ResourceLimit> {
    let mut widened = BTreeMap::new();
    let mut last = first;
    let mut measures = 1;
    loop {
        let mut changed = false;
        for (vertex, tolerance) in last {
            if widened
                .get(&vertex)
                .is_none_or(|&stated: &f64| tolerance > stated)
            {
                widened.insert(vertex, tolerance);
                changed = true;
            }
        }
        if !changed {
            return Ok(Settled {
                widened,
                settled: true,
            });
        }
        if measures > vertices {
            return Ok(Settled {
                widened,
                settled: false,
            });
        }
        last = again(&widened)?;
        measures += 1;
    }
}

fn settle_whole(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    read: &dyn Fn(&str) -> bool,
    workers: usize,
) -> Result<Settled, ResourceLimit> {
    let index = ModelIndex::new_model_only(ir);
    let mut distances = CarrierDistances::default();
    let mut run = |widened: &BTreeMap<String, f64>| {
        measure(ctx, &index, widened, read, &mut distances, workers)
    };
    settle(ir.geometry.vertices.len(), run(&BTreeMap::new())?, run)
}

fn write_into_delta(
    ir: &mut CadIr,
    annotations: &mut Annotations,
    widening: DeltaWidening,
    written: &mut Vec<(AnnotationKey, f64)>,
) {
    let DeltaWidening { holder, vertices } = widening;
    let evaluations = &mut ir.design.evaluations;
    let states = &mut ir.process.states;
    if let Ok(at) =
        evaluations.binary_search_by(|evaluation| evaluation.id.as_str().cmp(holder.as_str()))
    {
        let evaluation = &mut evaluations[at];
        if let Some(content) = &mut evaluation.content {
            let stated = &mut content.delta.records.vertices;
            state_vertices(&evaluation.id, stated, annotations, vertices, written);
        }
    } else if let Ok(at) = states.binary_search_by(|state| state.id.as_str().cmp(holder.as_str())) {
        let state = &mut states[at];
        if let Some(content) = &mut state.content {
            let stated = &mut content.delta.records.vertices;
            state_vertices(&state.id, stated, annotations, vertices, written);
        }
    }
}

fn state_vertices(
    holder: &impl Qualifier,
    stated: &mut Vec<Vertex>,
    annotations: &mut Annotations,
    vertices: Vec<WidenedVertex>,
    written: &mut Vec<(AnnotationKey, f64)>,
) {
    let mut added = Vec::new();
    for WidenedVertex {
        vertex,
        source,
        increase,
    } in vertices
    {
        let key = AnnotationKey::in_delta(holder, &vertex.id);
        match stated.binary_search_by(|stated| stated.id.as_str().cmp(vertex.id.as_str())) {
            Ok(at) => stated[at] = vertex,
            Err(_) => {
                annotations.copy_annotations(&source, key.clone());
                added.push(vertex);
            }
        }
        written.push((key, increase));
    }
    if !added.is_empty() {
        stated.append(&mut added);
        stated.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    }
}

const TOLERANCE: FieldName = crate::field_name!("tolerance");

const MEASURED_WHEN_DERIVED: [&str; 8] = [
    "geometry.value.direction",
    "geometry.value.axis",
    "geometry.value.ref_direction",
    "geometry.value.major_direction",
    "geometry.value.normal",
    "geometry.value.u_axis",
    "carrier.param_range",
    "metadata.form.fit_tolerance",
];

fn note_is_computed(note: &ExactnessNote) -> bool {
    note.entity() != Exactness::ByteExact
        || note
            .fields()
            .iter()
            .any(|(field, exactness)| match exactness {
                Exactness::ByteExact => false,
                Exactness::Derived => {
                    *field != TOLERANCE && !MEASURED_WHEN_DERIVED.contains(&field.as_str())
                }
                Exactness::Inferred | Exactness::Unknown => *field != TOLERANCE,
            })
}

fn build_computed_keys<'a>(
    annotations: &'a Annotations,
    workers: usize,
) -> HashSet<&'a str, FastBuildHasher> {
    let computed = |(key, note): (&'a AnnotationKey, &ExactnessNote)| {
        note_is_computed(note).then_some(key.as_str())
    };
    let exactness = annotations.exactness();
    if workers <= 1 || exactness.len() < 1024 {
        return exactness.iter().filter_map(computed).collect();
    }
    let entries: Vec<_> = exactness.iter().collect();
    let chunks: Vec<_> = entries
        .chunks(entries.len().div_ceil(workers).max(256))
        .collect();
    let parts: Vec<Vec<&str>> = Schedule::at_once(workers).map(chunks.len(), |at| {
        chunks[at].iter().copied().filter_map(computed).collect()
    });
    let mut keys = HashSet::with_capacity_and_hasher(
        parts.iter().map(Vec::len).sum(),
        FastBuildHasher::default(),
    );
    keys.extend(parts.into_iter().flatten());
    keys
}

#[derive(Default)]
struct CarrierDistances(HashMap<String, Vec<(CarrierId, Option<f64>)>>);

#[derive(Clone, PartialEq, Eq)]
enum CarrierId {
    Curve(String),
    Surface(String),
}

impl CarrierId {
    fn names(&self, carrier: ComparedCarrier<'_>) -> bool {
        match (self, carrier) {
            (Self::Curve(id), ComparedCarrier::Curve(curve)) => id == curve.id.as_str(),
            (Self::Surface(id), ComparedCarrier::Surface(surface, _)) => id == surface,
            _ => false,
        }
    }
}

impl From<ComparedCarrier<'_>> for CarrierId {
    fn from(carrier: ComparedCarrier<'_>) -> Self {
        match carrier {
            ComparedCarrier::Curve(curve) => Self::Curve(curve.id.as_str().to_owned()),
            ComparedCarrier::Surface(surface, _) => Self::Surface(surface.to_owned()),
        }
    }
}

fn measure<'ir>(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'ir>,
    widened: &BTreeMap<String, f64>,
    read: &dyn Fn(&str) -> bool,
    distances: &mut CarrierDistances,
    workers: usize,
) -> Result<BTreeMap<String, f64>, ResourceLimit> {
    let ir = index.ir();
    let vertices: HashMap<&str, Point3, FastBuildHasher> =
        build_vertex_positions(ir, index, read, workers);
    let curve_ends = CurveEndComparisons::new(index, widened);
    let mut largest: HashMap<&str, f64, FastBuildHasher> =
        HashMap::with_hasher(FastBuildHasher::default());
    let mut misses: HashMap<&str, Vec<(f64, ComparedCarrier<'_>)>, FastBuildHasher> =
        HashMap::with_hasher(FastBuildHasher::default());
    let mut collect = |comparison: VertexComparison<'ir>| {
        if !read(comparison.subject) || !comparison.records.iter().all(read) {
            return;
        }
        for end in &comparison.ends {
            if !vertices.contains_key(end.vertex) || !end.distance.is_finite() {
                continue;
            }
            let distance = largest.entry(end.vertex).or_default();
            *distance = distance.max(end.distance);
            if end.distance > end.allowance {
                misses
                    .entry(end.vertex)
                    .or_default()
                    .push((end.distance, comparison.carrier));
            }
        }
    };
    compared_chunks(
        ctx,
        workers,
        &ir.geometry.edges,
        256,
        |ctx, edges, found| {
            for edge in edges {
                found.extend(curve_ends.edge(ctx, edge)?);
            }
            Ok::<_, ResourceLimit>(())
        },
        |found| found.into_iter().for_each(&mut collect),
    )?;
    compared_chunks(
        ctx,
        workers,
        &ir.geometry.coedges,
        256,
        |ctx, coedges, found| {
            for coedge in coedges {
                found.extend(curve_ends.coedge(ctx, coedge)?);
            }
            Ok::<_, ResourceLimit>(())
        },
        |found| found.into_iter().for_each(&mut collect),
    )?;
    pcurve_image_comparisons(
        ctx,
        index,
        &ModelEvaluationPass::new(),
        widened,
        workers,
        collect,
    )?;

    let mut tolerances = BTreeMap::new();
    let mut misses: Vec<_> = misses
        .into_iter()
        .map(|(vertex, missed)| {
            (
                vertex,
                missed,
                distances.0.remove(vertex).unwrap_or_default(),
            )
        })
        .collect();
    misses.sort_unstable_by(|a, b| a.0.cmp(b.0));
    compared_chunks(
        ctx,
        workers,
        &misses,
        16,
        |ctx, chunk, found| {
            for (vertex, missed, cached) in chunk {
                let position = vertices[vertex];
                let mut known = cached.clone();
                let mut near = true;
                for &(distance, carrier) in missed {
                    let measured = match known.iter().find(|(seen, _)| seen.names(carrier)) {
                        Some(&(_, measure)) => measure,
                        None => {
                            let measure = match carrier {
                                ComparedCarrier::Curve(curve) => {
                                    curve_distance(ctx, index, curve, position)?
                                }
                                ComparedCarrier::Surface(_, surface) => {
                                    surface_distance(ctx, surface, position)?
                                }
                            };
                            known.push((carrier.into(), measure));
                            measure
                        }
                    };
                    near = match measured {
                        Some(measured) => distance <= CARRIER_DISTANCE_FACTOR * measured,
                        None => clears(carrier, position, distance / CARRIER_DISTANCE_FACTOR),
                    };
                    if !near {
                        break;
                    }
                }
                found.push((*vertex, known, near));
            }
            Ok::<_, ResourceLimit>(())
        },
        |found| {
            for (vertex, known, near) in found {
                distances.0.insert(vertex.to_owned(), known);
                if near {
                    tolerances.insert(vertex.to_owned(), largest[vertex]);
                }
            }
        },
    )?;
    Ok(tolerances)
}

fn build_vertex_positions<'ir>(
    ir: &'ir CadIr,
    index: &ModelIndex<'ir>,
    read: &dyn Fn(&str) -> bool,
    workers: usize,
) -> HashMap<&'ir str, Point3, FastBuildHasher> {
    let vertices = &ir.geometry.vertices;
    let kept = vertices
        .iter()
        .filter(|vertex| read(vertex.id.as_str()) && read(vertex.point.as_str()))
        .map(|vertex| vertex.id.as_str());
    let position = |id: &'ir str| {
        let (position, _) = index.vertex_position(id)?;
        Some((id, *position))
    };
    let mut map = HashMap::with_capacity_and_hasher(vertices.len(), FastBuildHasher::default());
    if workers <= 1 || vertices.len() < 1024 {
        map.extend(kept.filter_map(position));
        return map;
    }
    let kept: Vec<&'ir str> = kept.collect();
    let chunk = kept.len().div_ceil(workers).max(256);
    map.extend(
        Schedule::at_once(workers)
            .map_chunks(&kept, chunk, |id| position(id))
            .flatten(),
    );
    map
}

fn surface_distance(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let Some(orig_solved) = surface.solved() else {
        return Ok(None);
    };
    let mut solved = orig_solved;
    let mut local_point = point;
    let mut transformed = false;
    let mut similarity = true;
    let mut scale = 1.0_f64;
    while let SolvedSurfaceGeometry::Transformed(placed) = solved {
        let transform = *placed.transform();
        match transform.similarity_scale() {
            Some((s, _)) => scale *= s,
            None => similarity = false,
        }
        let Some((inverse_point, _)) = crate::eval::inverse_affine_point(transform, local_point)
        else {
            return Ok(None);
        };
        local_point = inverse_point;
        transformed = true;
        solved = placed.basis();
    }
    let SolvedSurfaceGeometry::Nurbs(nurbs) = solved else {
        if !transformed {
            return Ok(orig_solved.signed_distance(point).map(f64::abs));
        }
        if similarity {
            return Ok(solved
                .signed_distance(local_point)
                .map(|d| (d * scale).abs())
                .filter(|d| d.is_finite()));
        }
        return Ok(None);
    };
    let parameters = crate::eval::nurbs_surface_closest_parameter_with_budget(
        ctx,
        nurbs,
        local_point,
        None,
        &WorkBudget::new(SURFACE_PROJECTION_WORK),
    )?;
    let Some(parameters) = parameters else {
        return Ok(None);
    };
    let parameters = parameters.get();
    Ok(
        finite_or_refusal(surface_point(ctx, orig_solved, parameters.u, parameters.v))?
            .map(|at| Point3::distance(at.get(), point))
            .filter(|distance| distance.is_finite()),
    )
}

fn clears(carrier: ComparedCarrier<'_>, point: Point3, radius: f64) -> bool {
    let ComparedCarrier::Surface(_, surface) = carrier else {
        return false;
    };
    let Some(mut solved) = surface.solved() else {
        return false;
    };
    let mut local_point = point;
    let mut local_radius = radius;
    while let SolvedSurfaceGeometry::Transformed(placed) = solved {
        let transform = *placed.transform();
        let Some((scale, _)) = transform.similarity_scale() else {
            return false;
        };
        let Some((inverse_point, _)) = crate::eval::inverse_affine_point(transform, local_point)
        else {
            return false;
        };
        local_point = inverse_point;
        local_radius /= scale;
        if !local_radius.is_finite() {
            return false;
        }
        solved = placed.basis();
    }
    let SolvedSurfaceGeometry::Nurbs(nurbs) = solved else {
        return false;
    };
    crate::eval::surface_clearance::nurbs_surface_clears_point_with_budget(
        nurbs,
        local_point,
        local_radius,
        &WorkBudget::new(SURFACE_CLEARANCE_WORK),
    ) == Some(true)
}

fn is_similarity_transform(transform: crate::transform::Transform) -> bool {
    transform.similarity_scale().is_some()
}

fn curve_distance(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    curve: &Curve,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let range = curve
        .parameter_range
        .map(IncreasingParameterInterval::endpoints);
    if crate::eval::curve_parameterized_by_supports(index, curve) {
        // The range counts in support parameters, which the cache does not.
        let Some(range) = range else {
            return Ok(None);
        };
        return nearest_sampled(range, &[], CARRIER_SAMPLES, point, |parameter| {
            crate::eval::model_curve_point_by_id(
                EvaluationAdmission::Decode(ctx),
                index,
                &curve.id,
                parameter,
            )
        });
    }
    let mut solved = curve.geometry.solved();
    let mut local_point = point;
    let mut transformed = false;
    let mut similarity = true;
    while let Some(SolvedCurveGeometry::Transformed(placed)) = solved {
        let transform = *placed.transform();
        similarity &= is_similarity_transform(transform);
        let Some((inverse_point, _)) = crate::eval::inverse_affine_point(transform, local_point)
        else {
            return Ok(None);
        };
        local_point = inverse_point;
        transformed = true;
        solved = Some(placed.basis());
    }
    match (solved, range) {
        (Some(SolvedCurveGeometry::Line(_)), _) => return line_distance(ctx, curve, range, point),
        (Some(SolvedCurveGeometry::Parabola(parabola)), None) if similarity => {
            return parabola_distance(ctx, curve, parabola, local_point, point);
        }
        (Some(SolvedCurveGeometry::Hyperbola(hyperbola)), None) if similarity => {
            return hyperbola_distance(ctx, curve, hyperbola, local_point, point);
        }
        (Some(SolvedCurveGeometry::Parabola(parabola)), None) => {
            // Non-similarity placement: basis-frame stationary points are not
            // nearest in model space, so bracket around the local estimate and
            // minimize distance directly in model space.
            let f = parabola.focal_distance().get();
            let (px, py) =
                frame_plane_coords(parabola.vertex().get(), parabola.frame(), local_point);
            let t_est = (py / (2.0 * f)).abs().max((px.abs() / f).sqrt()).max(1.0);
            let span = (2.0 * t_est + 2.0).min(1.0e6);
            return sampled_curve_distance(ctx, curve, solved, Some([-span, span]), point);
        }
        (Some(SolvedCurveGeometry::Hyperbola(hyperbola)), None) => {
            use crate::math::portable::Portable;
            let b = hyperbola.minor_radius().get();
            let (px, py) =
                frame_plane_coords(hyperbola.center().get(), hyperbola.frame(), local_point);
            let s_max = ((py.abs() + (px - hyperbola.major_radius().get()).portable_hypot(py)) / b)
                .max(1.0);
            let t_span = (s_max.portable_asinh() + 2.0).min(20.0);
            return sampled_curve_distance(ctx, curve, solved, Some([-t_span, t_span]), point);
        }
        (Some(SolvedCurveGeometry::Nurbs(nurbs)), _) if !transformed => {
            match nurbs_distance(nurbs, range, point) {
                Some(NurbsDistance::Exact(distance)) => return Ok(Some(distance)),
                Some(NurbsDistance::UpperBound(upper)) => {
                    let sampled = sampled_curve_distance(ctx, curve, solved, range, point)?;
                    return Ok(Some(sampled.map_or(upper, |distance| distance.min(upper))));
                }
                None => {}
            }
        }
        _ => {}
    }
    sampled_curve_distance(ctx, curve, solved, range, point)
}

fn sampled_curve_distance(
    ctx: &DecodeContext<'_>,
    curve: &Curve,
    solved: Option<&SolvedCurveGeometry>,
    range: Option<[f64; 2]>,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let domain = range.or_else(|| {
        solved?
            .closed_traversal_range()
            .map(IncreasingParameterInterval::endpoints)
    });
    let Some(domain) = domain else {
        return Ok(None);
    };
    let (knots, samples) = match solved {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => (nurbs.knots().as_slice(), CARRIER_SAMPLES / 4),
        _ => (&[][..], CARRIER_SAMPLES),
    };
    nearest_sampled(domain, knots, samples, point, |parameter| {
        curve_point(ctx, &curve.geometry, parameter)
    })
}

/// The distance from `point` to the nearest sample of the curve `at` over
/// `domain`, refined beside it.
fn nearest_sampled(
    domain: [f64; 2],
    knots: &[f64],
    samples: u32,
    point: Point3,
    at: impl Fn(f64) -> Result<crate::scalar::FinitePoint3, EvaluationFailure<Point3>>,
) -> Result<Option<f64>, ResourceLimit> {
    let nearest = minimum::sampled_spans(
        domain,
        knots,
        samples,
        CARRIER_REFINEMENTS,
        f64::NEG_INFINITY,
        |parameter| -> Result<f64, ResourceLimit> {
            Ok(finite_or_refusal(at(parameter))?
                .map_or(f64::INFINITY, |at| Point3::distance(at.get(), point)))
        },
    )?;
    Ok(nearest.map(|nearest| nearest.value))
}

fn best_curve_distance(
    ctx: &DecodeContext<'_>,
    curve: &Curve,
    point: Point3,
    parameters: impl IntoIterator<Item = f64>,
) -> Result<Option<f64>, ResourceLimit> {
    let mut best: Option<f64> = None;
    for parameter in parameters {
        if !parameter.is_finite() {
            continue;
        }
        if let Some(at) = finite_or_refusal(curve_point(ctx, &curve.geometry, parameter))? {
            let distance = Point3::distance(at.get(), point);
            if distance.is_finite() {
                best = Some(best.map_or(distance, |current| current.min(distance)));
            }
        }
    }
    Ok(best)
}

fn frame_plane_coords(
    origin: Point3,
    frame: &crate::scalar::OrthonormalFrame3,
    point: Point3,
) -> (f64, f64) {
    let x = *frame.reference().as_raw();
    let y = frame.axis().as_raw().cross(x);
    let dx = point.x - origin.x;
    let dy = point.y - origin.y;
    let dz = point.z - origin.z;
    (
        dx * x.x + dy * x.y + dz * x.z,
        dx * y.x + dy * y.y + dz * y.z,
    )
}

fn parabola_distance(
    ctx: &DecodeContext<'_>,
    curve: &Curve,
    parabola: &crate::geometry::analytic::ParabolaCurve,
    local_point: Point3,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    use crate::math::portable::Portable;

    let f = parabola.focal_distance().get();
    let (px, py) = frame_plane_coords(parabola.vertex().get(), parabola.frame(), local_point);
    let p = 2.0 - px / f;
    let q = -py / f;
    if !(p.is_finite() && q.is_finite()) {
        return Ok(None);
    }
    // Real roots of t^3 + p*t + q = 0 (stationary points of squared distance).
    // Rescale t = scale * u so the discriminant never overflows for large |p| or |q|.
    let scale = p.abs().sqrt().max(libm::cbrt(q.abs()));
    if !scale.is_finite() {
        return Ok(None);
    }
    let mut candidates = vec![0.0];
    if scale > 0.0 {
        let p_s = (p / scale) / scale;
        let q_s = ((q / scale) / scale) / scale;
        let half_q = 0.5 * q_s;
        let third_p = p_s / 3.0;
        let disc = half_q * half_q + third_p * third_p * third_p;
        if !disc.is_finite() {
            return Ok(None);
        }
        let mut roots = Vec::with_capacity(3);
        if disc >= 0.0 {
            let s = disc.sqrt();
            roots.push(libm::cbrt(-half_q + s) + libm::cbrt(-half_q - s));
        } else if third_p < 0.0 {
            let radius = 2.0 * (-third_p).sqrt();
            let ratio = ((3.0 * q_s) / (2.0 * p_s) * (-3.0 / p_s).sqrt()).clamp(-1.0, 1.0);
            let angle = ratio.portable_acos() / 3.0;
            for k in 0..3 {
                roots.push(
                    radius * (angle - f64::from(k) * std::f64::consts::TAU / 3.0).portable_cos(),
                );
            }
        }
        for root in &mut roots {
            for _ in 0..8 {
                let deriv = 3.0 * *root * *root + p_s;
                if !deriv.is_finite() || deriv == 0.0 {
                    break;
                }
                let step = ((*root * *root + p_s) * *root + q_s) / deriv;
                if !step.is_finite() {
                    break;
                }
                *root -= step;
            }
            candidates.push(*root * scale);
        }
    }
    best_curve_distance(ctx, curve, point, candidates)
}

fn hyperbola_distance(
    ctx: &DecodeContext<'_>,
    curve: &Curve,
    hyperbola: &crate::geometry::analytic::HyperbolaCurve,
    local_point: Point3,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    use crate::math::portable::Portable;

    let a = hyperbola.major_radius().get();
    let b = hyperbola.minor_radius().get();
    let (px, py) = frame_plane_coords(hyperbola.center().get(), hyperbola.frame(), local_point);
    let d0 = (px - a).portable_hypot(py);
    let s_max = (py.abs() + d0) / b;
    let scale = a.max(b);
    let (aa, bb) = (a / scale, b / scale);
    let sum_sq = aa * aa + bb * bb;
    let c1 = (aa / sum_sq) * (px / scale);
    let c2 = (bb / sum_sq) * (py / scale);
    if !(s_max.is_finite() && c1.is_finite() && c2.is_finite() && sum_sq > 0.0) {
        return Ok(None);
    }
    // h(s) = s - c1 * s / hypot(1, s) - c2 has derivative vanishing only at ±s_crit when c1 > 1.
    let h = |s: f64| s - c1 * (s / 1.0_f64.portable_hypot(s)) - c2;
    let mut splits = vec![-s_max];
    if c1 > 1.0 {
        let s_crit = (c1.portable_powf(2.0 / 3.0) - 1.0).max(0.0).sqrt();
        if s_crit < s_max {
            splits.push(-s_crit);
            splits.push(s_crit);
        }
    }
    splits.push(s_max);
    let mut candidates = vec![0.0];
    for pair in splits.windows(2) {
        let (mut lo, mut hi) = (pair[0], pair[1]);
        let (mut flo, fhi) = (h(lo), h(hi));
        if flo == 0.0 {
            candidates.push(lo.portable_asinh());
            continue;
        }
        if fhi == 0.0 {
            candidates.push(hi.portable_asinh());
            continue;
        }
        if flo.signum() == fhi.signum() {
            continue;
        }
        for _ in 0..64 {
            let mid = f64::midpoint(lo, hi);
            if mid == lo || mid == hi {
                break;
            }
            let fmid = h(mid);
            if fmid == 0.0 {
                lo = mid;
                hi = mid;
                break;
            }
            if fmid.signum() == flo.signum() {
                lo = mid;
                flo = fmid;
            } else {
                hi = mid;
            }
        }
        candidates.push(f64::midpoint(lo, hi).portable_asinh());
    }
    best_curve_distance(ctx, curve, point, candidates)
}

enum NurbsDistance {
    Exact(f64),
    UpperBound(f64),
}

struct HeapSpan {
    lower_bound: f64,
    depth: u32,
    poles: Vec<[f64; 4]>,
}

impl PartialEq for HeapSpan {
    fn eq(&self, other: &Self) -> bool {
        self.lower_bound.total_cmp(&other.lower_bound).is_eq()
    }
}

impl Eq for HeapSpan {}

impl PartialOrd for HeapSpan {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapSpan {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.lower_bound.total_cmp(&self.lower_bound)
    }
}

fn nurbs_distance(
    nurbs: &crate::geometry::nurbs::NurbsCurve,
    range: Option<[f64; 2]>,
    point: Point3,
) -> Option<NurbsDistance> {
    use crate::geometry::nurbs::bezier;
    use crate::math::portable::Portable;
    use std::collections::BinaryHeap;

    // resource-cap: MAX_DEPTH = N
    const MAX_DEPTH: u32 = 48;
    // resource-cap: MAX_VISITS = N
    const MAX_VISITS: usize = 8192;
    const NURBS_DISTANCE_REL_TOL: f64 = 1e-12;
    const PLANE_ROUNDING_GUARD: f64 = 1.0 - 16.0 * f64::EPSILON;

    let restricted = match range {
        Some(range) => Some(nurbs.restricted(range, 0.0).ok()?),
        None => None,
    };
    let active = restricted.as_ref().unwrap_or(nurbs);
    let degree = usize::try_from(active.degree()).ok()?;
    let points = active.pole_rows().raw_points();
    let weights = active.pole_rows().weights();
    let controls = bezier::positive_controls(&points, weights.as_deref())?;
    let spans = bezier::homogeneous_spans(degree, active.knots().as_slice(), &controls)?;
    let target = [point.x, point.y, point.z];
    let span_bounds = |poles: &[[f64; 4]]| -> Option<(f64, f64)> {
        let len = poles.len();
        if len == 0 {
            return None;
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut start = [0.0; 3];
        let mut end = [0.0; 3];
        let mut end_best = f64::INFINITY;
        for (idx, pole) in poles.iter().enumerate() {
            if !pole[3].is_finite() || pole[3] <= 0.0 {
                return None;
            }
            let coords = [pole[0] / pole[3], pole[1] / pole[3], pole[2] / pole[3]];
            if coords.iter().any(|c| !c.is_finite()) {
                return None;
            }
            for axis in 0..3 {
                lo[axis] = lo[axis].min(coords[axis]);
                hi[axis] = hi[axis].max(coords[axis]);
            }
            if idx == 0 {
                start = coords;
                let d = (coords[0] - target[0])
                    .portable_hypot(coords[1] - target[1])
                    .portable_hypot(coords[2] - target[2]);
                end_best = end_best.min(d);
            }
            if idx + 1 == len {
                end = coords;
                let d = (coords[0] - target[0])
                    .portable_hypot(coords[1] - target[1])
                    .portable_hypot(coords[2] - target[2]);
                end_best = end_best.min(d);
            }
        }
        let gap: [f64; 3] = std::array::from_fn(|axis| {
            (lo[axis] - target[axis])
                .max(0.0)
                .max(target[axis] - hi[axis])
        });
        let aabb_lb = gap[0].portable_hypot(gap[1]).portable_hypot(gap[2]);
        // Any unit direction u yields a convex-hull lower bound min_i (Q_i - P) . u.
        let chord: [f64; 3] = std::array::from_fn(|axis| end[axis] - start[axis]);
        let chord_sq = chord[0] * chord[0] + chord[1] * chord[1] + chord[2] * chord[2];
        let t = if chord_sq.is_finite() && chord_sq > 0.0 {
            let dot = (target[0] - start[0]) * chord[0]
                + (target[1] - start[1]) * chord[1]
                + (target[2] - start[2]) * chord[2];
            (dot / chord_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dir: [f64; 3] =
            std::array::from_fn(|axis| start[axis] + t * chord[axis] - target[axis]);
        let dir_len = dir[0].portable_hypot(dir[1]).portable_hypot(dir[2]);
        let plane_lb = if dir_len.is_finite() && dir_len > 0.0 {
            let unit = dir.map(|c| c / dir_len);
            let mut min_proj = f64::INFINITY;
            for pole in poles {
                let coords = [pole[0] / pole[3], pole[1] / pole[3], pole[2] / pole[3]];
                let proj = (coords[0] - target[0]) * unit[0]
                    + (coords[1] - target[1]) * unit[1]
                    + (coords[2] - target[2]) * unit[2];
                min_proj = min_proj.min(proj);
            }
            if min_proj.is_finite() && min_proj > 0.0 {
                min_proj * PLANE_ROUNDING_GUARD
            } else {
                0.0
            }
        } else {
            0.0
        };
        Some((aabb_lb.max(plane_lb), end_best))
    };
    let mut best = f64::INFINITY;
    let mut entries = Vec::with_capacity(spans.len());
    for span in spans {
        let (lower_bound, end_best) = span_bounds(&span.controls)?;
        best = best.min(end_best);
        entries.push(HeapSpan {
            lower_bound,
            depth: 0,
            poles: span.controls,
        });
    }
    let mut heap = BinaryHeap::from(entries);
    let mut visits = 0_usize;
    let mut incomplete = false;
    while let Some(span) = heap.pop() {
        if span.lower_bound >= best || best <= 0.0 {
            break;
        }
        if best - span.lower_bound <= NURBS_DISTANCE_REL_TOL * best {
            continue;
        }
        if span.depth >= MAX_DEPTH || visits >= MAX_VISITS {
            incomplete = true;
            continue;
        }
        visits += 1;
        let [left, right] = bezier::split(&span.poles, 0.5);
        for half in [left, right] {
            let (lower_bound, end_best) = span_bounds(&half)?;
            best = best.min(end_best);
            if lower_bound < best {
                heap.push(HeapSpan {
                    lower_bound,
                    depth: span.depth + 1,
                    poles: half,
                });
            }
        }
    }
    if !best.is_finite() {
        return None;
    }
    Some(if incomplete {
        NurbsDistance::UpperBound(best)
    } else {
        NurbsDistance::Exact(best)
    })
}

fn line_distance(
    ctx: &DecodeContext<'_>,
    curve: &Curve,
    range: Option<[f64; 2]>,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let (Some(origin), Some(unit)) = (
        finite_or_refusal(curve_point(ctx, &curve.geometry, 0.0))?,
        finite_or_refusal(curve_point(ctx, &curve.geometry, 1.0))?,
    ) else {
        return Ok(None);
    };
    let (origin, unit) = (origin.get(), unit.get());
    let direction = [unit.x - origin.x, unit.y - origin.y, unit.z - origin.z];
    let offset = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
    let length = direction
        .iter()
        .map(|component| component * component)
        .sum::<f64>();
    if !(length.is_finite() && length > 0.0) {
        return Ok(None);
    }
    let along = direction
        .iter()
        .zip(offset)
        .map(|(direction, offset)| direction * offset)
        .sum::<f64>()
        / length;
    let parameter = match range {
        Some([low, high]) => along.clamp(low, high),
        None => along,
    };
    Ok(
        finite_or_refusal(curve_point(ctx, &curve.geometry, parameter))?
            .map(|at| Point3::distance(at.get(), point))
            .filter(|distance| distance.is_finite()),
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parallel_tests {
    use super::*;
    use crate::test_support::design::{document, id};

    #[test]
    fn ordered_widening_preserves_refusals_and_inherited_tolerances() {
        let mut ir = document();
        let mut moved = ir.geometry.points[0].clone();
        let p = moved.position().get();
        moved.set_position(
            crate::scalar::FinitePoint3::new(Point3::new(p.x - 0.02, p.y - 0.02, p.z - 0.02))
                .unwrap(),
        );
        let root = ir.design.evaluations[0].clone();
        ir.design.evaluations = (0..6)
            .map(|i| {
                let mut state = root.clone();
                state.id = id("evaluation", &format!("state-{i}"));
                let content = state.content.as_mut().unwrap();
                content.delta.records.points = vec![moved.clone()];
                if i % 2 == 1 {
                    content.base = crate::design::evaluation::StateBase::Evaluation(id(
                        "evaluation",
                        &format!("state-{}", i - 1),
                    ));
                }
                state
            })
            .collect();
        let edges = ir.geometry.edges.clone();
        for _ in 0..24 {
            ir.geometry.edges.extend_from_slice(&edges);
        }
        let run = |workers, depth| {
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            let mut annotations = Annotations::default();
            let mut model = ir.clone();
            let losses = widen_on(
                &mut model,
                &mut annotations,
                &policy,
                Measured::Region,
                workers,
            );
            (model, annotations, losses)
        };
        for depth in [0, 1, 256] {
            let serial = run(1, depth);
            assert_eq!(serial, run(4, depth));
            let expected = if depth == 256 {
                DecodeLossCode::VertexToleranceWidened
            } else {
                DecodeLossCode::VertexToleranceUnmeasured
            };
            assert!(serial
                .2
                .iter()
                .any(|loss| loss.code == expected.note("").code));
        }
    }

    #[test]
    fn build_vertex_positions_parallel_matches_serial() {
        let mut ir = document();
        let template_v = ir.geometry.vertices[0].clone();
        ir.geometry.vertices = (0..1200)
            .map(|i| {
                let mut v = template_v.clone();
                v.id = crate::ids::VertexId::mint(format!("test:model:v#{i:04}")).unwrap();
                v
            })
            .collect();
        let index = ModelIndex::new_model_only(&ir);
        let read = |key: &str| !key.ends_with('3');
        let serial = build_vertex_positions(&ir, &index, &read, 1);
        let parallel = build_vertex_positions(&ir, &index, &read, 4);
        assert_eq!(parallel.len(), serial.len());
        for (k, v) in &serial {
            assert_eq!(parallel.get(k), Some(v));
        }
    }

    #[test]
    fn extent_error_reports_real_cause_under_unmeasured_loss_and_visits_other_forest() {
        use crate::design::evaluation::{EvaluationStatus, StateBase, StateDelta};
        use crate::geometry::{
            PlacedSurface, SolvedSurfaceGeometry, SurfaceGeometry, MAX_GEOMETRY_NESTING,
        };
        use crate::process::state::{ProcessBase, ProcessContent, ProcessState, ProcessStateOf};
        use crate::transform::Transform;
        use cadmpeg_core::CodecError;

        let mut ir = document();
        let mut surface = SolvedSurfaceGeometry::Nurbs(
            crate::test_support::nurbs::bilinear_surface([0.0, 0.0, 1.0, 1.0], 1.0, 1.0),
        );
        for _ in 0..MAX_GEOMETRY_NESTING {
            surface = SolvedSurfaceGeometry::Transformed(
                PlacedSurface::try_new(Box::new(surface), Transform::identity())
                    .expect("admitted nesting"),
            );
        }
        ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(surface);
        let process_id: crate::design::ids::ProcessStateId = id("process_state", "empty-stock");
        ir.process.states.push(ProcessState {
            content: Some(ProcessContent {
                base: ProcessBase::Design(StateBase::Empty),
                delta: StateDelta::default(),
            }),
            ..ProcessState::new(
                process_id.clone(),
                ProcessStateOf::Stock(id("setup", "setup-1")),
                EvaluationStatus::Current,
            )
        });

        let mut policy = DecodePolicy::default();
        policy.limits.max_recursion_depth =
            cadmpeg_core::decode::u64_from_index(MAX_GEOMETRY_NESTING * 4);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes_at(&[], &arena, &policy, DecodeDemand::everything())
                .unwrap();
        let mut visited = Vec::new();
        let err = visit_resolved_states(&ctx, &ir, &mut |state| {
            visited.push(state.holder.to_owned());
            Ok(())
        })
        .expect_err("extent read past default recursion depth must return Err");
        assert!(matches!(err, CodecError::Malformed(_)), "{err:?}");
        assert!(
            visited.contains(&process_id.as_str().to_owned()),
            "failing evaluation forest must not skip process forest: {visited:?}"
        );

        let expected_code = DecodeLossCode::VertexToleranceUnmeasured.note("").code;
        for workers in [1, 4] {
            let mut annotations = Annotations::default();
            let mut model = ir.clone();
            let losses = widen_on(
                &mut model,
                &mut annotations,
                &policy,
                Measured::Region,
                workers,
            );
            let unmeasured: Vec<_> = losses
                .iter()
                .filter(|loss| loss.code == expected_code)
                .collect();
            assert!(!unmeasured.is_empty(), "{losses:?}");
            assert!(
                unmeasured
                    .iter()
                    .any(|loss| loss.message.contains("stopped (")
                        && !loss.message.contains("resolved no state of")),
                "{unmeasured:?}"
            );
        }
    }

    #[test]
    fn fast_skip_and_multi_branch_match_serial() {
        use crate::design::evaluation::{
            Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
        };
        use crate::design::ids::{ContainerId, EvaluationId};
        use crate::design::refs::{Evaluated, Position};
        use crate::process::state::{ProcessBase, ProcessContent, ProcessState, ProcessStateOf};

        let mut ir = CadIr::empty();
        let scope: crate::ids::ProductDefinitionId = id("product_definition", "scope-1");
        let container: ContainerId = id("container", "c-1");
        let mut base_delta = StateDelta::default();
        let pid: crate::ids::PointId = id("point", "p-0");
        base_delta.records.points.push(crate::topology::Point::new(
            pid.clone(),
            crate::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            None,
        ));
        let eval_a: EvaluationId = id("evaluation", "a");
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: base_delta,
            }),
            ..Evaluation::new(
                eval_a.clone(),
                scope.clone(),
                Evaluated::State(Position::Start(container.clone())),
                EvaluationStatus::Current,
            )
        });
        // Comparison-empty child delta: removes nothing relevant and adds no geometry.
        let eval_b: EvaluationId = id("evaluation", "b");
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base: StateBase::Evaluation(eval_a),
                delta: StateDelta::default(),
            }),
            ..Evaluation::new(
                eval_b,
                scope,
                Evaluated::State(Position::Start(container)),
                EvaluationStatus::Current,
            )
        });
        // Separate branch in process forest anchored on Empty.
        let proc_id: crate::design::ids::ProcessStateId = id("process_state", "p-empty");
        ir.process.states.push(ProcessState {
            content: Some(ProcessContent {
                base: ProcessBase::Design(StateBase::Empty),
                delta: StateDelta::default(),
            }),
            ..ProcessState::new(
                proc_id,
                ProcessStateOf::Stock(id("setup", "setup-1")),
                EvaluationStatus::Current,
            )
        });
        let run = |workers: usize| {
            let mut model = ir.clone();
            let mut annotations = Annotations::default();
            let losses = widen_on(
                &mut model,
                &mut annotations,
                &DecodePolicy::default(),
                Measured::Region,
                workers,
            );
            (model, annotations, losses)
        };
        assert_eq!(run(1), run(4));
    }
}
