// SPDX-License-Identifier: Apache-2.0
//! ISO 16739 IFC schema classification and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch, Grammar};
use cadmpeg_core::CodecError;

use crate::parse::HeaderMetadata;

pub(crate) mod registry_ids;

use self::registry_ids::{
    IFC_IFC2X3, IFC_IFC4, IFC_IFC4X1, IFC_IFC4X2, IFC_IFC4X3, IFC_IFCXML, IFC_UNKNOWN,
};

const DECLARED_FILE_SCHEMA_IDENTIFIER: &str = "file_schema_identifier";
const DECLARED_FILE_SCHEMA_IDENTIFIERS: &str = "file_schema_identifiers";
const DECLARED_IMPLEMENTATION_LEVEL: &str = "implementation_level";

/// Recognized ISO 16739 IFC Part 21 schema families.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IfcSchema {
    Ifc2x3,
    Ifc4,
    Ifc4x1,
    Ifc4x2,
    Ifc4x3,
}

impl IfcSchema {
    pub(crate) fn from_identifier(identifier: &str) -> Option<Self> {
        let stem = strip_oid_suffix(identifier).trim();
        if stem.eq_ignore_ascii_case("IFC2X3") || stem.eq_ignore_ascii_case("IFC2X3_TC1") {
            Some(Self::Ifc2x3)
        } else if stem.eq_ignore_ascii_case("IFC4")
            || stem.eq_ignore_ascii_case("IFC4_ADD1")
            || stem.eq_ignore_ascii_case("IFC4_ADD2")
            || stem.eq_ignore_ascii_case("IFC4_ADD2_TC1")
        {
            Some(Self::Ifc4)
        } else if stem.eq_ignore_ascii_case("IFC4X1") {
            Some(Self::Ifc4x1)
        } else if stem.eq_ignore_ascii_case("IFC4X2") {
            Some(Self::Ifc4x2)
        } else if stem.eq_ignore_ascii_case("IFC4X3")
            || stem.eq_ignore_ascii_case("IFC4X3_ADD1")
            || stem.eq_ignore_ascii_case("IFC4X3_ADD2")
            || stem.eq_ignore_ascii_case("IFC4X3_TC1")
        {
            Some(Self::Ifc4x3)
        } else {
            None
        }
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::Ifc2x3 => IFC_IFC2X3,
            Self::Ifc4 => IFC_IFC4,
            Self::Ifc4x1 => IFC_IFC4X1,
            Self::Ifc4x2 => IFC_IFC4X2,
            Self::Ifc4x3 => IFC_IFC4X3,
        }
    }

    pub(crate) const fn family_label(self) -> &'static str {
        match self {
            Self::Ifc2x3 => "IFC2X3",
            Self::Ifc4 => "IFC4",
            Self::Ifc4x1 => "IFC4X1",
            Self::Ifc4x2 => "IFC4X2",
            Self::Ifc4x3 => "IFC4X3",
        }
    }
}

/// Strips an optional Part 21 object-identifier suffix (`{1 0 ...}`).
pub(crate) fn strip_oid_suffix(identifier: &str) -> &str {
    identifier
        .split_once('{')
        .map_or(identifier, |(stem, _)| stem)
}

/// Whether a Part 21 `FILE_SCHEMA` identifier names an IFC schema.
pub(crate) fn is_ifc_schema_identifier(identifier: &str) -> bool {
    let stem = strip_oid_suffix(identifier).trim().as_bytes();
    stem.len() >= 4
        && stem[..3].eq_ignore_ascii_case(b"IFC")
        && (stem[3].is_ascii_digit() || stem[3] == b'_')
}

/// Returns an `UnsupportedDialect` refusal for the `ifcXML` alternate encoding.
pub(crate) fn refuse_ifcxml(detail: &'static str) -> CodecError {
    CodecError::UnsupportedDialect {
        dialects: Box::new(DialectLayers::of(DialectMatch::refused(IFC_IFCXML))),
        message: detail.into(),
    }
}

/// Classifies an IFC Part 21 header into its registry dialect layers.
pub(crate) fn classify(header: &HeaderMetadata) -> (Option<IfcSchema>, DialectLayers) {
    let schema = match header.file_schema.as_slice() {
        [only] => IfcSchema::from_identifier(only),
        _ => None,
    };
    let mut matched = match schema {
        Some(known) => DialectMatch::admitted(known.dialect_id()),
        None => DialectMatch::unverified(IFC_UNKNOWN, Grammar::of(&IFC_IFC4X3)),
    };
    if let Some(first) = header.file_schema.first() {
        matched = matched.with_declared_entry(
            cadmpeg_core::nonblank_const!(DECLARED_FILE_SCHEMA_IDENTIFIER),
            first,
        );
    }
    if !header.file_schema.is_empty() {
        matched = matched.with_declared_entry(
            cadmpeg_core::nonblank_const!(DECLARED_FILE_SCHEMA_IDENTIFIERS),
            &header.file_schema.join(","),
        );
    }
    if let Some(level) = &header.implementation_level {
        matched = matched.with_declared_entry(
            cadmpeg_core::nonblank_const!(DECLARED_IMPLEMENTATION_LEVEL),
            level,
        );
    }
    (schema, DialectLayers::of(matched))
}

#[cfg(test)]
mod tests {
    use super::{is_ifc_schema_identifier, IfcSchema};

    #[test]
    fn recognizes_standard_ifc_schemas_and_rejects_step_schemas() {
        assert_eq!(
            IfcSchema::from_identifier("IFC2X3"),
            Some(IfcSchema::Ifc2x3)
        );
        assert_eq!(
            IfcSchema::from_identifier("ifc2x3_tc1"),
            Some(IfcSchema::Ifc2x3)
        );
        assert_eq!(IfcSchema::from_identifier("IFC4"), Some(IfcSchema::Ifc4));
        assert_eq!(
            IfcSchema::from_identifier("IFC4_ADD2"),
            Some(IfcSchema::Ifc4)
        );
        assert_eq!(
            IfcSchema::from_identifier("IFC4X1"),
            Some(IfcSchema::Ifc4x1)
        );
        assert_eq!(
            IfcSchema::from_identifier("IFC4X2"),
            Some(IfcSchema::Ifc4x2)
        );
        assert_eq!(
            IfcSchema::from_identifier("IFC4X3_ADD2"),
            Some(IfcSchema::Ifc4x3)
        );
        assert_eq!(
            IfcSchema::from_identifier("IFC4 { 1 2 3 }"),
            Some(IfcSchema::Ifc4)
        );
        assert_eq!(IfcSchema::from_identifier("IFC2X2_FINAL"), None);
        assert!(is_ifc_schema_identifier("IFC2X2_FINAL"));
        assert!(is_ifc_schema_identifier("IFC4X3_RC4"));
        assert!(is_ifc_schema_identifier("IFC_CUSTOM"));
        assert!(!is_ifc_schema_identifier("AP242"));
        assert!(!is_ifc_schema_identifier("AUTOMOTIVE_DESIGN"));
        assert!(!is_ifc_schema_identifier("CONFIG_CONTROL_DESIGN"));
        assert!(!is_ifc_schema_identifier("IFC"));
    }
}
