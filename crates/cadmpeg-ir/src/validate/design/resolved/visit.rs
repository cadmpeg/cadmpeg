// SPDX-License-Identifier: Apache-2.0
//! The resolved state of each evaluation and each process state, visited in
//! the order of its chain of bases, with the records its delta changes.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;

use super::super::records::DesignRecords;
use super::state::{Applied, Closure, State};
use super::walk::{Forest, Stored};
use super::{locate, Resolver};
use crate::document::Topology;
use crate::process::state::ProcessState;

/// The resolved state of an evaluation or a process state, with what its
/// delta changed.
pub(crate) struct StateView<'s, 'a> {
    /// The id of the evaluation or process state.
    pub(crate) holder: &'a str,
    forest: &'s Forest<'a>,
    at: usize,
    state: &'s State<'a>,
    applied: &'s Applied<'a>,
    holders: &'s HashMap<*const Topology, &'a str>,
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
        let located = self.state.records.get(id)?;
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
        readable(self.state.changed_vertices(ctx, self.applied))
    }

    /// The vertices of the state's edges at `vertex`.
    pub(crate) fn adjacent_vertices(
        &self,
        ctx: &DecodeContext<'_>,
        vertex: &str,
    ) -> Result<Option<Vec<&'a str>>, ResourceLimit> {
        readable(self.state.adjacent_vertices(ctx, vertex))
    }

    /// The records of the state that the comparisons ending at `vertices`
    /// read, as a `Topology` of their own in id order.
    pub(crate) fn compared(
        &self,
        ctx: &DecodeContext<'_>,
        vertices: &BTreeSet<&str>,
    ) -> Result<Option<Topology>, ResourceLimit> {
        readable(self.state.compared_topology(ctx, vertices))
    }

    /// The number of vertices of the state.
    pub(crate) fn vertex_count(&self) -> usize {
        self.state.vertex_count()
    }
}

/// `read`, or `None` where the references of a record cannot be read for
/// another reason than a resource limit.
fn readable<T>(read: Result<T, CodecError>) -> Result<Option<T>, ResourceLimit> {
    match read {
        Ok(read) => Ok(Some(read)),
        Err(CodecError::ResourceLimit(limit)) => Err(limit),
        Err(_) => Ok(None),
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
    visit: &mut dyn FnMut(StateView<'_, 'a>) -> Result<(), ResourceLimit>,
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
    let holders: HashMap<*const Topology, &'a str> = records()
        .filter_map(|record| Some((std::ptr::from_ref(&record.delta()?.records), record.id())))
        .collect();
    if holders.is_empty() {
        return Ok(());
    }
    let resolver = Resolver {
        ctx,
        index,
        geometry: locate(&ir.geometry),
        children: ir.geometry.child_lists(),
    };
    let closure = Closure { ctx, checks: None };
    let mut firsts: HashSet<usize> = HashSet::new();
    for (offset, ids) in [
        (
            0,
            evaluations
                .iter()
                .map(|evaluation| evaluation.id.as_str())
                .collect::<Vec<_>>(),
        ),
        (
            evaluations.len(),
            states.iter().map(|state| state.id.as_str()).collect(),
        ),
    ] {
        let mut seen = HashSet::new();
        firsts.extend(
            ids.into_iter()
                .enumerate()
                .filter(|&(_, id)| seen.insert(id))
                .map(|(at, _)| offset + at),
        );
    }
    for (forest, process) in [
        (Forest::of_evaluations(evaluations), false),
        (Forest::of_process_states(evaluations, states, &scope), true),
    ] {
        let walked = forest.walk(
            ctx,
            |bottom| match resolver.bottom(&closure, bottom) {
                Err(CodecError::ResourceLimit(limit)) => Err(limit.into()),
                Err(_) => Ok(None),
                state => state,
            },
            |at, record, state| {
                let Some(delta) = record.delta() else {
                    return Ok(());
                };
                let applied = state.apply(&closure, delta, None)?;
                let holder = record.id();
                if process != matches!(record, Stored::Process(_)) || !firsts.contains(&at) {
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
            },
        );
        if let Err(CodecError::ResourceLimit(limit)) = walked {
            return Err(limit);
        }
    }
    Ok(())
}
