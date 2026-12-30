// SPDX-License-Identifier: Apache-2.0
//! A writer of indexed Design records in the plain reference form of a
//! magic-1234 stream (f3d.md §3.1): eleven-byte indexed headers and
//! eleven-byte same-segment references `01 + u64 + 00 00`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use crate::writer::generate::native_bytes::f64_bytes;
use cadmpeg_f3d_native::bytes::{push_lp_text, push_lp_utf16};
use cadmpeg_f3d_native::records::references::DesignClassTag;

#[derive(Default)]
pub(in crate::writer::generate) struct DesignRecords {
    pub(in crate::writer::generate) bytes: Vec<u8>,
    pub(in crate::writer::generate) primaries: Vec<(u64, usize)>,
    pub(in crate::writer::generate) secondaries: Vec<(u32, usize)>,
}

#[derive(Clone, Copy)]
pub(in crate::writer::generate) enum Bind<'a> {
    Paired(&'a DesignClassTag),
    Ref(u32),
    Cross { target: u32, segment: u32 },
    U32(u32),
    U64(u64),
    F32s(&'a [f32]),
    F64(f64),
    F64s(&'a [f64]),
    Units(&'a str),
    Utf16(&'a str),
    Bytes(&'a [u8]),
}

impl DesignRecords {
    pub(in crate::writer::generate) fn record(
        &mut self,
        class: &DesignClassTag,
        record_index: u32,
    ) -> &mut Self {
        self.primaries
            .push((u64::from(record_index), self.bytes.len()));
        self.indexed_header(class, record_index)
    }

    pub(in crate::writer::generate) fn header(
        &mut self,
        class: &DesignClassTag,
        record_index: u32,
    ) -> &mut Self {
        self.secondaries.push((record_index, self.bytes.len()));
        self.indexed_header(class, record_index)
    }

    fn indexed_header(&mut self, class: &DesignClassTag, record_index: u32) -> &mut Self {
        self.bytes.extend_from_slice(&3u32.to_le_bytes());
        self.bytes.extend_from_slice(class.as_str().as_bytes());
        self.u32(record_index)
    }

    pub(super) fn templated(
        &mut self,
        class: &DesignClassTag,
        record_index: u32,
        template: &[u8],
        unstated: &[(usize, usize)],
        binds: &[(usize, Bind<'_>)],
    ) -> Result<&mut Self, CodecError> {
        let start = self.bytes.len();
        self.primaries.push((u64::from(record_index), start));
        self.bytes.extend_from_slice(template);
        let mut header = DesignRecords::default();
        header.indexed_header(class, record_index);
        self.place(start, 0, &header.bytes, unstated)?;
        let mut bound = vec![(0, header.bytes.len())];
        for (offset, bind) in binds {
            let mut value = DesignRecords::default();
            match bind {
                Bind::Paired(class) => {
                    let at = start.checked_add(*offset).ok_or_else(|| {
                        CodecError::NotImplemented("Design record offset overflow".into())
                    })?;
                    self.secondaries.push((record_index, at));
                    value.indexed_header(class, record_index);
                }
                Bind::Ref(target) => {
                    value.reference(*target);
                }
                Bind::Cross { target, segment } => {
                    value.cross_segment_reference(u64::from(*target), *segment);
                }
                Bind::U32(number) => {
                    value.u32(*number);
                }
                Bind::U64(number) => {
                    value.u64(*number);
                }
                Bind::F32s(numbers) => {
                    for number in *numbers {
                        value.f32(*number);
                    }
                }
                Bind::F64(number) => {
                    value.f64(*number);
                }
                Bind::F64s(numbers) => {
                    value.f64s(numbers.iter().copied());
                }
                Bind::Units(text) => {
                    value.code_units(text);
                }
                Bind::Utf16(text) => {
                    value.lp_utf16(text)?;
                }
                Bind::Bytes(bytes) => {
                    value.raw(bytes);
                }
            }
            self.place(start, *offset, &value.bytes, unstated)?;
            bound.push((*offset, value.bytes.len()));
        }
        bound.sort_unstable();
        if bound != unstated {
            return Err(CodecError::malformed(format_args!(
                "Design record {record_index} binds the slots {bound:?} of a template whose unstated slots are {unstated:?}"
            )));
        }
        Ok(self)
    }

    fn place(
        &mut self,
        start: usize,
        offset: usize,
        value: &[u8],
        unstated: &[(usize, usize)],
    ) -> Result<(), CodecError> {
        if !unstated.contains(&(offset, value.len())) {
            return Err(CodecError::malformed(format_args!(
                "a {}-byte value at offset {offset} fills no unstated template slot",
                value.len()
            )));
        }
        let from = start
            .checked_add(offset)
            .ok_or_else(|| CodecError::NotImplemented("Design record offset overflow".into()))?;
        let to = from
            .checked_add(value.len())
            .ok_or_else(|| CodecError::NotImplemented("Design record offset overflow".into()))?;
        let slot = self.bytes.get_mut(from..to).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "a {}-byte value at offset {offset} exceeds the template buffer",
                value.len()
            ))
        })?;
        slot.copy_from_slice(value);
        Ok(())
    }

    pub(super) fn sorted(self) -> Result<Self, CodecError> {
        let mut starts = self.primaries.clone();
        starts.sort_unstable_by_key(|&(_, offset)| offset);
        let mut frames = starts
            .iter()
            .enumerate()
            .map(|(position, &(index, start))| {
                let next = position.checked_add(1).ok_or_else(|| {
                    CodecError::NotImplemented("Design record count overflow".into())
                })?;
                let end = starts.get(next).map_or(self.bytes.len(), |&(_, next)| next);
                Ok((index, start, end))
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        frames.sort_unstable_by_key(|&(index, _, _)| index);
        if frames.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(CodecError::Malformed(
                "two Design records share one record index".into(),
            ));
        }
        let mut paired = std::collections::HashMap::new();
        for (record, offset) in self.secondaries {
            let n = starts.partition_point(|&(_, start)| start <= offset);
            match n.checked_sub(1).and_then(|prev| starts.get(prev)) {
                Some(&(_, record_start)) if offset < self.bytes.len() => {
                    paired
                        .entry(record_start)
                        .or_insert_with(Vec::new)
                        .push((record, offset));
                }
                _ => {}
            }
        }
        let mut sorted = DesignRecords::default();
        for (index, start, end) in frames {
            let moved = sorted.bytes.len();
            sorted.primaries.push((index, moved));
            for (record, offset) in paired.remove(&start).unwrap_or_default() {
                let relocated = offset
                    .checked_sub(start)
                    .and_then(|rel| rel.checked_add(moved))
                    .ok_or_else(|| {
                        CodecError::NotImplemented("Design record offset overflow".into())
                    })?;
                sorted.secondaries.push((record, relocated));
            }
            sorted.bytes.extend_from_slice(&self.bytes[start..end]);
        }
        Ok(sorted)
    }

    pub(in crate::writer::generate) fn zeros(&mut self, count: usize) -> &mut Self {
        self.bytes.extend(std::iter::repeat_n(0_u8, count));
        self
    }

    pub(in crate::writer::generate) fn byte(&mut self, value: u8) -> &mut Self {
        self.bytes.push(value);
        self
    }

    pub(in crate::writer::generate) fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(bytes);
        self
    }

    pub(in crate::writer::generate) fn u16(&mut self, value: u16) -> &mut Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub(in crate::writer::generate) fn u32(&mut self, value: u32) -> &mut Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub(in crate::writer::generate) fn u64(&mut self, value: u64) -> &mut Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub(in crate::writer::generate) fn f32(&mut self, value: f32) -> &mut Self {
        self.bytes.extend_from_slice(&(value + 0.0).to_le_bytes());
        self
    }

    pub(in crate::writer::generate) fn f64(&mut self, value: f64) -> &mut Self {
        self.bytes.extend_from_slice(&f64_bytes(value));
        self
    }

    pub(in crate::writer::generate) fn f64s(
        &mut self,
        values: impl IntoIterator<Item = f64>,
    ) -> &mut Self {
        for value in values {
            self.f64(value);
        }
        self
    }

    pub(in crate::writer::generate) fn reference(&mut self, record_index: u32) -> &mut Self {
        self.byte(1).u64(u64::from(record_index)).zeros(2)
    }

    pub(super) fn member(&mut self, record_index: u32, member: u32) -> &mut Self {
        self.reference(record_index).u32(member)
    }

    pub(super) fn cross_segment_reference(&mut self, target: u64, segment: u32) -> &mut Self {
        self.byte(1).u64(target).byte(0).byte(1).u32(segment)
    }

    pub(in crate::writer::generate) fn lp_ascii(
        &mut self,
        value: &str,
    ) -> Result<&mut Self, CodecError> {
        push_lp_text(&mut self.bytes, value)?;
        Ok(self)
    }

    pub(in crate::writer::generate) fn lp_utf16(
        &mut self,
        value: &str,
    ) -> Result<&mut Self, CodecError> {
        push_lp_utf16(&mut self.bytes, value)?;
        Ok(self)
    }

    /// Append the code units of a text whose count a template already states.
    pub(super) fn code_units(&mut self, value: &str) -> &mut Self {
        self.bytes
            .extend(value.encode_utf16().flat_map(u16::to_le_bytes));
        self
    }
}
