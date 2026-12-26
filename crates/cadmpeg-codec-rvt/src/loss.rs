// SPDX-License-Identifier: Apache-2.0
//! Stable Autodesk Revit transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("rvt");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RvtLossCode {
    ContainerNoncanonical,
    BasicFileInfoUnreadable,
    PartAtomUnreadable,
    TransmissionDataUnreadable,
    PreviewUnreadable,
    GlobalTablesPending,
    PartitionsPending,
    ExternalReferencesPending,
}
}

impl RvtLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::BasicFileInfoUnreadable => (
                "basic-file-info.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PartAtomUnreadable => {
                ("part-atom.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::TransmissionDataUnreadable => (
                "transmission-data.unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PreviewUnreadable => ("preview.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::GlobalTablesPending => (
                "global.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::PartitionsPending => (
                "partitions.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ExternalReferencesPending => (
                "references.decode-pending",
                LossTaxonomy::AssemblyComponentsExternal,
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
        note.code.namespace() == "rvt" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::RvtLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (RvtLossCode::ContainerNoncanonical, "container.noncanonical"),
            (
                RvtLossCode::BasicFileInfoUnreadable,
                "basic-file-info.unreadable",
            ),
            (RvtLossCode::PartAtomUnreadable, "part-atom.unreadable"),
            (
                RvtLossCode::TransmissionDataUnreadable,
                "transmission-data.unreadable",
            ),
            (RvtLossCode::PreviewUnreadable, "preview.unreadable"),
            (RvtLossCode::GlobalTablesPending, "global.decode-pending"),
            (RvtLossCode::PartitionsPending, "partitions.decode-pending"),
            (
                RvtLossCode::ExternalReferencesPending,
                "references.decode-pending",
            ),
        ];
        assert_eq!(RvtLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "rvt");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
