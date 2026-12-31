// SPDX-License-Identifier: Apache-2.0
//! Bounded ownership and decompression limits for untrusted decode input.
//!
//! [`DecodeArena`] owns stable buffers, [`DecodeContext`] owns session state,
//! and [`View`] provides bounded navigation within one address space.

mod arena;
mod budget;
pub mod collect;
mod companion;
mod context;
mod deflate;
mod demand;
mod depth;
mod fork;
mod input;
mod part;
mod policy;
mod probe;
pub(crate) mod scan_budget;
mod scope;
mod scratch;
mod spool;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
mod transaction;
pub mod tree;
mod unique;
mod utf16;
mod view;
mod whole_input;
pub mod zstd;

#[cfg(test)]
mod tests;

pub use crate::error::resource::{
    LimitScope, ResourceDimension, ResourceFailure, ResourceLimit, SourceLocation,
};
pub use crate::space::{ByteRange, SpaceId};
pub use arena::DecodeArena;
pub use budget::{
    work_units, AtomicWorkPool, BudgetExhausted, DepthGuard, WorkBudget, WorkBudgetRecursionGuard,
};
pub use companion::{Companion, CompanionError, CompanionLoad, Companions};
pub use context::{DecodeContext, ExpandSpec, ExpandWriter};
pub use demand::{DecodeDemand, NativeDemand, Omissions, Omitted, Product};
pub use depth::DecodeDepth;
pub use fork::{wave_ranges, ForkOptions, Forked};
pub use policy::{DecodePolicy, InspectOptions, ResourceLimits};
pub use probe::{ParseError, ParseErrorKind};
pub use scope::{ArenaClass, ArenaClasses, ContentScope, ScopeDependency};
pub use scratch::ScratchContext;
pub use spool::{MemorySpool, Spool, SpoolStorage, StoredBytes};
pub use transaction::{DecodeCheckpoint, DecodeSpaceRebinding, DecodeTrace, Rollback};
pub use unique::{
    exactly_one, extend_unique, insert_unique, insert_unique_with, repeated_keys,
    unique_btree_index, unique_entries, unique_index, unique_keys, UniqueTable,
};
pub use utf16::{
    utf16le, utf16le_checked, utf16le_counted, utf16le_lossy, utf16le_lossy_text, utf16le_text,
    utf16le_units,
};
pub use view::{
    bounded_count, bounded_len, id_from_index, index_from_u32, index_from_u64, u64_from_index,
    BoundedCount, View,
};
pub use whole_input::WholeInput;
