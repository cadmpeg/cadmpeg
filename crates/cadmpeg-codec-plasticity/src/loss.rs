// SPDX-License-Identifier: Apache-2.0
//! Stable Plasticity `.plasticity` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("plasticity");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlasticityLossCode {
    ContainerNoncanonical,
    ContainerUnknownChunk,
    ManifestUnreadable,
    HierarchyInvalid,
    BodyUnreadable,
    BodyPartial,
    BodyScanCapped,
    MaterialColorAssumed,
    MaterialColorRefused,
    ExtrasNotTransferred,
    PreviewUnreadable,
    SourceDialectUnverified,
}
}

impl PlasticityLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ContainerUnknownChunk => {
                ("container.unknown-chunk", LossTaxonomy::AssetNotTransferred)
            }
            Self::ManifestUnreadable => {
                ("manifest.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::HierarchyInvalid => ("hierarchy.invalid", LossTaxonomy::MetadataNotTransferred),
            Self::BodyUnreadable => ("body.unreadable", LossTaxonomy::MissingGeometryStream),
            Self::BodyPartial => ("body.partial", LossTaxonomy::GeometryNotTransferred),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::MaterialColorAssumed => {
                ("material.color-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::MaterialColorRefused => (
                "material.color-refused",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::ExtrasNotTransferred => {
                ("extras.not-transferred", LossTaxonomy::AssetNotTransferred)
            }
            Self::PreviewUnreadable => (
                "metadata.preview-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SourceDialectUnverified => (
                "source.dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        // A recovered container deviation is malformed input (CADIR §3.2).
        let floor = matches!(
            self,
            Self::ContainerNoncanonical | Self::SourceDialectUnverified
        )
        .then_some(Severity::Warning);
        let kind = NamespacedLossKind::new(NAMESPACE, code, taxonomy).with_strict_floor(floor);
        LossNote::new(LossKind::from(kind), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "plasticity" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::PlasticityLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (
                PlasticityLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (
                PlasticityLossCode::ContainerUnknownChunk,
                "container.unknown-chunk",
            ),
            (
                PlasticityLossCode::ManifestUnreadable,
                "manifest.unreadable",
            ),
            (PlasticityLossCode::HierarchyInvalid, "hierarchy.invalid"),
            (PlasticityLossCode::BodyUnreadable, "body.unreadable"),
            (PlasticityLossCode::BodyPartial, "body.partial"),
            (PlasticityLossCode::BodyScanCapped, "body.scan-capped"),
            (
                PlasticityLossCode::MaterialColorAssumed,
                "material.color-assumed",
            ),
            (
                PlasticityLossCode::MaterialColorRefused,
                "material.color-refused",
            ),
            (
                PlasticityLossCode::ExtrasNotTransferred,
                "extras.not-transferred",
            ),
            (
                PlasticityLossCode::PreviewUnreadable,
                "metadata.preview-unreadable",
            ),
            (
                PlasticityLossCode::SourceDialectUnverified,
                "source.dialect-unverified",
            ),
        ];
        assert_eq!(PlasticityLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "plasticity");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
