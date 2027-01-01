// SPDX-License-Identifier: Apache-2.0
//! Stable ISO 16739 IFC transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("ifc");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IfcLossCode {
    HeaderNoncanonical,
    SyntaxSkipped,
    EntityRepeated,
    SchemaUnknown,
    DataScanCapped,
    GeometryPending,
    PropertiesPending,
    SpatialPending,
    UnitsUnrecognized,
    PlacementCycle,
    HierarchyCycle,
    GeometryUnsupported,
    GeometryInvalid,
    PropertyUnsupported,
    MaterialUnsupported,
    StyleUnsupported,
    MaterialValueClamped,
}
}

impl IfcLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::HeaderNoncanonical => (
                "header.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::SyntaxSkipped => ("syntax.skipped", LossTaxonomy::DecodeDiagnostic),
            Self::EntityRepeated => ("entity.repeated", LossTaxonomy::DecodeDiagnostic),
            Self::SchemaUnknown => ("schema.unknown", LossTaxonomy::DecodeDiagnostic),
            Self::DataScanCapped => ("data.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::GeometryPending => (
                "geometry.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::PropertiesPending => (
                "properties.decode-pending",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SpatialPending => (
                "spatial.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::UnitsUnrecognized => ("units.unrecognized", LossTaxonomy::DecodeDiagnostic),
            Self::PlacementCycle => ("placement.cycle", LossTaxonomy::DecodeDiagnostic),
            Self::HierarchyCycle => ("hierarchy.cycle", LossTaxonomy::DecodeDiagnostic),
            Self::GeometryUnsupported => {
                ("geometry.unsupported", LossTaxonomy::GeometryNotTransferred)
            }
            Self::GeometryInvalid => ("geometry.invalid", LossTaxonomy::GeometryNotTransferred),
            Self::PropertyUnsupported => {
                ("property.unsupported", LossTaxonomy::MetadataNotTransferred)
            }
            Self::MaterialUnsupported => {
                ("material.unsupported", LossTaxonomy::MetadataNotTransferred)
            }
            Self::StyleUnsupported => ("style.unsupported", LossTaxonomy::MetadataNotTransferred),
            Self::MaterialValueClamped => (
                "material.value-clamped",
                LossTaxonomy::MaterialNotTransferred,
            ),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "ifc" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::IfcLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (IfcLossCode::HeaderNoncanonical, "header.noncanonical"),
            (IfcLossCode::SyntaxSkipped, "syntax.skipped"),
            (IfcLossCode::EntityRepeated, "entity.repeated"),
            (IfcLossCode::SchemaUnknown, "schema.unknown"),
            (IfcLossCode::DataScanCapped, "data.scan-capped"),
            (IfcLossCode::GeometryPending, "geometry.decode-pending"),
            (IfcLossCode::PropertiesPending, "properties.decode-pending"),
            (IfcLossCode::SpatialPending, "spatial.decode-pending"),
            (IfcLossCode::UnitsUnrecognized, "units.unrecognized"),
            (IfcLossCode::PlacementCycle, "placement.cycle"),
            (IfcLossCode::HierarchyCycle, "hierarchy.cycle"),
            (IfcLossCode::GeometryUnsupported, "geometry.unsupported"),
            (IfcLossCode::GeometryInvalid, "geometry.invalid"),
            (IfcLossCode::PropertyUnsupported, "property.unsupported"),
            (IfcLossCode::MaterialUnsupported, "material.unsupported"),
            (IfcLossCode::StyleUnsupported, "style.unsupported"),
            (IfcLossCode::MaterialValueClamped, "material.value-clamped"),
        ];
        assert_eq!(IfcLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "ifc");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
