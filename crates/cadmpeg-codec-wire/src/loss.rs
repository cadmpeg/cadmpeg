// SPDX-License-Identifier: Apache-2.0
//! Stable `Autodesk Alias` `.wire` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("wire");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WireLossCode {
    SourceDialectUnverified,
    ContainerNoncanonical,
    HeaderPrefixPending,
    MetadataPending,
    BodyPending,
}
}

impl WireLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::SourceDialectUnverified => (
                "source.dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderPrefixPending => (
                "header-prefix.decode-pending",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MetadataPending => (
                "metadata.decode-pending",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::BodyPending => (
                "body.decode-pending",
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
        note.code.namespace() == "wire" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::WireLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (
                WireLossCode::SourceDialectUnverified,
                "source.dialect-unverified",
            ),
            (
                WireLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (
                WireLossCode::HeaderPrefixPending,
                "header-prefix.decode-pending",
            ),
            (WireLossCode::MetadataPending, "metadata.decode-pending"),
            (WireLossCode::BodyPending, "body.decode-pending"),
        ];
        assert_eq!(WireLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "wire");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
