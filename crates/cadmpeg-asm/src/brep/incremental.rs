// SPDX-License-Identifier: Apache-2.0
//! Pure `cadmpeg-asm` crate-clean subphase-ordered incremental B-rep engine.
//!
//! Exposes opaque `pub` types with private fields (zero host-codec predicates):
//! - Layer A: [`SlotAdmissionTracker`], [`PassthroughUnknownTracker`],
//!   [`AdditiveTraceTotals`]
//! - Layer B: [`AsmIncrementalEngine`], [`AsmEngineSnapshot`],
//!   [`AsmRewindCheckpoint`], [`AsmStepOutput`], [`AsmPagedArenas`],
//!   [`PagedArena`], [`OrderKey`], [`DirtyEditManifest`], [`SubphaseId`],
//!   [`InputSource`], [`WholeDecodeReason`], [`AsmStepPlan`] / [`StepPlan`].

mod admission;
mod engine;
mod graph;
mod minter;
mod paged;
mod subphases;
mod types;

pub use admission::{
    PassthroughTriggerMask, PassthroughUnknownTracker, SlotAdmissionError, SlotAdmissionTracker,
    TrackedUnknownEntry,
};
pub use engine::{
    decode_whole_state_local, decode_whole_unit_local, decode_whole_unit_scoped, AsmEngineSnapshot,
    AsmIncrementalEngine, AsmPagedArenas, AsmRewindCheckpoint, AsmStepError, AsmStepInput,
    AsmStepOutput, WaveExecutionOutput, WaveStepInput, WaveStepResult,
};
pub use paged::{PagedArena, SlotDiffEntry, SlotPagedMap};
pub use types::{
    AdditiveTraceTotals, ArenaDirtyKeys, ArenaKind, AsmSlotChange, AsmStepPlan, DirtyEditManifest,
    InputSource, OrderKey, SlotRecord, StepPlan, SubphaseId, WholeDecodeReason,
};

#[cfg(test)]
mod tests;
