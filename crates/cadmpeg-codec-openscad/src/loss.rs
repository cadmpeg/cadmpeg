// SPDX-License-Identifier: Apache-2.0
//! Stable `OpenSCAD` `.csg` and `.scad` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("openscad");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenScadLossCode {
    ContainerNoncanonical,
    BodyScanCapped,
    ExternalUnresolved,
    UnitsAssumed,
    ProceduralUnevaluated,
    OperationPending,
    MeshNoncanonical,
    AppearanceOpacityUnread,
}
}

impl OpenScadLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::ExternalUnresolved => (
                "external.unresolved",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::UnitsAssumed => (
                "document.units-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ProceduralUnevaluated => (
                "procedural.unevaluated",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::OperationPending => (
                "operation.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MeshNoncanonical => ("mesh.noncanonical", LossTaxonomy::GeometryNotTransferred),
            Self::AppearanceOpacityUnread => (
                "appearance.opacity-unread",
                LossTaxonomy::MaterialNotTransferred,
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
        note.code.namespace() == "openscad" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::OpenScadLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (
                OpenScadLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (OpenScadLossCode::BodyScanCapped, "body.scan-capped"),
            (OpenScadLossCode::ExternalUnresolved, "external.unresolved"),
            (OpenScadLossCode::UnitsAssumed, "document.units-assumed"),
            (
                OpenScadLossCode::ProceduralUnevaluated,
                "procedural.unevaluated",
            ),
            (
                OpenScadLossCode::OperationPending,
                "operation.decode-pending",
            ),
            (OpenScadLossCode::MeshNoncanonical, "mesh.noncanonical"),
            (
                OpenScadLossCode::AppearanceOpacityUnread,
                "appearance.opacity-unread",
            ),
        ];
        assert_eq!(OpenScadLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "openscad");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
