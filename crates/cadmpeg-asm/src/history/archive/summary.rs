// SPDX-License-Identifier: Apache-2.0
//! Tag-preserving structural summaries of archived records.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use super::ids::SlotId;
use crate::sab::Token;

/// Exact SAB wire integer tag. `Token::Long` stays distinct from the other
/// integer tags because vertex, coedge, body-key, and face-key fields accept
/// only it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntegerTag {
    /// `0x02` unsigned 8-bit.
    Char,
    /// `0x03` signed 16-bit.
    Short,
    /// `0x04` integer of the stream's reference width.
    Long,
    /// `0x15` enumeration.
    Enum,
    /// `0x17` 64-bit attribute integer.
    Int64,
}

/// Exact `Token::Ref` classification: a resolved entity slot, or the exact
/// negative value (`-1` and `-2` stay distinct).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChunkRef {
    /// A non-negative reference, resolved from revision to entity slot.
    Resolved(SlotId),
    /// A negative reference, kept verbatim.
    Negative(i64),
}

impl ChunkRef {
    /// The resolved entity slot when this reference is non-negative.
    #[must_use]
    pub const fn as_slot(self) -> Option<SlotId> {
        match self {
            Self::Resolved(slot) => Some(slot),
            Self::Negative(_) => None,
        }
    }
}

/// Exact summary of one payload value chunk (`Record::chunk`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkSummary {
    /// A reference.
    Ref(ChunkRef),
    /// An integer with its wire tag.
    Integer {
        /// Wire tag of the integer.
        tag: IntegerTag,
        /// Value of the integer.
        value: i64,
    },
    /// Any other value chunk.
    Other,
}

impl ChunkSummary {
    /// True for every integer tag (`Char | Short | Long | Enum | Int64`).
    #[must_use]
    pub const fn is_integer(self) -> bool {
        matches!(self, Self::Integer { .. })
    }

    /// The value of a `Token::Long` chunk; `None` for every other tag.
    #[must_use]
    pub const fn as_long(self) -> Option<i64> {
        match self {
            Self::Integer {
                tag: IntegerTag::Long,
                value,
            } => Some(value),
            _ => None,
        }
    }

    /// The resolved slot of a non-negative reference chunk.
    #[must_use]
    pub const fn as_slot(self) -> Option<SlotId> {
        match self {
            Self::Ref(ChunkRef::Resolved(slot)) => Some(slot),
            _ => None,
        }
    }

    /// Whether the chunk is a reference of any value.
    #[must_use]
    pub const fn is_ref(self) -> bool {
        matches!(self, Self::Ref(_))
    }

    /// The summary of `token` before revision resolution: a non-negative
    /// reference carries its raw revision identifier until the archive
    /// resolves it.
    pub(super) fn of_raw(token: &Token) -> Self {
        match *token {
            Token::Ref(value) => match SlotId::new(value) {
                Some(raw) => Self::Ref(ChunkRef::Resolved(raw)),
                None => Self::Ref(ChunkRef::Negative(value)),
            },
            Token::Char(value) => Self::Integer {
                tag: IntegerTag::Char,
                value: i64::from(value),
            },
            Token::Short(value) => Self::Integer {
                tag: IntegerTag::Short,
                value: i64::from(value),
            },
            Token::Long(value) => Self::Integer {
                tag: IntegerTag::Long,
                value,
            },
            Token::Enum(value) => Self::Integer {
                tag: IntegerTag::Enum,
                value,
            },
            Token::Int64(value) => Self::Integer {
                tag: IntegerTag::Int64,
                value,
            },
            _ => Self::Other,
        }
    }
}

/// One summarized reference or integer chunk and its chunk index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SparseChunk {
    /// Index of the chunk in `Record::chunk` order.
    pub chunk_index: u32,
    /// The chunk.
    pub value: ChunkSummary,
}

/// A structural query the archive summary does not answer exactly; the
/// caller materializes the record instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeedsMaterialization;

impl std::fmt::Display for NeedsMaterialization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the archive summary does not hold this structural query")
    }
}

impl std::error::Error for NeedsMaterialization {}

/// Interned record name of one archived revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecordKindTag(pub(super) u32);

/// Subtype scopes of one record in the grammar of the history binder: token
/// positions of named definitions, and the target of each `{ref N}` or
/// `{N ...}` reference, `None` where it is malformed or negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BinderSubtypeMeta<'a> {
    /// Raw token positions of the subtype definitions.
    pub definitions: &'a [u32],
    /// Targets of the subtype references, in token order.
    pub references: &'a [Option<u64>],
}
