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
//! carrier's frame or a derived edge parameter range states a kernel
//! convention the decoder converted on a record it read, and leaves the
//! record measured. A vertex is left as stored where a
//! missing position lies more than twice as far from it as the carrier
//! itself does, or where that carrier distance can be neither measured nor
//! bounded: there a range is off, not the vertex.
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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;

use crate::annotations::{AnnotationBuilder, AnnotationKey, Annotations, FieldName, Qualifier};
use crate::codec::loss::DecodeLossCode;
use crate::document::Topology;
use crate::eval::admission::ModelEvaluationPass;
use crate::eval::decode::{curve_point, surface_point_solved};
use crate::eval::finite_or_refusal;
use crate::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::index::identities::FastBuildHasher;
use crate::index::ModelIndex;
use crate::math::Point3;
use crate::provenance::Exactness;
use crate::report::loss::LossNote;
use crate::scalar::PositiveLength;
use crate::topology::{IncreasingParameterInterval, Vertex};
use crate::validate::design::resolved::visit::StateView;
use crate::validate::geometry_consistency::{
    compared_chunks, pcurve_image_comparisons, ComparedCarrier, CurveEndComparisons,
    VertexComparison,
};
use crate::validate::process::evaluations::visit_resolved_states;
use crate::CadIr;

/// A compared position farther from the vertex than this many times the
/// vertex's distance from the carrier is off on the carrier.
const CARRIER_DISTANCE_FACTOR: f64 = 2.0;

/// Parameters sampled across a carrier's domain to find its nearest point.
const CARRIER_SAMPLES: u32 = 64;

/// Golden-section steps that refine the nearest sampled parameter.
const CARRIER_REFINEMENTS: usize = 48;

/// The work one NURBS surface projection may spend.
const SURFACE_PROJECTION_WORK: usize = 1_000_000;

/// The work that bounding a NURBS surface's distance from below may spend.
const SURFACE_CLEARANCE_WORK: usize = 100_000;

/// Widens the tolerance of each vertex of the current geometry of `ir`, and
/// of each resolved state of its evaluations and process states, that a
/// compared position misses; marks each widened tolerance derived in
/// `annotations`; and returns the `geometry.vertex-tolerance-widened` loss
/// where it widens one. The pass measures in a session of its own under
/// `policy`. Where it meets a resource ceiling of that session, it widens no
/// tolerance of the geometry it has not measured and returns the
/// `geometry.vertex-tolerance-unmeasured` loss. That loss names each
/// evaluation and process state with content whose resolved state the pass
/// does not measure, and each geometry that [`settle`] leaves unsettled.
pub(super) fn widen(
    ir: &mut CadIr,
    annotations: &mut Annotations,
    policy: &DecodePolicy,
) -> Vec<LossNote> {
    widen_measuring(ir, annotations, policy, Measured::Region)
}

/// What the pass measures of the resolved state of an evaluation or a
/// process state.
#[derive(Clone, Copy)]
enum Measured {
    /// The vertices whose comparisons its delta changes, over a base the
    /// pass measured.
    Region,
    /// Every record, which widens as `Region` does.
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
    let measured = DecodeContext::from_root_bytes_limit(&[], &arena, policy)
        .map_err(CodecError::from)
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
        let stopped = CodecError::from(stopped);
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

/// The ids of the evaluations and process states with content that are not
/// `measured`, sorted.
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

/// The vertex tolerances widened in the resolved state of an evaluation or a
/// process state, which that state's delta states.
struct DeltaWidening {
    /// The id of the evaluation or process state.
    holder: String,
    vertices: Vec<WidenedVertex>,
}

/// A vertex tolerance widened in a resolved state.
struct WidenedVertex {
    /// The vertex as the resolved state holds it, with its widened tolerance.
    vertex: Vertex,
    /// The annotation key of the resolved state's record of the vertex.
    source: String,
    /// The widened tolerance less the tolerance in force before.
    increase: f64,
}

/// The tolerances the pass widens in resolved states, in the order it
/// measures them.
struct StateWidening<'w> {
    /// The tolerances widened in the current geometry.
    current: &'w BTreeMap<String, f64>,
    measured: Measured,
    /// For each vertex, each evaluation or process state that widens it,
    /// with the tolerance it states there.
    by_state: HashMap<String, HashMap<String, PositiveLength>>,
    /// The evaluations and process states whose resolved state the pass
    /// measured until a measure widened nothing.
    measured_states: HashSet<String>,
    /// The evaluations and process states whose resolved state still widened
    /// at the bound of [`settle`].
    unsettled: BTreeSet<String>,
    widened: Vec<DeltaWidening>,
}

/// A comparison region detached before the forest walk undoes its delta.
struct PendingState {
    alone: CadIr,
    excluded: HashSet<String, FastBuildHasher>,
    sources: HashMap<String, String, FastBuildHasher>,
    bases: Vec<usize>,
    changed: Option<BTreeSet<String>>,
}

impl PendingState {
    fn run(&self, ctx: &DecodeContext<'_>, workers: usize) -> Result<Settled, ResourceLimit> {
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

    /// Resolve deltas once in forest order. Measure independent roots and
    /// successive regions together, assuming that pending bases settle.
    /// A region that needs adjacent records must resume on the live walk,
    /// so discard the transaction and let the serial visitor expand it.
    fn measure_batches(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        computed_keys: &HashSet<&str, FastBuildHasher>,
        workers: usize,
    ) -> Result<(), ()> {
        let mut jobs = Vec::new();
        let mut pending = Vec::new();
        let mut records = 0;
        let mut retry = false;
        let mut key_buf = String::new();
        visit_resolved_states(ctx, ir, &mut |state| {
            if retry {
                return Ok(());
            }
            let base = state.bases().next().is_some_and(|base| {
                self.measured_states.contains(base) || pending.iter().any(|id| id == base)
            });
            let changed = match (self.measured, base) {
                (Measured::Region, true) => state.changed_vertices(ctx)?,
                _ => None,
            };
            let (topology, changed) = match changed {
                Some(ids) => match state.compared(ctx, &ids)? {
                    Some(region) => (region, Some(ids.into_iter().map(str::to_owned).collect())),
                    None => (state.whole(), None),
                },
                None => (state.whole(), None),
            };
            let alone = self.alone(ir, &state, topology);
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
            records += geometry.edges.len() + geometry.coedges.len() + geometry.vertices.len();
            jobs.push(PendingState {
                alone,
                excluded,
                sources,
                bases: state.pending_bases(&pending),
                changed,
            });
            pending.push(state.holder.to_owned());
            if jobs.len() >= workers || records >= 32768 {
                retry = !self.commit_batch(ctx, workers, &pending, &mut jobs)?;
                pending.clear();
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
        let mut forks = if jobs.len() > 1 {
            ctx.fork_each(workers, jobs, |local, job| job.run(local, 1).ok())
        } else {
            Vec::new()
        }
        .into_iter();
        let mut serial = false;
        for (holder, mut job) in pending.iter().zip(jobs.drain(..)) {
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
                Some(fork) if !serial && !stale && ctx.commit_fork(&fork) => fork.value,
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

    /// The tolerance that the vertex `id`, which the delta of `source` holds
    /// (the current geometry where `None`), states in `state` after the
    /// widenings of the states its chain of bases passes.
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

    /// Measures one resolved state, each vertex at the tolerance the states
    /// below it widen, between the records `read` admits by annotation key.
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

    /// Measures every record of the state; `None` where it holds no vertex.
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

    /// Measures the comparisons ending at `vertices`, the vertices whose
    /// comparisons the state's delta changes, and adds the vertices of the
    /// edges at each vertex a measure widens: the allowances of their
    /// comparisons rise with it. Every other vertex is compared as in the
    /// base, where a measure widened nothing further, and widens nothing.
    /// `None` where the references of a record cannot be read.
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

    /// `topology` as the geometry of a document of its own, each vertex at
    /// the tolerance the states below `state` widen.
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

/// The geometry with inherited tolerances, and its own widenings.
type StateMeasure = (Topology, Settled);

/// The tolerances that measuring one geometry until a measure widens none
/// states.
struct Settled {
    /// Each widened vertex with its tolerance.
    widened: BTreeMap<String, f64>,
    /// Whether the last measure widened no vertex further.
    settled: bool,
}

/// Merges `first` and the measures `again` makes, each at the tolerances
/// widened before it, until a measure widens no vertex further. Where the
/// measure after `vertices` measures, the geometry's vertex count, still
/// widens one, the result is unsettled.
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

/// States the widened vertices of `widening` in the delta of its evaluation or
/// process state: each replaces the delta's record of its id, or joins the
/// delta in id order with the annotations of the resolved state's record. Adds
/// each vertex's annotation key in that delta, with its increase, to
/// `written`. Does nothing where no evaluation or process state of that id has
/// content.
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

/// States `vertices` among the vertex records `stated`, in id order, of the
/// delta of `holder`.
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

/// The annotated field of a vertex's tolerance.
const TOLERANCE: FieldName = crate::field_name!("tolerance");

/// The fields whose `derived` mark states a kernel convention the decoder
/// converted on a record it read: a unit direction of a solved carrier's
/// frame, which a decoder normalizes from the vector it reads, and an edge's
/// parameter range, which a decoder maps onto the carrier's parameterization.
/// Neither moves a position the carrier evaluates, and a range that is off
/// is the carrier-distance case, which leaves the vertex as stored.
const CONVERTED: [&str; 7] = [
    "geometry.value.direction",
    "geometry.value.axis",
    "geometry.value.ref_direction",
    "geometry.value.major_direction",
    "geometry.value.normal",
    "geometry.value.u_axis",
    "carrier.param_range",
];

/// Whether the annotations mark the record computed rather than read: the
/// record is not byte-exact, or a field other than its `tolerance` is not,
/// other than a [`CONVERTED`] field that is derived.
fn note_is_computed(note: &crate::annotations::ExactnessNote) -> bool {
    note.entity() != Exactness::ByteExact
        || note
            .fields()
            .iter()
            .any(|(field, exactness)| match exactness {
                Exactness::ByteExact => false,
                Exactness::Derived => *field != TOLERANCE && !CONVERTED.contains(&field.as_str()),
                Exactness::Inferred | Exactness::Unknown => *field != TOLERANCE,
            })
}

fn build_computed_keys(
    annotations: &Annotations,
    workers: usize,
) -> HashSet<&str, FastBuildHasher> {
    let exactness = annotations.exactness();
    if exactness.is_empty() {
        return HashSet::with_hasher(FastBuildHasher::default());
    }
    if workers > 1 && exactness.len() >= 1024 {
        let entries: Vec<(&str, &crate::annotations::ExactnessNote)> =
            exactness.iter().map(|(k, v)| (k.as_str(), v)).collect();
        let chunks: Vec<&[(&str, &crate::annotations::ExactnessNote)]> = entries
            .chunks(entries.len().div_ceil(workers).max(256))
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let collected = std::sync::Mutex::new(Vec::new());
        let worker = || {
            let mut local = Vec::new();
            loop {
                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(chunk) = chunks.get(idx) else {
                    break;
                };
                for &(key, note) in *chunk {
                    if note_is_computed(note) {
                        local.push(key);
                    }
                }
            }
            if !local.is_empty() {
                collected
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(local);
            }
        };
        let helpers = workers.min(chunks.len()) - 1;
        cadmpeg_core::parallelism::join_pool(helpers, &worker, worker);
        let parts = collected
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let total: usize = parts.iter().map(Vec::len).sum();
        let mut set = HashSet::with_capacity_and_hasher(total, FastBuildHasher::default());
        for part in parts {
            set.extend(part);
        }
        return set;
    }
    let mut set = HashSet::with_hasher(FastBuildHasher::default());
    for (key, note) in exactness {
        if note_is_computed(note) {
            set.insert(key.as_str());
        }
    }
    set
}

/// The distance of each vertex from each carrier it was measured from, by the
/// ids of both. A pass raises the tolerances of one geometry between its
/// measures and moves no vertex and no carrier, so a distance holds for each
/// measure of the geometry.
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

/// The tolerance each vertex of `ir`'s geometry states after one measure,
/// for the vertices it widens, measuring only between the records `read`
/// admits. `distances` holds the distances of earlier measures of the
/// geometry.
fn measure<'ir>(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'ir>,
    widened: &BTreeMap<String, f64>,
    read: &dyn Fn(&str) -> bool,
    distances: &mut CarrierDistances,
    workers: usize,
) -> Result<BTreeMap<String, f64>, ResourceLimit> {
    let ir = index.ir();
    // Each vertex read from the source, with its position.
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
                                    curve_distance(ctx, curve, position)?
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
    if workers > 1 && !cfg!(target_arch = "wasm32") && vertices.len() >= 1024 {
        let kept: Vec<&'ir str> = vertices
            .iter()
            .filter(|vertex| read(vertex.id.as_str()) && read(vertex.point.as_str()))
            .map(|vertex| vertex.id.as_str())
            .collect();
        let chunks: Vec<&[&'ir str]> = kept.chunks(kept.len().div_ceil(workers).max(256)).collect();
        if chunks.len() > 1 {
            let results: Vec<std::sync::Mutex<Vec<(&'ir str, Point3)>>> = (0..chunks.len())
                .map(|_| std::sync::Mutex::new(Vec::new()))
                .collect();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let run = || loop {
                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(chunk) = chunks.get(idx) else {
                    break;
                };
                let local: Vec<(&'ir str, Point3)> = chunk
                    .iter()
                    .filter_map(|&id| {
                        let (position, _) = index.vertex_position(id)?;
                        Some((id, *position))
                    })
                    .collect();
                *results[idx]
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = local;
            };
            let helpers = workers.min(chunks.len()) - 1;
            cadmpeg_core::parallelism::join_pool(helpers, &run, run);
            let mut map = HashMap::with_capacity_and_hasher(kept.len(), FastBuildHasher::default());
            for part in results {
                map.extend(
                    part.into_inner()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
            }
            return map;
        }
    }
    let mut map = HashMap::with_capacity_and_hasher(vertices.len(), FastBuildHasher::default());
    map.extend(
        vertices
            .iter()
            .filter(|vertex| read(vertex.id.as_str()) && read(vertex.point.as_str()))
            .filter_map(|vertex| {
                let (position, _) = index.vertex_position(vertex.id.as_str())?;
                Some((vertex.id.as_str(), *position))
            }),
    );
    map
}

/// The distance of `point` from `surface`, or `None` where the surface has
/// no solved geometry this pass projects onto or the projection has no
/// finite point.
fn surface_distance(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let Some(solved) = surface.solved() else {
        return Ok(None);
    };
    let parameters = match solved {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            crate::eval::nurbs_surface_closest_parameter_with_budget(
                ctx,
                nurbs,
                point,
                None,
                &WorkBudget::new(SURFACE_PROJECTION_WORK),
            )?
        }
        _ => crate::eval::analytic_surface_parameters_solved(solved, point),
    };
    let Some(parameters) = parameters else {
        return Ok(None);
    };
    let parameters = parameters.get();
    Ok(finite_or_refusal(surface_point_solved(
        ctx,
        solved,
        parameters.u,
        parameters.v,
    ))?
    .map(|at| Point3::distance(at.get(), point))
    .filter(|distance| distance.is_finite()))
}

/// Whether a carrier whose distance from `point` was not measured is known to
/// lie at least `radius` from it. Only a NURBS surface is bounded.
fn clears(carrier: ComparedCarrier<'_>, point: Point3, radius: f64) -> bool {
    let ComparedCarrier::Surface(_, surface) = carrier else {
        return false;
    };
    let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.solved() else {
        return false;
    };
    crate::eval::surface_clearance::nurbs_surface_clears_point_with_budget(
        nurbs,
        point,
        radius,
        &WorkBudget::new(SURFACE_CLEARANCE_WORK),
    ) == Some(true)
}

/// The distance of `point` from `curve` over the curve's own domain, or
/// `None` where the curve has no domain this pass searches or no finite
/// point in it.
fn curve_distance(
    ctx: &DecodeContext<'_>,
    curve: &Curve,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let range = curve
        .parameter_range
        .map(IncreasingParameterInterval::endpoints);
    let solved = curve.geometry.solved();
    if let Some(SolvedCurveGeometry::Line(_)) = solved {
        return line_distance(ctx, curve, range, point);
    }
    let domain = range.or_else(|| match solved {
        Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
            Some([0.0, std::f64::consts::TAU])
        }
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => crate::eval::nurbs_curve_parameter_domain(nurbs)
            .map(IncreasingParameterInterval::endpoints),
        _ => None,
    });
    let Some([low, high]) = domain else {
        return Ok(None);
    };
    let distance_at = |parameter: f64| -> Result<Option<f64>, ResourceLimit> {
        Ok(
            finite_or_refusal(curve_point(ctx, &curve.geometry, parameter))?
                .map(|at| Point3::distance(at.get(), point))
                .filter(|distance| distance.is_finite()),
        )
    };
    let step = (high - low) / f64::from(CARRIER_SAMPLES);
    let mut nearest: Option<(f64, f64)> = None;
    for sample in 0..=CARRIER_SAMPLES {
        let parameter = low + step * f64::from(sample);
        if let Some(distance) = distance_at(parameter)? {
            if nearest.is_none_or(|(_, best)| distance < best) {
                nearest = Some((parameter, distance));
            }
        }
    }
    let Some((parameter, mut best)) = nearest else {
        return Ok(None);
    };
    let (mut a, mut b) = ((parameter - step).max(low), (parameter + step).min(high));
    let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
    for _ in 0..CARRIER_REFINEMENTS {
        let (left, right) = (b - ratio * (b - a), a + ratio * (b - a));
        let (Some(at_left), Some(at_right)) = (distance_at(left)?, distance_at(right)?) else {
            break;
        };
        best = best.min(at_left).min(at_right);
        if at_left < at_right {
            b = right;
        } else {
            a = left;
        }
    }
    Ok(Some(best))
}

/// The distance of `point` from a line, over its `range` where it has one.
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
    use crate::validate::design::fixture::{document, id};

    #[test]
    fn ordered_widening_preserves_refusals_and_inherited_tolerances() {
        let mut ir = document();
        let mut moved = ir.geometry.points[0].clone();
        let p = moved.position().get();
        moved.set_position(
            crate::units::FinitePoint3::new(Point3::new(p.x - 0.02, p.y - 0.02, p.z - 0.02))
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
}
