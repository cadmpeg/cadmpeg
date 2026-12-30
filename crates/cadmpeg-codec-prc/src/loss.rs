// SPDX-License-Identifier: Apache-2.0
//! Stable PRC and 3D PDF transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("prc");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrcLossCode {
    PdfStreamFilterUnsupported,
    PdfStreamUnreadable,
    PdfScanCapped,
    SectionUnreadable,
    ModelFileMetadataUnreadable,
    GeometryPending,
    TessellationPending,
    ProductTreePending,
}
}

impl PrcLossCode {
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
            Self::SectionUnreadable => ("section.unreadable", LossTaxonomy::DecodeDiagnostic),
            Self::ModelFileMetadataUnreadable => (
                "model-file.metadata-unreadable",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::GeometryPending => (
                "geometry.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::TessellationPending => (
                "tessellation.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ProductTreePending => (
                "tree.decode-pending",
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
        note.code.namespace() == "prc" && note.code.local_code() == code
    }
}
