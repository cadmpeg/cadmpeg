// SPDX-License-Identifier: Apache-2.0
//! Stable Graphisoft `ArchiCAD` `.pln` / `.pla` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("pln");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlnLossCode {
    ContainerNoncanonical,
    CompressionUnreadable,
    BodyScanCapped,
    PreviewUnreadable,
    LegacyPending,
    DatabasePending,
}
}

impl PlnLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::CompressionUnreadable => (
                "compression.unreadable",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::PreviewUnreadable => ("preview.unreadable", LossTaxonomy::AssetNotTransferred),
            Self::LegacyPending => (
                "legacy.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DatabasePending => (
                "database.decode-pending",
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
        note.code.namespace() == "pln" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::PlnLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (PlnLossCode::ContainerNoncanonical, "container.noncanonical"),
            (PlnLossCode::CompressionUnreadable, "compression.unreadable"),
            (PlnLossCode::BodyScanCapped, "body.scan-capped"),
            (PlnLossCode::PreviewUnreadable, "preview.unreadable"),
            (PlnLossCode::LegacyPending, "legacy.decode-pending"),
            (PlnLossCode::DatabasePending, "database.decode-pending"),
        ];
        assert_eq!(PlnLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "pln");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
