// SPDX-License-Identifier: Apache-2.0
//! Stable Bentley `MicroStation` DGN transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("dgn");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DgnLossCode {
    ContainerNoncanonical,
    MetadataUnreadable,
    PreviewUnreadable,
    BodyScanCapped,
    ElementsPending,
    ModelMetadataPending,
}
}

impl DgnLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::PreviewUnreadable => ("preview.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::ObjectRecordsUntransferred),
            Self::ElementsPending => (
                "elements.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ModelMetadataPending => (
                "models.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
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
        note.code.namespace() == "dgn" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::DgnLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (DgnLossCode::ContainerNoncanonical, "container.noncanonical"),
            (DgnLossCode::MetadataUnreadable, "metadata.unreadable"),
            (DgnLossCode::PreviewUnreadable, "preview.unreadable"),
            (DgnLossCode::BodyScanCapped, "body.scan-capped"),
            (DgnLossCode::ElementsPending, "elements.decode-pending"),
            (DgnLossCode::ModelMetadataPending, "models.decode-pending"),
        ];
        assert_eq!(DgnLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "dgn");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
