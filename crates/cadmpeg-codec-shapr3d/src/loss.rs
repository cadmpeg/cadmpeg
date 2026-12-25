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
    SketchesPending,
    ItemNameUnresolved,
    ItemPlacementAssumed,
    ItemPlacementUnresolved,
    MaterialDefinitionUnresolved,
    MaterialUnreadable,
    MaterialFaceUnresolved,
    MaterialColorSpaceAssumed,
    DocumentUnitsAssumed,
    FolderStructureNoncanonical,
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
            Self::SketchesPending => (
                "sketch.decode-pending",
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
            Self::DocumentUnitsAssumed => (
                "document.units-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::FolderStructureNoncanonical => {
                ("folder.noncanonical", LossTaxonomy::MetadataNotTransferred)
            }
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
    use cadmpeg_ir::report::loss::LossTaxonomy;

    #[test]
    fn pins_shapr3d_loss_codes_and_taxonomies() {
        let expected = [
            (
                Shapr3dLossCode::ContainerNoncanonical,
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            (
                Shapr3dLossCode::MetadataUnreadable,
                "metadata.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                Shapr3dLossCode::WorkspaceUnreadable,
                "workspace.unreadable",
                LossTaxonomy::MissingGeometryStream,
            ),
            (
                Shapr3dLossCode::WorkspaceScanCapped,
                "workspace.scan-capped",
                LossTaxonomy::DecodeDiagnostic,
            ),
            (
                Shapr3dLossCode::BodiesPending,
                "body.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            (
                Shapr3dLossCode::HistoryPending,
                "history.decode-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            (
                Shapr3dLossCode::SketchesPending,
                "sketch.decode-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            (
                Shapr3dLossCode::ItemNameUnresolved,
                "item.name-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                Shapr3dLossCode::ItemPlacementAssumed,
                "item.placement-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            (
                Shapr3dLossCode::ItemPlacementUnresolved,
                "item.placement-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            (
                Shapr3dLossCode::MaterialDefinitionUnresolved,
                "material.definition-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                Shapr3dLossCode::MaterialUnreadable,
                "material.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                Shapr3dLossCode::MaterialFaceUnresolved,
                "material.face-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                Shapr3dLossCode::MaterialColorSpaceAssumed,
                "material.color-space-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            (
                Shapr3dLossCode::DocumentUnitsAssumed,
                "document.units-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            (
                Shapr3dLossCode::FolderStructureNoncanonical,
                "folder.noncanonical",
                LossTaxonomy::MetadataNotTransferred,
            ),
        ];
        for (variant, code, taxonomy) in expected {
            let note = variant.note("pin");
            assert_eq!(note.code.namespace(), "shapr3d");
            assert_eq!(note.code.local_code(), code);
            assert_eq!(variant.descriptor().1, taxonomy);
            assert!(variant.matches(&note));
        }
    }
}
