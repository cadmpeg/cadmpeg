// SPDX-License-Identifier: Apache-2.0
//! Stable `Vectorworks` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("vwx");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VwxLossCode {
    ContainerNoncanonical,
    LayoutUnsupported,
    BodyUnreadable,
    BodyScanCapped,
    RecordTruncated,
    RecordTreeAnomaly,
    SolidBodyUnreadable,
    SolidBodyPartial,
    SolidCacheMissing,
    BodiesPending,
    ScenePending,
}
}

impl VwxLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::LayoutUnsupported => {
                ("layout.unsupported", LossTaxonomy::SourceDialectUnverified)
            }
            Self::BodyUnreadable => ("body.unreadable", LossTaxonomy::MissingGeometryStream),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::RecordTruncated => ("record.truncated", LossTaxonomy::MissingGeometryStream),
            Self::RecordTreeAnomaly => (
                "record.tree-anomaly",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::SolidBodyUnreadable => {
                ("solid.body-unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::SolidBodyPartial => ("solid.body-partial", LossTaxonomy::DecodeDiagnostic),
            Self::SolidCacheMissing => {
                ("solid.cache-missing", LossTaxonomy::GeometryNotTransferred)
            }
            Self::BodiesPending => ("body.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::ScenePending => (
                "scene.decode-pending",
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
        note.code.namespace() == "vwx" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::VwxLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (VwxLossCode::ContainerNoncanonical, "container.noncanonical"),
            (VwxLossCode::LayoutUnsupported, "layout.unsupported"),
            (VwxLossCode::BodyUnreadable, "body.unreadable"),
            (VwxLossCode::BodyScanCapped, "body.scan-capped"),
            (VwxLossCode::RecordTruncated, "record.truncated"),
            (VwxLossCode::RecordTreeAnomaly, "record.tree-anomaly"),
            (VwxLossCode::SolidBodyUnreadable, "solid.body-unreadable"),
            (VwxLossCode::SolidBodyPartial, "solid.body-partial"),
            (VwxLossCode::SolidCacheMissing, "solid.cache-missing"),
            (VwxLossCode::BodiesPending, "body.decode-pending"),
            (VwxLossCode::ScenePending, "scene.decode-pending"),
        ];
        assert_eq!(VwxLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "vwx");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
