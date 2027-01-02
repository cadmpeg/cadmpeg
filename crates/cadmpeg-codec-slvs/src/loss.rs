// SPDX-License-Identifier: Apache-2.0
//! Stable `SolveSpace` `.slvs` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("slvs");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlvsLossCode {
    ContainerNoncanonical,
    RecordUnknown,
    BodyScanCapped,
    LinkUnresolved,
    DesignPending,
    ConstraintsPending,
    SurfacePending,
    HoleInsideHole,
    CurvePending,
    StylePending,
}
}

impl SlvsLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::RecordUnknown => ("record.unknown", LossTaxonomy::RecordNotTyped),
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::LinkUnresolved => ("link.unresolved", LossTaxonomy::AssemblyComponentsExternal),
            Self::DesignPending => (
                "design.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ConstraintsPending => (
                "constraints.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::SurfacePending => (
                "surface.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::HoleInsideHole => ("surface.hole-inside-hole", LossTaxonomy::DecodeDiagnostic),
            Self::CurvePending => ("curve.decode-pending", LossTaxonomy::GeometryNotTransferred),
            Self::StylePending => ("style.decode-pending", LossTaxonomy::MetadataNotTransferred),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }

    #[cfg(test)]
    pub(crate) fn matches(self, note: &LossNote) -> bool {
        let (code, _) = self.descriptor();
        note.code.namespace() == "slvs" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::SlvsLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (
                SlvsLossCode::ContainerNoncanonical,
                "container.noncanonical",
            ),
            (SlvsLossCode::RecordUnknown, "record.unknown"),
            (SlvsLossCode::BodyScanCapped, "body.scan-capped"),
            (SlvsLossCode::LinkUnresolved, "link.unresolved"),
            (SlvsLossCode::DesignPending, "design.decode-pending"),
            (
                SlvsLossCode::ConstraintsPending,
                "constraints.decode-pending",
            ),
            (SlvsLossCode::SurfacePending, "surface.decode-pending"),
            (SlvsLossCode::HoleInsideHole, "surface.hole-inside-hole"),
            (SlvsLossCode::CurvePending, "curve.decode-pending"),
            (SlvsLossCode::StylePending, "style.decode-pending"),
        ];
        assert_eq!(SlvsLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "slvs");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
