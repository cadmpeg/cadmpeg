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
        let (_, rows_start) = psb::entity_ref(payload, header.rows_start)?;
        Some((header, rows_start))
    }
}
