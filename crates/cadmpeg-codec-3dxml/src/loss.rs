// SPDX-License-Identifier: Apache-2.0
//! Stable `3DXML` transfer-loss vocabulary.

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
    AttributesNotTransferred,
    DocumentReferenceUnresolved,
    DocumentMemberUnreadable,
    StructureElementUnread,
    DocumentSectionNotTransferred,
    MaterialDecodePending,
    AuthoredBrepOpaque,
    AuthoredTessellationOpaque,
    BriefcaseStreamNotRead,
    ExactMeshDisagrees,
    ProductStructureIncomplete,
    TessellationInvalid,
    RepresentationContentUnread,
    TessellationLodOmitted,
    AppearanceAlphaRefused,
    ViewNotTransferred,
    ViewFrameAssumed,
    PreviewNotTransferred,
    ViewPropertyNotTransferred,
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
            Self::AttributesNotTransferred => (
                "attributes.not-transferred",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::DocumentReferenceUnresolved => (
                "document.reference-unresolved",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::DocumentMemberUnreadable => (
                "document.member-unreadable",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::StructureElementUnread => (
                "assembly.element-unread",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DocumentSectionNotTransferred => (
                "document.section-not-transferred",
                LossTaxonomy::ObjectRecordsUntransferred,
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
            Self::BriefcaseStreamNotRead => (
                "briefcase.stream-not-read",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ExactMeshDisagrees => {
                ("exact.mesh-disagrees", LossTaxonomy::GeometryNotTransferred)
            }
            Self::ProductStructureIncomplete => (
                "assembly.structure-incomplete",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::TessellationInvalid => {
                ("tessellation.invalid", LossTaxonomy::GeometryNotTransferred)
            }
            Self::RepresentationContentUnread => (
                "representation.content-unread",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::TessellationLodOmitted => (
                "tessellation.lod-omitted",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ViewNotTransferred => {
                ("view.not-transferred", LossTaxonomy::MetadataNotTransferred)
            }
            Self::ViewFrameAssumed => ("view.frame-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::PreviewNotTransferred => {
                ("preview.not-transferred", LossTaxonomy::AssetNotTransferred)
            }
            Self::ViewPropertyNotTransferred => (
                "view.property-not-transferred",
                LossTaxonomy::AppearanceReduced,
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
                ThreeDxmlLossCode::AttributesNotTransferred,
                "attributes.not-transferred",
            ),
            (
                ThreeDxmlLossCode::DocumentReferenceUnresolved,
                "document.reference-unresolved",
            ),
            (
                ThreeDxmlLossCode::DocumentMemberUnreadable,
                "document.member-unreadable",
            ),
            (
                ThreeDxmlLossCode::StructureElementUnread,
                "assembly.element-unread",
            ),
            (
                ThreeDxmlLossCode::DocumentSectionNotTransferred,
                "document.section-not-transferred",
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
                ThreeDxmlLossCode::BriefcaseStreamNotRead,
                "briefcase.stream-not-read",
            ),
            (
                ThreeDxmlLossCode::ExactMeshDisagrees,
                "exact.mesh-disagrees",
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
                ThreeDxmlLossCode::RepresentationContentUnread,
                "representation.content-unread",
            ),
            (
                ThreeDxmlLossCode::TessellationLodOmitted,
                "tessellation.lod-omitted",
            ),
            (
                ThreeDxmlLossCode::AppearanceAlphaRefused,
                "appearance.alpha-refused",
            ),
            (
                ThreeDxmlLossCode::ViewNotTransferred,
                "view.not-transferred",
            ),
            (ThreeDxmlLossCode::ViewFrameAssumed, "view.frame-assumed"),
            (
                ThreeDxmlLossCode::PreviewNotTransferred,
                "preview.not-transferred",
            ),
            (
                ThreeDxmlLossCode::ViewPropertyNotTransferred,
                "view.property-not-transferred",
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
