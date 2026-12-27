// SPDX-License-Identifier: Apache-2.0
//! Stable `SketchUp` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("skp");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkpLossCode {
    ContainerNoncanonical,
    VersionMapUnreadable,
    VersionMapCapped,
    MetadataUnreadable,
    MetadataScanCapped,
    ThumbnailUnreadable,
    ModelStreamUnreadable,
    ModelScanCapped,
    RecordMalformed,
    RecordUnsupported,
    DanglingReference,
    DefinitionCycle,
    NestingLimit,
    MaterialXmlUnreadable,
    TextureUnreadable,
    GeometryPending,
    AppearancePending,
}
}

impl SkpLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::VersionMapUnreadable => (
                "header.version-map-unreadable",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::VersionMapCapped => ("header.version-map-capped", LossTaxonomy::DecodeDiagnostic),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::MetadataScanCapped => ("metadata.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::ThumbnailUnreadable => {
                ("thumbnail.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::ModelStreamUnreadable => {
                ("model.unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::ModelScanCapped => ("model.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::RecordMalformed => ("model.record-malformed", LossTaxonomy::DecodeDiagnostic),
            Self::RecordUnsupported => (
                "model.record-unsupported",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DanglingReference => ("model.dangling-reference", LossTaxonomy::DecodeDiagnostic),
            Self::DefinitionCycle => ("model.definition-cycle", LossTaxonomy::DecodeDiagnostic),
            Self::NestingLimit => ("model.nesting-limit", LossTaxonomy::DecodeDiagnostic),
            Self::MaterialXmlUnreadable => (
                "material.xml-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::TextureUnreadable => (
                "material.texture-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::GeometryPending => (
                "geometry.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::AppearancePending => (
                "appearance.decode-pending",
                LossTaxonomy::MetadataNotTransferred,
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
        note.code.namespace() == "skp" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::SkpLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (SkpLossCode::ContainerNoncanonical, "container.noncanonical"),
            (
                SkpLossCode::VersionMapUnreadable,
                "header.version-map-unreadable",
            ),
            (SkpLossCode::VersionMapCapped, "header.version-map-capped"),
            (SkpLossCode::MetadataUnreadable, "metadata.unreadable"),
            (SkpLossCode::MetadataScanCapped, "metadata.scan-capped"),
            (SkpLossCode::ThumbnailUnreadable, "thumbnail.unreadable"),
            (SkpLossCode::ModelStreamUnreadable, "model.unreadable"),
            (SkpLossCode::ModelScanCapped, "model.scan-capped"),
            (SkpLossCode::RecordMalformed, "model.record-malformed"),
            (SkpLossCode::RecordUnsupported, "model.record-unsupported"),
            (SkpLossCode::DanglingReference, "model.dangling-reference"),
            (SkpLossCode::DefinitionCycle, "model.definition-cycle"),
            (SkpLossCode::NestingLimit, "model.nesting-limit"),
            (
                SkpLossCode::MaterialXmlUnreadable,
                "material.xml-unreadable",
            ),
            (
                SkpLossCode::TextureUnreadable,
                "material.texture-unreadable",
            ),
            (SkpLossCode::GeometryPending, "geometry.decode-pending"),
            (SkpLossCode::AppearancePending, "appearance.decode-pending"),
        ];
        assert_eq!(SkpLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "skp");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
