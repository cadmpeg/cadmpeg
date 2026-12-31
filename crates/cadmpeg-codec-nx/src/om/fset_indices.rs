// SPDX-License-Identifier: Apache-2.0
//! Prefix-anchored FSET compact-index lanes, without a target namespace.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{CompactIndexAtom, CountedIndexMembers, LocatedCompactIndex};
use super::operation_record::OperationPayload;
use crate::layout::fset_parameter_prefix as prefix;
use cadmpeg_core::CodecError;
use std::num::NonZeroU8;

const INDEX_START: usize = prefix::LEN + 2;
const EMPTY_LANE_LEN: usize = prefix::LEN + 4;
const SUFFIX: [u8; 3] = [0, 3, 0];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FsetIndexValues {
    Empty,
    Counted(CountedIndexMembers<LocatedCompactIndex<u64>, 1>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FsetIndexLane {
    parameter_class_index: NonZeroU8,
    source_offset: u64,
    values: FsetIndexValues,
}

impl FsetIndexLane {
    pub(crate) fn new(
        parameter_class_index: u8,
        source_offset: u64,
        values: FsetIndexValues,
    ) -> Result<Self, &'static str> {
        let parameter_class_index = NonZeroU8::new(parameter_class_index)
            .ok_or("parameter_class_index: requires a nonzero one-based index")?;
        let mut at = crate::om::checked_relocate(source_offset, INDEX_START)
            .ok_or("source_offset: FSET prefix overflows")?;
        match &values {
            FsetIndexValues::Empty => {
                crate::om::checked_relocate(source_offset, EMPTY_LANE_LEN)
                    .ok_or("source_offset: empty FSET lane overflows")?;
            }
            FsetIndexValues::Counted(members) => {
                for member in members.as_slice() {
                    if member.offset != at {
                        return Err("members.source_offset: requires serialized index order");
                    }
                    at = at
                        .checked_add(u64::from(member.atom.byte_len()))
                        .ok_or("members.source_offset: FSET index overflows")?;
                }
                at.checked_add(3)
                    .ok_or("source_offset: FSET suffix overflows")?;
            }
        }
        Ok(Self {
            parameter_class_index,
            source_offset,
            values,
        })
    }

    pub(crate) fn parameter_class_index(&self) -> u8 {
        self.parameter_class_index.get()
    }

    pub(crate) fn source_offset(&self) -> u64 {
        self.source_offset
    }

    pub(crate) fn values(&self) -> &FsetIndexValues {
        &self.values
    }

    pub(crate) fn read(
        record: OperationPayload<'_>,
        entry_offset: u64,
    ) -> Result<Option<Self>, CodecError> {
        if record.name() != "FSET" {
            return Ok(None);
        }
        let bytes = record.payload();
        let Some(class) = bytes
            .get(prefix::CLASS_INDEX)
            .copied()
            .filter(|value| *value != 0)
        else {
            return Ok(None);
        };
        if bytes.get(prefix::FIXED_PREFIX..prefix::ZEROS) != Some(&prefix::FIXED_PREFIX_VALUE)
            || bytes.get(prefix::ZEROS..prefix::LEN) != Some(&prefix::ZEROS_VALUE)
        {
            return Ok(None);
        }
        let Some(source_offset) = super::checked_relocate(entry_offset, record.payload_offset())
        else {
            return Ok(None);
        };
        if bytes.get(prefix::LEN..EMPTY_LANE_LEN) == Some(&[0, 0, 3, 0]) {
            return Ok(Self::new(class, source_offset, FsetIndexValues::Empty).ok());
        }
        let Some((members, end)) =
            CountedIndexMembers::read_prefixed(bytes, prefix::LEN, CompactIndexAtom::read_sized)
        else {
            return Ok(None);
        };
        if bytes
            .get(end..)
            .is_none_or(|rest| !rest.starts_with(&SUFFIX))
        {
            return Ok(None);
        }
        let mut at = INDEX_START;
        let Some(members) = members.try_map(|atom| {
            let offset = super::checked_relocate(source_offset, at)?;
            at = at.checked_add(atom.raw().len())?;
            Some(LocatedCompactIndex { atom, offset })
        }) else {
            return Ok(None);
        };
        Ok(Self::new(class, source_offset, FsetIndexValues::Counted(members)).ok())
    }
}
