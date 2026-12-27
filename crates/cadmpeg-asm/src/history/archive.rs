// SPDX-License-Identifier: Apache-2.0
//! Single-parse byte-backed history archive.
//!
//! [`RawSabArchive::build`] frames one ASM history stream once and indexes
//! every revision without keeping its tokens. Opaque archive-scoped handles
//! tie every record access to the archive that minted it:
//!
//! - [`ArchiveKey`] names a stream; [`RevisionId`] is a revision ordinal no
//!   caller can construct; [`SlotId`] is a validated entity slot.
//! - [`RawSabArchive::validate_batch`] mints [`ArchiveRevisions`];
//!   [`ArchiveLease::bind`] binds a batch to the leased bytes as
//!   [`BoundRevisions`], which materializes by batch position only.
//! - [`ArchiveLease::materialize`] reserves a record's decoded token and
//!   owned-string bytes in a [`MemoryLedger`] before it allocates them, and
//!   yields a read-only [`ArchivedRecord`] carrying an [`ArchiveRecordId`].
//! - [`ByteSubtypeTable`] indexes the subtype definitions of one state's
//!   record table by byte extent, and [`ReferenceReach`] measures subtype
//!   reference depth over it within an edge budget.

mod ids;
mod lease;
mod ledger;
mod raw;
mod subtypes;
mod summary;
mod symbolic;

pub use ids::{
    ArchiveKey, ArchiveRecordId, ArchiveRecordKey, ArchiveRevisions, RevisionId, SlotId,
};
pub use lease::{
    ArchiveLease, ArchivedRecord, BoundRevisions, MaterializeError, MaterializedBatch, TokenCursor,
    MAX_MATERIALIZED_RECORD_BYTES,
};
pub use ledger::{ExecutionAuthority, MemoryLedger, MemoryReservation};
pub use raw::{ArchiveOutcome, RawSabArchive, RevisionMeta, MAX_RECORD_DESCRIPTOR_BYTES};
pub use subtypes::{
    BoundedSubtypeLeaseCache, ByteSubtypeDef, ByteSubtypeTable, EnclosingScopeNode, ReferenceReach,
    StoragePreference, SubtypeCheckpoint, SubtypeIndexOptions, SubtypeIndexStorage, SubtypeTokens,
};
pub use summary::{
    AttributeBase, BinderSubtypeMeta, ChunkRef, ChunkSummary, IntegerTag, NeedsMaterialization,
    RecordKindTag, SparseChunk,
};
pub use symbolic::{symbolic_binding_census, BindingCensus, SymbolicVersions};

#[cfg(test)]
mod tests;
