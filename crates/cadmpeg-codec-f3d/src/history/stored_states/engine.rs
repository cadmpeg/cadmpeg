// SPDX-License-Identifier: Apache-2.0
//! The incremental decode of the record tables of one history.
//!
//! [`F3dIncrementalDecoder`] drives the pure `cadmpeg-asm`
//! [`AsmIncrementalEngine`] from the slot deltas that the walk reports, keeps
//! the per-region sketch state of [`SketchRegionState`] in step with the
//! engine's dirty rows, and runs `check_links` over the attributes that each
//! step adds after the step's transaction succeeds. A step whose unit decode
//! fails hands back a [`RewindCheckpoint`] that authorizes the decode of the
//! table for its state (`Purpose::State`).

use std::sync::Arc;

use cadmpeg_asm::brep::carriers::StreamCarriers;
use cadmpeg_asm::brep::incremental::{
    decode_whole_local, materialize_slot_changes, ArenaKind, AsmIncrementalEngine,
    AsmRewindCheckpoint, AsmSlotChange, AsmStepError, AsmStepInput, AsmStepOutput, OrderKey,
    SlotRecord, WaveExecutionOutput, WaveStepInput, WholeDecodeMode,
};
use cadmpeg_asm::brep::LocalAsmBrep;
use cadmpeg_asm::history::{
    materialize_slots, ArchiveLease, ArchivedRecord, ExecutionAuthority, MemoryLedger, SlotVersions,
};
use cadmpeg_asm::ids::BrepIdScope;
use cadmpeg_asm::kernel_header::KernelHeader;
use cadmpeg_asm::sab::Record;
use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::units::Tolerances;

use super::retention::F3dRetentionState;
use super::row_snapshot::RowSnapshot;
use super::sketch_regions::SketchRegionState;

/// Backing archive for [`super::StateDecoder`] and on-demand table materialization.
#[derive(Clone, Copy)]
pub(super) enum StateArchive<'a> {
    Lease {
        lease: ArchiveLease<'a>,
        ledger: &'a MemoryLedger,
        authority: ExecutionAuthority,
    },
    Legacy(&'a HistoricalRecordArchive),
}

impl<'a> StateArchive<'a> {
    /// The record of `revision` where it carries `slot`.
    #[inline]
    fn load<T>(
        self,
        slot: i64,
        revision: i64,
        archived: impl FnOnce(ArchivedRecord) -> T,
        borrowed: impl FnOnce(&'a Record) -> T,
    ) -> Option<T> {
        match self {
            Self::Lease {
                lease,
                ledger,
                authority,
            } => {
                let key = lease.archive().key_at_slot(revision, slot)?;
                Some(archived(lease.materialize_as(key, ledger, authority).ok()?))
            }
            Self::Legacy(archive) => archive
                .get(revision)
                .filter(|record| i64::try_from(record.index) == Ok(slot))
                .map(borrowed),
        }
    }

    /// The records of `versions` in slot order, for a decode by
    /// `Purpose::State`.
    pub(super) fn table(self, versions: &SlotVersions) -> Option<Vec<TableRecord<'a>>> {
        materialize_slots(versions.iter(), |(slot, revision)| {
            self.load(
                slot,
                revision,
                |record| TableRecord::Archived(Arc::new(record)),
                TableRecord::Borrowed,
            )
        })
    }
}

/// One live record materialized on demand from an [`ArchiveLease`] or borrowed
/// from a legacy [`HistoricalRecordArchive`] for `Purpose::State` fallback.
#[derive(Clone)]
pub(super) enum TableRecord<'a> {
    Archived(Arc<ArchivedRecord>),
    Borrowed(&'a Record),
}

impl AsRef<Record> for TableRecord<'_> {
    #[inline]
    fn as_ref(&self) -> &Record {
        match self {
            Self::Archived(rec) => rec.as_record(),
            Self::Borrowed(rec) => rec,
        }
    }
}

/// The transfer that the retention pipeline of one state ran, observed by tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TransferEligibility {
    /// The rows of the last state, updated by the rows this state changes.
    LivePatch,
    /// Every kept row, transferred again.
    FullPatch,
    /// The fresh transfer after Stage-1 retention rolled back.
    Fresh,
}

/// The stream that the record tables of one history decode from.
pub(super) struct UnitSource<'s, 'c> {
    pub(super) bytes: &'s [u8],
    pub(super) header: &'s KernelHeader,
    pub(super) carriers: &'s StreamCarriers<'c>,
    pub(super) stream: &'s str,
}

/// The state that a failed unit decode leaves the decoder in, which only the
/// decode of the table for its state may consume.
pub(super) struct RewindCheckpoint {
    to: Rewind,
}

enum Rewind {
    /// The engine stands at `engine`, which has not applied `unapplied`.
    Engine {
        engine: Box<AsmRewindCheckpoint>,
        unapplied: Vec<i64>,
    },
    /// The engine decodes the next table whole.
    Refill,
}

/// The outcome of the decode of one record table by the incremental engine.
///
/// Only a failed transaction of the unit decode authorizes the decode of the
/// table for its state; a failed `check_links` after the transaction is the
/// state's failure.
pub(super) enum UnitDecodeResult {
    /// The engine decoded the table by units.
    Incremental(Box<AsmStepOutput>),
    /// The table decoded for its state, with unqualified ids.
    WholeLocal(Box<LocalAsmBrep>),
    /// The unit decode failed; decode the table for its state.
    RetryAsStatePurpose(RewindCheckpoint),
    /// The table decoded but an attribute it adds does not link.
    DecodeFailed(String),
}

/// How body IDs of a decoded graph are matched against held and head body IDs
/// before transfer.
///
/// Namespace-scoped graphs minted via a validated [`BrepIdScope`] apply only
/// the lightweight member prefix (no-op when `prefix` is empty); unqualified
/// graphs (`LocalAsmBrep` from `Purpose::State` fallback or invalid-namespace
/// `BrepIdScope::try_new == None`) run baseline namespace qualification at the
/// original observable position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GraphBodySelector<'a> {
    /// Graph rows already carry their validated namespace; apply only `prefix`.
    Scoped { prefix: &'a str },
    /// Graph rows are unqualified; qualify by `namespace` then apply `prefix`.
    Local {
        namespace: Option<&'a str>,
        prefix: &'a str,
    },
}

impl<'a> GraphBodySelector<'a> {
    /// Selector matching a decoder configured with `scope` for
    /// `(namespace, prefix)`.
    pub(super) const fn for_scope(
        scope: Option<&BrepIdScope>,
        namespace: Option<&'a str>,
        prefix: &'a str,
    ) -> Self {
        if scope.is_some() {
            Self::Scoped { prefix }
        } else {
            Self::Local { namespace, prefix }
        }
    }

    /// Maps `body` from the decoded graph to its held/head identity.
    pub(super) fn select(self, body: &BodyId) -> Result<BodyId, CodecError> {
        match self {
            Self::Scoped { prefix } => apply_member_prefix(prefix, body),
            Self::Local { namespace, prefix } => {
                if prefix.is_empty() && namespace.is_none() {
                    return Ok(body.clone());
                }
                let id = match namespace {
                    Some(namespace) => crate::brep::Brep::qualified_body(
                        cadmpeg_f3d_native::ids::ID_FORMAT,
                        namespace,
                        body,
                    )?,
                    None => body.clone(),
                };
                apply_member_prefix(prefix, &id)
            }
        }
    }
}

fn apply_member_prefix(prefix: &str, body: &BodyId) -> Result<BodyId, CodecError> {
    if prefix.is_empty() {
        return Ok(body.clone());
    }
    BodyId::mint(body.as_str().replacen("f3d:", &format!("f3d:{prefix}"), 1))
        .map_err(CodecError::malformed)
}

/// Outcome of decoding a record table directly from [`SlotVersions`].
pub(super) enum HotUnitOutcome {
    /// Whole-table admission rejected the state (`empty`, `unread`, `dangling`,
    /// or slot/index mismatch).
    IncompleteTable,
    /// Unit decode completed (incremental, retry-as-state-purpose, or link failure).
    Result(UnitDecodeResult),
}

/// The F3D side of the incremental engine at the last state it decoded: the
/// ASM engine (temporarily removable so the Producer thread can execute Wave
/// `W+1` while the Consumer updates `sketch_regions` and `retention` for Wave
/// `W`), per-region sketch state, witness reachability graph, and
/// post-retention subset/admission state.
#[derive(Clone)]
pub(super) struct F3dEngineSnapshot {
    asm: Option<AsmIncrementalEngine>,
    sketch_regions: SketchRegionState<OrderKey>,
    retention: F3dRetentionState,
}

impl F3dEngineSnapshot {
    fn new(scope: Option<BrepIdScope>, tolerances: Tolerances) -> Self {
        Self {
            asm: Some(AsmIncrementalEngine::new(
                cadmpeg_f3d_native::ids::ID_FORMAT,
                scope,
            )),
            sketch_regions: SketchRegionState::new(),
            retention: F3dRetentionState::new(tolerances),
        }
    }
}

/// The incremental decode of the record tables that one walk visits.
#[derive(Clone, Default)]
pub(super) struct F3dIncrementalDecoder {
    scope: Option<BrepIdScope>,
    tolerances: Tolerances,
    snapshot: Option<F3dEngineSnapshot>,
    unapplied: Vec<i64>,
}

impl F3dIncrementalDecoder {
    /// Creates a production decoder authorized to mint directly into `namespace`
    /// when [`BrepIdScope::try_new`] accepts it, falling back to unqualified local
    /// minting (without refusing upfront) when `namespace` is invalid.
    pub(super) fn new(namespace: Option<&str>, tolerances: Tolerances) -> Self {
        Self {
            scope: BrepIdScope::try_new(cadmpeg_f3d_native::ids::ID_FORMAT, namespace),
            tolerances,
            snapshot: None,
            unapplied: Vec::new(),
        }
    }

    /// Creates a decoder authorized to mint directly into `namespace` when
    /// [`BrepIdScope::try_new`] accepts it, falling back to unqualified local
    /// minting (without refusing upfront) when `namespace` is invalid.
    #[cfg(test)]
    pub(super) fn with_namespace(namespace: Option<&str>) -> Self {
        Self::new(namespace, Tolerances::default())
    }

    /// Body selector matching this decoder's active [`BrepIdScope`].
    pub(super) fn body_selector<'a>(
        &self,
        namespace: Option<&'a str>,
        prefix: &'a str,
    ) -> GraphBodySelector<'a> {
        GraphBodySelector::for_scope(self.scope.as_ref(), namespace, prefix)
    }

    /// Whether this decoder currently has an initialized incremental snapshot.
    pub(super) fn is_initialized(&self) -> bool {
        self.snapshot.is_some()
    }

    /// Whether this decoder has no pending unapplied slot changes from an earlier
    /// fallback or link failure (required before launching a batched wave).
    pub(super) fn has_no_unapplied(&self) -> bool {
        self.unapplied.is_empty()
    }

    /// Whether this decoder holds a validated [`BrepIdScope`].
    pub(super) fn is_scoped(&self) -> bool {
        self.scope.is_some()
    }

    /// Whether `body` is currently classified as a sketch-region body by the
    /// incremental [`SketchRegionState`] (`region_count > 0 && failing_region_count == 0`).
    pub(super) fn is_sketch_region_body(&self, body: &BodyId) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.sketch_regions.is_sketch_region_body(body))
    }

    /// Removes `asm` temporarily so a Producer helper thread can advance Wave
    /// `W+1` while the calling thread commits Wave `W` against `retention` and
    /// `sketch_regions`. Must be paired with [`Self::restore_asm`].
    pub(super) fn take_asm(&mut self) -> Option<AsmIncrementalEngine> {
        self.snapshot.as_mut()?.asm.take()
    }

    /// Restores `asm` after [`Self::take_asm`].
    pub(super) fn restore_asm(&mut self, asm: AsmIncrementalEngine) {
        if let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.asm = Some(asm);
        }
    }

    /// Rewinds ASM engine state to `checkpoint` and resets retention sync so
    /// subsequent steps re-seed cleanly.
    pub(super) fn rewind_asm(&mut self, checkpoint: &AsmRewindCheckpoint, unapplied: Vec<i64>) {
        if let Some(snapshot) = self.snapshot.as_mut() {
            if let Some(asm) = snapshot.asm.as_mut() {
                asm.rewind(checkpoint);
            }
            snapshot.retention.reset(self.tolerances);
        }
        self.unapplied = unapplied;
    }

    /// Marks retention unsynced (for example after a `Purpose::State` fallback
    /// or Stage-2 `Fresh` fallback) without discarding the ASM snapshot.
    pub(super) fn invalidate_retention(&mut self) {
        if let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.retention.reset(self.tolerances);
        }
    }

    /// Runs the incremental `WitnessReachGraph` + `RetentionAdmissionState` +
    /// `RowSnapshot` pipeline on `out` without materializing a dense `AsmBrep`
    /// or full `Topology`.
    pub(super) fn retain_and_admit(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        selected_bodies: &[BodyId],
        prefix: &str,
        skip_manifest: bool,
    ) -> Result<Option<(RowSnapshot, bool)>, CodecError> {
        let Some(snapshot) = self.snapshot.as_mut() else {
            return Ok(None);
        };
        snapshot.retention.retain_and_admit(
            ctx,
            out,
            selected_bodies,
            prefix,
            self.tolerances,
            skip_manifest,
        )
    }

    /// Decodes a pre-planned physical state incrementally using its pre-built
    /// `O(Δ)` `delta_changes` without cloning a dense `SlotVersions`, falling
    /// back to `rev_tree.to_slot_versions()` ONLY when a refill or unapplied
    /// merge is required.
    pub(super) fn decode_unit_from_planned(
        &mut self,
        ctx: &DecodeContext<'_>,
        (pending_delta_slots, planned_slots, delta_changes, rev_tree): (
            Option<&[i64]>,
            &[i64],
            &[AsmSlotChange],
            &super::row_snapshot::SlotRevisionTree,
        ),
        archive: StateArchive<'_>,
        source: &UnitSource<'_, '_>,
        workers: usize,
    ) -> HotUnitOutcome {
        if self.snapshot.is_some()
            && self.unapplied.is_empty()
            && pending_delta_slots == Some(planned_slots)
        {
            #[cfg(test)]
            let forced_fail = forced_unit_failure();
            #[cfg(not(test))]
            let forced_fail = false;

            let Some(mut snapshot) = self.snapshot.take() else {
                return HotUnitOutcome::IncompleteTable;
            };
            let Some(asm) = snapshot.asm.as_mut() else {
                self.snapshot = Some(snapshot);
                return HotUnitOutcome::IncompleteTable;
            };
            let slots = planned_slots.to_vec();
            let input = AsmStepInput {
                changes: delta_changes.to_vec(),
                bulletin_duplicates: Vec::new(),
                bytes: source.bytes,
                header: Some(source.header),
                token_table: source.carriers.table(),
                shared: None,
                stream: source.stream,
                subtype_defs_mutated: false,
                force_whole_decode: None,
            };
            let before = asm.checkpoint();
            let applied = if forced_fail {
                Err(AsmStepError::Codec(CodecError::malformed(
                    "a test fails this unit decode",
                )))
            } else {
                asm.apply_step(ctx, &input, workers.max(1))
            };
            return match applied {
                Ok(out) => match check_added_links(&out) {
                    Ok(()) => {
                        if snapshot.sketch_regions.apply_step(&out).is_err() {
                            return HotUnitOutcome::Result(UnitDecodeResult::DecodeFailed(
                                "the sketch regions of the engine's rows lost count".to_owned(),
                            ));
                        }
                        self.snapshot = Some(snapshot);
                        HotUnitOutcome::Result(UnitDecodeResult::Incremental(Box::new(out)))
                    }
                    Err(error) => {
                        asm.rewind(&before);
                        self.snapshot = Some(snapshot);
                        self.unapplied = slots;
                        HotUnitOutcome::Result(UnitDecodeResult::DecodeFailed(error.to_string()))
                    }
                },
                Err(AsmStepError::Admission(_)) => {
                    self.snapshot = Some(snapshot);
                    self.unapplied = slots;
                    HotUnitOutcome::IncompleteTable
                }
                Err(AsmStepError::Codec(_)) => {
                    self.snapshot = Some(snapshot);
                    self.unapplied.clone_from(&slots);
                    HotUnitOutcome::Result(UnitDecodeResult::RetryAsStatePurpose(
                        RewindCheckpoint {
                            to: Rewind::Engine {
                                engine: Box::new(before),
                                unapplied: slots,
                            },
                        },
                    ))
                }
            };
        }
        let versions = rev_tree.to_slot_versions();
        self.decode_unit_from_versions(
            ctx,
            &versions,
            pending_delta_slots,
            archive,
            source,
            workers,
        )
    }

    /// Decodes `versions` incrementally by materializing ONLY `delta_slots`
    /// (or all active slots on initial step / refill) from `archive`.
    pub(super) fn decode_unit_from_versions(
        &mut self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        delta_slots: Option<&[i64]>,
        archive: StateArchive<'_>,
        source: &UnitSource<'_, '_>,
        workers: usize,
    ) -> HotUnitOutcome {
        #[cfg(test)]
        let forced_fail = forced_unit_failure();
        #[cfg(not(test))]
        let forced_fail = false;

        let (mut snapshot, slots, refill) = match (self.snapshot.take(), delta_slots) {
            (Some(snapshot), Some(delta)) => {
                let mut changed = std::mem::take(&mut self.unapplied);
                changed.extend_from_slice(delta);
                changed.sort_unstable();
                changed.dedup();
                (snapshot, changed, false)
            }
            _ => {
                self.unapplied.clear();
                (
                    F3dEngineSnapshot::new(self.scope.clone(), self.tolerances),
                    Vec::new(),
                    true,
                )
            }
        };

        let changes = if refill {
            build_full_slot_changes(versions, archive, workers)
        } else {
            build_delta_slot_changes(&slots, versions, archive, workers)
        };

        let Some(asm) = snapshot.asm.as_mut() else {
            if !refill {
                self.snapshot = Some(snapshot);
                self.unapplied = slots;
            }
            return HotUnitOutcome::IncompleteTable;
        };
        let input = AsmStepInput {
            changes,
            bulletin_duplicates: Vec::new(),
            bytes: source.bytes,
            header: Some(source.header),
            token_table: source.carriers.table(),
            shared: None,
            stream: source.stream,
            subtype_defs_mutated: false,
            force_whole_decode: None,
        };
        let before = asm.checkpoint();
        let applied = if forced_fail {
            Err(AsmStepError::Codec(CodecError::malformed(
                "a test fails this unit decode",
            )))
        } else {
            asm.apply_step(ctx, &input, workers.max(1))
        };
        match applied {
            Ok(out) => match check_added_links(&out) {
                Ok(()) => {
                    if snapshot.sketch_regions.apply_step(&out).is_err() {
                        return HotUnitOutcome::Result(UnitDecodeResult::DecodeFailed(
                            "the sketch regions of the engine's rows lost count".to_owned(),
                        ));
                    }
                    self.snapshot = Some(snapshot);
                    HotUnitOutcome::Result(UnitDecodeResult::Incremental(Box::new(out)))
                }
                Err(error) => {
                    asm.rewind(&before);
                    if !refill {
                        self.snapshot = Some(snapshot);
                        self.unapplied = slots;
                    }
                    HotUnitOutcome::Result(UnitDecodeResult::DecodeFailed(error.to_string()))
                }
            },
            Err(AsmStepError::Admission(_)) => {
                // Incomplete record table (empty, unread, dangling, or slot mismatch).
                // Keep engine state rolled back and carry unapplied slots forward so a
                // later complete state sees the full accumulated slot delta.
                if !refill {
                    self.snapshot = Some(snapshot);
                    self.unapplied = slots;
                }
                HotUnitOutcome::IncompleteTable
            }
            Err(AsmStepError::Codec(_)) => {
                let to = if refill {
                    Rewind::Refill
                } else {
                    self.snapshot = Some(snapshot);
                    self.unapplied.clone_from(&slots);
                    Rewind::Engine {
                        engine: Box::new(before),
                        unapplied: slots,
                    }
                };
                HotUnitOutcome::Result(UnitDecodeResult::RetryAsStatePurpose(RewindCheckpoint {
                    to,
                }))
            }
        }
    }

    /// Executes a subphase-barriered multi-step wave of `AsmStepInput`s through
    /// [`AsmIncrementalEngine::apply_wave`] on a checkpointed scratch context so
    /// per-want admission replays exact `AdditiveTraceTotals` during commit.
    pub(super) fn execute_asm_wave(
        &mut self,
        ctx: &DecodeContext<'_>,
        wave_changes: &[Arc<[AsmSlotChange]>],
        source: &UnitSource<'_, '_>,
        workers: usize,
    ) -> Result<WaveExecutionOutput, AsmStepError> {
        let Some(asm) = self.snapshot.as_mut().and_then(|s| s.asm.as_mut()) else {
            return Err(AsmStepError::Codec(CodecError::malformed(
                "ASM wave requires an initialized snapshot",
            )));
        };
        let inputs: Vec<WaveStepInput<'_>> = wave_changes
            .iter()
            .map(|changes| WaveStepInput {
                changes: changes.to_vec(),
                bulletin_duplicates: Vec::new(),
                bytes: source.bytes,
                header: Some(source.header),
                token_table: source.carriers.table(),
                shared: None,
                stream: source.stream,
                subtype_defs_mutated: false,
                force_whole_decode: None,
            })
            .collect();
        let wave_arena = DecodeArena::new();
        let wave_ctx = ctx.checkpoint().resume(&wave_arena);
        let result = asm.apply_wave(&wave_ctx, &inputs, workers.max(1));
        #[cfg(test)]
        if result.is_ok() {
            note(|obs| obs.waves += 1);
        }
        result
    }

    /// Executes a wave on a detached `AsmIncrementalEngine` against a
    /// pre-captured `DecodeCheckpoint` (for 2-stage Producer-Consumer overlap).
    pub(super) fn execute_asm_wave_detached(
        asm: &mut AsmIncrementalEngine,
        ctx_checkpoint: &DecodeCheckpoint,
        wave_changes: &[Arc<[AsmSlotChange]>],
        source: &UnitSource<'_, '_>,
        workers: usize,
    ) -> Result<WaveExecutionOutput, AsmStepError> {
        let inputs: Vec<WaveStepInput<'_>> = wave_changes
            .iter()
            .map(|changes| WaveStepInput {
                changes: changes.to_vec(),
                bulletin_duplicates: Vec::new(),
                bytes: source.bytes,
                header: Some(source.header),
                token_table: source.carriers.table(),
                shared: None,
                stream: source.stream,
                subtype_defs_mutated: false,
                force_whole_decode: None,
            })
            .collect();
        let wave_arena = DecodeArena::new();
        let wave_ctx = ctx_checkpoint.resume(&wave_arena);
        asm.apply_wave(&wave_ctx, &inputs, workers.max(1))
    }

    /// Commits one pre-decoded wave step output onto `F3dEngineSnapshot`:
    /// replays its exact `AdditiveTraceTotals` onto `ctx`, verifies
    /// `check_added_links`, and advances `sketch_regions` in `O(Δ)`.
    pub(super) fn accept_wave_step_output(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
        step_checkpoint: &AsmRewindCheckpoint,
    ) -> Result<(), WaveStepAcceptError> {
        let Some(snapshot) = self.snapshot.as_mut() else {
            return Err(WaveStepAcceptError::NotInitialized);
        };
        if !out.trace_totals().apply_to(ctx) {
            return Err(WaveStepAcceptError::ResourceLimit);
        }
        if let Err(error) = check_added_links(out) {
            return Err(WaveStepAcceptError::Links(error.to_string()));
        }
        if let Some(asm) = snapshot.asm.as_mut() {
            asm.rewind(step_checkpoint);
        }
        if snapshot.sketch_regions.apply_step(out).is_err() {
            self.snapshot = None;
            return Err(WaveStepAcceptError::Links(
                "the sketch regions of the engine's rows lost count".to_owned(),
            ));
        }
        Ok(())
    }

    /// Consumer-only wave step commit used while a Producer thread concurrently
    /// executes Wave `W+1` on the detached `AsmIncrementalEngine`.
    pub(super) fn accept_wave_step_output_consumer(
        &mut self,
        ctx: &DecodeContext<'_>,
        out: &AsmStepOutput,
    ) -> Result<(), WaveStepAcceptError> {
        let Some(snapshot) = self.snapshot.as_mut() else {
            return Err(WaveStepAcceptError::NotInitialized);
        };
        if !out.trace_totals().apply_to(ctx) {
            return Err(WaveStepAcceptError::ResourceLimit);
        }
        if let Err(error) = check_added_links(out) {
            return Err(WaveStepAcceptError::Links(error.to_string()));
        }
        if snapshot.sketch_regions.apply_step(out).is_err() {
            return Err(WaveStepAcceptError::SketchLost(
                "the sketch regions of the engine's rows lost count".to_owned(),
            ));
        }
        Ok(())
    }

    /// Records that a speculative Producer wave succeeded so unit tests count it.
    #[cfg(test)]
    pub(super) fn note_wave_completed() {
        note(|obs| obs.waves += 1);
    }

    /// Materializes the active table on demand from `versions` + `archive` and
    /// decodes it for its state (`Purpose::State`), after a transactional unit
    /// decode failure handed back `checkpoint`.
    pub(super) fn retry_as_state_purpose_from_versions(
        &mut self,
        ctx: &DecodeContext<'_>,
        checkpoint: RewindCheckpoint,
        versions: &SlotVersions,
        archive: StateArchive<'_>,
        source: &UnitSource<'_, '_>,
    ) -> Result<UnitDecodeResult, CodecError> {
        let Some(table) = archive.table(versions) else {
            return Err(CodecError::malformed("its record table is incomplete"));
        };
        self.invalidate_retention();
        self.retry_as_state_purpose(ctx, checkpoint, &table, source)
    }

    /// Decodes `table` for its state after the unit decode that handed back
    /// `checkpoint` failed.
    pub(super) fn retry_as_state_purpose(
        &mut self,
        ctx: &DecodeContext<'_>,
        checkpoint: RewindCheckpoint,
        table: &[impl AsRef<Record>],
        source: &UnitSource<'_, '_>,
    ) -> Result<UnitDecodeResult, CodecError> {
        match checkpoint.to {
            Rewind::Engine { engine, unapplied } => match &mut self.snapshot {
                Some(snapshot) => {
                    if let Some(asm) = snapshot.asm.as_mut() {
                        asm.rewind(&engine);
                    }
                    self.unapplied = unapplied;
                }
                None => self.unapplied.clear(),
            },
            Rewind::Refill => {
                self.snapshot = None;
                self.unapplied.clear();
            }
        }
        let local = decode_whole_local(
            ctx,
            table,
            (Some(source.header), source.carriers.table()),
            None,
            source.stream,
            cadmpeg_f3d_native::ids::ID_FORMAT,
            WholeDecodeMode::State(source.bytes),
        )?;
        crate::brep::check_links(&local.as_brep().attributes)?;
        Ok(UnitDecodeResult::WholeLocal(Box::new(local)))
    }

    /// Drops the engine state after a table whose unit decode it accepted
    /// but the caller does not, handing back the checkpoint that authorizes
    /// the decode of the table for its state; the next table decodes whole.
    pub(super) fn abandon(&mut self) -> RewindCheckpoint {
        self.snapshot = None;
        self.unapplied.clear();
        RewindCheckpoint { to: Rewind::Refill }
    }
}

/// Failure reason when accepting a pre-decoded wave step onto `ctx`.
pub(super) enum WaveStepAcceptError {
    NotInitialized,
    ResourceLimit,
    Links(String),
    SketchLost(String),
}

fn build_slot_changes_legacy(
    pairs: &[(i64, Option<i64>)],
    archive: StateArchive<'_>,
) -> Vec<AsmSlotChange> {
    let mut changes = Vec::with_capacity(pairs.len());
    for &(slot, revision) in pairs {
        let Some(revision) = revision else {
            changes.push(AsmSlotChange::Remove { slot });
            continue;
        };
        let materialized = archive.load(slot, revision, SlotRecord::from_archived, |record| {
            SlotRecord::from_record(Arc::new(record.clone()))
        });
        match materialized {
            Some(record) => changes.push(AsmSlotChange::Upsert { slot, record }),
            None => changes.push(AsmSlotChange::Unresolved { slot }),
        }
    }
    changes
}

fn build_slot_changes_from_pairs(
    pairs: &[(i64, Option<i64>)],
    archive: StateArchive<'_>,
    workers: usize,
) -> Vec<AsmSlotChange> {
    match archive {
        StateArchive::Lease {
            lease,
            ledger,
            authority,
        } => materialize_slot_changes(&lease, pairs, ledger, authority, workers),
        StateArchive::Legacy(_) => build_slot_changes_legacy(pairs, archive),
    }
}

/// Builds `AsmSlotChange`s for every active slot in `versions` (initial step / refill).
pub(super) fn build_full_slot_changes(
    versions: &SlotVersions,
    archive: StateArchive<'_>,
    workers: usize,
) -> Vec<AsmSlotChange> {
    let mut pairs: Vec<(i64, Option<i64>)> = versions
        .iter()
        .map(|(slot, rev)| (slot, Some(rev)))
        .collect();
    pairs.sort_unstable_by_key(|&(slot, _)| slot);
    build_slot_changes_from_pairs(&pairs, archive, workers)
}

/// Builds `AsmSlotChange`s for only the `O(Δ)` slots in `slots`.
pub(super) fn build_delta_slot_changes(
    slots: &[i64],
    versions: &SlotVersions,
    archive: StateArchive<'_>,
    workers: usize,
) -> Vec<AsmSlotChange> {
    let pairs: Vec<(i64, Option<i64>)> = slots
        .iter()
        .map(|&slot| (slot, versions.get(slot)))
        .collect();
    build_slot_changes_from_pairs(&pairs, archive, workers)
}

/// Materializes all unique `(slot, revision)` pairs across a wave batch in one
/// slab pass (`materialize_slot_changes`), scattering `Arc`-backed results back
/// into each step's exact slot order.
pub(super) fn build_wave_delta_slot_changes(
    step_pairs: &[Vec<(i64, Option<i64>)>],
    archive: StateArchive<'_>,
    workers: usize,
) -> Vec<Arc<[AsmSlotChange]>> {
    if step_pairs.len() == 1 {
        return vec![Arc::from(build_slot_changes_from_pairs(
            &step_pairs[0],
            archive,
            workers,
        ))];
    }
    let total: usize = step_pairs.iter().map(Vec::len).sum();
    if total == 0 {
        return step_pairs.iter().map(|_| Arc::from([])).collect();
    }
    let mut index_by_pair: FastMap<(i64, Option<i64>), usize> = FastMap::default();
    index_by_pair.reserve(total);
    let mut unique_pairs: Vec<(i64, Option<i64>)> = Vec::with_capacity(total);
    let mut step_indices: Vec<Vec<usize>> = Vec::with_capacity(step_pairs.len());
    for pairs in step_pairs {
        let mut indices = Vec::with_capacity(pairs.len());
        for &pair in pairs {
            let idx = *index_by_pair.entry(pair).or_insert_with(|| {
                let next = unique_pairs.len();
                unique_pairs.push(pair);
                next
            });
            indices.push(idx);
        }
        step_indices.push(indices);
    }
    let materialized = build_slot_changes_from_pairs(&unique_pairs, archive, workers);
    step_indices
        .into_iter()
        .map(|indices| {
            let changes: Vec<AsmSlotChange> = indices
                .into_iter()
                .map(|i| materialized[i].clone())
                .collect();
            Arc::from(changes)
        })
        .collect()
}

/// `check_links` over the attributes that `out` inserts or changes, in row
/// order.
fn check_added_links(out: &AsmStepOutput) -> Result<(), CodecError> {
    let Some(dirty) = out.dirty_manifest().arena(ArenaKind::Attributes) else {
        return Ok(());
    };
    let attributes = out.arenas().attributes();
    crate::brep::check_links(
        dirty
            .upserted()
            .iter()
            .filter_map(|&key| attributes.get(key).map(|attribute| &**attribute)),
    )
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Fails the `count` unit decodes on this thread after the next `after`.
#[cfg(test)]
pub(super) fn force_unit_failures(after: u32, count: u32) {
    FORCED.with(|forced| forced.set((after, count)));
}

/// The unit decodes on this thread still to fail, for `restore`.
#[cfg(test)]
pub(super) fn forced() -> (u32, u32) {
    FORCED.with(std::cell::Cell::get)
}

/// Whether a test fails this unit decode.
#[cfg(test)]
pub(super) fn forced_unit_failure() -> bool {
    FORCED.with(|forced| match forced.get() {
        (_, 0) => false,
        (0, count) => {
            forced.set((0, count - 1));
            true
        }
        (after, count) => {
            forced.set((after - 1, count));
            false
        }
    })
}

/// What the incremental engine decoded on this thread, for tests.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Observed {
    pub(super) units: usize,
    pub(super) waves: usize,
    pub(super) link_failures: usize,
    pub(super) state_purposes: usize,
    pub(super) transfers: Vec<TransferEligibility>,
}

#[cfg(test)]
thread_local! {
    static OBSERVED: std::cell::RefCell<Observed> = std::cell::RefCell::default();
}

#[cfg(test)]
pub(super) fn note(update: impl FnOnce(&mut Observed)) {
    OBSERVED.with(|observed| update(&mut observed.borrow_mut()));
}

/// Takes what the incremental engine observed on this thread since the last take.
#[cfg(test)]
pub(super) fn take_observed() -> Observed {
    OBSERVED.with(|observed| std::mem::take(&mut *observed.borrow_mut()))
}

/// What the incremental engine observed on this thread so far, for `restore`.
#[cfg(test)]
pub(super) fn observed() -> Observed {
    OBSERVED.with(|observed| observed.borrow().clone())
}

/// Forgets what the incremental engine observed on this thread after `saved`.
#[cfg(test)]
pub(super) fn restore_observed(saved: Observed) {
    OBSERVED.with(|observed| *observed.borrow_mut() = saved);
}
