// SPDX-License-Identifier: Apache-2.0
//! Stable Kubotek `KeyCreator` / CADKEY (`.ckd`) transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{
    LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind,
};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("ckd");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CkdLossCode {
    ContainerNoncanonical,
    HeaderUnreadable,
    MetadataUnreadable,
    EntityTablesDecodePending,
    AcisBrepDecodePending,
    LayersDecodePending,
    LayoutsDecodePending,
    NotesDecodePending,
    ScanCapped,
}
}

impl CkdLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderUnreadable => ("header.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::EntityTablesDecodePending => (
                "entity-tables.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AcisBrepDecodePending => (
                "acis-brep.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::LayersDecodePending => (
                "layers.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::LayoutsDecodePending => {
                ("layouts.decode-pending", LossTaxonomy::AssetNotTransferred)
            }
            Self::NotesDecodePending => (
                "notes.decode-pending",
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

    use super::CkdLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (CkdLossCode::ContainerNoncanonical, "container.noncanonical"),
            (CkdLossCode::HeaderUnreadable, "header.unreadable"),
            (CkdLossCode::MetadataUnreadable, "metadata.unreadable"),
            (
                CkdLossCode::EntityTablesDecodePending,
                "entity-tables.decode-pending",
            ),
            (
                CkdLossCode::AcisBrepDecodePending,
                "acis-brep.decode-pending",
            ),
            (CkdLossCode::LayersDecodePending, "layers.decode-pending"),
            (CkdLossCode::LayoutsDecodePending, "layouts.decode-pending"),
            (CkdLossCode::NotesDecodePending, "notes.decode-pending"),
            (CkdLossCode::ScanCapped, "scan.capped"),
        ];
        assert_eq!(CkdLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "ckd");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
