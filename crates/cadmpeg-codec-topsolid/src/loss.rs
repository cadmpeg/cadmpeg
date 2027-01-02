// SPDX-License-Identifier: Apache-2.0
//! Stable `TopSolid` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("topsolid");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TopSolidLossCode {
    ContainerNoncanonical,
    ManifestUnreadable,
    MetadataUnreadable,
    FeatureTreeDecodePending,
    BrepDecodePending,
    ParasolidBodyDecodePending,
    AssemblyConstraintsDecodePending,
    PdmPropertiesDecodePending,
    PreviewDecodePending,
    ScanCapped,
}
}

impl TopSolidLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ManifestUnreadable => {
                ("manifest.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::FeatureTreeDecodePending => (
                "feature-tree.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::BrepDecodePending => {
                ("brep.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::ParasolidBodyDecodePending => (
                "parasolid.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::AssemblyConstraintsDecodePending => (
                "assembly-constraints.decode-pending",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::PdmPropertiesDecodePending => (
                "pdm-properties.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::PreviewDecodePending => {
                ("preview.decode-pending", LossTaxonomy::AssetNotTransferred)
            }
            Self::ScanCapped => ("scan.capped", LossTaxonomy::MetadataNotTransferred),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        // A recovered container deviation is malformed input (CADIR §3.2).
        let floor = matches!(self, Self::ContainerNoncanonical).then_some(Severity::Warning);
        let kind = NamespacedLossKind::new(NAMESPACE, code, taxonomy).with_strict_floor(floor);
        LossNote::new(LossKind::from(kind), message)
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

    use super::TopSolidLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (
                TopSolidLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (TopSolidLossCode::ManifestUnreadable, "manifest.unreadable"),
            (TopSolidLossCode::MetadataUnreadable, "metadata.unreadable"),
            (
                TopSolidLossCode::FeatureTreeDecodePending,
                "feature-tree.decode-pending",
            ),
            (TopSolidLossCode::BrepDecodePending, "brep.decode-pending"),
            (
                TopSolidLossCode::ParasolidBodyDecodePending,
                "parasolid.decode-pending",
            ),
            (
                TopSolidLossCode::AssemblyConstraintsDecodePending,
                "assembly-constraints.decode-pending",
            ),
            (
                TopSolidLossCode::PdmPropertiesDecodePending,
                "pdm-properties.decode-pending",
            ),
            (
                TopSolidLossCode::PreviewDecodePending,
                "preview.decode-pending",
            ),
            (TopSolidLossCode::ScanCapped, "scan.capped"),
        ];
        assert_eq!(TopSolidLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "topsolid");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
