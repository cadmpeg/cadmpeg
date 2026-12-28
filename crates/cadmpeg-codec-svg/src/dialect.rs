// SPDX-License-Identifier: Apache-2.0
//! W3C SVG specification version classification and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch, Grammar};

pub(crate) mod registry_ids;

use self::registry_ids::{SVG_1_0, SVG_1_1, SVG_1_2, SVG_2_0, SVG_UNKNOWN};

const DECLARED_VERSION: &str = "version";
const DECLARED_BASE_PROFILE: &str = "base_profile";
const DECLARED_DOCTYPE: &str = "doctype";

/// Recognized W3C SVG specification editions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SvgVersion {
    V1_0,
    V1_1,
    V1_2,
    V2_0,
}

impl SvgVersion {
    pub(crate) fn from_version_attr(raw: &str) -> Option<Self> {
        match raw.trim() {
            "1.0" => Some(Self::V1_0),
            "1.1" => Some(Self::V1_1),
            "1.2" => Some(Self::V1_2),
            "2.0" | "2" => Some(Self::V2_0),
            _ => None,
        }
    }

    pub(crate) fn from_doctype(doctype: &str) -> Option<Self> {
        if doctype.contains("DTD SVG 1.0") {
            Some(Self::V1_0)
        } else if doctype.contains("DTD SVG 1.1") {
            Some(Self::V1_1)
        } else {
            None
        }
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::V1_0 => SVG_1_0,
            Self::V1_1 => SVG_1_1,
            Self::V1_2 => SVG_1_2,
            Self::V2_0 => SVG_2_0,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::V1_0 => "1.0",
            Self::V1_1 => "1.1",
            Self::V1_2 => "1.2",
            Self::V2_0 => "2.0",
        }
    }
}

/// Classifies an SVG root document into its registry dialect layers.
pub(crate) fn classify(
    version_attr: Option<&str>,
    base_profile: Option<&str>,
    doctype: Option<&str>,
) -> (Option<SvgVersion>, DialectLayers) {
    let version = match version_attr.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => SvgVersion::from_version_attr(raw),
        None => Some(
            doctype
                .and_then(SvgVersion::from_doctype)
                .unwrap_or(SvgVersion::V2_0),
        ),
    };
    let mut matched = match version {
        Some(known) => DialectMatch::admitted(known.dialect_id()),
        None => DialectMatch::unverified(SVG_UNKNOWN, Grammar::of(&SVG_2_0)),
    };
    if let Some(raw) = version_attr.map(str::trim).filter(|s| !s.is_empty()) {
        matched = matched.with_declared_entry(cadmpeg_core::nonblank_const!(DECLARED_VERSION), raw);
    }
    if let Some(profile) = base_profile.map(str::trim).filter(|s| !s.is_empty()) {
        matched = matched.with_declared_entry(
            cadmpeg_core::nonblank_const!(DECLARED_BASE_PROFILE),
            profile,
        );
    }
    if let Some(dt) = doctype.map(str::trim).filter(|s| !s.is_empty()) {
        matched = matched.with_declared_entry(cadmpeg_core::nonblank_const!(DECLARED_DOCTYPE), dt);
    }
    (version, DialectLayers::of(matched))
}

#[cfg(test)]
mod tests {
    use super::{classify, SvgVersion};

    #[test]
    fn classifies_explicit_versions_doctypes_and_versionless_svg2() {
        let (v, layers) = classify(Some("1.1"), Some("full"), None);
        assert_eq!(v, Some(SvgVersion::V1_1));
        assert_eq!(layers.primary().dialect().as_str(), "svg:1.1");

        let (v, layers) = classify(Some("1.0"), None, None);
        assert_eq!(v, Some(SvgVersion::V1_0));
        assert_eq!(layers.primary().dialect().as_str(), "svg:1.0");

        let (v, layers) = classify(Some("1.2"), Some("tiny"), None);
        assert_eq!(v, Some(SvgVersion::V1_2));
        assert_eq!(layers.primary().dialect().as_str(), "svg:1.2");

        let (v, layers) = classify(Some("2.0"), None, None);
        assert_eq!(v, Some(SvgVersion::V2_0));
        assert_eq!(layers.primary().dialect().as_str(), "svg:2.0");

        let (v, layers) = classify(None, None, None);
        assert_eq!(v, Some(SvgVersion::V2_0));
        assert_eq!(layers.primary().dialect().as_str(), "svg:2.0");

        let (v, layers) = classify(None, None, Some("PUBLIC \"-//W3C//DTD SVG 1.1//EN\""));
        assert_eq!(v, Some(SvgVersion::V1_1));
        assert_eq!(layers.primary().dialect().as_str(), "svg:1.1");

        let (v, layers) = classify(Some("3.0"), None, None);
        assert_eq!(v, None);
        assert_eq!(layers.primary().dialect().as_str(), "svg:unknown");
    }
}
