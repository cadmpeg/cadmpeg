// SPDX-License-Identifier: Apache-2.0
//! The resolved state of each evaluation and each process state, visited in
//! the order of its chain of bases, with the records its delta changes.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;

use super::super::records::DesignRecords;
use super::state::{Applied, RefGraph, State};
use super::walk::{Forest, Stored};
use super::{delta_records, Resolver};
use crate::document::Topology;
use crate::index::FastBuildHasher;
use crate::process::state::ProcessState;

/// The resolved state of an evaluation or a process state, with what its
/// delta changed.
pub(crate) struct StateView<'s, 'a> {
    /// The id of the evaluation or process state.
    pub(crate) holder: &'a str,
    forest: &'s Forest<'a>,
    at: usize,
    state: &'s State<'a>,
    applied: &'s Applied,
    holders: &'s HashMap<*const Topology, &'a str, FastBuildHasher>,
}

impl<'a> StateView<'_, 'a> {
    /// The ids of the evaluations and process states that the chain of bases
    /// below `holder` passes, nearest first.
    pub(crate) fn bases(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.forest.bases(self.at).map(Stored::id)
    }

    /// The evaluation or process state whose delta holds the state's record
    /// `id`; `None` for a record of the current geometry.
    pub(crate) fn source(&self, id: &str) -> Option<&'a str> {
        let located = self.state.get(id)?;
        self.holders
            .get(&std::ptr::from_ref(located.topology))
            .copied()
    }

    /// The pending ancestors whose widenings can reach a vertex before
    /// its source replaces it. The walk visits a base before its children.
    pub(crate) fn pending_bases(&self, pending: &[String]) -> Vec<usize> {
        self.bases()
            .map_while(|base| pending.iter().position(|holder| holder == base))
            .collect()
    }

    /// Every record of the state, as a `Topology` of its own.
    pub(crate) fn whole(&self) -> Topology {
        self.state.topology()
    }

    /// The vertices whose comparisons of part 10 can differ from those of
    /// the base: the vertices of each edge whose comparisons read a record
    /// the delta states or removes, in the base or in the state. Every other
    /// vertex is compared as in the base.
    pub(crate) fn changed_vertices(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<BTreeSet<&'a str>>, ResourceLimit> {
        let _depth = ctx.enter_nested_limit("compare a resolved state")?;
        Ok(Some(self.state.changed_vertices(self.applied)))
    }

    /// The vertices of the state's edges at `vertex`.
    pub(crate) fn adjacent_vertices(
        &self,
        ctx: &DecodeContext<'_>,
        vertex: &str,
    ) -> Result<Option<Vec<&'a str>>, ResourceLimit> {
        let _depth = ctx.enter_nested_limit("compare a resolved state")?;
        Ok(Some(self.state.adjacent_vertices(vertex)))
    }

    /// The records of the state that the comparisons ending at `vertices`
    /// read, as a `Topology` of their own in id order.
    pub(crate) fn compared(
        &self,
        ctx: &DecodeContext<'_>,
        vertices: &BTreeSet<&str>,
    ) -> Result<Option<Topology>, ResourceLimit> {
        let _depth = ctx.enter_nested_limit("compare a resolved state")?;
        Ok(Some(self.state.compared_topology(vertices)))
    }

    /// The number of vertices of the state.
    pub(crate) fn vertex_count(&self) -> usize {
        self.state.vertex_count()
    }
}

/// Visits the resolved state of each evaluation, then of each process state,
/// with content and whose chain of bases resolves, with the same resolution
/// the checks of resolved states use. The first record of each id is
/// visited, each after the records of its chain of bases. `scope` gives the
/// design scope of a process state's setup, which a `Current` base reads.
/// Only a resource limit stops the visits with an error. A chain whose
/// bottom does not resolve is not visited; where a delta cannot be applied
/// for another reason, the visits of its walk end. The checks of resolved
/// states report both. A visited state holds its records and their
/// referrers, without what only the checks read.
pub(in crate::validate) fn visit_states<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'a>,
    scope: impl Fn(&ProcessState) -> Option<&'a str>,
    visit: &mut dyn FnMut(StateView<'_, '_>) -> Result<(), ResourceLimit>,
) -> Result<(), ResourceLimit> {
    let ir = index.ir;
    let evaluations = &ir.design.evaluations;
    let states = &ir.process.states;
    let records = || {
        evaluations
            .iter()
            .map(Stored::Evaluation)
            .chain(states.iter().map(Stored::Process))
    };
    let total_records = evaluations.len() + states.len();
    let holders: HashMap<*const Topology, &'a str, FastBuildHasher> = {
        let mut map = HashMap::with_capacity_and_hasher(total_records, FastBuildHasher::default());
        for record in records() {
            if let Some(delta) = record.delta() {
                map.insert(std::ptr::from_ref(&delta.records), record.id());
            }
        }
        map
    };
    if holders.is_empty() {
        return Ok(());
    }
    let graph = match RefGraph::new(
        ctx,
        std::iter::once(&ir.geometry).chain(delta_records(records().filter_map(Stored::delta))),
        None,
    ) {
        Ok(graph) => graph,
        Err(CodecError::ResourceLimit(limit)) => return Err(limit),
        Err(_) => return Ok(()),
    };
    let resolver = Resolver::new(index, &graph);
    let mut seen = HashSet::with_capacity_and_hasher(total_records, FastBuildHasher::default());
    let firsts: Vec<bool> = records()
        .map(|record| seen.insert((matches!(record, Stored::Process(_)), record.id())))
        .collect();
    for (forest, process) in [
        (Forest::of_evaluations(evaluations), false),
        (Forest::of_process_states(evaluations, states, &scope), true),
    ] {
        let (bottoms, children) = forest.branches();
        let resolved_bottoms: Vec<(_, Option<State<'_>>)> =
            if bottoms.len() >= 2 && cadmpeg_core::parallelism() >= 2 {
                let jobs: Vec<_> = bottoms.into_iter().collect();
                let out = std::sync::Mutex::new(
                    std::iter::repeat_with(|| None)
                        .take(jobs.len())
                        .collect::<Vec<Option<Option<State<'_>>>>>(),
                );
                let next = std::sync::atomic::AtomicUsize::new(0);
                let workers = cadmpeg_core::parallelism().min(4).min(jobs.len());
                let work = || {
                    let worker_index = DesignRecords::new(ir);
                    let worker_resolver = Resolver::new(&worker_index, &graph);
                    let mut local = Vec::new();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((below, _)) = jobs.get(at) else {
                            break;
                        };
                        local.push((at, worker_resolver.bottom(false, *below)));
                    }
                    if !local.is_empty() {
                        let mut out = out
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        for (at, state) in local {
                            out[at] = Some(state);
                        }
                    }
                };
                cadmpeg_core::parallelism::join_pool(workers - 1, &work, work);
                let out = out
                    .into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                jobs.into_iter()
                    .zip(out)
                    .map(|((_, roots), state)| (roots, state.flatten()))
                    .collect()
            } else {
                bottoms
                    .into_iter()
                    .map(|(below, roots)| (roots, resolver.bottom(false, below)))
                    .collect()
            };
        let mut walked = Ok(());
        for (roots, state) in resolved_bottoms {
            let Some(state) = state else {
                continue;
            };
            if let Err(error) =
                forest.walk_roots(state, &roots, &children, true, |at, record, state| {
                    let Some(delta) = record.delta() else {
                        return Ok(());
                    };
                    let applied = state.apply(false, delta, None)?;
                    let holder = record.id();
                    if process != matches!(record, Stored::Process(_)) || !firsts[at] {
                        return Ok(());
                    }
                    visit(StateView {
                        holder,
                        forest: &forest,
                        at,
                        state,
                        applied: &applied,
                        holders: &holders,
                    })
                    .map_err(CodecError::from)
                })
            {
                walked = Err(error);
                break;
            }
        }
        if let Err(CodecError::ResourceLimit(limit)) = walked {
            return Err(limit);
        }
    }
    Ok(())
}
