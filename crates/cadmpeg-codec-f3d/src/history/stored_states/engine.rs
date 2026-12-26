// SPDX-License-Identifier: Apache-2.0
//! The incremental decode of the record tables of one history.
//!
//! [`F3dIncrementalDecoder`] drives the pure `cadmpeg-asm`
//! [`AsmIncrementalEngine`] from the slot deltas that the walk's record table
//! reports, keeps the per-region sketch state of [`SketchRegionState`] in step
//! with the engine's dirty rows, and runs `check_links` over the attributes
//! that each step adds after the step's transaction succeeds. A step whose
//! unit decode fails hands back a [`RewindCheckpoint`] that authorizes the
//! decode of the table for its state (`Purpose::State`), as the decode by
//! units does.
//!
//! [`ShadowOracle`] runs this decoder beside the decode by units of a
//! [`super::StateDecoder`] and fails on the first state whose graph, link
//! check, sketch-region bodies, or fallback differ. It runs in every test
//! build, and outside tests when [`SHADOW_ORACLE_ENV`] is set.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use cadmpeg_asm::brep::carriers::StreamCarriers;
use cadmpeg_asm::brep::incremental::{
    decode_whole_state_local, decode_whole_unit_local, ArenaKind, AsmIncrementalEngine,
    AsmRewindCheckpoint, AsmSlotChange, AsmStepError, AsmStepInput, AsmStepOutput, OrderKey,
    SlotRecord, WaveExecutionOutput, WaveStepInput,
};
use cadmpeg_asm::brep::units::{Origins, TableDelta};
use cadmpeg_asm::brep::{AsmBrep, LocalAsmBrep};
use cadmpeg_asm::history::SlotVersions;
use cadmpeg_asm::ids::BrepIdScope;
use cadmpeg_asm::kernel_header::KernelHeader;
use cadmpeg_asm::sab::Record;
use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::units::Tolerances;

use super::retention::F3dRetentionState;
use super::row_snapshot::RowSnapshot;
use super::sketch_regions::SketchRegionState;
use super::table::{StateArchive, TableRecord};

/// The environment variable that turns the shadow oracle on outside tests.
///
/// Any value but empty or `0` turns it on. The oracle doubles the decode of
/// every stored state and panics on the first difference, so it is a
/// verification switch, never a production setting.
const SHADOW_ORACLE_ENV: &str = "CADMPEG_F3D_SHADOW_ORACLE";

/// Where the rows of a decoded graph come from, for the patch that transfers
/// them.
///
/// This is independent of which transfer the patch can run: a graph with no
/// origins (the decode of a table for its state) makes every row new without
/// forcing a full transfer or invalidating the patch's sequence.
pub(super) enum OriginAvailability {
    /// The decode by units states the origin of each row.
    Incremental(Box<Origins>),
    /// Every row is new.
    AllNew,
}

impl OriginAvailability {
    /// The origins of the rows, if the decode states them.
    pub(super) fn origins(&self) -> Option<&Origins> {
        match self {
            Self::Incremental(origins) => Some(origins),
            Self::AllNew => None,
        }
    }
}

/// The transfer that the patch of one state ran, observed by tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TransferEligibility {
    /// The rows of the last state, updated by the rows this state changes.
    LivePatch,
    /// Every kept row, transferred again.
    FullPatch,
    /// The fresh transfer after the patch transaction failed.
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
    reason: String,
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

impl RewindCheckpoint {
    /// Why the unit decode failed.
    pub(super) fn reason(&self) -> &str {
        &self.reason
    }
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

/// Outcome of decoding a record table directly from [`SlotVersions`] without
/// constructing a dense [`RecordTable`].
pub(super) enum HotUnitOutcome {
    /// Whole-table admission rejected the state (`empty`, `unread`, `dangling`,
    /// or slot/index mismatch — identical to legacy `RecordTable` returning `None`).
    IncompleteTable,
    /// Unit decode completed (incremental, retry-as-state-purpose, or link failure).
    Result(UnitDecodeResult),
}

/// The F3D side of the incremental engine at the last state it decoded: the
/// ASM engine, per-region sketch state, witness reachability graph, and
/// post-retention subset/admission state.
#[derive(Clone)]
pub(super) struct F3dEngineSnapshot {
    asm: AsmIncrementalEngine,
    sketch_regions: SketchRegionState<OrderKey>,
    retention: F3dRetentionState,
}

impl F3dEngineSnapshot {
    fn new(scope: Option<BrepIdScope>, tolerances: Tolerances) -> Self {
        Self {
            asm: AsmIncrementalEngine::new(cadmpeg_f3d_native::ids::ID_FORMAT, scope),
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

    /// Rewinds ASM engine state to `checkpoint` and resets retention sync so
    /// subsequent steps re-seed cleanly.
    pub(super) fn rewind_asm(&mut self, checkpoint: &AsmRewindCheckpoint, unapplied: Vec<i64>) {
        if let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.asm.rewind(checkpoint);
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
            let before = snapshot.asm.checkpoint();
            let applied = if forced_fail {
                Err(AsmStepError::Codec(CodecError::malformed(
                    "a test fails this unit decode",
                )))
            } else {
                snapshot.asm.apply_step(ctx, &input, workers.max(1))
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
                        snapshot.asm.rewind(&before);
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
                Err(AsmStepError::Codec(error)) => {
                    self.snapshot = Some(snapshot);
                    self.unapplied.clone_from(&slots);
                    HotUnitOutcome::Result(UnitDecodeResult::RetryAsStatePurpose(
                        RewindCheckpoint {
                            to: Rewind::Engine {
                                engine: Box::new(before),
                                unapplied: slots,
                            },
                            reason: error.to_string(),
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
    /// (or all active slots on initial step / refill) from `archive`, without
    /// maintaining a dense `RecordTable`.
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
            build_full_slot_changes(versions, archive)
        } else {
            build_delta_slot_changes(&slots, versions, archive)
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
        let before = snapshot.asm.checkpoint();
        let applied = if forced_fail {
            Err(AsmStepError::Codec(CodecError::malformed(
                "a test fails this unit decode",
            )))
        } else {
            snapshot.asm.apply_step(ctx, &input, workers.max(1))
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
                    snapshot.asm.rewind(&before);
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
            Err(AsmStepError::Codec(error)) => {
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
                    reason: error.to_string(),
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
        wave_changes: Vec<Vec<AsmSlotChange>>,
        source: &UnitSource<'_, '_>,
        workers: usize,
    ) -> Result<WaveExecutionOutput, AsmStepError> {
        let Some(snapshot) = self.snapshot.as_mut() else {
            return Err(AsmStepError::Codec(CodecError::malformed(
                "ASM wave requires an initialized snapshot",
            )));
        };
        let inputs: Vec<WaveStepInput<'_>> = wave_changes
            .into_iter()
            .map(|changes| WaveStepInput {
                changes,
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
        let result = snapshot.asm.apply_wave(&wave_ctx, &inputs, workers.max(1));
        #[cfg(test)]
        if result.is_ok() {
            note(|obs| obs.waves += 1);
        }
        result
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
        snapshot.asm.rewind(step_checkpoint);
        if snapshot.sketch_regions.apply_step(out).is_err() {
            self.snapshot = None;
            return Err(WaveStepAcceptError::Links(
                "the sketch regions of the engine's rows lost count".to_owned(),
            ));
        }
        Ok(())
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
        let Some(table) = materialize_table_for_fallback(versions, archive) else {
            return Err(CodecError::malformed("its record table is incomplete"));
        };
        self.invalidate_retention();
        self.retry_as_state_purpose(ctx, checkpoint, &table, source)
    }

    /// Decodes `table`, which differs from the last table that this decoder
    /// was given by the slots of `delta`.
    pub(super) fn decode_unit(
        &mut self,
        ctx: &DecodeContext<'_>,
        table: &[impl AsRef<Record>],
        delta: TableDelta<'_>,
        source: &UnitSource<'_, '_>,
    ) -> UnitDecodeResult {
        self.step(ctx, table, delta, source, false)
    }

    /// Gives `table` to the decoder as [`Self::decode_unit`] does, failing
    /// its unit decode as a failed transaction does.
    #[cfg(test)]
    pub(super) fn fail_unit(
        &mut self,
        ctx: &DecodeContext<'_>,
        table: &[impl AsRef<Record>],
        delta: TableDelta<'_>,
        source: &UnitSource<'_, '_>,
    ) -> UnitDecodeResult {
        self.step(ctx, table, delta, source, true)
    }

    fn step(
        &mut self,
        ctx: &DecodeContext<'_>,
        table: &[impl AsRef<Record>],
        delta: TableDelta<'_>,
        source: &UnitSource<'_, '_>,
        fail: bool,
    ) -> UnitDecodeResult {
        let (mut snapshot, slots, refill) = match (self.snapshot.take(), delta) {
            (Some(snapshot), TableDelta::Changed { slots }) => {
                let mut changed = std::mem::take(&mut self.unapplied);
                changed.extend_from_slice(slots);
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
            table.iter().map(|record| upsert(record.as_ref())).collect()
        } else {
            slots
                .iter()
                .map(|&slot| {
                    usize::try_from(slot)
                        .ok()
                        .and_then(|index| {
                            table
                                .binary_search_by_key(&index, |record| record.as_ref().index)
                                .ok()
                        })
                        .map_or(Ok(AsmSlotChange::Remove { slot }), |at| {
                            upsert(table[at].as_ref())
                        })
                })
                .collect()
        };
        let changes = match changes {
            Ok(changes) => changes,
            Err(reason) => {
                return UnitDecodeResult::DecodeFailed(reason);
            }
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
        let before = snapshot.asm.checkpoint();
        // On failure the engine stands at `before`: `apply_step` rewinds a
        // failed transaction itself, and a failed link check rewinds here so
        // that the next table checks the links of these slots again, as the
        // decode by units decodes their units again.
        let applied = if fail {
            Err("a test fails this unit decode".to_owned())
        } else {
            snapshot
                .asm
                .apply_step(ctx, &input, 1)
                .map_err(|error| error.to_string())
        };
        let failure = match applied {
            Ok(out) => match check_added_links(&out) {
                Ok(()) => {
                    if snapshot.sketch_regions.apply_step(&out).is_err() {
                        // The sketch state lost count of the rows it mirrors,
                        // which is a defect of this decoder: decode the next
                        // table whole and report this one.
                        return UnitDecodeResult::DecodeFailed(
                            "the sketch regions of the engine's rows lost count".to_owned(),
                        );
                    }
                    self.snapshot = Some(snapshot);
                    return UnitDecodeResult::Incremental(Box::new(out));
                }
                Err(error) => {
                    snapshot.asm.rewind(&before);
                    StepFailure::Links(error.to_string())
                }
            },
            Err(reason) => StepFailure::Unit(reason),
        };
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
        match failure {
            StepFailure::Links(reason) => UnitDecodeResult::DecodeFailed(reason),
            StepFailure::Unit(reason) => {
                UnitDecodeResult::RetryAsStatePurpose(RewindCheckpoint { to, reason })
            }
        }
    }

    /// Decodes `table` for its state after the unit decode that handed back
    /// `checkpoint` failed, as the decode by units falls back.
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
                    snapshot.asm.rewind(&engine);
                    self.unapplied = unapplied;
                }
                None => self.unapplied.clear(),
            },
            Rewind::Refill => {
                self.snapshot = None;
                self.unapplied.clear();
            }
        }
        let local = decode_whole_state_local(
            ctx,
            table,
            source.bytes,
            (Some(source.header), source.carriers.table()),
            None,
            source.stream,
            cadmpeg_f3d_native::ids::ID_FORMAT,
        )?;
        crate::brep::check_links(&local.as_brep().attributes)?;
        Ok(UnitDecodeResult::WholeLocal(Box::new(local)))
    }

    /// Drops the engine state after a table whose unit decode it accepted
    /// but the caller does not, handing back the checkpoint that authorizes
    /// the decode of the table for its state; the next table decodes whole.
    pub(super) fn abandon(&mut self, reason: &str) -> RewindCheckpoint {
        self.snapshot = None;
        self.unapplied.clear();
        RewindCheckpoint {
            to: Rewind::Refill,
            reason: reason.to_owned(),
        }
    }

    /// The bodies of the last decoded graph whose every region is a sketch
    /// region.
    pub(super) fn sketch_region_bodies(&self) -> HashSet<BodyId> {
        self.snapshot
            .as_ref()
            .map(|snapshot| snapshot.sketch_regions.bodies().cloned().collect())
            .unwrap_or_default()
    }

    /// Whether the sketch-region bodies of the last decoded graph are exactly
    /// `bodies`.
    pub(super) fn sketch_regions_are(&self, bodies: &HashSet<BodyId>) -> bool {
        self.snapshot
            .as_ref()
            .map_or(bodies.is_empty(), |snapshot| {
                bodies
                    .iter()
                    .all(|body| snapshot.sketch_regions.is_sketch_region_body(body))
                    && snapshot.sketch_regions.bodies().count() == bodies.len()
            })
    }
}

/// Failure reason when accepting a pre-decoded wave step onto `ctx`.
pub(super) enum WaveStepAcceptError {
    NotInitialized,
    ResourceLimit,
    Links(String),
}

/// Builds `AsmSlotChange`s for every active slot in `versions` (initial step / refill).
pub(super) fn build_full_slot_changes(
    versions: &SlotVersions,
    archive: StateArchive<'_>,
) -> Vec<AsmSlotChange> {
    let mut slots: Vec<i64> = versions.keys().collect();
    if versions.has_overflow() {
        slots.sort_unstable();
    }
    build_delta_slot_changes(&slots, versions, archive)
}

/// Builds `AsmSlotChange`s for only the `O(Δ)` slots in `slots`.
pub(super) fn build_delta_slot_changes(
    slots: &[i64],
    versions: &SlotVersions,
    archive: StateArchive<'_>,
) -> Vec<AsmSlotChange> {
    let mut changes = Vec::with_capacity(slots.len());
    for &slot in slots {
        let Some(revision) = versions.get(slot) else {
            changes.push(AsmSlotChange::Remove { slot });
            continue;
        };
        let materialized = match archive {
            StateArchive::Lease {
                lease,
                ledger,
                authority,
            } => {
                let raw = lease.archive();
                raw.record_key(revision)
                    .filter(|&key| {
                        raw.slot_of(key).map(cadmpeg_asm::history::SlotId::get) == Some(slot)
                    })
                    .and_then(|key| lease.materialize_as(key, ledger, authority).ok())
                    .map(SlotRecord::from_archived)
            }
            StateArchive::Legacy(legacy) => legacy
                .get(revision)
                .filter(|record| i64::try_from(record.index).ok() == Some(slot))
                .map(|record| SlotRecord::from_record(Arc::new(record.clone()))),
        };
        match materialized {
            Some(record) => changes.push(AsmSlotChange::Upsert { slot, record }),
            None => changes.push(AsmSlotChange::Unresolved { slot }),
        }
    }
    changes
}

/// Materializes the complete sorted record table on demand ONLY for rare
/// `Purpose::State` fallback.
fn materialize_table_for_fallback<'a>(
    versions: &SlotVersions,
    archive: StateArchive<'a>,
) -> Option<Vec<TableRecord<'a>>> {
    if versions.is_empty() {
        return None;
    }
    let mut slots: Vec<i64> = versions.keys().collect();
    if versions.has_overflow() {
        slots.sort_unstable();
    }
    let mut out = Vec::with_capacity(slots.len());
    for slot in slots {
        let revision = versions.get(slot)?;
        let record = match archive {
            StateArchive::Lease {
                lease,
                ledger,
                authority,
            } => {
                let raw = lease.archive();
                let key = raw.record_key(revision)?;
                if raw.slot_of(key)?.get() != slot {
                    return None;
                }
                TableRecord::Archived(Arc::new(lease.materialize_as(key, ledger, authority).ok()?))
            }
            StateArchive::Legacy(legacy) => {
                let record = legacy.get(revision)?;
                if i64::try_from(record.index).ok() != Some(slot) {
                    return None;
                }
                TableRecord::Borrowed(record)
            }
        };
        out.push(record);
    }
    Some(out)
}

enum StepFailure {
    Links(String),
    Unit(String),
}

fn upsert(record: &Record) -> Result<AsmSlotChange, String> {
    let slot = i64::try_from(record.index)
        .map_err(|_| "a record index exceeds the slots of the engine".to_owned())?;
    Ok(AsmSlotChange::Upsert {
        slot,
        record: SlotRecord::from_record(Arc::new(record.clone())),
    })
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

/// Why the unit transaction of the decode by units failed.
pub(super) enum UnitFailure {
    /// Its charges do not fit the decode's resource limits left.
    Unfit,
    /// It fails for this reason.
    Failed(String),
    /// A test fails it, and the engine's with it.
    #[cfg(test)]
    Forced,
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Fails the `count` unit decodes on this thread after the next `after`, in
/// both decoders.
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

/// What the decode by units of one table gave.
pub(super) enum LegacyUnit<'g> {
    /// The unit transaction succeeded; `linked` is the `check_links` outcome
    /// over its new attributes.
    Decoded {
        graph: &'g AsmBrep,
        linked: Result<(), String>,
    },
    /// The unit transaction failed, and the table decoded for its state.
    StatePurpose {
        unit: UnitFailure,
        state: Result<&'g AsmBrep, String>,
    },
}

/// How strictly the shadow oracle compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Strictness {
    /// Every difference fails.
    All,
    /// Every difference fails except a unit decode that only the engine fits
    /// in the resource limits left: the oracle counts it and follows the
    /// decode of the table for its state, as the decode by units does.
    Graphs,
}

/// Whether the shadow oracle was explicitly enabled via [`SHADOW_ORACLE_ENV`].
pub(super) fn env_shadow_oracle_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os(SHADOW_ORACLE_ENV)
            .and_then(|v| v.to_str().map(|s| !matches!(s.trim(), "" | "0")))
            .unwrap_or(false)
    })
}

/// The strictness of the shadow oracle, if it runs: always in tests (where
/// the decodes' charges are compared too), and outside tests when
/// [`SHADOW_ORACLE_ENV`] is set (`strict` for [`Strictness::All`]).
pub(super) fn shadow_oracle() -> Option<Strictness> {
    static STRICTNESS: OnceLock<Option<Strictness>> = OnceLock::new();
    if cfg!(test) {
        return Some(Strictness::Graphs);
    }
    *STRICTNESS.get_or_init(|| {
        let value = std::env::var_os(SHADOW_ORACLE_ENV)?;
        match value.to_str().map(str::trim) {
            Some("" | "0") => None,
            Some("strict") => Some(Strictness::All),
            _ => Some(Strictness::Graphs),
        }
    })
}

/// A table whose incremental decode differs from its decode by units.
pub(super) struct OracleMismatch {
    stream: String,
    table: u64,
    what: String,
}

impl std::fmt::Display for OracleMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "F3D shadow oracle: table {} of stream {} differs: {}",
            self.table, self.stream, self.what
        )
    }
}

/// Stops the decode on a mismatch of the shadow oracle, which runs only to
/// verify the incremental engine.
///
/// # Panics
///
/// On a mismatch, with its description.
pub(super) fn verify(outcome: Result<(), OracleMismatch>) {
    let mismatch = outcome.err();
    assert!(
        mismatch.is_none(),
        "{}",
        mismatch.map_or_else(String::new, |mismatch| mismatch.to_string())
    );
}

/// The incremental decoder run beside the decode by units, failing on the
/// first table whose outcome differs.
#[derive(Clone)]
pub(super) struct ShadowOracle {
    decoder: F3dIncrementalDecoder,
    strictness: Strictness,
    tables: u64,
    /// The charges on the decode after the unit transaction of the decode by
    /// units, compared with those of the engine.
    #[cfg(test)]
    pub(super) legacy_usage: Option<cadmpeg_core::decode::test_support::ResourceUsage>,
}

impl ShadowOracle {
    pub(super) fn new(strictness: Strictness) -> Self {
        Self {
            decoder: F3dIncrementalDecoder::default(),
            strictness,
            tables: 0,
            #[cfg(test)]
            legacy_usage: None,
        }
    }

    /// Decodes `table` incrementally from the context at `before` (where the
    /// decode by units started) and checks the outcome against `legacy`.
    pub(super) fn observe(
        &mut self,
        before: &DecodeCheckpoint,
        (table, delta): (&[impl AsRef<Record>], TableDelta<'_>),
        source: &UnitSource<'_, '_>,
        legacy: LegacyUnit<'_>,
    ) -> Result<(), OracleMismatch> {
        if let Some(next) = self.tables.checked_add(1) {
            self.tables = next;
        }
        let tables = self.tables;
        let mismatch = |what: String| OracleMismatch {
            stream: source.stream.to_owned(),
            table: tables,
            what,
        };
        let arena = DecodeArena::new();
        let local = before.resume(&arena);
        #[cfg(test)]
        let engine = if matches!(
            legacy,
            LegacyUnit::StatePurpose {
                unit: UnitFailure::Forced,
                ..
            }
        ) {
            self.decoder.fail_unit(&local, table, delta, source)
        } else {
            self.decoder.decode_unit(&local, table, delta, source)
        };
        #[cfg(not(test))]
        let engine = self.decoder.decode_unit(&local, table, delta, source);
        match (legacy, engine) {
            (
                LegacyUnit::Decoded {
                    graph,
                    linked: Ok(()),
                },
                UnitDecodeResult::Incremental(out),
            ) => {
                #[cfg(test)]
                {
                    let legacy = self.legacy_usage.take();
                    if legacy != Some(local.usage()) {
                        return Err(mismatch(format!(
                            "the decodes charge differently: engine {:?}, decode by units {legacy:?}",
                            local.usage()
                        )));
                    }
                    note(|observed| observed.units += 1);
                }
                if let Some(difference) = graph_difference(&out.to_asm_brep_for_oracle(), graph) {
                    let referee = referee(before, table, source, graph, &out);
                    return Err(mismatch(format!(
                        "the unit graphs differ: {difference}; {referee}"
                    )));
                }
                let legacy = crate::brep::graph_ops::sketch_region_bodies(graph);
                if !self.decoder.sketch_regions_are(&legacy) {
                    let engine = self.decoder.sketch_region_bodies();
                    return Err(mismatch(format!(
                        "the sketch-region bodies differ: engine {engine:?}, decode by units {legacy:?}"
                    )));
                }
                Ok(())
            }
            (
                LegacyUnit::Decoded {
                    linked: Err(legacy),
                    ..
                },
                UnitDecodeResult::DecodeFailed(engine),
            ) => {
                #[cfg(test)]
                note(|observed| observed.link_failures += 1);
                if legacy == engine {
                    Ok(())
                } else {
                    Err(mismatch(format!(
                        "the link checks fail differently: engine {engine:?}, decode by units {legacy:?}"
                    )))
                }
            }
            (
                LegacyUnit::StatePurpose { state, .. },
                UnitDecodeResult::RetryAsStatePurpose(checkpoint),
            ) => self
                .state_purpose(before, checkpoint, table, source, state)
                .map_err(mismatch),
            (
                LegacyUnit::StatePurpose {
                    unit: UnitFailure::Unfit,
                    state,
                },
                UnitDecodeResult::Incremental(_),
            ) if self.strictness == Strictness::Graphs => {
                #[cfg(test)]
                note(|observed| observed.resource_divergences += 1);
                let checkpoint = self
                    .decoder
                    .abandon("the decode by units does not fit the decode's resource limits left");
                self.state_purpose(before, checkpoint, table, source, state)
                    .map_err(mismatch)
            }
            (legacy, engine) => Err(mismatch(format!(
                "the decodes take different paths: engine {}, decode by units {}",
                describe_engine(&engine),
                describe_legacy(&legacy)
            ))),
        }
    }

    /// Decodes `table` for its state after the engine's unit decode handed
    /// back `checkpoint`, and checks the outcome against `legacy`.
    fn state_purpose(
        &mut self,
        before: &DecodeCheckpoint,
        checkpoint: RewindCheckpoint,
        table: &[impl AsRef<Record>],
        source: &UnitSource<'_, '_>,
        legacy: Result<&AsmBrep, String>,
    ) -> Result<(), String> {
        #[cfg(test)]
        note(|observed| observed.state_purposes += 1);
        let arena = DecodeArena::new();
        let local = before.resume(&arena);
        let engine = match self
            .decoder
            .retry_as_state_purpose(&local, checkpoint, table, source)
        {
            Ok(UnitDecodeResult::WholeLocal(brep)) => Ok(brep),
            Ok(other) => {
                return Err(format!(
                    "the state decode {} instead of decoding the table",
                    describe_engine(&other)
                ));
            }
            Err(error) => Err(error.to_string()),
        };
        match (legacy, engine) {
            (Ok(legacy), Ok(engine)) => graph_difference(engine.as_brep(), legacy)
                .map_or(Ok(()), |difference| {
                    Err(format!("the state graphs differ: {difference}"))
                }),
            (Err(legacy), Err(engine)) if legacy == engine => Ok(()),
            (legacy, engine) => Err(format!(
                "the state decodes differ: engine {:?}, decode by units {:?}",
                engine.err(),
                legacy.err()
            )),
        }
    }
}

/// What the shadow oracle compared on this thread, for tests.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Observed {
    pub(super) units: usize,
    pub(super) waves: usize,
    pub(super) link_failures: usize,
    pub(super) state_purposes: usize,
    pub(super) resource_divergences: usize,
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

/// Takes what the shadow oracle compared on this thread since the last take.
#[cfg(test)]
pub(super) fn take_observed() -> Observed {
    OBSERVED.with(|observed| std::mem::take(&mut *observed.borrow_mut()))
}

/// What the shadow oracle compared on this thread so far, for `restore`.
#[cfg(test)]
pub(super) fn observed() -> Observed {
    OBSERVED.with(|observed| observed.borrow().clone())
}

/// Forgets what the shadow oracle compared on this thread after `saved`.
#[cfg(test)]
pub(super) fn restore_observed(saved: Observed) {
    OBSERVED.with(|observed| *observed.borrow_mut() = saved);
}

/// Which unit graph a whole decode of `table` by units agrees with, to tell
/// which decoder a difference is the defect of.
fn referee(
    before: &DecodeCheckpoint,
    table: &[impl AsRef<Record>],
    source: &UnitSource<'_, '_>,
    legacy: &AsmBrep,
    engine: &AsmStepOutput,
) -> String {
    let arena = DecodeArena::new();
    let local = before.resume(&arena);
    match decode_whole_unit_local(
        &local,
        table,
        source.bytes,
        (Some(source.header), source.carriers.table()),
        None,
        source.stream,
        cadmpeg_f3d_native::ids::ID_FORMAT,
    ) {
        Ok(whole) => match (
            graph_difference(&engine.to_asm_brep_for_oracle(), whole.as_brep()),
            graph_difference(legacy, whole.as_brep()),
        ) {
            (None, Some(difference)) => {
                format!("the whole decode agrees with the engine, not the decode by units ({difference})")
            }
            (Some(difference), None) => {
                format!("the whole decode agrees with the decode by units, not the engine ({difference})")
            }
            (None, None) => "the whole decode agrees with both".to_owned(),
            (Some(_), Some(_)) => "the whole decode agrees with neither".to_owned(),
        },
        Err(error) => format!("the whole decode fails ({error})"),
    }
}

fn describe_engine(engine: &UnitDecodeResult) -> String {
    match engine {
        UnitDecodeResult::Incremental(_) => "decoded the units".to_owned(),
        UnitDecodeResult::WholeLocal(_) => "decoded the table for its state".to_owned(),
        UnitDecodeResult::RetryAsStatePurpose(checkpoint) => {
            format!("failed the unit decode ({})", checkpoint.reason())
        }
        UnitDecodeResult::DecodeFailed(reason) => format!("failed the link check ({reason})"),
    }
}

fn describe_legacy(legacy: &LegacyUnit<'_>) -> String {
    match legacy {
        LegacyUnit::Decoded { linked: Ok(()), .. } => "decoded the units".to_owned(),
        LegacyUnit::Decoded {
            linked: Err(reason),
            ..
        } => format!("failed the link check ({reason})"),
        LegacyUnit::StatePurpose {
            unit: UnitFailure::Unfit,
            ..
        } => {
            "failed the unit decode (it does not fit the decode's resource limits left)".to_owned()
        }
        LegacyUnit::StatePurpose {
            unit: UnitFailure::Failed(reason),
            ..
        } => format!("failed the unit decode ({reason})"),
        #[cfg(test)]
        LegacyUnit::StatePurpose {
            unit: UnitFailure::Forced,
            ..
        } => "failed the unit decode a test fails".to_owned(),
    }
}

/// The first field in which `engine` differs from `legacy`, if any.
fn graph_difference(engine: &AsmBrep, legacy: &AsmBrep) -> Option<String> {
    macro_rules! rows {
        ($($field:ident),* $(,)?) => {
            $(
                if engine.$field != legacy.$field {
                    let at = engine
                        .$field
                        .iter()
                        .zip(&legacy.$field)
                        .position(|(engine, legacy)| engine != legacy);
                    return Some(format!(
                        "`{}` has {} rows against {} (first difference at {at:?})",
                        stringify!($field),
                        engine.$field.len(),
                        legacy.$field.len()
                    ));
                }
            )*
        };
    }
    rows!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        pcurves,
        procedural_surfaces,
        procedural_curves,
        body_native_keys,
        attributes,
        unknowns,
        unbounded_faces,
        withheld,
        undecoded_procedural_curve_edges,
        approximated_procedural_curve_edges,
    );
    macro_rules! serialized {
        ($($field:ident),* $(,)?) => {
            $(
                if cadmpeg_core::serde_erase::json::to_value(&engine.$field).ok()
                    != cadmpeg_core::serde_erase::json::to_value(&legacy.$field).ok()
                {
                    return Some(format!("`{}` differs", stringify!($field)));
                }
            )*
        };
    }
    serialized!(
        edge_continuities,
        edge_ownerships,
        vertex_ownerships,
        face_sidedness,
        face_native_keys,
        tolerant_coedge_parameters,
        tolerant_edge_tails,
        tolerant_vertex_tails,
        mesh_surface_sentinels,
        transform_hints,
        wire_topologies,
        stats,
    );
    if engine.chain_order.body_regions != legacy.chain_order.body_regions {
        return Some("the region chains of the bodies differ".to_owned());
    }
    if engine.chain_order.shell_faces != legacy.chain_order.shell_faces {
        return Some("the face chains of the shells differ".to_owned());
    }
    if engine.annotation_records.len() != legacy.annotation_records.len() {
        return Some(format!(
            "`annotation_records` has {} rows against {}",
            engine.annotation_records.len(),
            legacy.annotation_records.len()
        ));
    }
    None
}
