// SPDX-License-Identifier: Apache-2.0
//! Checked common-frame prefixes, repeated-ordinal suffixes and source positions.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::CompactIndexAtom;
use super::reference_index::CanonicalFeatureReferenceToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommonFramePrefix([CompactIndexAtom; 3]);

impl CommonFramePrefix {
    pub(crate) fn from_wire(
        indices: [u32; 3],
        raw: &[impl AsRef<[u8]>; 3],
        marker: [u8; 3],
    ) -> Result<Self, &'static str> {
        let [a, b, c] = [0, 1, 2].map(|slot| {
            CompactIndexAtom::from_wire(indices[slot], raw[slot].as_ref())
                .map_err(|_| "indices/raw_indices: invalid compact token")
        });
        let prefix = Self([a?, b?, c?]);
        let widths = prefix.0.map(|token| token.raw().len());
        if !matches!(widths, [1, 1, 1] | [1, 2, 2]) || prefix.marker() != marker {
            return Err("indices/raw_indices/marker: inconsistent common-frame prefix");
        }
        Ok(prefix)
    }

    pub(super) fn read(bytes: &[u8], marker: [u8; 3]) -> Option<Self> {
        let (widths, marker_at, third_at) = match marker {
            [1, 3, 2] => ([1, 2, 2], 5_usize, 3_usize),
            [1, 1, 1] => ([1, 1, 1], 3_usize, 2_usize),
            _ => return None,
        };
        (bytes.get(marker_at..marker_at.checked_add(3)?) == Some(&marker)).then_some(())?;
        let first = CompactIndexAtom::read(bytes)?;
        let second = CompactIndexAtom::read(bytes.get(widths[0]..)?)?;
        let third = CompactIndexAtom::read(bytes.get(third_at..)?)?;
        let tokens = [first, second, third];
        (tokens.map(|token| token.raw().len()) == widths).then_some(Self(tokens))
    }

    pub(crate) fn indices(self) -> [u32; 3] {
        self.0.map(CompactIndexAtom::value)
    }
    #[cfg(test)]
    pub(crate) fn raw_indices(self) -> [Vec<u8>; 3] {
        self.0.map(|token| token.raw().to_vec())
    }
    pub(crate) fn raw_indices_ref(&self) -> [&[u8]; 3] {
        self.0.each_ref().map(super::compact::CompactIndexAtom::raw)
    }
    pub(crate) fn marker(self) -> [u8; 3] {
        if self.0[1].raw().len() == 1 {
            [1, 1, 1]
        } else {
            [1, 3, 2]
        }
    }
    pub(super) fn byte_len(self) -> usize {
        if self.0[1].raw().len() == 1 {
            6
        } else {
            8
        }
    }
    fn index_offsets(self) -> [usize; 3] {
        if self.0[1].raw().len() == 1 {
            [0, 1, 2]
        } else {
            [0, 1, 3]
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommonFrameSuffix<T = ()> {
    local_ordinal: CanonicalFeatureReferenceToken,
    object: Option<(CanonicalFeatureReferenceToken, T)>,
}

impl CommonFrameSuffix {
    pub(crate) fn from_wire(
        local_ordinal: u32,
        raw_local_ordinal: &[u8],
        object_index: Option<u32>,
        raw_object_index: &[u8],
    ) -> Result<Self, &'static str> {
        let local_ordinal =
            CanonicalFeatureReferenceToken::from_wire(local_ordinal, raw_local_ordinal)
                .map_err(|_| "local_ordinal/raw_local_ordinal: invalid canonical token")?;
        let object = match object_index {
            None if raw_object_index == [0xff] => None,
            None => return Err("object_index/raw_object_index: null requires ff"),
            Some(value) => Some(
                CanonicalFeatureReferenceToken::from_wire(value, raw_object_index)
                    .map_err(|_| "object_index/raw_object_index: invalid canonical token")?,
            ),
        };
        Ok(Self {
            local_ordinal,
            object: object.map(|token| (token, ())),
        })
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let local_ordinal = CanonicalFeatureReferenceToken::read(bytes)?;
        let width = local_ordinal.raw().len();
        let double_width = width.checked_mul(2)?;
        (bytes.get(width..double_width) == Some(local_ordinal.raw())).then_some(())?;
        let object_bytes = bytes.get(double_width..)?;
        let object = if *object_bytes.first()? == 0xff {
            None
        } else {
            Some(CanonicalFeatureReferenceToken::read(object_bytes)?)
        };
        let suffix = Self {
            local_ordinal,
            object: object.map(|token| (token, ())),
        };
        (bytes.get(suffix.byte_len().checked_sub(1)?) == Some(&0)).then_some(suffix)
    }

    pub(crate) fn with_target<T>(
        self,
        target: Option<T>,
    ) -> Result<CommonFrameSuffix<Option<T>>, &'static str> {
        if self.object.is_none() && target.is_some() {
            return Err("data_block requires a non-null object_index");
        }
        Ok(self.map_target(|_, ()| target))
    }
}

impl<T> CommonFrameSuffix<T> {
    pub(crate) fn map_target<U>(self, map: impl FnOnce(u32, T) -> U) -> CommonFrameSuffix<U> {
        CommonFrameSuffix {
            local_ordinal: self.local_ordinal,
            object: self
                .object
                .map(|(token, target)| (token, map(token.value(), target))),
        }
    }
    pub(crate) fn target(&self) -> Option<&T> {
        self.object.as_ref().map(|(_, target)| target)
    }
    pub(crate) fn local_ordinal(&self) -> u32 {
        self.local_ordinal.value()
    }
    /// The number of the save that the local ordinal states.
    pub(crate) fn save(&self) -> Option<u32> {
        self.local_ordinal.number()
    }
    pub(crate) fn raw_local_ordinal(&self) -> &[u8] {
        self.local_ordinal.raw()
    }
    pub(crate) fn object_index(&self) -> Option<u32> {
        self.object.as_ref().map(|(token, _)| token.value())
    }
    pub(crate) fn raw_object_index(&self) -> &[u8] {
        self.object
            .as_ref()
            .map_or(&[0xff], |(token, _)| token.raw())
    }
    fn object_offset(&self) -> usize {
        match self.local_ordinal.raw().len() {
            1 => 2,
            2 => 4,
            _ => 6,
        }
    }
    pub(super) fn byte_len(&self) -> usize {
        let object_len = match self.raw_object_index().len() {
            1 => 1,
            2 => 2,
            _ => 3,
        };
        match (self.object_offset(), object_len) {
            (2, 1) => 4,
            (2, 2) => 5,
            (2, _) => 6,
            (4, 1) => 6,
            (4, 2) => 7,
            (4, _) => 8,
            (_, 1) => 8,
            (_, 2) => 9,
            (_, _) => 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommonFrame<O, T = ()> {
    prefix: CommonFramePrefix,
    state: [u8; 8],
    suffix: CommonFrameSuffix<T>,
    offset: O,
    index_offsets: [O; 3],
    state_offset: O,
    local_ordinal_offset: O,
    object_index_offset: O,
    end_offset: O,
}

impl<O, T> CommonFrame<O, T> {
    pub(crate) fn prefix(&self) -> CommonFramePrefix {
        self.prefix
    }
    pub(crate) fn state(&self) -> [u8; 8] {
        self.state
    }
    pub(crate) fn suffix(&self) -> &CommonFrameSuffix<T> {
        &self.suffix
    }
    pub(crate) fn byte_len(&self) -> usize {
        let prefix_len = self.prefix.byte_len();
        let suffix_len = self.suffix.byte_len();
        match prefix_len {
            6 => match suffix_len {
                4 => 18,
                5 => 19,
                6 => 20,
                7 => 21,
                8 => 22,
                9 => 23,
                _ => 24,
            },
            _ => match suffix_len {
                4 => 20,
                5 => 21,
                6 => 22,
                7 => 23,
                8 => 24,
                9 => 25,
                _ => 26,
            },
        }
    }
    pub(crate) fn legacy_inactive_modules(&self) -> Option<bool> {
        boolean(self.state[3])
    }
    pub(crate) fn modifies_parasolid_data(&self) -> Option<bool> {
        boolean(self.state[4])
    }
    pub(crate) fn split_tracking_data(&self) -> [u8; 2] {
        [self.state[5], self.state[6]]
    }
    pub(crate) fn group_count(&self) -> u8 {
        self.state[7]
    }
}

fn boolean(value: u8) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TerminalFrame<O, T = ()> {
    suffix: CommonFrameSuffix<T>,
    offset: O,
    object_index_offset: O,
    end_offset: O,
}

impl<O, T> TerminalFrame<O, T> {
    pub(crate) fn suffix(&self) -> &CommonFrameSuffix<T> {
        &self.suffix
    }
}

macro_rules! frame_positions {
    ($offset:ty, $widen:path) => {
        impl<T> CommonFrame<$offset, T> {
            pub(crate) fn new(
                prefix: CommonFramePrefix,
                state: [u8; 8],
                suffix: CommonFrameSuffix<T>,
                offset: $offset,
            ) -> Option<Self> {
                let rel_index = prefix.index_offsets();
                let index_offsets = [
                    offset.checked_add($widen(rel_index[0]))?,
                    offset.checked_add($widen(rel_index[1]))?,
                    offset.checked_add($widen(rel_index[2]))?,
                ];
                let state_offset = offset.checked_add($widen(prefix.byte_len()))?;
                let local_ordinal_offset = state_offset.checked_add(8)?;
                let object_index_offset =
                    local_ordinal_offset.checked_add($widen(suffix.object_offset()))?;
                let end_offset = local_ordinal_offset.checked_add($widen(suffix.byte_len()))?;
                Some(Self {
                    prefix,
                    state,
                    suffix,
                    offset,
                    index_offsets,
                    state_offset,
                    local_ordinal_offset,
                    object_index_offset,
                    end_offset,
                })
            }
            pub(crate) fn offset(&self) -> $offset {
                self.offset
            }
            pub(crate) fn local_ordinal_offset(&self) -> $offset {
                self.local_ordinal_offset
            }
        }
        impl<T> TerminalFrame<$offset, T> {
            pub(crate) fn new(suffix: CommonFrameSuffix<T>, offset: $offset) -> Option<Self> {
                let object_index_offset = offset.checked_add($widen(suffix.object_offset()))?;
                let end_offset = offset.checked_add($widen(suffix.byte_len()))?;
                Some(Self {
                    suffix,
                    offset,
                    object_index_offset,
                    end_offset,
                })
            }
            pub(crate) fn offset(&self) -> $offset {
                self.offset
            }
        }
    };
}
frame_positions!(usize, std::convert::identity);
frame_positions!(u64, cadmpeg_core::decode::u64_from_index);

impl<T> CommonFrame<usize, T> {
    pub(super) fn end_offset(&self) -> usize {
        self.end_offset
    }
}

impl<T> CommonFrame<u64, T> {
    pub(crate) fn index_offsets(&self) -> [u64; 3] {
        self.index_offsets
    }
    pub(crate) fn state_offset(&self) -> u64 {
        self.state_offset
    }
    pub(crate) fn object_index_offset(&self) -> u64 {
        self.object_index_offset
    }
}

impl<T> TerminalFrame<usize, T> {
    pub(super) fn end_offset(&self) -> usize {
        self.end_offset
    }
}

impl<T> TerminalFrame<u64, T> {
    pub(crate) fn object_index_offset(&self) -> u64 {
        self.object_index_offset
    }
}
