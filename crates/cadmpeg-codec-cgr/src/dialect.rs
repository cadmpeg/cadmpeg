// SPDX-License-Identifier: Apache-2.0
//! Dialect identity classification for CATIA V5 Graphical Representation (`.cgr`).

pub(crate) mod registry_ids;

use cadmpeg_core::dialect::{DialectId, DialectMatch};

/// Structural storage family identified for a `.cgr` container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CgrDialect {
    /// Standalone `V5_CFV2` container whose `SceneGraph` stream uses another
    /// or opaque layout.
    V5Cfv2,
    /// Standalone `V5_CFV2` container whose `SceneGraph` stream embeds a nested
    /// `V5_CFV2` stream store.
    V5Cfv2Nested,
    /// Standalone `V5_CFV2` container whose `SceneGraph` stream opens with an
    /// `A3 FF` `BagRep`/`3DRep` scene tree.
    V5Cfv2BagRep,
    /// `V5_CFV2` container whose outer directory is unreadable or incomplete.
    Unknown,
}

impl CgrDialect {
    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::V5Cfv2 => registry_ids::CGR_V5_CFV2,
            Self::V5Cfv2Nested => registry_ids::CGR_V5_CFV2_NESTED,
            Self::V5Cfv2BagRep => registry_ids::CGR_V5_CFV2_BAGREP,
            Self::Unknown => registry_ids::CGR_UNKNOWN,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::V5Cfv2 => "cgr:v5-cfv2",
            Self::V5Cfv2Nested => "cgr:v5-cfv2-nested",
            Self::V5Cfv2BagRep => "cgr:v5-cfv2-bagrep",
            Self::Unknown => "cgr:unknown",
        }
    }

    pub(crate) fn dialect_match(self) -> DialectMatch {
        match self {
            Self::Unknown => DialectMatch::residual(self.id()),
            Self::V5Cfv2 | Self::V5Cfv2Nested | Self::V5Cfv2BagRep => {
                DialectMatch::admitted(self.id())
            }
        }
    }
}
