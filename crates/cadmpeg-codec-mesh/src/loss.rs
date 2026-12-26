// SPDX-License-Identifier: Apache-2.0
//! Stable mesh transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("mesh");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshLossCode {
    SourceUnitAssumed,
    SourceMaterialOmitted,
    SourceFacetSkipped,
    WriterFaceUnmeshed,
    WriterFaceCoarse,
    WriterMeshOpen,
    WriterPlacementUnresolved,
}
}

impl MeshLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::SourceUnitAssumed => (
                "source.unit-assumed",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::SourceMaterialOmitted => (
                "source.material-omitted",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::SourceFacetSkipped => (
                "source.facet-skipped",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::WriterFaceUnmeshed => {
                ("writer.face-unmeshed", LossTaxonomy::GeometryNotTransferred)
            }
            Self::WriterFaceCoarse => (
                "writer.face-coarse",
                LossTaxonomy::GeometryAgreementSampled,
            ),
            Self::WriterMeshOpen => ("writer.mesh-open", LossTaxonomy::GeometryAgreementSampled),
            Self::WriterPlacementUnresolved => (
                "writer.placement-unresolved",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
        }
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }
}
