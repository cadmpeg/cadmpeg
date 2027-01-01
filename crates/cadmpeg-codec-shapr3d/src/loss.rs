// SPDX-License-Identifier: Apache-2.0
//! Stable `Shapr3D` transfer-loss vocabulary.

use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("shapr3d");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shapr3dLossCode {
    ContainerNoncanonical,
    MetadataUnreadable,
    WorkspaceUnreadable,
    WorkspaceScanCapped,
    BodyUnreadable,
    BodyPartial,
    BodyDeltaUnverified,
    BodyChunkIncomplete,
    BodyRevisionUncommitted,
    BodyTransformUnreadable,
    BodySourceUnsupported,
    DesignNameAmbiguous,
    HistoryExpressionPartial,
    HistoryExtrudeOptionPartial,
    HistoryNodeDamaged,
    HistoryOptionPartial,
    HistoryReferenceUnresolved,
    HistoryStepNative,
    HistoryTransformPartial,
    HistoryTreeIncomplete,
    ItemNameUnresolved,
    ItemPlacementAssumed,
    ItemPlacementUnresolved,
    MaterialDefinitionUnresolved,
    MaterialUnreadable,
    MaterialFaceUnresolved,
    MaterialColorSpaceAssumed,
    DocumentUnitsAssumed,
    DocumentUnitsUnreadable,
    FolderStructureNoncanonical,
    SketchRowUnreadable,
    SketchCurveUnsupported,
    SketchCurveUnverified,
    SketchCurveMissingRef,
    SketchPeriodicUnrolled,
    SketchSplineMagnitudeOmitted,
    SketchConstraintNative,
    SketchConstraintUnverified,
    SketchVisibilityNotTransferred,
    SketchAuxTablesPending,
    SketchHistoryConstraintsPending,
    SketchHistoryRefsPending,
    SketchSymbolsGroupingPending,
    SketchScanCapped,
}
}

impl Shapr3dLossCode {
    /// The value of `read`, or a loss of this code that says `failure` and the
    /// error. A resource limit and an I/O error end the decode.
    pub(crate) fn optional<T>(
        self,
        read: Result<T, CodecError>,
        failure: impl std::fmt::Display,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<T>, CodecError> {
        match read {
            Ok(value) => Ok(Some(value)),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
            Err(error) => {
                losses.push(self.note(format!("{failure}: {error}")));
                Ok(None)
            }
        }
    }

    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::WorkspaceUnreadable => {
                ("workspace.unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::WorkspaceScanCapped => ("workspace.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::BodyUnreadable => ("body.unreadable", LossTaxonomy::MissingGeometryStream),
            Self::BodyPartial => ("body.partial", LossTaxonomy::GeometryNotTransferred),
            Self::BodyDeltaUnverified => ("body.delta-unverified", LossTaxonomy::DecodeDiagnostic),
            Self::BodyChunkIncomplete => {
                ("body.chunk-incomplete", LossTaxonomy::MissingGeometryStream)
            }
            Self::BodyRevisionUncommitted => {
                ("body.revision-uncommitted", LossTaxonomy::DecodeDiagnostic)
            }
            Self::BodyTransformUnreadable => (
                "body.transform-unreadable",
                LossTaxonomy::BodyTransformNotApplied,
            ),
            Self::BodySourceUnsupported => (
                "body.source-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::DesignNameAmbiguous => (
                "design.name-ambiguous",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::HistoryExpressionPartial => (
                "history.expression-partial",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::HistoryOptionPartial => (
                "history.option-partial",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::HistoryExtrudeOptionPartial => (
                "history.extrude-option-partial",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::HistoryNodeDamaged => ("history.node-damaged", LossTaxonomy::DecodeDiagnostic),
            Self::HistoryReferenceUnresolved => (
                "history.reference-unresolved",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::HistoryStepNative => {
                ("history.step-native", LossTaxonomy::FeatureHistoryRetained)
            }
            Self::HistoryTransformPartial => (
                "history.transform-partial",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::HistoryTreeIncomplete => {
                ("history.tree-incomplete", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SketchRowUnreadable => ("sketch.row-unreadable", LossTaxonomy::DecodeDiagnostic),
            Self::SketchCurveUnsupported => (
                "sketch.curve-unsupported",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::ItemNameUnresolved => {
                ("item.name-unresolved", LossTaxonomy::MetadataNotTransferred)
            }
            Self::ItemPlacementAssumed => (
                "item.placement-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ItemPlacementUnresolved => (
                "item.placement-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MaterialDefinitionUnresolved => (
                "material.definition-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MaterialUnreadable => {
                ("material.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::MaterialFaceUnresolved => (
                "material.face-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MaterialColorSpaceAssumed => (
                "material.color-space-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::DocumentUnitsUnreadable => (
                "document.units-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DocumentUnitsAssumed => (
                "document.units-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::FolderStructureNoncanonical => {
                ("folder.noncanonical", LossTaxonomy::MetadataNotTransferred)
            }
            Self::SketchCurveUnverified => (
                "sketch.curve-unverified",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchCurveMissingRef => (
                "sketch.curve-missing-ref",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchPeriodicUnrolled => (
                "sketch.periodic-unroll-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::SketchSplineMagnitudeOmitted => (
                "sketch.spline-magnitude-omitted",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchConstraintNative => (
                "sketch.constraint-native",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchConstraintUnverified => (
                "sketch.constraint-unverified",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchVisibilityNotTransferred => (
                "sketch.visibility-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SketchAuxTablesPending => (
                "sketch.aux-tables-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchHistoryConstraintsPending => (
                "sketch.history-constraints-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchHistoryRefsPending => (
                "sketch.history-refs-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchSymbolsGroupingPending => (
                "sketch.symbols-grouping-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchScanCapped => ("sketch.scan-capped", LossTaxonomy::DecodeDiagnostic),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        // A recovered container deviation is malformed input (CADIR §3.2).
        let floor = matches!(self, Self::ContainerNoncanonical).then_some(Severity::Warning);
        let kind = NamespacedLossKind::new(NAMESPACE, code, taxonomy).with_strict_floor(floor);
        LossNote::new(LossKind::from(kind), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "shapr3d" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::Shapr3dLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (
                Shapr3dLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (Shapr3dLossCode::MetadataUnreadable, "metadata.unreadable"),
            (Shapr3dLossCode::WorkspaceUnreadable, "workspace.unreadable"),
            (
                Shapr3dLossCode::WorkspaceScanCapped,
                "workspace.scan-capped",
            ),
            (Shapr3dLossCode::BodyUnreadable, "body.unreadable"),
            (Shapr3dLossCode::BodyPartial, "body.partial"),
            (
                Shapr3dLossCode::BodyDeltaUnverified,
                "body.delta-unverified",
            ),
            (
                Shapr3dLossCode::BodyChunkIncomplete,
                "body.chunk-incomplete",
            ),
            (
                Shapr3dLossCode::BodyRevisionUncommitted,
                "body.revision-uncommitted",
            ),
            (
                Shapr3dLossCode::BodyTransformUnreadable,
                "body.transform-unreadable",
            ),
            (
                Shapr3dLossCode::BodySourceUnsupported,
                "body.source-unsupported",
            ),
            (
                Shapr3dLossCode::DesignNameAmbiguous,
                "design.name-ambiguous",
            ),
            (
                Shapr3dLossCode::HistoryExpressionPartial,
                "history.expression-partial",
            ),
            (
                Shapr3dLossCode::HistoryExtrudeOptionPartial,
                "history.extrude-option-partial",
            ),
            (Shapr3dLossCode::HistoryNodeDamaged, "history.node-damaged"),
            (
                Shapr3dLossCode::HistoryOptionPartial,
                "history.option-partial",
            ),
            (
                Shapr3dLossCode::HistoryReferenceUnresolved,
                "history.reference-unresolved",
            ),
            (Shapr3dLossCode::HistoryStepNative, "history.step-native"),
            (
                Shapr3dLossCode::HistoryTransformPartial,
                "history.transform-partial",
            ),
            (
                Shapr3dLossCode::HistoryTreeIncomplete,
                "history.tree-incomplete",
            ),
            (Shapr3dLossCode::ItemNameUnresolved, "item.name-unresolved"),
            (
                Shapr3dLossCode::ItemPlacementAssumed,
                "item.placement-assumed",
            ),
            (
                Shapr3dLossCode::ItemPlacementUnresolved,
                "item.placement-unresolved",
            ),
            (
                Shapr3dLossCode::MaterialDefinitionUnresolved,
                "material.definition-unresolved",
            ),
            (Shapr3dLossCode::MaterialUnreadable, "material.unreadable"),
            (
                Shapr3dLossCode::MaterialFaceUnresolved,
                "material.face-unresolved",
            ),
            (
                Shapr3dLossCode::MaterialColorSpaceAssumed,
                "material.color-space-assumed",
            ),
            (
                Shapr3dLossCode::DocumentUnitsAssumed,
                "document.units-assumed",
            ),
            (
                Shapr3dLossCode::DocumentUnitsUnreadable,
                "document.units-unreadable",
            ),
            (
                Shapr3dLossCode::FolderStructureNoncanonical,
                "folder.noncanonical",
            ),
            (
                Shapr3dLossCode::SketchRowUnreadable,
                "sketch.row-unreadable",
            ),
            (
                Shapr3dLossCode::SketchCurveUnsupported,
                "sketch.curve-unsupported",
            ),
            (
                Shapr3dLossCode::SketchCurveUnverified,
                "sketch.curve-unverified",
            ),
            (
                Shapr3dLossCode::SketchCurveMissingRef,
                "sketch.curve-missing-ref",
            ),
            (
                Shapr3dLossCode::SketchPeriodicUnrolled,
                "sketch.periodic-unroll-assumed",
            ),
            (
                Shapr3dLossCode::SketchSplineMagnitudeOmitted,
                "sketch.spline-magnitude-omitted",
            ),
            (
                Shapr3dLossCode::SketchConstraintNative,
                "sketch.constraint-native",
            ),
            (
                Shapr3dLossCode::SketchConstraintUnverified,
                "sketch.constraint-unverified",
            ),
            (
                Shapr3dLossCode::SketchVisibilityNotTransferred,
                "sketch.visibility-not-transferred",
            ),
            (
                Shapr3dLossCode::SketchAuxTablesPending,
                "sketch.aux-tables-pending",
            ),
            (
                Shapr3dLossCode::SketchHistoryConstraintsPending,
                "sketch.history-constraints-pending",
            ),
            (
                Shapr3dLossCode::SketchHistoryRefsPending,
                "sketch.history-refs-pending",
            ),
            (
                Shapr3dLossCode::SketchSymbolsGroupingPending,
                "sketch.symbols-grouping-pending",
            ),
            (Shapr3dLossCode::SketchScanCapped, "sketch.scan-capped"),
        ];
        assert_eq!(Shapr3dLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "shapr3d");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
