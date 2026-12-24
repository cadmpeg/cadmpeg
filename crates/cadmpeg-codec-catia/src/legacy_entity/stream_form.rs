// SPDX-License-Identifier: Apache-2.0
//! The form of the stream that holds a legacy run (§7.1): the version and the
//! byte order that its header states, and the record heads that open its
//! identities.

use cadmpeg_core::decode::View;

use super::{CatiaLegacyIdentityLead, LegacyEntityIdentity};
use crate::wire::tokens::entity_identity;

/// The first class of every run, the class of its opening record head.
pub(super) const OPENING_CLASS: &[u8] = b"catalogManager";
const OPENING_TEXT: &[u8] = b"\x0fcatalogManager";
/// Markers of the stream that holds a run.
const STREAM_MARKERS: [&[u8]; 3] = [b"OSMN", b"OSMB", b"SPEC"];
/// Longest distance from a stream marker to the opening record head.
const HEADER_SPAN: usize = 400;
/// Longest record opening: a marker and two names.
const RECORD_OPENING_SPAN: usize = 110;
/// Longest record head tail: the flags after the record stamp.
const HEAD_TAIL: usize = 12;
/// The byte in the place of an absent name of a record opening.
pub(super) const UNNAMED: u8 = 0x01;
/// Lead of a record stamp in its sixteen-byte form.
const STAMP_LEAD: [u8; 2] = [0xfe, 0xf6];
/// Offset of the version whose selector byte is `81`.
const VERSION_BASE: u8 = 0x81;
/// The first version whose identities store a record lead.
const LEAD_VERSION: u8 = 6;
/// The first version whose record lead counts the names after it. The lead of
/// an earlier version is the first byte of the type token.
const COUNTED_LEAD_VERSION: u8 = 10;
/// The record lead that no name follows.
const BARE_LEAD: u8 = 0x81;
/// The first version whose type descriptors store a byte after the type.
const DESCRIPTOR_BYTE_VERSION: u8 = 13;
/// The first version whose record heads store three selectors.
const THREE_SELECTOR_VERSION: u8 = 14;
/// The first version whose object records name their slots in four bits.
const WIDE_SLOT_VERSION: u8 = 15;
/// The first version that can store a flag before a record lead, and that
/// stores an identity after each item of a reference list.
const PERSISTENT_IDENTITY_VERSION: u8 = 26;
/// The version whose productions a run without a stream header uses.
const HEADERLESS_VERSION: u8 = THREE_SELECTOR_VERSION;

/// The byte order of the selectors, the lengths, the wide table references,
/// and the reals of a stream. An identity is little-endian in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
    pub(super) fn u32_at(self, bytes: &[u8], at: usize) -> Option<u32> {
        match self {
            Self::Little => View::u32_le_at(bytes, at),
            Self::Big => View::u32_be_at(bytes, at),
        }
    }

    pub(super) fn u64_at(self, bytes: &[u8], at: usize) -> Option<u64> {
        match self {
            Self::Little => View::u64_le_at(bytes, at),
            Self::Big => View::u64_be_at(bytes, at),
        }
    }

    /// The value of an entity-identity token. Its four-byte form is in the byte
    /// order of the stream.
    pub(super) fn selector(self, bytes: &[u8], at: usize) -> Option<(u32, usize)> {
        if self == Self::Big && bytes.get(at) == Some(&0x80) {
            return Some((self.u32_at(bytes, at.checked_add(1)?)?, at.checked_add(5)?));
        }
        entity_identity(bytes, at)
    }
}

/// [`printable_text`] that does not start with a space.
pub(super) fn short_text(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    printable_text(bytes, at).filter(|(text, _)| text.first() != Some(&0x20))
}

/// `<inclusive-length:02..33> <text>` with printable text.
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

/// What the header of a run's stream states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StreamForm<'a> {
    version: u8,
    pub(super) order: ByteOrder,
    /// The texts of the header, the first entries of the string table.
    pub(super) texts: Vec<&'a [u8]>,
}

impl<'a> StreamForm<'a> {
    /// The form in which a run without a stream header is read.
    pub(super) fn headerless() -> Self {
        Self {
            version: HEADERLESS_VERSION,
            order: ByteOrder::Little,
            texts: Vec::new(),
        }
    }

    /// The offset of the last opening class in `data[from..to]` and the form of
    /// the stream header before it.
    pub(super) fn find(data: &'a [u8], from: usize, to: usize) -> Option<(usize, Self)> {
        let opening = from + memchr::memmem::rfind(data.get(from..to)?, OPENING_TEXT)?;
        Some((opening, Self::before(data, opening)?))
    }

    /// The form of the stream header before the opening class at `opening`.
    pub(super) fn before(data: &'a [u8], opening: usize) -> Option<Self> {
        let window = data.get(opening - opening.min(HEADER_SPAN)..opening)?;
        STREAM_MARKERS.iter().find_map(|marker| {
            let start = memchr::memmem::rfind(window, marker)?.checked_add(marker.len())?;
            Self::header(window, start)
        })
    }

    /// `text* <version> (81 | 82) text*`.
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
        take(at + 2);
        Some(Self {
            version: version - VERSION_BASE,
            order,
            texts,
        })
    }

    pub(super) fn has_descriptor_byte(&self) -> bool {
        self.version >= DESCRIPTOR_BYTE_VERSION
    }

    /// The end of the stamp of the record head whose class ends at `at`.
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
            end.checked_add(STAMP_LEAD.len() + 16)
        } else if matches!(bytes.get(end), Some(0x80 | 0xd1..=0xe4)) {
            Some(self.order.selector(bytes, end)?.1)
        } else {
            None
        }
    }

    /// Whether the tail of the record head whose class ends at `at` ends at
    /// `identity`.
    pub(super) fn head_ends(&self, bytes: &[u8], at: usize, identity: usize) -> bool {
        self.head(bytes, at)
            .and_then(|end| identity.checked_sub(end))
            .is_some_and(|tail| (1..=HEAD_TAIL).contains(&tail))
    }

    /// The number of low bits of an object record's first byte that name its
    /// slots. The other bits state its type.
    pub(super) fn object_slot_bits(&self) -> u32 {
        if self.version >= WIDE_SLOT_VERSION {
            4
        } else {
            3
        }
    }

    /// Whether an identity follows each item of an object record's list.
    pub(super) fn list_items_store_identities(&self) -> bool {
        self.version >= PERSISTENT_IDENTITY_VERSION
    }

    /// The place of the record lead in the bytes after an entity identity,
    /// which start at `at`.
    fn lead_at(&self, bytes: &[u8], at: usize) -> usize {
        let flagged =
            self.version >= PERSISTENT_IDENTITY_VERSION && matches!(bytes.get(at), Some(0 | 1));
        at + usize::from(flagged)
    }

    /// The place of the type token in `bytes`, the bytes after an entity
    /// identity. `name_end` gives the end of a name. A version without a record
    /// lead stores no type token.
    pub(super) fn type_token(
        &self,
        bytes: &[u8],
        name_end: impl Fn(usize) -> Option<usize>,
    ) -> Option<usize> {
        if self.version < COUNTED_LEAD_VERSION {
            return (self.version >= LEAD_VERSION).then_some(0);
        }
        let lead_at = self.lead_at(bytes, 0);
        let names = bytes.get(lead_at)?.checked_sub(BARE_LEAD)?;
        (0..names).try_fold(lead_at + 1, |at, _| name_end(at))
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
            let lead_at = self.lead_at(data, end);
            (Some(self.record_lead(*data.get(lead_at)?)?), lead_at + 1)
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

    /// The identities of the run whose opening class is at `opening`, up to
    /// `to`. Identity one follows the opening head, and a record opening stands
    /// before each later identity.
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
        for at in memchr::memchr_iter(0xea, data.get(from..to)?).map(|relative| from + relative) {
            let Some(identity) = self.identity(data, at, to) else {
                continue;
            };
            if identity.entity_id > last.entity_id && self.record_opens(data, last.offset + 5, at) {
                identities.push(identity);
                last = identity;
            }
        }
        Some(identities)
    }

    /// Whether a record opening between `from` and `identity` ends at
    /// `identity`.
    fn record_opens(&self, data: &[u8], from: usize, identity: usize) -> bool {
        let from = from.max(identity - identity.min(RECORD_OPENING_SPAN));
        (from..identity)
            .rev()
            .any(|marker| self.opening_at(data, marker, identity))
    }

    /// A record head, a head `00 01 …` without a class,
    /// `08 <name> <name> <selector> <selector>`, or
    /// `03 (01 | <name>) <name>`.
    fn opening_at(&self, data: &[u8], marker: usize, identity: usize) -> bool {
        let Some(&kind) = data.get(marker) else {
            return false;
        };
        let name = marker + 1;
        let names = || name_ends(data, name).filter(move |end| *end < identity);
        let head = || names().any(|end| self.head_ends(data, end, identity));
        let unnamed = (data.get(name) == Some(&UNNAMED)).then_some(name + 1);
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

/// The ends of the names that can start at `at`: a text, a byte reference, or a
/// wide reference.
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
