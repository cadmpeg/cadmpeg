// SPDX-License-Identifier: Apache-2.0
//! Prefix-anchored FSET compact-index lanes, without a target namespace.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::{CountedIndexMembers, LocatedCompactIndex};
use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use crate::layout::fset_parameter_prefix as prefix;
use cadmpeg_core::CodecError;
use std::num::NonZeroU8;

const COUNT_OFFSET: usize = prefix::LEN + 1;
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
        let mut at = source_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(INDEX_START))
            .ok_or("source_offset: FSET prefix overflows")?;
        match &values {
            FsetIndexValues::Empty => {
                source_offset
                    .checked_add(cadmpeg_core::decode::u64_from_index(EMPTY_LANE_LEN))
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
        let Some(source_offset) = entry_offset.checked_add(cadmpeg_core::decode::u64_from_index(
            record.payload_offset(),
        )) else {
            return Ok(None);
        };
        if bytes.get(prefix::LEN..EMPTY_LANE_LEN) == Some(&[0, 0, 3, 0]) {
            return Ok(Self::new(class, source_offset, FsetIndexValues::Empty).ok());
        }
        if bytes.get(prefix::LEN) != Some(&1) {
            return Ok(None);
        }
        let Some(member_count) = bytes
            .get(COUNT_OFFSET)
            .copied()
            .and_then(|count| count.checked_sub(1))
            .filter(|member_count| *member_count >= 1)
        else {
            return Ok(None);
        };
        let mut r = Reader {
            bytes,
            at: INDEX_START,
        };
        let mut members = Vec::with_capacity(usize::from(member_count));
        for _ in 0..member_count {
            let at = r.at;
            let Some(atom) = r.compact() else {
                return Ok(None);
            };
            let Some(offset) = source_offset.checked_add(cadmpeg_core::decode::u64_from_index(at))
            else {
                return Ok(None);
            };
            members.push(LocatedCompactIndex { atom, offset });
        }
        if r.fixed(&SUFFIX).is_none() {
            return Ok(None);
        }
        let members = CountedIndexMembers::new(members)
            .map_err(|_| CodecError::malformed("NX validated FSET count changed"))?;
        Ok(Self::new(class, source_offset, FsetIndexValues::Counted(members)).ok())
    }
}
