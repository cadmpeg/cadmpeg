// SPDX-License-Identifier: Apache-2.0
//! Stable Autodesk `DWF` / `DWFx` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("dwf");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DwfLossCode {
    ContainerNoncanonical,
    ManifestUnreadable,
    DescriptorUnreadable,
    MetadataUnreadable,
    W2dGeometryDecodePending,
    W3dGeometryDecodePending,
    XpsGeometryDecodePending,
    ObjectDataDecodePending,
    ThumbnailDecodePending,
    SectionScanCapped,
}
}

impl DwfLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ManifestUnreadable => {
                ("manifest.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::DescriptorUnreadable => (
                "descriptor.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::W2dGeometryDecodePending => {
                ("w2d.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::W3dGeometryDecodePending => {
                ("w3d.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::XpsGeometryDecodePending => {
                ("xps.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::ObjectDataDecodePending => (
                "object-data.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ThumbnailDecodePending => (
                "thumbnail.decode-pending",
                LossTaxonomy::AssetNotTransferred,
            ),
            Self::SectionScanCapped => {
                ("section.scan-capped", LossTaxonomy::MetadataNotTransferred)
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
        note.code.namespace() == NAMESPACE.as_str() && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::DwfLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (DwfLossCode::ContainerNoncanonical, "container.noncanonical"),
            (DwfLossCode::ManifestUnreadable, "manifest.unreadable"),
            (DwfLossCode::DescriptorUnreadable, "descriptor.unreadable"),
            (DwfLossCode::MetadataUnreadable, "metadata.unreadable"),
            (DwfLossCode::W2dGeometryDecodePending, "w2d.decode-pending"),
            (DwfLossCode::W3dGeometryDecodePending, "w3d.decode-pending"),
            (DwfLossCode::XpsGeometryDecodePending, "xps.decode-pending"),
            (
                DwfLossCode::ObjectDataDecodePending,
                "object-data.decode-pending",
            ),
            (
                DwfLossCode::ThumbnailDecodePending,
                "thumbnail.decode-pending",
            ),
            (DwfLossCode::SectionScanCapped, "section.scan-capped"),
        ];
        assert_eq!(DwfLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "dwf");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
