// SPDX-License-Identifier: Apache-2.0
//! The resolved state of each evaluation and each process state, visited in
//! the order of its chain of bases, with the records its delta changes.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use super::state::{Applied, State};
use super::walk::{Forest, Stored};
use super::Resolver;
use crate::brep::Topology;
use crate::document::CadIr;
use crate::identity_hash::FastBuildHasher;
use crate::process::state::ProcessState;
use crate::queries::design::DesignRecords;
use crate::queries::process::{setup_of_state, ProcessRecords};

pub(crate) struct StateView<'s, 'a> {
    pub(crate) holder: &'a str,
    forest: &'s Forest<'a>,
    at: usize,
    state: &'s State<'a>,
    applied: &'s Applied,
    holders: &'s HashMap<*const Topology, &'a str, FastBuildHasher>,
}

impl<'a> StateView<'_, 'a> {
    pub(crate) fn bases(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.forest.bases(self.at).map(Stored::id)
    }

    pub(crate) fn source(&self, id: &str) -> Option<&'a str> {
        let located = self.state.get(id)?;
        self.holders
            .get(&std::ptr::from_ref(located.topology))
            .copied()
    }

    pub(crate) fn pending_bases(&self, pending: &[String]) -> Vec<usize> {
        self.bases()
            .map_while(|base| pending.iter().position(|holder| holder == base))
            .collect()
    }

    pub(crate) fn whole(&self) -> Topology {
        self.state.topology()
    }

    pub(crate) fn changed_vertices(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<BTreeSet<&'a str>>, ResourceLimit> {
        let _depth = ctx.enter_nested_limit("compare a resolved state")?;
        Ok(Some(self.state.changed_vertices(self.applied)))
    }

    pub(crate) fn adjacent_vertices(
        &self,
        ctx: &DecodeContext<'_>,
        vertex: &str,
    ) -> Result<Option<Vec<&'a str>>, ResourceLimit> {
        let _depth = ctx.enter_nested_limit("compare a resolved state")?;
        Ok(Some(self.state.adjacent_vertices(vertex)))
    }

    pub(crate) fn compared(
        &self,
        ctx: &DecodeContext<'_>,
        vertices: &BTreeSet<&str>,
    ) -> Result<Option<Topology>, ResourceLimit> {
        let _depth = ctx.enter_nested_limit("compare a resolved state")?;
        Ok(Some(self.state.compared_topology(vertices)))
    }

    pub(crate) fn vertex_count(&self) -> usize {
        self.state.vertex_count()
    }
}

pub(crate) fn visit_resolved_states(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    visit: &mut dyn FnMut(StateView<'_, '_>) -> Result<(), ResourceLimit>,
) -> Result<(), CodecError> {
    let design = std::sync::Arc::new(DesignRecords::new(ir));
    let records = ProcessRecords::new(design.clone());
    visit_states(
        ctx,
        &design,
        |state| setup_of_state(&records, state).and_then(|setup| records.scope_of_setup(setup)),
        visit,
    )
}

fn visit_states<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'a>,
    scope: impl Fn(&ProcessState) -> Option<&'a str>,
    visit: &mut dyn FnMut(StateView<'_, '_>) -> Result<(), ResourceLimit>,
) -> Result<(), CodecError> {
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
    let graph = Resolver::graph_for_deltas(ctx, index, None, records().filter_map(Stored::delta))?;
    let resolver = Resolver::new(index, &graph);
    let mut seen = HashSet::with_capacity_and_hasher(total_records, FastBuildHasher::default());
    let firsts: Vec<bool> = records()
        .map(|record| seen.insert((matches!(record, Stored::Process(_)), record.id())))
        .collect();
    let mut first_error: Option<CodecError> = None;
    for (forest, process) in [
        (Forest::of_evaluations(evaluations), false),
        (Forest::of_process_states(evaluations, states, &scope), true),
    ] {
        let (bottoms, children) = forest.branches();
        let bottoms: Vec<_> = bottoms.into_iter().collect();
        let resolved = Schedule::at_once(cadmpeg_core::parallelism())
            .map(bottoms.len(), |at| resolver.bottom(false, bottoms[at].0));
        let mut walked = Ok(());
        for ((_, roots), state) in bottoms.into_iter().zip(resolved) {
            let state = match state {
                Ok(Some(state)) => state,
                Ok(None) => continue,
                Err(error) => {
                    walked = Err(error);
                    break;
                }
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
        if let Err(error) = walked {
            if matches!(error, CodecError::ResourceLimit(_)) {
                return Err(error);
            }
            if first_error.is_none() {
                first_error = Some(error);
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}
