// SPDX-License-Identifier: Apache-2.0
//! Stable `IDX` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("idx");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdxLossCode {
    UnknownVersion,
    UnitAssumed,
    UnknownUnit,
    IncrementalTransaction,
    UnresolvedReference,
    CyclicHierarchy,
    InvalidTransform,
    UnsupportedGeometry,
    DegenerateGeometry,
    InvertedBounds,
    ZeroThicknessProfile,
    OpenContour,
    CutoutBooleanPending,
    KeepoutSemanticsNotModeled,
    ExternalModelUnresolved,
    EcadPropertiesUnmodeled,
    WorkCapped,
}
}

impl IdxLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::UnknownVersion => (
                "header.unknown-version",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::UnitAssumed => ("header.unit-assumed", LossTaxonomy::MetadataNotTransferred),
            Self::UnknownUnit => (
                "header.unknown-unit",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::IncrementalTransaction => (
                "transaction.incremental-not-modeled",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::UnresolvedReference => (
                "body.unresolved-reference",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::CyclicHierarchy => (
                "assembly.cyclic-hierarchy",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::InvalidTransform => (
                "assembly.invalid-transform",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::UnsupportedGeometry => (
                "geometry.unsupported-entity",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            Self::DegenerateGeometry => {
                ("geometry.degenerate", LossTaxonomy::SourceTopologyInvalid)
            }
            Self::InvertedBounds => (
                "geometry.inverted-bounds",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ZeroThicknessProfile => (
                "geometry.zero-thickness-profile",
                LossTaxonomy::TopologyGaugeSubstituted,
            ),
            Self::OpenContour => (
                "geometry.open-contour",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::CutoutBooleanPending => (
                "geometry.cutout-boolean-pending",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::KeepoutSemanticsNotModeled => (
                "ecad.keepout-semantics-not-modeled",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ExternalModelUnresolved => (
                "model.external-unresolved",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::EcadPropertiesUnmodeled => (
                "ecad.properties-unmodeled",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::WorkCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == NAMESPACE.as_str() && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::IdxLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (IdxLossCode::UnknownVersion, "header.unknown-version"),
            (IdxLossCode::UnitAssumed, "header.unit-assumed"),
            (IdxLossCode::UnknownUnit, "header.unknown-unit"),
            (
                IdxLossCode::IncrementalTransaction,
                "transaction.incremental-not-modeled",
            ),
            (
                IdxLossCode::UnresolvedReference,
                "body.unresolved-reference",
            ),
            (IdxLossCode::CyclicHierarchy, "assembly.cyclic-hierarchy"),
            (IdxLossCode::InvalidTransform, "assembly.invalid-transform"),
            (
                IdxLossCode::UnsupportedGeometry,
                "geometry.unsupported-entity",
            ),
            (IdxLossCode::DegenerateGeometry, "geometry.degenerate"),
            (IdxLossCode::InvertedBounds, "geometry.inverted-bounds"),
            (
                IdxLossCode::ZeroThicknessProfile,
                "geometry.zero-thickness-profile",
            ),
            (IdxLossCode::OpenContour, "geometry.open-contour"),
            (
                IdxLossCode::CutoutBooleanPending,
                "geometry.cutout-boolean-pending",
            ),
            (
                IdxLossCode::KeepoutSemanticsNotModeled,
                "ecad.keepout-semantics-not-modeled",
            ),
            (
                IdxLossCode::ExternalModelUnresolved,
                "model.external-unresolved",
            ),
            (
                IdxLossCode::EcadPropertiesUnmodeled,
                "ecad.properties-unmodeled",
            ),
            (IdxLossCode::WorkCapped, "body.scan-capped"),
        ];
        assert_eq!(IdxLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "idx");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
