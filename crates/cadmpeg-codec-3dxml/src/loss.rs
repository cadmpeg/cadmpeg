// SPDX-License-Identifier: Apache-2.0
//! Stable `3DXML` / `3DEXPERIENCE` `.3dxc` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("3dxml");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThreeDxmlLossCode {
    ContainerNoncanonical,
    ManifestUnreadable,
    RootDocumentMissing,
    RootDocumentUnreadable,
    BodyDecodePending,
    AssemblyDecodePending,
    MaterialDecodePending,
    AuthoredBrepOpaque,
    AuthoredTessellationOpaque,
    ProductStructureIncomplete,
    TessellationInvalid,
    TessellationLodOmitted,
    AppearanceAlphaRefused,
}
}

impl ThreeDxmlLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::AppearanceAlphaRefused => (
                "appearance.alpha-refused",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ManifestUnreadable => {
                ("manifest.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::RootDocumentMissing => {
                ("document.root-missing", LossTaxonomy::MissingGeometryStream)
            }
            Self::RootDocumentUnreadable => (
                "document.root-unreadable",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::BodyDecodePending => {
                ("body.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::AssemblyDecodePending => (
                "assembly.decode-pending",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::MaterialDecodePending => (
                "material.decode-pending",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::AuthoredBrepOpaque => {
                ("authored.brep-opaque", LossTaxonomy::GeometryNotTransferred)
            }
            Self::AuthoredTessellationOpaque => (
                "authored.tessellation-opaque",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ProductStructureIncomplete => (
                "assembly.structure-incomplete",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::TessellationInvalid => {
                ("tessellation.invalid", LossTaxonomy::GeometryNotTransferred)
            }
            Self::TessellationLodOmitted => (
                "tessellation.lod-omitted",
                LossTaxonomy::GeometryNotTransferred,
            ),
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

    use super::ThreeDxmlLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (
                ThreeDxmlLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (ThreeDxmlLossCode::ManifestUnreadable, "manifest.unreadable"),
            (
                ThreeDxmlLossCode::RootDocumentMissing,
                "document.root-missing",
            ),
            (
                ThreeDxmlLossCode::RootDocumentUnreadable,
                "document.root-unreadable",
            ),
            (ThreeDxmlLossCode::BodyDecodePending, "body.decode-pending"),
            (
                ThreeDxmlLossCode::AssemblyDecodePending,
                "assembly.decode-pending",
            ),
            (
                ThreeDxmlLossCode::MaterialDecodePending,
                "material.decode-pending",
            ),
            (
                ThreeDxmlLossCode::AuthoredBrepOpaque,
                "authored.brep-opaque",
            ),
            (
                ThreeDxmlLossCode::AuthoredTessellationOpaque,
                "authored.tessellation-opaque",
            ),
            (
                ThreeDxmlLossCode::ProductStructureIncomplete,
                "assembly.structure-incomplete",
            ),
            (
                ThreeDxmlLossCode::TessellationInvalid,
                "tessellation.invalid",
            ),
            (
                ThreeDxmlLossCode::TessellationLodOmitted,
                "tessellation.lod-omitted",
            ),
            (
                ThreeDxmlLossCode::AppearanceAlphaRefused,
                "appearance.alpha-refused",
            ),
        ];
        assert_eq!(ThreeDxmlLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "3dxml");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
