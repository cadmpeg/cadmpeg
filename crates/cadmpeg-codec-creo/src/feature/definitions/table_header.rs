// SPDX-License-Identifier: Apache-2.0
//! Headers of the section tables that carry no name.

use crate::psb;
use crate::uniqueness::exactly_one;
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, Copy)]
pub(super) struct TableHeader<'a> {
    pub(super) offset: usize,
    pub(super) declared_count: u32,
    pub(super) class: u32,
    pub(super) class_bytes: &'a [u8],
    pub(super) rows_start: usize,
}

impl<'a> TableHeader<'a> {
    pub(super) fn at(payload: &'a [u8], offset: usize) -> Option<Self> {
        let mut view = View::over_retained(payload);
        view.seek(offset)?;
        let header = psb::raw_array_header(&mut view, psb::complete_compact, psb::reference)?;
        psb::expect(&mut view, &[0xe2])?;
        Some(Self {
            offset,
            declared_count: header.count,
            class: header.class,
            class_bytes: header.class_bytes,
            rows_start: view.position(),
        })
    }

    pub(super) fn all(
        payload: &'a [u8],
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = Self> + 'a {
        (start..end).filter_map(|offset| Self::at(payload, offset))
    }

    pub(super) fn sole(payload: &'a [u8], start: usize, end: usize, class: u32) -> Option<Self> {
        exactly_one(Self::all(payload, start, end).filter(|header| header.class == class))
    }

    pub(super) fn row_class(self, payload: &'a [u8], end: usize) -> Option<(&'a [u8], usize)> {
        let (_, after) = psb::entity_ref(payload, self.rows_start)?;
        (after <= end).then_some((payload.get(self.rows_start..after)?, after))
    }

    pub(super) fn sole_positional(
        payload: &'a [u8],
        start: usize,
        end: usize,
        class: u32,
    ) -> Option<(Self, usize)> {
        let header = Self::sole(payload, start, end, class)?;
        let (_, rows_start) = header.row_class(payload, end)?;
        Some((header, rows_start))
    }

    pub(super) fn skip_named_wrapper(payload: &[u8], cursor: usize) -> Option<usize> {
        if payload
            .get(cursor)
            .is_some_and(|byte| matches!(byte, 0xf1 | 0xf3))
        {
            cursor.checked_add(1)
        } else if matches!(
            payload.get(cursor..cursor.checked_add(2)?),
            Some([0xf4, 0x04 | 0x05])
        ) {
            cursor.checked_add(2)
        } else {
            Some(cursor)
        }
    }
}
