// SPDX-License-Identifier: Apache-2.0
//! Sections and index maps of a Deltas stream.

use crate::xmt::NonNullXmt;
use cadmpeg_core::decode::View;
use serde::{Deserialize, Serialize};

/// Kind of one Deltas section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    /// The leading node section.
    Leading,
    /// An index-map section.
    Map,
    /// A PMARK section.
    Pmark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub(crate) struct MapKind(u16);

impl TryFrom<u16> for MapKind {
    type Error = &'static str;
    fn try_from(value: u16) -> Result<Self, Self::Error> {
        if value < 2 {
            return Err("map kind must be at least two");
        }
        Ok(Self(value))
    }
}

impl From<MapKind> for u16 {
    fn from(value: MapKind) -> Self {
        value.0
    }
}

/// One index-map entry: a node index and its node type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "[u32; 2]", into = "[u32; 2]")]
pub struct MapEntry(NonNullXmt, MapKind);

pub(crate) enum MapRead {
    End,
    Entry(MapEntry),
}

impl TryFrom<[u32; 2]> for MapEntry {
    type Error = &'static str;
    fn try_from([xmt, kind]: [u32; 2]) -> Result<Self, Self::Error> {
        if xmt > crate::pointer::MAX_VALUE {
            return Err("map XMT exceeds the canonical encoding range");
        }
        Ok(Self(
            NonNullXmt::try_from(xmt)?,
            MapKind::try_from(u16::try_from(kind).map_err(|_| "map kind exceeds u16")?)?,
        ))
    }
}

impl From<MapEntry> for [u32; 2] {
    fn from(value: MapEntry) -> Self {
        [u32::from(value.0), u32::from(u16::from(value.1))]
    }
}

impl MapEntry {
    pub(crate) fn read(view: &mut View<'_>, maximum: u16) -> Option<MapRead> {
        let value = crate::records::positive(view)?.checked_add(1)?;
        if value == 1 {
            return Some(MapRead::End);
        }
        let xmt = NonNullXmt::try_from(value).ok()?;
        let kind = view.u16_be().filter(|kind| *kind <= maximum)?;
        Some(MapRead::Entry(Self(xmt, MapKind::try_from(kind).ok()?)))
    }

    /// Node index of the entry.
    #[must_use]
    pub(crate) fn index(self) -> u32 {
        self.0.into()
    }

    /// Node type of the entry.
    #[must_use]
    pub(crate) fn kind(self) -> u16 {
        self.1.into()
    }

    /// Encoded byte length of the entry.
    pub fn encoded_len(self) -> u64 {
        if u32::from(self.0) <= 32_767 {
            4
        } else {
            6
        }
    }
}

/// The four bytes that end an index map, in stream order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TerminalBytes([u8; 4]);

impl From<[u8; 4]> for TerminalBytes {
    fn from(value: [u8; 4]) -> Self {
        Self(value)
    }
}

impl From<TerminalBytes> for [u8; 4] {
    fn from(value: TerminalBytes) -> Self {
        value.0
    }
}
