// SPDX-License-Identifier: Apache-2.0
//! Pattern row layouts with their exact scalar families.

use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

use super::branch_items::BranchItems;
use super::scalar::{
    is_shifted_ieee_f32_marker, is_shifted_ieee_f64_marker, shifted_four_bytes, ShiftedBinary64,
};
use super::state_index::StateIndexToken;

const PATTERN_ATOM_SCALE: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PatternNarrow([u8; 4], FiniteReal);

impl Eq for PatternNarrow {}

impl PatternNarrow {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let atom = shifted_four_bytes(bytes)?;
        let [b0, b1, b2, b3] = atom.decoded;
        let widened = [b0, b1, b2, b2, b2, b2, b2, b3];
        // endian-exception: reconstructed-scalar
        let value = FiniteReal::new(f64::from_be_bytes(widened) * PATTERN_ATOM_SCALE)?;
        Some(Self(atom.raw, value))
    }

    pub(crate) fn value(self) -> FiniteReal {
        self.1
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 4] {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PatternWide(ShiftedBinary64, FiniteReal);

impl Eq for PatternWide {}

impl PatternWide {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let atom = ShiftedBinary64::read(bytes)?;
        let value = FiniteReal::new(atom.value().get() * PATTERN_ATOM_SCALE)?;
        Some(Self(atom, value))
    }

    pub(crate) fn value(self) -> FiniteReal {
        self.1
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 8] {
        self.0.as_bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatternAtom {
    Narrow(PatternNarrow),
    Wide(PatternWide),
}

impl PatternAtom {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let &first = bytes.first()?;
        if is_shifted_ieee_f32_marker(first) {
            PatternNarrow::read(bytes.get(..4)?).map(Self::Narrow)
        } else if is_shifted_ieee_f64_marker(first) {
            PatternWide::read(bytes.get(..8)?).map(Self::Wide)
        } else {
            None
        }
    }

    pub(crate) fn value(self) -> FiniteReal {
        match self {
            Self::Narrow(atom) => atom.value(),
            Self::Wide(atom) => atom.value(),
        }
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match self {
            Self::Narrow(atom) => atom.as_bytes(),
            Self::Wide(atom) => atom.as_bytes(),
        }
    }

    pub(crate) fn encoding(self) -> PatternScalarEncoding {
        match self {
            Self::Narrow(_) => PatternScalarEncoding::Binary32,
            Self::Wide(_) => PatternScalarEncoding::Binary64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PatternScalarEncoding {
    ExactOne,
    /// A four-byte atom.
    Binary32,
    /// An eight-byte atom.
    Binary64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatternTerminal {
    ExactOne,
    Narrow(PatternNarrow),
}

impl PatternTerminal {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.first() == Some(&1) {
            Some(Self::ExactOne)
        } else {
            PatternNarrow::read(bytes.get(..4)?).map(Self::Narrow)
        }
    }

    pub(crate) fn value(self) -> FiniteReal {
        match self {
            Self::ExactOne => FiniteReal::ONE,
            Self::Narrow(atom) => atom.value(),
        }
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match self {
            Self::ExactOne => &[1],
            Self::Narrow(atom) => atom.as_bytes(),
        }
    }

    pub(crate) fn encoding(self) -> PatternScalarEncoding {
        match self {
            Self::ExactOne => PatternScalarEncoding::ExactOne,
            Self::Narrow(_) => PatternScalarEncoding::Binary32,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PatternValue<A, O> {
    pub(crate) scalar: A,
    pub(crate) offset: O,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternWideValues<O> {
    pub(crate) first: [PatternValue<PatternWide, O>; 4],
    pub(crate) terminal: PatternValue<PatternTerminal, O>,
}

const INSTANCE_MARK: [u8; 3] = [0x01, 0x01, 0x03];
const INSTANCE_END: [u8; 5] = [0x00, 0x00, 0xff, 0x00, 0x00];

/// The instance that a transform row states at its end: two places and a key,
/// each in the form of an object number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PatternInstance([StateIndexToken; 3], [u32; 3]);

impl PatternInstance {
    /// Reads `01 01 03  place[2]  key  00 00 ff 00 00`, and gives the offset
    /// of the first place.
    pub(super) fn read_row_end(bytes: &[u8], at: &mut usize) -> Option<(Self, usize)> {
        let start = *at + INSTANCE_MARK.len();
        bytes.get(*at..start)?.eq(&INSTANCE_MARK).then_some(())?;
        let instance = Self::read(bytes.get(start..)?)?;
        let end = start + instance.byte_len();
        let next = end + INSTANCE_END.len();
        bytes.get(end..next)?.eq(&INSTANCE_END).then_some(())?;
        *at = next;
        Some((instance, start))
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let first = StateIndexToken::read_at(bytes, 0)?;
        let mut at = first.raw().len();
        let second = StateIndexToken::read_at(bytes, at)?;
        at += second.raw().len();
        let tokens = [first, second, StateIndexToken::read_at(bytes, at)?];
        let [Some(first), Some(second), Some(key)] = tokens.map(StateIndexToken::object_number)
        else {
            return None;
        };
        Some(Self(tokens, [first, second, key]))
    }

    pub(crate) fn from_wire(place: [u32; 2], key: u32, raw: &[u8]) -> Result<Self, &'static str> {
        let instance = Self::read(raw)
            .filter(|instance| instance.byte_len() == raw.len())
            .ok_or("must contain two places and a key")?;
        if instance.place() != place || instance.key() != key {
            return Err("decoded place or key disagrees with its token");
        }
        Ok(instance)
    }

    /// The place in the grid of the pattern, from 0 in each direction.
    pub(crate) fn place(self) -> [u32; 2] {
        let [first, second, _] = self.1;
        [first, second]
    }

    /// The number of the instance less one.
    pub(crate) fn key(self) -> u32 {
        self.1[2]
    }

    pub(crate) fn raw(&self) -> Vec<u8> {
        self.0
            .iter()
            .flat_map(StateIndexToken::raw)
            .copied()
            .collect()
    }

    fn byte_len(&self) -> usize {
        self.0.iter().map(|token| token.raw().len()).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocatedPatternInstance<O> {
    pub(crate) instance: PatternInstance,
    /// The offset of the first place.
    pub(crate) offset: O,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternRow<V, O> {
    pub(crate) values: V,
    pub(crate) end: LocatedPatternInstance<O>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PatternRows<O> {
    Scalar(BranchItems<PatternRow<PatternValue<PatternAtom, O>, O>>),
    Wide(BranchItems<PatternRow<PatternWideValues<O>, O>>),
}

impl<O: Copy> PatternRows<O> {
    pub(crate) fn declared_count(&self) -> u8 {
        match self {
            Self::Scalar(rows) => rows.declared_count(),
            Self::Wide(rows) => rows.declared_count(),
        }
    }

    /// The instance of each row, in the order of the rows.
    pub(crate) fn instances(&self) -> Vec<LocatedPatternInstance<O>> {
        match self {
            Self::Scalar(rows) => rows.as_slice().iter().map(|row| row.end).collect(),
            Self::Wide(rows) => rows.as_slice().iter().map(|row| row.end).collect(),
        }
    }

    pub(crate) fn map<P>(self, mut offset: impl FnMut(O) -> P) -> PatternRows<P> {
        match self {
            Self::Scalar(rows) => PatternRows::Scalar(rows.map_indexed(|_, row| PatternRow {
                values: PatternValue {
                    scalar: row.values.scalar,
                    offset: offset(row.values.offset),
                },
                end: LocatedPatternInstance {
                    instance: row.end.instance,
                    offset: offset(row.end.offset),
                },
            })),
            Self::Wide(rows) => PatternRows::Wide(rows.map_indexed(|_, row| PatternRow {
                values: PatternWideValues {
                    first: row.values.first.map(|value| PatternValue {
                        scalar: value.scalar,
                        offset: offset(value.offset),
                    }),
                    terminal: PatternValue {
                        scalar: row.values.terminal.scalar,
                        offset: offset(row.values.terminal.offset),
                    },
                },
                end: LocatedPatternInstance {
                    instance: row.end.instance,
                    offset: offset(row.end.offset),
                },
            })),
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
