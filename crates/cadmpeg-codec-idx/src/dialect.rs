// SPDX-License-Identifier: Apache-2.0
//! `ProSTEP` iViP EDMD / IDX schema version classification and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch, Grammar};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{IDX_UNKNOWN, IDX_V2, IDX_V3, IDX_V4, IDX_V4_5};

/// Recognized `ProSTEP` iViP EDMD / IDX schema version families.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdxVersion {
    V2,
    V3,
    V4,
    V4_5,
}

impl IdxVersion {
    /// Classifies an IDX header `<Version>` token (for example `2.0`, `3.0`,
    /// `4.0`, `4.5`, or `IDXv4.5`) into a known schema family.
    pub(crate) fn from_token(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let stripped = trimmed
            .strip_prefix("IDXv")
            .or_else(|| trimmed.strip_prefix("idxv"))
            .or_else(|| trimmed.strip_prefix("IDX"))
            .or_else(|| trimmed.strip_prefix("idx"))
            .or_else(|| trimmed.strip_prefix('v'))
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed)
            .trim();
        if stripped.is_empty() {
            return None;
        }
        let mut parts = stripped.split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = match parts.next() {
            Some(tok) => {
                let digits: String = tok.chars().take_while(char::is_ascii_digit).collect();
                if digits.is_empty() {
                    return None;
                }
                digits.parse::<u32>().ok()?
            }
            None => 0,
        };
        match (major, minor) {
            (2, _) => Some(Self::V2),
            (3, _) => Some(Self::V3),
            (4, 5) => Some(Self::V4_5),
            (4, 0..=4) => Some(Self::V4),
            _ => None,
        }
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::V2 => IDX_V2,
            Self::V3 => IDX_V3,
            Self::V4 => IDX_V4,
            Self::V4_5 => IDX_V4_5,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::V2 => "2.x",
            Self::V3 => "3.x",
            Self::V4 => "4.0",
            Self::V4_5 => "4.5",
        }
    }
}

/// Builds the registry dialect layers for a classified IDX document.
pub(crate) fn layers(
    version: Option<IdxVersion>,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = match version {
        Some(known) => DialectMatch::admitted(known.dialect_id()),
        None => DialectMatch::unverified(IDX_UNKNOWN, Grammar::of(&IDX_V4_5)),
    };
    for (key, value) in declared {
        if !value.is_empty() {
            matched = matched.with_declared_entry(key, &value);
        }
    }
    DialectLayers::of(matched)
}

#[cfg(test)]
mod tests {
    use super::IdxVersion;

    #[test]
    fn classifies_idx_version_tokens() {
        assert_eq!(IdxVersion::from_token("2"), Some(IdxVersion::V2));
        assert_eq!(IdxVersion::from_token("2.0"), Some(IdxVersion::V2));
        assert_eq!(IdxVersion::from_token("2.1"), Some(IdxVersion::V2));
        assert_eq!(IdxVersion::from_token("3.0"), Some(IdxVersion::V3));
        assert_eq!(IdxVersion::from_token("3.0.1"), Some(IdxVersion::V3));
        assert_eq!(IdxVersion::from_token("4"), Some(IdxVersion::V4));
        assert_eq!(IdxVersion::from_token("4.0"), Some(IdxVersion::V4));
        assert_eq!(IdxVersion::from_token("4.1"), Some(IdxVersion::V4));
        assert_eq!(IdxVersion::from_token("4.5"), Some(IdxVersion::V4_5));
        assert_eq!(IdxVersion::from_token("IDXv4.5"), Some(IdxVersion::V4_5));
        assert_eq!(IdxVersion::from_token("v4.5.0"), Some(IdxVersion::V4_5));
        assert_eq!(IdxVersion::from_token("1.0"), None);
        assert_eq!(IdxVersion::from_token("5.0"), None);
        assert_eq!(IdxVersion::from_token(""), None);
        assert_eq!(IdxVersion::from_token("invalid"), None);
    }
}
