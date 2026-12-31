// SPDX-License-Identifier: Apache-2.0
//! Stable U3D and 3D PDF transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};
use cadmpeg_pdf::PdfDiagnosticKind;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("u3d");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum U3dLossCode {
    PdfStreamFilterUnsupported,
    PdfStreamUnreadable,
    PdfUnsupportedPayload,
    PdfLinkUnresolved,
    PdfViewIncomplete,
    PdfAttachmentNotDecoded,
    PdfScanCapped,
    PdfXrefRebuilt,
    BlockUnreadable,
    BlockScanCapped,
    MetadataUnreadable,
    UnitsUnspecified,
    MeshUnreadable,
    ExactGeometryUnavailable,
    CompressedContinuationPending,
    ProgressiveContinuationPending,
    PointSetPending,
    LineSetPending,
    ShadingResourcesPending,
    UnsupportedModifier,
    UnsupportedBlock,
    PmiSemanticsUnavailable,
    OccurrenceAssociationUnresolved,
    AppearanceOpacityUnread,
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
            Self::PdfUnsupportedPayload => (
                "pdf.unsupported-payload",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            Self::PdfLinkUnresolved => {
                ("pdf.link-unresolved", LossTaxonomy::ReferenceGraphNotClosed)
            }
            Self::PdfViewIncomplete => (
                "pdf.view-incomplete",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::PdfScanCapped => ("pdf.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::PdfAttachmentNotDecoded => (
                "pdf.attachment-not-decoded",
                LossTaxonomy::AssetNotTransferred,
            ),
            Self::PdfXrefRebuilt => ("pdf.xref-rebuilt", LossTaxonomy::DecodeDiagnostic),
            Self::BlockUnreadable => ("block.unreadable", LossTaxonomy::DecodeDiagnostic),
            Self::BlockScanCapped => ("block.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::UnitsUnspecified => ("units.unspecified", LossTaxonomy::DecodeDiagnostic),
            Self::MeshUnreadable => ("mesh.unreadable", LossTaxonomy::GeometryNotTransferred),
            Self::ExactGeometryUnavailable => (
                "geometry.exact-unavailable",
                LossTaxonomy::GeometryNotTransferred,
            ),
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
            Self::PmiSemanticsUnavailable => {
                ("pmi.semantics-unavailable", LossTaxonomy::PmiOmitted)
            }
            Self::OccurrenceAssociationUnresolved => (
                "association.occurrence-unresolved",
                LossTaxonomy::SourceAssociationOmitted,
            ),
            Self::AppearanceOpacityUnread => (
                "appearance.opacity-unread",
                LossTaxonomy::MaterialNotTransferred,
            ),
        }
    }

    /// The code under which a diagnostic of the PDF reader is reported.
    pub(crate) const fn for_pdf(kind: &PdfDiagnosticKind) -> Self {
        match kind {
            PdfDiagnosticKind::StreamFilterUnsupported => Self::PdfStreamFilterUnsupported,
            PdfDiagnosticKind::StreamUnreadable => Self::PdfStreamUnreadable,
            PdfDiagnosticKind::UnsupportedPayload => Self::PdfUnsupportedPayload,
            PdfDiagnosticKind::LinkUnresolved => Self::PdfLinkUnresolved,
            PdfDiagnosticKind::ScanCapped => Self::PdfScanCapped,
            PdfDiagnosticKind::XrefRebuilt => Self::PdfXrefRebuilt,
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
