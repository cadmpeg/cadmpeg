// SPDX-License-Identifier: Apache-2.0
//! Fixed word-reference groups inside a byte-framed FSET graph.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::operation_record::OperationPayload;
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FsetReferences<B> {
    offset: u64,
    selector: String,
    first: [(u16, B); 2],
    second: [(u16, B); 3],
    first_offsets: [u64; 2],
    second_offsets: [u64; 3],
}

impl<B> FsetReferences<B> {
    pub(crate) fn new(
        offset: u64,
        selector: String,
        first: [(u16, B); 2],
        second: [(u16, B); 3],
    ) -> Result<Self, &'static str> {
        if !(1..=247).contains(&selector.len())
            || !selector
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b'>')
        {
            return Err("selector: requires 1 through 247 graphic ASCII bytes excluding >");
        }
        let selector_len = cadmpeg_core::decode::u64_from_index(selector.len());
        let frame_len = selector_len
            .checked_add(22)
            .ok_or("source_offset: FSET frame overflows")?;
        offset
            .checked_add(frame_len)
            .ok_or("source_offset: FSET frame overflows")?;
        let first_start = offset
            .checked_add(3)
            .and_then(|at| at.checked_add(selector_len))
            .ok_or("source_offset: FSET frame overflows")?;
        let first_offsets = [
            first_start,
            first_start
                .checked_add(3)
                .ok_or("source_offset: FSET frame overflows")?,
        ];
        let second_start = offset
            .checked_add(10)
            .and_then(|at| at.checked_add(selector_len))
            .ok_or("source_offset: FSET frame overflows")?;
        let second_offsets = [
            second_start,
            second_start
                .checked_add(3)
                .ok_or("source_offset: FSET frame overflows")?,
            second_start
                .checked_add(6)
                .ok_or("source_offset: FSET frame overflows")?,
        ];
        Ok(Self {
            offset,
            selector,
            first,
            second,
            first_offsets,
            second_offsets,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }
    pub(crate) fn selector(&self) -> &str {
        &self.selector
    }
    pub(crate) fn first(&self) -> &[(u16, B); 2] {
        &self.first
    }
    pub(crate) fn second(&self) -> &[(u16, B); 3] {
        &self.second
    }
    pub(crate) fn first_offsets(&self) -> [u64; 2] {
        self.first_offsets
    }
    pub(crate) fn second_offsets(&self) -> [u64; 3] {
        self.second_offsets
    }
}

pub(crate) fn word_reference_bytes(index: u16) -> [u8; 3] {
    let [high, low] = index.to_be_bytes();
    [0x90, high, low]
}

impl FsetReferences<()> {
    pub(crate) fn read(record: OperationPayload<'_>) -> Option<Self> {
        if record.name() != "FSET" {
            return None;
        }
        let bytes = record.payload();
        let read_word = |at: &mut usize| {
            if bytes.get(*at) != Some(&0x90) {
                return None;
            }
            let index = View::u16_be_at(bytes, at.checked_add(1)?)?;
            *at = at.checked_add(3)?;
            Some((index, ()))
        };
        let decode = |start: usize| {
            if bytes.get(start) != Some(&1) {
                return None;
            }
            let len = usize::from(*bytes.get(start.checked_add(1)?)?);
            if len < 9 {
                return None;
            }
            let body_start = start.checked_add(2)?;
            let body_end = body_start.checked_add(len)?;
            if bytes.get(body_start) != Some(&b'<')
                || bytes.get(body_end.checked_sub(1)?) != Some(&b'>')
            {
                return None;
            }
            let selector_end = body_end.checked_sub(7)?;
            let selector =
                std::str::from_utf8(bytes.get(body_start.checked_add(1)?..selector_end)?).ok()?;
            let mut at = selector_end;
            let first = [read_word(&mut at)?, read_word(&mut at)?];
            at = at.checked_add(1)?;
            let second = [
                read_word(&mut at)?,
                read_word(&mut at)?,
                read_word(&mut at)?,
            ];
            if bytes.get(at..at.checked_add(3)?) != Some(&[0, 3, 0]) {
                return None;
            }
            Self::new(
                cadmpeg_core::decode::u64_from_index(record.payload_offset().checked_add(start)?),
                selector.to_string(),
                first,
                second,
            )
            .ok()
        };
        super::unique_candidate(
            bytes
                .len()
                .checked_sub(1)
                .into_iter()
                .flat_map(|last| 0..last)
                .filter_map(decode),
        )
    }

    pub(crate) fn resolve<B>(
        self,
        file_base: u64,
        mut target: impl FnMut(u16) -> B,
    ) -> Option<FsetReferences<B>> {
        let offset = self.offset.checked_add(file_base)?;
        let first = self.first.map(|(index, ())| (index, target(index)));
        let second = self.second.map(|(index, ())| (index, target(index)));
        FsetReferences::new(offset, self.selector, first, second).ok()
    }
}
