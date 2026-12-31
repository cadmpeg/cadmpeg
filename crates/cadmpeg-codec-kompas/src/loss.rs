// SPDX-License-Identifier: Apache-2.0
//! Stable ASCON KOMPAS-3D transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("kompas");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KompasLossCode {
    ContainerNoncanonical,
    ManifestUnreadable,
    MetadataUnreadable,
    C3dGeometryDecodePending,
    FeatureTreeDecodePending,
    SketchesDecodePending,
    DrawingViewsDecodePending,
    DrawingAnnotationsDecodePending,
    ExternalReferencesUnresolved,
    PreviewDecodePending,
    ScanCapped,
}
}

impl KompasLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ManifestUnreadable => {
                ("manifest.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::C3dGeometryDecodePending => (
                "c3d-geometry.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::FeatureTreeDecodePending => (
                "feature-tree.decode-pending",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchesDecodePending => (
                "sketches.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::DrawingViewsDecodePending => (
                "drawing-views.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::DrawingAnnotationsDecodePending => (
                "drawing-annotations.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ExternalReferencesUnresolved => (
                "references.external-unresolved",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::PreviewDecodePending => {
                ("preview.decode-pending", LossTaxonomy::AssetNotTransferred)
            }
            Self::ScanCapped => ("scan.capped", LossTaxonomy::MetadataNotTransferred),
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
        note.code.namespace() == NAMESPACE.as_str() && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::KompasLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (
                KompasLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (KompasLossCode::ManifestUnreadable, "manifest.unreadable"),
            (KompasLossCode::MetadataUnreadable, "metadata.unreadable"),
            (
                KompasLossCode::C3dGeometryDecodePending,
                "c3d-geometry.decode-pending",
            ),
            (
                KompasLossCode::FeatureTreeDecodePending,
                "feature-tree.decode-pending",
            ),
            (
                KompasLossCode::SketchesDecodePending,
                "sketches.decode-pending",
            ),
            (
                KompasLossCode::DrawingViewsDecodePending,
                "drawing-views.decode-pending",
            ),
            (
                KompasLossCode::DrawingAnnotationsDecodePending,
                "drawing-annotations.decode-pending",
            ),
            (
                KompasLossCode::ExternalReferencesUnresolved,
                "references.external-unresolved",
            ),
            (
                KompasLossCode::PreviewDecodePending,
                "preview.decode-pending",
            ),
            (KompasLossCode::ScanCapped, "scan.capped"),
        ];
        assert_eq!(KompasLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "kompas");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
