// SPDX-License-Identifier: Apache-2.0
//! Stable Autodesk Navisworks transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("nwd");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NwdLossCode {
    ContainerNoncanonical,
    HeaderUnreadable,
    StreamUnreadable,
    CompressedStreamCorrupt,
    PasswordProtected,
    ExpiryPresent,
    SceneGraphDecodePending,
    GeometryDecodePending,
    ViewpointsDecodePending,
    ClashTestsDecodePending,
    PropertyTablesDecodePending,
    ScanCapped,
    SourceDialectUnverified,
}
}

impl NwdLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderUnreadable => ("header.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::StreamUnreadable => ("stream.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::CompressedStreamCorrupt => (
                "compressed-stream.corrupt",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PasswordProtected => (
                "security.password-protected",
                LossTaxonomy::AssetNotTransferred,
            ),
            Self::ExpiryPresent => (
                "security.expiry-present",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SceneGraphDecodePending => (
                "scene-graph.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::GeometryDecodePending => (
                "geometry.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ViewpointsDecodePending => (
                "viewpoints.decode-pending",
                LossTaxonomy::AssetNotTransferred,
            ),
            Self::ClashTestsDecodePending => (
                "clash-tests.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::PropertyTablesDecodePending => (
                "property-tables.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ScanCapped => ("scan.capped", LossTaxonomy::MetadataNotTransferred),
            Self::SourceDialectUnverified => (
                "source.dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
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
        note.code.namespace() == NAMESPACE.as_str() && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::NwdLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (NwdLossCode::ContainerNoncanonical, "container.noncanonical"),
            (NwdLossCode::HeaderUnreadable, "header.unreadable"),
            (NwdLossCode::StreamUnreadable, "stream.unreadable"),
            (
                NwdLossCode::CompressedStreamCorrupt,
                "compressed-stream.corrupt",
            ),
            (
                NwdLossCode::PasswordProtected,
                "security.password-protected",
            ),
            (NwdLossCode::ExpiryPresent, "security.expiry-present"),
            (
                NwdLossCode::SceneGraphDecodePending,
                "scene-graph.decode-pending",
            ),
            (
                NwdLossCode::GeometryDecodePending,
                "geometry.decode-pending",
            ),
            (
                NwdLossCode::ViewpointsDecodePending,
                "viewpoints.decode-pending",
            ),
            (
                NwdLossCode::ClashTestsDecodePending,
                "clash-tests.decode-pending",
            ),
            (
                NwdLossCode::PropertyTablesDecodePending,
                "property-tables.decode-pending",
            ),
            (NwdLossCode::ScanCapped, "scan.capped"),
            (
                NwdLossCode::SourceDialectUnverified,
                "source.dialect-unverified",
            ),
        ];
        assert_eq!(NwdLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "nwd");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
