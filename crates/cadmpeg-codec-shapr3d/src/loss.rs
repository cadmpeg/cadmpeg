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
    HistoryNodeDamaged,
    HistoryStepNative,
    HistoryTreeIncomplete,
    HistoryVariablesPending,
    SketchesPending,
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
            Self::HistoryNodeDamaged => ("history.node-damaged", LossTaxonomy::DecodeDiagnostic),
            Self::HistoryStepNative => {
                ("history.step-native", LossTaxonomy::FeatureHistoryRetained)
            }
            Self::HistoryTreeIncomplete => {
                ("history.tree-incomplete", LossTaxonomy::DecodeDiagnostic)
            }
            Self::HistoryVariablesPending => (
                "history.variables-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchesPending => (
                "sketch.decode-pending",
                LossTaxonomy::FeatureHistoryRetained,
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
        note.code.namespace() == "shapr3d" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_history_loss_code_names() {
        let cases = [
            (Shapr3dLossCode::HistoryNodeDamaged, "history.node-damaged"),
            (Shapr3dLossCode::HistoryStepNative, "history.step-native"),
            (
                Shapr3dLossCode::HistoryTreeIncomplete,
                "history.tree-incomplete",
            ),
            (
                Shapr3dLossCode::HistoryVariablesPending,
                "history.variables-pending",
            ),
        ];
        for (code, expected) in cases {
            let note = code.note("pin");
            assert_eq!(note.code.namespace(), "shapr3d");
            assert_eq!(note.code.local_code(), expected);
            assert!(code.matches(&note));
        }
    }
}
