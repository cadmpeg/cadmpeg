// SPDX-License-Identifier: Apache-2.0
//! Stable C3D Labs geometric kernel transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("c3d");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum C3dLossCode {
    ContainerNoncanonical,
    HeaderUnreadable,
    SectionUnreadable,
    CompressedStreamCorrupt,
    BrepDecodePending,
    CurvesDecodePending,
    MeshDecodePending,
    AssemblyDecodePending,
    AttributesDecodePending,
    ScanCapped,
}
}

impl C3dLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderUnreadable => ("header.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::SectionUnreadable => ("section.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::CompressedStreamCorrupt => (
                "compressed-stream.corrupt",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::BrepDecodePending => {
                ("brep.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::CurvesDecodePending => (
                "curves.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MeshDecodePending => {
                ("mesh.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::AssemblyDecodePending => (
                "assembly.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AttributesDecodePending => (
                "attributes.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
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

    use super::C3dLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (C3dLossCode::ContainerNoncanonical, "container.noncanonical"),
            (C3dLossCode::HeaderUnreadable, "header.unreadable"),
            (C3dLossCode::SectionUnreadable, "section.unreadable"),
            (
                C3dLossCode::CompressedStreamCorrupt,
                "compressed-stream.corrupt",
            ),
            (C3dLossCode::BrepDecodePending, "brep.decode-pending"),
            (C3dLossCode::CurvesDecodePending, "curves.decode-pending"),
            (C3dLossCode::MeshDecodePending, "mesh.decode-pending"),
            (
                C3dLossCode::AssemblyDecodePending,
                "assembly.decode-pending",
            ),
            (
                C3dLossCode::AttributesDecodePending,
                "attributes.decode-pending",
            ),
            (C3dLossCode::ScanCapped, "scan.capped"),
        ];
        assert_eq!(C3dLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "c3d");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
