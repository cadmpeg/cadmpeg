// SPDX-License-Identifier: Apache-2.0
//! The form of the stream that holds a legacy run (§7.1): the version and the
//! byte order that its header states, and the record heads that open its
//! identities.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use super::{CatiaLegacyIdentityLead, LegacyEntityIdentity};
use crate::wire::tokens::ByteOrder;

pub(super) const OPENING_CLASS: &[u8] = b"catalogManager";
const OPENING_TEXT: &[u8] = b"\x0fcatalogManager";
const STREAM_MARKERS: [&[u8]; 3] = [b"OSMN", b"OSMB", b"SPEC"];
const HEADER_SPAN: usize = 400;
const RECORD_OPENING_SPAN: usize = 110;
const HEAD_TAIL: usize = 12;
pub(super) const UNNAMED: u8 = 0x01;
const STAMP_LEAD: [u8; 2] = [0xfe, 0xf6];
const VERSION_BASE: u8 = 0x81;
const LEAD_VERSION: u8 = 6;
const COUNTED_LEAD_VERSION: u8 = 10;
const BARE_LEAD: u8 = 0x81;
const DESCRIPTOR_BYTE_VERSION: u8 = 13;
const THREE_SELECTOR_VERSION: u8 = 14;
const WIDE_SLOT_VERSION: u8 = 15;
const PERSISTENT_IDENTITY_VERSION: u8 = 26;
const HEADERLESS_VERSION: u8 = THREE_SELECTOR_VERSION;

pub(super) fn short_text(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    printable_text(bytes, at).filter(|(text, _)| text.first() != Some(&0x20))
}

fn printable_text(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let lead = *bytes.get(at)?;
    if !(0x02..=0x33).contains(&lead) {
        return None;
    }
    let end = at.checked_add(usize::from(lead))?;
    let text = bytes.get(at.checked_add(1)?..end)?;
    let printable = |byte: &u8| *byte >= 0x20 && *byte != 0x7f;
    text.iter().all(printable).then_some((text, end))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StreamForm<'a> {
    version: u8,
    pub(super) order: ByteOrder,
    pub(super) texts: Vec<&'a [u8]>,
}

impl<'a> StreamForm<'a> {
    pub(super) fn headerless() -> Self {
        Self {
            version: HEADERLESS_VERSION,
            order: ByteOrder::Little,
            texts: Vec::new(),
        }
    }

    pub(super) fn find(data: &'a [u8], from: usize, to: usize) -> Option<(usize, Self)> {
        let opening =
            from.checked_add(memchr::memmem::rfind(data.get(from..to)?, OPENING_TEXT)?)?;
        Some((opening, Self::before(data, opening)?))
    }

    pub(super) fn before(data: &'a [u8], opening: usize) -> Option<Self> {
        let start = opening.checked_sub(opening.min(HEADER_SPAN))?;
        let window = data.get(start..opening)?;
        STREAM_MARKERS.iter().find_map(|marker| {
            let start = memchr::memmem::rfind(window, marker)?.checked_add(marker.len())?;
            Self::header(window, start)
        })
    }

    fn header(window: &'a [u8], start: usize) -> Option<Self> {
        let mut texts = Vec::new();
        let mut take = |mut at: usize| {
            while let Some((text, next)) = short_text(window, at) {
                texts.push(text);
                at = next;
            }
            at
        };
        let at = take(start);
        let &[version @ 0x81..=0xd0, order] = window.get(at..at.checked_add(2)?)? else {
            return None;
        };
        let order = match order {
            0x81 => ByteOrder::Big,
            0x82 => ByteOrder::Little,
            _ => return None,
        };
        take(at.checked_add(2)?);
        Some(Self {
            version: version.checked_sub(VERSION_BASE)?,
            order,
            texts,
        })
    }

    pub(super) fn has_descriptor_byte(&self) -> bool {
        self.version >= DESCRIPTOR_BYTE_VERSION
    }

    fn head(&self, bytes: &[u8], at: usize) -> Option<usize> {
        let mut end = at;
        let selectors = if self.version >= THREE_SELECTOR_VERSION {
            3
        } else {
            2
        };
        for _ in 0..selectors {
            end = self.order.selector(bytes, end)?.1;
        }
        if bytes.get(end..end.checked_add(STAMP_LEAD.len())?)? == STAMP_LEAD {
            end.checked_add(STAMP_LEAD.len())?.checked_add(16)
        } else if matches!(bytes.get(end), Some(0x80 | 0xd1..=0xe4)) {
            Some(self.order.selector(bytes, end)?.1)
        } else {
            None
        }
    }

    pub(super) fn head_ends(&self, bytes: &[u8], at: usize, identity: usize) -> bool {
        self.head(bytes, at)
            .and_then(|end| identity.checked_sub(end))
            .is_some_and(|tail| (1..=HEAD_TAIL).contains(&tail))
    }

    pub(super) fn object_slot_bits(&self) -> u32 {
        if self.version >= WIDE_SLOT_VERSION {
            4
        } else {
            3
        }
    }

    pub(super) fn list_items_store_identities(&self) -> bool {
        self.version >= PERSISTENT_IDENTITY_VERSION
    }

    fn lead_at(&self, bytes: &[u8], at: usize) -> Option<usize> {
        let flagged =
            self.version >= PERSISTENT_IDENTITY_VERSION && matches!(bytes.get(at), Some(0 | 1));
        at.checked_add(usize::from(flagged))
    }

    pub(super) fn type_token(
        &self,
        bytes: &[u8],
        name_end: impl Fn(usize) -> Option<usize>,
    ) -> Option<usize> {
        if self.version < COUNTED_LEAD_VERSION {
            return (self.version >= LEAD_VERSION).then_some(0);
        }
        let lead_at = self.lead_at(bytes, 0)?;
        let names = bytes.get(lead_at)?.checked_sub(BARE_LEAD)?;
        (0..names).try_fold(lead_at.checked_add(1)?, |at, _| name_end(at))
    }

    /// `EA <u32le>` at `at`, and the record lead of a version that stores one.
    fn identity(&self, data: &[u8], at: usize, to: usize) -> Option<LegacyEntityIdentity> {
        if data.get(at) != Some(&0xea) {
            return None;
        }
        let entity_id = View::u32_le_at(data, at.checked_add(1)?).filter(|id| *id != 0)?;
        let end = at.checked_add(5)?;
        let (lead, end) = if self.version < LEAD_VERSION {
            (None, end)
        } else {
            let lead_at = self.lead_at(data, end)?;
            (
                Some(self.record_lead(*data.get(lead_at)?)?),
                lead_at.checked_add(1)?,
            )
        };
        (end <= to).then_some(LegacyEntityIdentity {
            offset: at,
            entity_id,
            lead,
        })
    }

    fn record_lead(&self, byte: u8) -> Option<CatiaLegacyIdentityLead> {
        let admitted = if self.version < COUNTED_LEAD_VERSION {
            matches!(byte, 0x81 | 0x82 | 0xe5 | 0xfd)
        } else {
            matches!(byte, 0x81..=0x84)
        };
        CatiaLegacyIdentityLead::try_from(byte)
            .ok()
            .filter(|_| admitted)
    }

    pub(super) fn identities(
        &self,
        data: &[u8],
        opening: usize,
        to: usize,
    ) -> Option<Vec<LegacyEntityIdentity>> {
        let head_end = self.head(data, opening.checked_add(OPENING_TEXT.len())?)?;
        let first = (head_end..=head_end.checked_add(HEAD_TAIL)?).find_map(|at| {
            self.identity(data, at, to)
                .filter(|identity| identity.entity_id == 1)
        })?;
        let mut identities = vec![first];
        let mut last = first;
        let from = first.offset.checked_add(5)?;
        for relative in memchr::memchr_iter(0xea, data.get(from..to)?) {
            let at = from.checked_add(relative)?;
            let Some(identity) = self.identity(data, at, to) else {
                continue;
            };
            let after_last = last.offset.checked_add(5)?;
            if identity.entity_id > last.entity_id && self.record_opens(data, after_last, at) {
                identities.push(identity);
                last = identity;
            }
        }
        Some(identities)
    }

    fn record_opens(&self, data: &[u8], from: usize, identity: usize) -> bool {
        let Some(lookback) = identity.checked_sub(identity.min(RECORD_OPENING_SPAN)) else {
            return false;
        };
        let from = from.max(lookback);
        (from..identity)
            .rev()
            .any(|marker| self.opening_at(data, marker, identity))
    }

    fn opening_at(&self, data: &[u8], marker: usize, identity: usize) -> bool {
        let Some(&kind) = data.get(marker) else {
            return false;
        };
        let Some(name) = marker.checked_add(1) else {
            return false;
        };
        let names = || name_ends(data, name).filter(move |end| *end < identity);
        let head = || names().any(|end| self.head_ends(data, end, identity));
        let unnamed = (data.get(name) == Some(&UNNAMED))
            .then(|| name.checked_add(1))
            .flatten();
        match kind {
            0x00 => head() || unnamed.is_some_and(|end| self.head_ends(data, end, identity)),
            0x02 | 0x07 => head(),
            0x03 => {
                head()
                    || names()
                        .chain(unnamed)
                        .any(|second| name_ends(data, second).any(|end| end == identity))
            }
            0x08 => names()
                .flat_map(|second| name_ends(data, second))
                .any(|end| {
                    self.order
                        .selector(data, end)
                        .and_then(|(_, end)| self.order.selector(data, end))
                        .is_some_and(|(_, end)| end == identity)
                }),
            _ => false,
        }
    }
}

fn name_ends(bytes: &[u8], at: usize) -> impl Iterator<Item = usize> {
    let lead = bytes.get(at).copied();
    let short = lead.and_then(|lead| match lead {
        0x34..=0xfd => at.checked_add(1),
        _ => printable_text(bytes, at).map(|(_, end)| end),
    });
    let wide = lead
        .filter(|lead| *lead == 0x32)
        .and_then(|_| at.checked_add(5));
    short.into_iter().chain(wide)
}
