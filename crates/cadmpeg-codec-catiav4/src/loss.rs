// SPDX-License-Identifier: Apache-2.0
//! Stable CATIA V4 transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("catiav4");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatiaV4LossCode {
    ContainerNoncanonical,
    HeaderUnreadable,
    BodyScanCapped,
    GeometryPending,
    IndexPending,
}
}

impl CatiaV4LossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderUnreadable => ("header.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::GeometryPending => (
                "geometry.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::IndexPending => (
                "index.decode-pending",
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
        note.code.namespace() == "catiav4" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::CatiaV4LossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (
                CatiaV4LossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (CatiaV4LossCode::HeaderUnreadable, "header.unreadable"),
            (CatiaV4LossCode::BodyScanCapped, "body.scan-capped"),
            (CatiaV4LossCode::GeometryPending, "geometry.decode-pending"),
            (CatiaV4LossCode::IndexPending, "index.decode-pending"),
        ];
        assert_eq!(CatiaV4LossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "catiav4");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
