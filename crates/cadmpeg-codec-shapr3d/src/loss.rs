// SPDX-License-Identifier: Apache-2.0
//! Stable `Shapr3D` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("shapr3d");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shapr3dLossCode {
    ContainerNoncanonical,
    MetadataUnreadable,
    WorkspaceUnreadable,
    WorkspaceScanCapped,
    BodiesPending,
    HistoryPending,
    SketchRowUnreadable,
    SketchCurveUnsupported,
    SketchCurveUnverified,
    SketchCurveMissingRef,
    SketchPeriodicUnrolled,
    SketchConstraintNative,
    SketchVisibilityNotTransferred,
    SketchAuxTablesPending,
    SketchHistoryConstraintsPending,
    SketchHistoryRefsPending,
    SketchSymbolsGroupingPending,
    SketchScanCapped,
}
}

impl Shapr3dLossCode {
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
            Self::BodiesPending => ("body.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::HistoryPending => (
                "history.decode-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchRowUnreadable => ("sketch.row-unreadable", LossTaxonomy::DecodeDiagnostic),
            Self::SketchCurveUnsupported => (
                "sketch.curve-unsupported",
                LossTaxonomy::FeatureHistoryRetained,
            ),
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
            Self::SketchConstraintNative => (
                "sketch.constraint-native",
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
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "shapr3d" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use super::Shapr3dLossCode;

    #[test]
    fn pins_sketch_loss_code_spellings() {
        let cases = [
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
                Shapr3dLossCode::SketchConstraintNative,
                "sketch.constraint-native",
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
        for (code, expected) in cases {
            let note = code.note("test");
            assert_eq!(note.code.namespace(), "shapr3d");
            assert_eq!(note.code.local_code(), expected);
            assert!(code.matches(&note));
        }
    }
}
