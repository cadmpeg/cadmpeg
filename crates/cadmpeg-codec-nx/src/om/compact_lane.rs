// SPDX-License-Identifier: Apache-2.0
//! Compact-index lanes with token positions derived from their framing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{
    CheckedOffset, CompactIndexAtom, CompactIndexTarget, CountedIndexMembers, LocatedCompactIndex,
    PositionedIndex,
};

pub(crate) mod scan;

const COUNTED_PREFIX: u16 = 2;
const COUNTED_TERMINATOR_LEN: u16 = 2;
const ABR_TERMINATOR_LEN: u16 = 7;
const COUNTED_TERMINATOR: [u8; 2] = [0x01, 0x11];
const ABR_TERMINATOR: [u8; 7] = [0x02, 0x11, b'A', b'B', b'R', 0xff, 0x03];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CountedLane<T = (), O = usize> {
    offset: O,
    anchor_offset: O,
    members_offset: O,
    anchor: CompactIndexTarget<T>,
    members: CountedIndexMembers<CompactIndexTarget<T>>,
}

impl<T, O> CountedLane<T, O> {
    pub(crate) fn declared_count(&self) -> u8 {
        self.members.declared_count()
    }
    fn byte_len(&self) -> Option<u16> {
        COUNTED_PREFIX
            .checked_add(u16::from(self.anchor.atom.byte_len()))?
            .checked_add(super::compact::compact_targets_byte_len(
                self.members.as_slice().iter().map(Some),
            )?)?
            .checked_add(COUNTED_TERMINATOR_LEN)
    }
}

impl<T, O: CheckedOffset> CountedLane<T, O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn anchor(&self) -> PositionedIndex<'_, T, O> {
        self.anchor.positioned(self.anchor_offset)
    }
    pub(crate) fn members(&self) -> impl Iterator<Item = PositionedIndex<'_, T, O>> + Clone {
        super::compact::positioned_compact_stream(
            self.members.as_slice(),
            self.members_offset,
            |index| usize::from(index.atom.byte_len()),
            |index, offset| index.positioned(offset),
        )
    }
}

impl<T> CountedLane<T, usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<CountedLane<T, u64>> {
        CountedLane::<T, u64>::new(
            self.anchor,
            self.members,
            super::checked_relocate(base, self.offset)?,
        )
    }
}

impl<O> CountedLane<(), O> {
    pub(crate) fn try_resolve<T>(
        self,
        mut resolve: impl FnMut(CompactIndexAtom) -> Option<T>,
    ) -> Option<CountedLane<T, O>> {
        let anchor = self.anchor.try_resolve(&mut resolve)?;
        let members = self
            .members
            .try_map(|index| index.try_resolve(&mut resolve))?;
        Some(CountedLane {
            offset: self.offset,
            anchor_offset: self.anchor_offset,
            members_offset: self.members_offset,
            anchor,
            members,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AbrLane<T = (), O = usize> {
    offset: O,
    slot_offsets: [O; 16],
    slots: [Option<CompactIndexTarget<T>>; 16],
}

impl<T, O> AbrLane<T, O> {
    fn byte_len(&self) -> Option<u16> {
        1_u16
            .checked_add(super::compact::compact_targets_byte_len(
                self.slots.iter().map(Option::as_ref),
            )?)?
            .checked_add(ABR_TERMINATOR_LEN)
    }
}

impl<T, O: Copy> AbrLane<T, O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn slots(&self) -> [LocatedCompactIndex<O, Option<&CompactIndexTarget<T>>>; 16] {
        std::array::from_fn(|i| LocatedCompactIndex {
            atom: self.slots[i].as_ref(),
            offset: self.slot_offsets[i],
        })
    }
}

impl<T> AbrLane<T, usize> {
    pub(crate) fn into_absolute(self, base: u64) -> Option<AbrLane<T, u64>> {
        AbrLane::<T, u64>::new(self.slots, super::checked_relocate(base, self.offset)?)
    }
}

impl<O> AbrLane<(), O> {
    pub(crate) fn try_resolve<T>(
        self,
        mut resolve: impl FnMut(CompactIndexAtom) -> Result<Option<T>, cadmpeg_core::CodecError>,
    ) -> Result<Option<AbrLane<T, O>>, cadmpeg_core::CodecError> {
        let mut slots = std::array::from_fn(|_| None);
        for (slot, source) in slots.iter_mut().zip(self.slots) {
            *slot = match source {
                Some(index) => Some(CompactIndexTarget {
                    atom: index.atom,
                    target: match resolve(index.atom)? {
                        Some(target) => target,
                        None => return Ok(None),
                    },
                }),
                None => None,
            };
        }
        Ok(Some(AbrLane {
            offset: self.offset,
            slot_offsets: self.slot_offsets,
            slots,
        }))
    }
}

macro_rules! checked_origins {
    ($offset:ty) => {
        impl<T> CountedLane<T, $offset> {
            pub(crate) fn new(
                anchor: CompactIndexTarget<T>,
                members: CountedIndexMembers<CompactIndexTarget<T>>,
                offset: $offset,
            ) -> Option<Self> {
                let anchor_offset = offset.checked_add(<$offset>::from(COUNTED_PREFIX))?;
                let members_offset =
                    anchor_offset.checked_add(<$offset>::from(anchor.atom.byte_len()))?;
                let lane = Self {
                    offset,
                    anchor_offset,
                    members_offset,
                    anchor,
                    members,
                };
                offset.checked_add(<$offset>::from(lane.byte_len()?))?;
                Some(lane)
            }
        }
        impl<T> AbrLane<T, $offset> {
            pub(crate) fn new(
                slots: [Option<CompactIndexTarget<T>>; 16],
                offset: $offset,
            ) -> Option<Self> {
                let cursor = offset.checked_add(1)?;
                let slot_offsets: [$offset; 16] = super::compact::positioned_compact_stream(
                    &slots,
                    cursor,
                    |slot| {
                        slot.as_ref()
                            .map_or(1, |index| usize::from(index.atom.byte_len()))
                    },
                    |_, current| current,
                )
                .collect::<Vec<_>>()
                .try_into()
                .ok()?;
                let lane = Self {
                    offset,
                    slot_offsets,
                    slots,
                };
                offset.checked_add(<$offset>::from(lane.byte_len()?))?;
                Some(lane)
            }
        }
    };
}
checked_origins!(usize);
checked_origins!(u64);
