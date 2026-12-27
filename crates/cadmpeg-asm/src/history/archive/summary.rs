// SPDX-License-Identifier: Apache-2.0
//! Tag-preserving structural summaries of archived records.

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

/// Layout of an attribute record's entity base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttributeBase {
    /// `reserved, marker, next, previous, owner`.
    Current,
    /// `reserved, next, previous, owner`.
    Legacy,
    /// `next` first, without owner.
    Compact,
}

impl AttributeBase {
    /// Chunk index of the next attribute of the chain.
    #[must_use]
    pub const fn next_chunk(self) -> usize {
        match self {
            Self::Current => 2,
            Self::Legacy => 1,
            Self::Compact => 0,
        }
    }

    /// Chunk index of the owner, where the layout has one.
    #[must_use]
    pub const fn owner_chunk(self) -> Option<usize> {
        match self {
            Self::Current => Some(4),
            Self::Legacy => Some(3),
            Self::Compact => None,
        }
    }

    /// Classify the first five chunk kinds of an attribute exactly as
    /// `brep::attributes` does: references at `0, 2, 3, 4` with an integer
    /// at `1`, else references at `0..4`, else a reference at `0`.
    pub(super) fn classify(head: [ChunkClass; 5]) -> Option<Self> {
        use ChunkClass::{Integer, Ref};
        match head {
            [Ref, Integer, Ref, Ref, Ref] => Some(Self::Current),
            [Ref, Ref, Ref, Ref, _] => Some(Self::Legacy),
            [Ref, ..] => Some(Self::Compact),
            _ => None,
        }
    }

    pub(super) const fn to_bits(layout: Option<Self>) -> u8 {
        match layout {
            None => 0,
            Some(Self::Current) => 1,
            Some(Self::Legacy) => 2,
            Some(Self::Compact) => 3,
        }
    }

    pub(super) const fn from_bits(bits: u8) -> Option<Self> {
        match bits {
            1 => Some(Self::Current),
            2 => Some(Self::Legacy),
            3 => Some(Self::Compact),
            _ => None,
        }
    }
}

/// Kind of one leading chunk, for attribute layout classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChunkClass {
    Absent,
    Ref,
    Integer,
    Other,
}

impl ChunkClass {
    pub(super) fn of(token: &Token) -> Self {
        match token {
            Token::Ref(_) => Self::Ref,
            Token::Char(_)
            | Token::Short(_)
            | Token::Long(_)
            | Token::Enum(_)
            | Token::Int64(_) => Self::Integer,
            _ => Self::Other,
        }
    }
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
