// SPDX-License-Identifier: Apache-2.0
//! ISO 23952 QIF version classification and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch, Grammar};

pub(crate) mod registry_ids;

use self::registry_ids::{QIF_2_0, QIF_2_1, QIF_3_0, QIF_UNKNOWN};

pub(crate) const QIF3_NAMESPACE: &str = "http://qifstandards.org/xsd/qif3";
pub(crate) const QIF2_NAMESPACE: &str = "http://qifstandards.org/xsd/qif2";

const DECLARED_VERSION_QIF: &str = "version_qif";
const DECLARED_NAMESPACE: &str = "namespace";
const DECLARED_ID_MAX: &str = "id_max";
const DECLARED_SECTIONS: &str = "sections";

/// Recognized QIF specification version bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QifVersion {
    V2_0,
    V2_1,
    V3_0,
}

impl QifVersion {
    pub(crate) fn from_version_and_namespace(
        version_qif: Option<&str>,
        namespace: Option<&str>,
    ) -> Option<Self> {
        if let Some(raw) = version_qif.map(str::trim).filter(|s| !s.is_empty()) {
            return parse_version_token(raw);
        }
        match namespace.map(str::trim) {
            Some(QIF3_NAMESPACE) => Some(Self::V3_0),
            Some(QIF2_NAMESPACE) => Some(Self::V2_0),
            _ => None,
        }
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::V2_0 => QIF_2_0,
            Self::V2_1 => QIF_2_1,
            Self::V3_0 => QIF_3_0,
        }
    }
}

fn parse_version_token(version: &str) -> Option<QifVersion> {
    let mut parts = version.split('.');
    let major = parts.next()?;
    let minor = parts.next()?;
    if parts
        .next()
        .is_some_and(|patch| !patch.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    if parts.next().is_some() {
        return None;
    }
    match (major, minor) {
        ("3", "0") => Some(QifVersion::V3_0),
        ("2", "1") => Some(QifVersion::V2_1),
        ("2", "0") => Some(QifVersion::V2_0),
        _ => None,
    }
}

/// Classifies QIF root identity metadata into registry dialect layers.
pub(crate) fn classify(
    version_qif: Option<&str>,
    namespace: Option<&str>,
    id_max: Option<&str>,
    sections: &[String],
) -> (Option<QifVersion>, DialectLayers) {
    let version = QifVersion::from_version_and_namespace(version_qif, namespace);
    let mut matched = match version {
        Some(known) => DialectMatch::admitted(known.dialect_id()),
        None => DialectMatch::unverified(QIF_UNKNOWN, Grammar::of(&QIF_3_0)),
    };
    if let Some(ver) = version_qif.map(str::trim).filter(|s| !s.is_empty()) {
        matched =
            matched.with_declared_entry(cadmpeg_core::nonblank_const!(DECLARED_VERSION_QIF), ver);
    }
    if let Some(ns) = namespace.map(str::trim).filter(|s| !s.is_empty()) {
        matched =
            matched.with_declared_entry(cadmpeg_core::nonblank_const!(DECLARED_NAMESPACE), ns);
    }
    if let Some(id_max) = id_max.map(str::trim).filter(|s| !s.is_empty()) {
        matched =
            matched.with_declared_entry(cadmpeg_core::nonblank_const!(DECLARED_ID_MAX), id_max);
    }
    if !sections.is_empty() {
        matched = matched.with_declared_entry(
            cadmpeg_core::nonblank_const!(DECLARED_SECTIONS),
            &sections.join(","),
        );
    }
    (version, DialectLayers::of(matched))
}

#[cfg(test)]
mod tests {
    use super::{classify, QifVersion, QIF2_NAMESPACE, QIF3_NAMESPACE};

    #[test]
    fn classifies_known_versions_and_namespace_fallbacks() {
        assert_eq!(
            QifVersion::from_version_and_namespace(Some("3.0.0"), Some(QIF3_NAMESPACE)),
            Some(QifVersion::V3_0)
        );
        assert_eq!(
            QifVersion::from_version_and_namespace(Some("3.0"), None),
            Some(QifVersion::V3_0)
        );
        assert_eq!(
            QifVersion::from_version_and_namespace(Some("2.1.0"), Some(QIF2_NAMESPACE)),
            Some(QifVersion::V2_1)
        );
        assert_eq!(
            QifVersion::from_version_and_namespace(Some("2.0.0"), Some(QIF2_NAMESPACE)),
            Some(QifVersion::V2_0)
        );
        assert_eq!(
            QifVersion::from_version_and_namespace(None, Some(QIF3_NAMESPACE)),
            Some(QifVersion::V3_0)
        );
        assert_eq!(
            QifVersion::from_version_and_namespace(None, Some(QIF2_NAMESPACE)),
            Some(QifVersion::V2_0)
        );
        assert_eq!(
            QifVersion::from_version_and_namespace(Some("3.1.0"), Some(QIF3_NAMESPACE)),
            None
        );
        assert_eq!(
            QifVersion::from_version_and_namespace(Some("1.9.1"), None),
            None
        );
        assert_eq!(QifVersion::from_version_and_namespace(None, None), None);
    }

    #[test]
    fn unknown_version_uses_unverified_qif_unknown_row() {
        let (ver, layers) = classify(Some("4.0.0"), Some(QIF3_NAMESPACE), Some("12"), &[]);
        assert_eq!(ver, None);
        assert_eq!(layers.primary().dialect().as_str(), "qif:unknown");
        assert_eq!(
            layers
                .primary()
                .declared()
                .get("version_qif")
                .map(String::as_str),
            Some("4.0.0")
        );
    }
}
