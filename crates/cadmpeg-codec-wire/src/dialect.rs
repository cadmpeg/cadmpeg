// SPDX-License-Identifier: Apache-2.0
//! `Autodesk Alias` `.wire` dialect classification.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{
    WIRE_POWERANIMATOR_7, WIRE_POWERANIMATOR_9_0, WIRE_STUDIO_8_5, WIRE_STUDIO_9_0, WIRE_UNKNOWN,
};

/// Product banner recorded at header offset `0x0C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AliasProduct {
    PowerAnimator,
    Studio,
}

impl AliasProduct {
    pub(crate) const fn banner(self) -> &'static [u8] {
        match self {
            Self::PowerAnimator => b"Alias PowerAnimator",
            Self::Studio => b"Alias Studio",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::PowerAnimator => "Alias PowerAnimator",
            Self::Studio => "Alias Studio",
        }
    }
}

/// Recognized `Autodesk Alias` `.wire` header dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WireDialect {
    PowerAnimator7,
    Studio8_5,
    PowerAnimator9_0,
    Studio9_0,
    UnknownBanner(AliasProduct),
}

impl WireDialect {
    pub(crate) const fn product(self) -> AliasProduct {
        match self {
            Self::PowerAnimator7 | Self::PowerAnimator9_0 => AliasProduct::PowerAnimator,
            Self::Studio8_5 | Self::Studio9_0 => AliasProduct::Studio,
            Self::UnknownBanner(product) => product,
        }
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::PowerAnimator7 => WIRE_POWERANIMATOR_7,
            Self::Studio8_5 => WIRE_STUDIO_8_5,
            Self::PowerAnimator9_0 => WIRE_POWERANIMATOR_9_0,
            Self::Studio9_0 => WIRE_STUDIO_9_0,
            Self::UnknownBanner(_) => WIRE_UNKNOWN,
        }
    }

    pub(crate) const fn pronom_puid(self) -> Option<&'static str> {
        match self {
            Self::PowerAnimator7 => Some("fmt/1916"),
            Self::Studio8_5 => Some("fmt/1170"),
            Self::PowerAnimator9_0 => Some("fmt/1171"),
            Self::Studio9_0 => Some("fmt/1175"),
            Self::UnknownBanner(_) => None,
        }
    }

    pub(crate) const fn is_verified(self) -> bool {
        !matches!(self, Self::UnknownBanner(_))
    }
}

pub(crate) fn layers(
    dialect: WireDialect,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = if dialect.is_verified() {
        DialectMatch::admitted(dialect.dialect_id())
    } else {
        DialectMatch::residual(dialect.dialect_id())
    };
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
