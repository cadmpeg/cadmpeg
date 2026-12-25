// SPDX-License-Identifier: Apache-2.0
//! Headers of the section tables that carry no name.

use crate::decode::uniqueness::exactly_one;
use crate::psb;

/// A table header `f8 <count> f7 <class> fb e2`.
#[derive(Debug, Clone, Copy)]
pub(super) struct TableHeader<'a> {
    pub(super) offset: usize,
    pub(super) declared_count: u32,
    pub(super) class: u32,
    /// The bytes `f7 <class>`, which the separators of the table repeat.
    pub(super) class_bytes: &'a [u8],
    pub(super) rows_start: usize,
}

impl<'a> TableHeader<'a> {
    /// The header at exactly `offset`.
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

    /// The headers that start in `start..end`, in stored order.
    pub(super) fn all(
        payload: &'a [u8],
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = Self> + 'a {
        (start..end).filter_map(|offset| Self::at(payload, offset))
    }

    /// The first header of `class` that starts in `start..end`.
    pub(super) fn first(payload: &'a [u8], start: usize, end: usize, class: u32) -> Option<Self> {
        Self::all(payload, start, end).find(|header| header.class == class)
    }

    /// The header of `class` that starts in `start..end`, when there is one.
    pub(super) fn sole(payload: &'a [u8], start: usize, end: usize, class: u32) -> Option<Self> {
        exactly_one(Self::all(payload, start, end).filter(|header| header.class == class))
    }
}
