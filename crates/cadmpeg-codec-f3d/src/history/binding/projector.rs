// SPDX-License-Identifier: Apache-2.0
//! The history transitions that the rows of the incremental ASM engine give.

use cadmpeg_asm::brep::incremental::{
    materialize_slot_changes, AsmIncrementalEngine, AsmStepInput, AsmStepOutput,
};
use cadmpeg_asm::history::{
    ArchiveLease, DeltaStateView, EntityVersionWalker, ExecutionAuthority, MemoryLedger,
    SlotVersions,
};
use cadmpeg_asm::nurbs::toks::SubtypeTable;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalTopology, AsmHistoricalTransition,
};

use super::indexed::IndexedTopology;
use super::transition_geometry;
use crate::history::topology_rows::historical_topology_with_tags;

/// The stream of one history.
struct Stream<'a> {
    lease: ArchiveLease<'a>,
    ledger: &'a MemoryLedger,
    subtypes: &'a SubtypeTable,
    header: Option<cadmpeg_asm::kernel_header::KernelHeader>,
}

/// The rows of one state, and the record revision of each slot it holds.
struct State {
    id: i64,
    ordinal: usize,
    topology: AsmHistoricalTopology,
    versions: SlotVersions,
    sorted: Vec<(i64, i64)>,
}

/// The topology rows of the state that `out` holds.
fn project(out: &AsmStepOutput) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let brep = crate::brep::Brep::from_asm(out.to_asm_brep())?;
    Ok(historical_topology_with_tags(&brep)?.filter(IndexedTopology::ordered))
}

/// The transition of each state of `stream`, by state ordinal.
fn transitions(
    ctx: &DecodeContext<'_>,
    stream: &Stream<'_>,
    views: &[DeltaStateView<'_>],
    states: &[AsmDeltaState],
) -> Result<FastMap<usize, AsmHistoricalTransition>, String> {
    let archive = stream.lease.archive();
    let active_count = i64::try_from(archive.active_count()).map_err(|e| e.to_string())?;
    let archived_ids: Vec<i64> = archive.archived_ids().collect();
    let mut walker = EntityVersionWalker::new(views, active_count, &archived_ids);
    let mut engine = AsmIncrementalEngine::new(cadmpeg_f3d_native::ids::ID_FORMAT, None);
    let mut result = FastMap::default();
    let mut newer: Option<State> = None;
    while let Some(ordinal) = walker.next_step() {
        let versions = walker.versions().clone();
        let mut pairs: Vec<(i64, Option<i64>)> = versions
            .iter()
            .filter(|&(slot, revision)| {
                newer
                    .as_ref()
                    .is_none_or(|state| state.versions.get(slot) != Some(revision))
            })
            .map(|(slot, revision)| (slot, Some(revision)))
            .collect();
        if let Some(state) = &newer {
            pairs.extend(
                state
                    .versions
                    .iter()
                    .filter(|&(slot, _)| versions.get(slot).is_none())
                    .map(|(slot, _)| (slot, None)),
            );
        }
        pairs.sort_unstable_by_key(|&(slot, _)| slot);
        let changes = materialize_slot_changes(
            &stream.lease,
            &pairs,
            stream.ledger,
            ExecutionAuthority::GlobalCoordinator,
            1,
        );
        let out = engine
            .apply_step(
                ctx,
                &AsmStepInput {
                    changes,
                    bulletin_duplicates: Vec::new(),
                    bytes: stream.lease.bytes(),
                    header: stream.header.as_ref(),
                    token_table: stream.subtypes,
                    shared: None,
                    stream: "history",
                    subtype_defs_mutated: false,
                    force_whole_decode: None,
                },
                1,
            )
            .map_err(|error| format!("engine step: {error}"))?;
        let topology = project(&out)
            .map_err(|error| format!("projection: {error}"))?
            .ok_or("projection: a state does not give a topology")?;
        let mut sorted: Vec<(i64, i64)> = versions.iter().collect();
        sorted.sort_unstable_by_key(|&(slot, _)| slot);
        let older = State {
            id: states[ordinal].state_id,
            ordinal,
            topology,
            versions,
            sorted,
        };
        if let Some(newer) = &newer {
            let mut transition = AsmHistoricalTransition::between_sorted(
                Some((older.id, &older.topology, &older.sorted)),
                (newer.id, &newer.topology, &newer.sorted),
            )
            .ok_or("transition: rows do not give a delta")?;
            transition.geometry_unchanged = transition_geometry::unchanged_lease(
                &transition,
                &older.versions,
                &newer.versions,
                &stream.lease,
            );
            result.insert(newer.ordinal, transition);
        }
        newer = Some(older);
    }
    if !walker.complete() {
        return Err("the walk of the states is incomplete".to_owned());
    }
    if let Some(oldest) = newer {
        let transition = AsmHistoricalTransition::between_sorted(
            None,
            (oldest.id, &oldest.topology, &oldest.sorted),
        )
        .ok_or("transition: rows do not give a delta")?;
        result.insert(oldest.ordinal, transition);
    }
    Ok(result)
}

mod compare;
