// SPDX-License-Identifier: Apache-2.0
//! Stable U3D and 3D PDF transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("u3d");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum U3dLossCode {
    PdfStreamFilterUnsupported,
    PdfStreamUnreadable,
    PdfScanCapped,
    BlockUnreadable,
    BlockScanCapped,
    MetadataUnreadable,
    UnitsUnspecified,
    MeshUnreadable,
    CompressedContinuationPending,
    ProgressiveContinuationPending,
    PointSetPending,
    LineSetPending,
    ShadingResourcesPending,
    UnsupportedModifier,
    UnsupportedBlock,
}
}

impl U3dLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::PdfStreamFilterUnsupported => (
                "pdf.stream-filter-unsupported",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::PdfStreamUnreadable => {
                ("pdf.stream-unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::PdfScanCapped => ("pdf.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::BlockUnreadable => ("block.unreadable", LossTaxonomy::DecodeDiagnostic),
            Self::BlockScanCapped => ("block.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::UnitsUnspecified => ("units.unspecified", LossTaxonomy::DecodeDiagnostic),
            Self::MeshUnreadable => ("mesh.unreadable", LossTaxonomy::GeometryNotTransferred),
            Self::CompressedContinuationPending => (
                "mesh.compressed-continuation-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ProgressiveContinuationPending => (
                "mesh.progressive-continuation-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::PointSetPending => (
                "point-set.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::LineSetPending => (
                "line-set.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ShadingResourcesPending => (
                "shading.resources-pending",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::UnsupportedModifier => (
                "modifier.unsupported",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::UnsupportedBlock => (
                "block.unsupported",
                LossTaxonomy::ObjectRecordsUntransferred,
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
        note.code.namespace() == "u3d" && note.code.local_code() == code
    }
}
