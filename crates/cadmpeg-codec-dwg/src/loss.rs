// SPDX-License-Identifier: Apache-2.0
//! Stable `AutoCAD` `.dwg` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("dwg");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DwgLossCode {
    ContainerNoncanonical,
    SectionDirectoryUnreadable,
    SectionEncrypted,
    MetadataUnreadable,
    BodyScanCapped,
    ObjectsPending,
    AcisStoragePending,
}
}

impl DwgLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::SectionDirectoryUnreadable => (
                "section-directory.unreadable",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::SectionEncrypted => ("section.encrypted", LossTaxonomy::AssetNotTransferred),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::ObjectsPending => (
                "objects.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AcisStoragePending => (
                "acis-storage.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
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
        note.code.namespace() == "dwg" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::DwgLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (DwgLossCode::ContainerNoncanonical, "container.noncanonical"),
            (
                DwgLossCode::SectionDirectoryUnreadable,
                "section-directory.unreadable",
            ),
            (DwgLossCode::SectionEncrypted, "section.encrypted"),
            (DwgLossCode::MetadataUnreadable, "metadata.unreadable"),
            (DwgLossCode::BodyScanCapped, "body.scan-capped"),
            (DwgLossCode::ObjectsPending, "objects.decode-pending"),
            (
                DwgLossCode::AcisStoragePending,
                "acis-storage.decode-pending",
            ),
        ];
        assert_eq!(DwgLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "dwg");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
