// SPDX-License-Identifier: Apache-2.0
//! Stable mesh transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("mesh");

cadmpeg_ir::loss_codes! {
/// The losses of the mesh codecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshLossCode {
    /// The file states no unit.
    SourceUnitAssumed,
    /// The file states materials or colors.
    SourceMaterialOmitted,
    /// A facet names an absent or non-finite vertex.
    SourceFacetSkipped,
    /// Triangles became curved faces or features that the file does not state.
    SourceShapeRecognized,
    /// A mesh has too many triangles for the search for curved faces.
    SourceShapeNotSearched,
    /// A mesh gives no body.
    SourceMeshSkipped,
    /// A face does not mesh.
    WriterFaceUnmeshed,
    /// A face is coarser than the limits.
    WriterFaceCoarse,
    /// A solid gives a mesh that is not closed.
    WriterMeshOpen,
    /// The occurrences do not resolve to placements.
    WriterPlacementUnresolved,
    /// An occurrence states no placement.
    WriterPlacementAssumed,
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
            Self::SourceShapeRecognized => (
                "source.shape-recognized",
                LossTaxonomy::GeometryAgreementSampled,
            ),
            Self::SourceShapeNotSearched => (
                "source.shape-not-searched",
                LossTaxonomy::GeometryAgreementSampled,
            ),
            Self::SourceMeshSkipped => {
                ("source.mesh-skipped", LossTaxonomy::GeometryNotTransferred)
            }
            Self::WriterFaceUnmeshed => {
                ("writer.face-unmeshed", LossTaxonomy::GeometryNotTransferred)
            }
            Self::WriterFaceCoarse => {
                ("writer.face-coarse", LossTaxonomy::GeometryAgreementSampled)
            }
            Self::WriterMeshOpen => ("writer.mesh-open", LossTaxonomy::GeometryAgreementSampled),
            Self::WriterPlacementUnresolved => (
                "writer.placement-unresolved",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::WriterPlacementAssumed => (
                "writer.placement-assumed",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
        }
    }

    /// The loss note of this code.
    #[must_use]
    pub fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = self.descriptor();
        LossNote::new(LossKind::namespaced(NAMESPACE, code, taxonomy), message)
    }
}
