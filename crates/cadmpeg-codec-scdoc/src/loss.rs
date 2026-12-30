// SPDX-License-Identifier: Apache-2.0
//! Stable `SpaceClaim` / Discovery (`scdoc`) transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("scdoc");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScdocLossCode {
    ContainerNoncanonical,
    DocumentUnreadable,
    MetadataUnreadable,
    BodyDecodePending,
    FacetsDecodePending,
    AssemblyDecodePending,
    SelectionDecodePending,
    SimulationDecodePending,
}
}

impl ScdocLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::DocumentUnreadable => {
                ("document.unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::BodyDecodePending => {
                ("body.decode-pending", LossTaxonomy::GeometryNotTransferred)
            }
            Self::FacetsDecodePending => (
                "facets.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::AssemblyDecodePending => (
                "assembly.decode-pending",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::SelectionDecodePending => (
                "selection.decode-pending",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SimulationDecodePending => (
                "simulation.decode-pending",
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
        note.code.namespace() == NAMESPACE.as_str() && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::ScdocLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (
                ScdocLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (ScdocLossCode::DocumentUnreadable, "document.unreadable"),
            (ScdocLossCode::MetadataUnreadable, "metadata.unreadable"),
            (ScdocLossCode::BodyDecodePending, "body.decode-pending"),
            (ScdocLossCode::FacetsDecodePending, "facets.decode-pending"),
            (
                ScdocLossCode::AssemblyDecodePending,
                "assembly.decode-pending",
            ),
            (
                ScdocLossCode::SelectionDecodePending,
                "selection.decode-pending",
            ),
            (
                ScdocLossCode::SimulationDecodePending,
                "simulation.decode-pending",
            ),
        ];
        assert_eq!(ScdocLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "scdoc");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
