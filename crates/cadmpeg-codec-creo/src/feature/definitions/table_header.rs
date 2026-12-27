// SPDX-License-Identifier: Apache-2.0
//! Headers of the section tables that carry no name.

use crate::psb;
use crate::uniqueness::exactly_one;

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
        (payload.get(offset) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
        let (declared_count, class_start) = psb::compact_int(payload, offset + 1);
        (payload.get(class_start) == Some(&psb::token::ENTITY_REF)).then_some(())?;
        let (class, class_end) = psb::reference_id(payload, class_start + 1).ok()?;
        let rows_start = class_end + 2;
        (payload.get(class_end..rows_start) == Some(&[psb::token::ARRAY_CLOSE, 0xe2]))
            .then_some(())?;
        Some(Self {
            offset,
            declared_count,
            class,
            class_bytes: payload.get(class_start..class_end)?,
            rows_start,
        })
    }

    pub(super) fn all(
        payload: &'a [u8],
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = Self> + 'a {
        (start..end).filter_map(|offset| Self::at(payload, offset))
    }

    pub(super) fn first(payload: &'a [u8], start: usize, end: usize, class: u32) -> Option<Self> {
        Self::all(payload, start, end).find(|header| header.class == class)
    }

    pub(super) fn sole(payload: &'a [u8], start: usize, end: usize, class: u32) -> Option<Self> {
        exactly_one(Self::all(payload, start, end).filter(|header| header.class == class))
    }

    pub(super) fn sole_positional(
        payload: &'a [u8],
        start: usize,
        end: usize,
        class: u32,
    ) -> Option<(Self, usize)> {
        let header = Self::sole(payload, start, end, class)?;
        (payload.get(header.rows_start) == Some(&psb::token::ENTITY_REF)).then_some(())?;
        let (_, rows_start) = psb::reference_id(payload, header.rows_start + 1).ok()?;
        Some((header, rows_start))
    }
}
