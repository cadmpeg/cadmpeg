// SPDX-License-Identifier: Apache-2.0
//! Stable ISO 23952 QIF transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("qif");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QifLossCode {
    DialectUnverified,
    DocumentUnreadable,
    UnitsAssumed,
    UnitsUnrecognized,
    ProductReferenceUnresolved,
    ProductCycleBroken,
    ExternalReferenceUnresolved,
    TransformInvalid,
    MeshInvalid,
    BinaryMeshPending,
    PointCloudInvalid,
    BrepDecodePending,
    PmiDecodePending,
    MetrologyDecodePending,
    InventoryCapped,
    PlanReferenceUnresolved,
    FixtureReferenceUnresolved,
    DeviceReferenceUnresolved,
    StatisticExclusionInvalid,
    ActualComponentInvalid,
    RevisionMismatch,
    ExternalItemMismatch,
    SchemaDependencyUnresolved,
    SignatureNotVerified,
    SharedQpidConflict,
    AppearanceUnreadable,
    TextCharactersOmitted,
}
}

impl QifLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::DialectUnverified => (
                "source.dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::DocumentUnreadable => {
                ("document.unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::UnitsAssumed => ("units.assumed-millimeters", LossTaxonomy::DecodeDiagnostic),
            Self::UnitsUnrecognized => ("units.unrecognized", LossTaxonomy::DecodeDiagnostic),
            Self::ProductReferenceUnresolved => (
                "product.reference-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::ProductCycleBroken => {
                ("product.cycle-broken", LossTaxonomy::SourceTopologyInvalid)
            }
            Self::ExternalReferenceUnresolved => (
                "product.external-reference-unresolved",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::TransformInvalid => (
                "product.transform-invalid",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::MeshInvalid => ("mesh.invalid", LossTaxonomy::GeometryNotTransferred),
            Self::BinaryMeshPending => (
                "mesh.binary-decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::PointCloudInvalid => {
                ("point-cloud.invalid", LossTaxonomy::GeometryNotTransferred)
            }
            Self::BrepDecodePending => {
                ("brep.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::PmiDecodePending => ("pmi.decode-pending", LossTaxonomy::PmiOmitted),
            Self::MetrologyDecodePending => (
                "metrology.decode-pending",
                LossTaxonomy::ProcessRecordOmitted,
            ),
            Self::InventoryCapped => ("document.inventory-capped", LossTaxonomy::DecodeDiagnostic),
            Self::PlanReferenceUnresolved => (
                "plan.reference-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::FixtureReferenceUnresolved => (
                "resource.fixture-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::DeviceReferenceUnresolved => (
                "resource.device-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::StatisticExclusionInvalid => (
                "statistics.exclusion-invalid",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::ActualComponentInvalid => (
                "results.actual-component-invalid",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::RevisionMismatch => ("results.revision-mismatch", LossTaxonomy::DecodeDiagnostic),
            Self::ExternalItemMismatch => (
                "results.external-item-mismatch",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::SchemaDependencyUnresolved => (
                "validation.schema-dependency-unresolved",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SignatureNotVerified => (
                "document.signature-not-verified",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AppearanceUnreadable => (
                "appearance.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SharedQpidConflict => (
                "document.shared-qpid-conflict",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::TextCharactersOmitted => (
                "text.characters-omitted",
                LossTaxonomy::AttributesNotTransferred,
            ),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        self.matches_kind(&note.code)
    }

    #[cfg(test)]
    pub(crate) fn matches_kind(self, kind: &LossKind) -> bool {
        let (code, _) = self.descriptor();
        kind.namespace() == NAMESPACE.as_str() && kind.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::QifLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (QifLossCode::DialectUnverified, "source.dialect-unverified"),
            (QifLossCode::DocumentUnreadable, "document.unreadable"),
            (QifLossCode::UnitsAssumed, "units.assumed-millimeters"),
            (QifLossCode::UnitsUnrecognized, "units.unrecognized"),
            (
                QifLossCode::ProductReferenceUnresolved,
                "product.reference-unresolved",
            ),
            (QifLossCode::ProductCycleBroken, "product.cycle-broken"),
            (
                QifLossCode::ExternalReferenceUnresolved,
                "product.external-reference-unresolved",
            ),
            (QifLossCode::TransformInvalid, "product.transform-invalid"),
            (QifLossCode::MeshInvalid, "mesh.invalid"),
            (QifLossCode::BinaryMeshPending, "mesh.binary-decode-pending"),
            (QifLossCode::PointCloudInvalid, "point-cloud.invalid"),
            (QifLossCode::BrepDecodePending, "brep.decode-pending"),
            (QifLossCode::PmiDecodePending, "pmi.decode-pending"),
            (
                QifLossCode::MetrologyDecodePending,
                "metrology.decode-pending",
            ),
            (QifLossCode::InventoryCapped, "document.inventory-capped"),
            (
                QifLossCode::PlanReferenceUnresolved,
                "plan.reference-unresolved",
            ),
            (
                QifLossCode::FixtureReferenceUnresolved,
                "resource.fixture-unresolved",
            ),
            (
                QifLossCode::DeviceReferenceUnresolved,
                "resource.device-unresolved",
            ),
            (
                QifLossCode::StatisticExclusionInvalid,
                "statistics.exclusion-invalid",
            ),
            (
                QifLossCode::ActualComponentInvalid,
                "results.actual-component-invalid",
            ),
            (QifLossCode::RevisionMismatch, "results.revision-mismatch"),
            (
                QifLossCode::ExternalItemMismatch,
                "results.external-item-mismatch",
            ),
            (
                QifLossCode::SchemaDependencyUnresolved,
                "validation.schema-dependency-unresolved",
            ),
            (
                QifLossCode::SignatureNotVerified,
                "document.signature-not-verified",
            ),
            (
                QifLossCode::SharedQpidConflict,
                "document.shared-qpid-conflict",
            ),
            (QifLossCode::AppearanceUnreadable, "appearance.unreadable"),
            (
                QifLossCode::TextCharactersOmitted,
                "text.characters-omitted",
            ),
        ];
        assert_eq!(QifLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "qif");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
