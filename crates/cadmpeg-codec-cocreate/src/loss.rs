// SPDX-License-Identifier: Apache-2.0
//! Stable PTC Creo Elements/Direct (`CoCreate` / `OneSpace Designer`)
//! transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("cocreate");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoCreateLossCode {
    ContainerNoncanonical,
    HeaderUnreadable,
    MemberUnreadable,
    BrepDecodePending,
    AssemblyRelationsDecodePending,
    FeatureDirectModelingDecodePending,
    DrawingDecodePending,
    TransformUnreadable,
    PreviewDecodePending,
    ScanCapped,
}
}

impl CoCreateLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderUnreadable => ("header.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::MemberUnreadable => ("member.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::BrepDecodePending => {
                ("brep.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::AssemblyRelationsDecodePending => (
                "assembly-relations.decode-pending",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::FeatureDirectModelingDecodePending => (
                "feature-direct-modeling.decode-pending",
                LossTaxonomy::ParametricRecordOmitted,
            ),
            Self::DrawingDecodePending => (
                "drawing.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::TransformUnreadable => (
                "transform.unreadable",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::PreviewDecodePending => {
                ("preview.decode-pending", LossTaxonomy::AssetNotTransferred)
            }
            Self::ScanCapped => ("body.scan-capped", LossTaxonomy::MetadataNotTransferred),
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

    use super::CoCreateLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (
                CoCreateLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (CoCreateLossCode::HeaderUnreadable, "header.unreadable"),
            (CoCreateLossCode::MemberUnreadable, "member.unreadable"),
            (CoCreateLossCode::BrepDecodePending, "brep.decode-pending"),
            (
                CoCreateLossCode::AssemblyRelationsDecodePending,
                "assembly-relations.decode-pending",
            ),
            (
                CoCreateLossCode::FeatureDirectModelingDecodePending,
                "feature-direct-modeling.decode-pending",
            ),
            (
                CoCreateLossCode::DrawingDecodePending,
                "drawing.decode-pending",
            ),
            (
                CoCreateLossCode::TransformUnreadable,
                "transform.unreadable",
            ),
            (
                CoCreateLossCode::PreviewDecodePending,
                "preview.decode-pending",
            ),
            (CoCreateLossCode::ScanCapped, "body.scan-capped"),
        ];
        assert_eq!(CoCreateLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "cocreate");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
