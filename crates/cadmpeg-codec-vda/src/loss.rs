// SPDX-License-Identifier: Apache-2.0
//! Stable DIN 66301 `VDA-FS` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("vda");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VdaLossCode {
    SyntaxNoncanonical,
    HeaderUnreadable,
    EntityInvalid,
    CurveDiscontinuous,
    SurfaceDiscontinuous,
    ConsNotTransferred,
    FaceTrimmingNotTransferred,
    HoleInsideHole,
    TopAdjacencyNotTransferred,
    StandaloneTransformNotTransferred,
    UnsupportedEntity,
    ScanCapped,
}
}

impl VdaLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::SyntaxNoncanonical => (
                "syntax.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderUnreadable => ("header.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::EntityInvalid => ("entity.invalid", LossTaxonomy::GeometryNotTransferred),
            Self::CurveDiscontinuous => {
                ("curve.discontinuous", LossTaxonomy::GeometryNotTransferred)
            }
            Self::SurfaceDiscontinuous => (
                "surface.discontinuous",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ConsNotTransferred => {
                ("cons.not-transferred", LossTaxonomy::GeometryNotTransferred)
            }
            Self::FaceTrimmingNotTransferred => (
                "face.trimming-not-transferred",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::HoleInsideHole => ("face.hole-inside-hole", LossTaxonomy::DecodeDiagnostic),
            Self::TopAdjacencyNotTransferred => (
                "top.adjacency-not-transferred",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::StandaloneTransformNotTransferred => (
                "tmat.standalone-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::UnsupportedEntity => ("entity.unsupported", LossTaxonomy::GeometryNotTransferred),
            Self::ScanCapped => ("scan.capped", LossTaxonomy::GeometryNotTransferred),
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

    use super::VdaLossCode;

    #[test]
    fn every_loss_code_spells_its_pinned_string() {
        let expected = [
            (VdaLossCode::SyntaxNoncanonical, "syntax.noncanonical"),
            (VdaLossCode::HeaderUnreadable, "header.unreadable"),
            (VdaLossCode::EntityInvalid, "entity.invalid"),
            (VdaLossCode::CurveDiscontinuous, "curve.discontinuous"),
            (VdaLossCode::SurfaceDiscontinuous, "surface.discontinuous"),
            (VdaLossCode::ConsNotTransferred, "cons.not-transferred"),
            (
                VdaLossCode::FaceTrimmingNotTransferred,
                "face.trimming-not-transferred",
            ),
            (VdaLossCode::HoleInsideHole, "face.hole-inside-hole"),
            (
                VdaLossCode::TopAdjacencyNotTransferred,
                "top.adjacency-not-transferred",
            ),
            (
                VdaLossCode::StandaloneTransformNotTransferred,
                "tmat.standalone-not-transferred",
            ),
            (VdaLossCode::UnsupportedEntity, "entity.unsupported"),
            (VdaLossCode::ScanCapped, "scan.capped"),
        ];
        assert_eq!(VdaLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "vda");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
