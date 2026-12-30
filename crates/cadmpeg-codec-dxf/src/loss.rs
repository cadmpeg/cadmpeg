// SPDX-License-Identifier: Apache-2.0
//! Stable `AutoCAD` `.dxf` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("dxf");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DxfLossCode {
    ContainerNoncanonical,
    MetadataUnreadable,
    CodepageUnsupported,
    BodyScanCapped,
    EntitiesPending,
    EntityDegenerate,
    BlockReferenceInvalid,
    AcisPending,
    AcisDecodeFailed,
    AcisDecodePartial,
    HatchFillNotTransferred,
    CurveUnbounded,
}
}

impl DxfLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::CodepageUnsupported => {
                ("codepage.unsupported", LossTaxonomy::MetadataNotTransferred)
            }
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::EntitiesPending => (
                "entities.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::EntityDegenerate => ("entity.degenerate", LossTaxonomy::GeometryNotTransferred),
            Self::BlockReferenceInvalid => (
                "block.reference-invalid",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::AcisPending => ("acis.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::AcisDecodeFailed => ("acis.decode-failed", LossTaxonomy::GeometryNotTransferred),
            Self::AcisDecodePartial => {
                ("acis.decode-partial", LossTaxonomy::GeometryNotTransferred)
            }
            Self::HatchFillNotTransferred => (
                "hatch.fill-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::CurveUnbounded => ("curve.unbounded", LossTaxonomy::GeometryNotTransferred),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "dxf" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::DxfLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (DxfLossCode::ContainerNoncanonical, "container.noncanonical"),
            (DxfLossCode::MetadataUnreadable, "metadata.unreadable"),
            (DxfLossCode::CodepageUnsupported, "codepage.unsupported"),
            (DxfLossCode::BodyScanCapped, "body.scan-capped"),
            (DxfLossCode::EntitiesPending, "entities.decode-pending"),
            (DxfLossCode::EntityDegenerate, "entity.degenerate"),
            (
                DxfLossCode::BlockReferenceInvalid,
                "block.reference-invalid",
            ),
            (DxfLossCode::AcisPending, "acis.decode-pending"),
            (DxfLossCode::AcisDecodeFailed, "acis.decode-failed"),
            (DxfLossCode::AcisDecodePartial, "acis.decode-partial"),
            (
                DxfLossCode::HatchFillNotTransferred,
                "hatch.fill-not-transferred",
            ),
            (DxfLossCode::CurveUnbounded, "curve.unbounded"),
        ];
        assert_eq!(DxfLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "dxf");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
