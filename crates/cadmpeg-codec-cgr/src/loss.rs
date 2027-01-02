// SPDX-License-Identifier: Apache-2.0
//! Stable CATIA `.cgr` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("cgr");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CgrLossCode {
    ContainerNoncanonical,
    DirectoryUnreadable,
    MetadataUnreadable,
    MetadataHeaderControlsOmitted,
    PreviewUnreadable,
    BodyScanCapped,
    SceneGraphPending,
    MeshPending,
    MaterialPending,
    SourceDialectUnverified,
}
}

impl CgrLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::DirectoryUnreadable => {
                ("directory.unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::MetadataHeaderControlsOmitted => (
                "metadata.header-controls-omitted",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::PreviewUnreadable => (
                "metadata.preview-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::SceneGraphPending => (
                "scene-graph.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::MeshPending => ("mesh.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::MaterialPending => (
                "material.decode-pending",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::SourceDialectUnverified => (
                "source.dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        // A recovered container deviation is malformed input (CADIR §3.2).
        let floor = matches!(
            self,
            Self::ContainerNoncanonical | Self::SourceDialectUnverified
        )
        .then_some(Severity::Warning);
        let kind = NamespacedLossKind::new(NAMESPACE, code, taxonomy).with_strict_floor(floor);
        LossNote::new(LossKind::from(kind), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "cgr" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::CgrLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (CgrLossCode::ContainerNoncanonical, "container.noncanonical"),
            (CgrLossCode::DirectoryUnreadable, "directory.unreadable"),
            (CgrLossCode::MetadataUnreadable, "metadata.unreadable"),
            (
                CgrLossCode::MetadataHeaderControlsOmitted,
                "metadata.header-controls-omitted",
            ),
            (
                CgrLossCode::PreviewUnreadable,
                "metadata.preview-unreadable",
            ),
            (CgrLossCode::BodyScanCapped, "body.scan-capped"),
            (CgrLossCode::SceneGraphPending, "scene-graph.decode-pending"),
            (CgrLossCode::MeshPending, "mesh.decode-pending"),
            (CgrLossCode::MaterialPending, "material.decode-pending"),
            (
                CgrLossCode::SourceDialectUnverified,
                "source.dialect-unverified",
            ),
        ];
        assert_eq!(CgrLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "cgr");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
