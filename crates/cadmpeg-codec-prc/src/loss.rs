// SPDX-License-Identifier: Apache-2.0
//! Stable PRC and 3D PDF transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};
use cadmpeg_pdf::PdfDiagnosticKind;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("prc");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrcLossCode {
    PdfStreamFilterUnsupported,
    PdfUnsupportedPayload,
    PdfViewIncomplete,
    PdfAttachmentNotDecoded,
    PdfScanCapped,
    SectionUnreadable,
    TessellationInvalid,
    TessellationVertexColorsUnsupported,
    TessellationTextureIncomplete,
    TessellationMarkupEntityUnsupported,
    GeometryContextScaleInvalid,
    GeometryCurveApproximated,
    GeometryCurveUnsupported,
    GeometrySurfaceUnsupported,
    GeometryPcurveUnsupported,
    GeometryFaceIncomplete,
    GeometryFaceOrientationUnstated,
    GeometryParameterizationAssumed,
    GeometryLoopMalformed,
    GeometryTopologyMalformed,
    GeometryWireAdjusted,
    TreeUnitUnstated,
    TreeReferenceUnresolved,
    TreeReferenceCycle,
    TreeTransformUnsupported,
    TreeOverrideUnsupported,
    TreeFilterNotApplied,
    TreeItemRemoved,
    TreeConstructionItemNotGeometry,
    TreeAttributeUnsupported,
    TreeEntityMalformed,
    StyleIndexUnresolved,
    ColorOutOfRange,
    PictureUnreadable,
    PictureFormatUnsupported,
    PictureLimitExceeded,
    TextureMappingNotApplied,
    TextureTransformApproximated,
    TextureChainTruncated,
    FillPatternNotTransferred,
    SceneDisplayNotTransferred,
    PrimitiveStyleNotTransferred,
    AppearanceLimitExceeded,
    MarkupTessIncomplete,
    MarkupLinkUnresolved,
    MarkupFollowStateOmitted,
    MarkupValueUnitUnstated,
    ViewMetadataOmitted,
    PdfXrefRebuilt,
    PdfStreamUnreadable,
    PdfLinkUnresolved,
    PmiSemanticsUnavailable,
    MarkupScreenSpaceOnly,
    MarkupPrimitiveUnsupported,
    MarkupFaceOrderAssumed,
}
}

impl PrcLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::PdfStreamFilterUnsupported => (
                "pdf.stream-filter-unsupported",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::PdfUnsupportedPayload => (
                "pdf.unsupported-payload",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            Self::PdfViewIncomplete => (
                "pdf.view-incomplete",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::PdfScanCapped => ("pdf.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::PdfAttachmentNotDecoded => (
                "pdf.attachment-not-decoded",
                LossTaxonomy::AssetNotTransferred,
            ),
            Self::SectionUnreadable => ("section.unreadable", LossTaxonomy::DecodeDiagnostic),
            Self::TessellationInvalid => {
                ("tessellation.invalid", LossTaxonomy::GeometryNotTransferred)
            }
            Self::TessellationVertexColorsUnsupported => (
                "tessellation.vertex-colors-unsupported",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::TessellationTextureIncomplete => (
                "tessellation.texture-incomplete",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::TessellationMarkupEntityUnsupported => (
                "tessellation.markup-entity-unsupported",
                LossTaxonomy::PmiOmitted,
            ),
            Self::GeometryContextScaleInvalid => (
                "geometry.context-scale-invalid",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::GeometryCurveApproximated => (
                "geometry.curve-approximated",
                LossTaxonomy::ProceduralReduced,
            ),
            Self::GeometryCurveUnsupported => (
                "geometry.curve-unsupported",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            Self::GeometrySurfaceUnsupported => (
                "geometry.surface-unsupported",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            Self::GeometryPcurveUnsupported => (
                "geometry.pcurve-unsupported",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            Self::GeometryFaceIncomplete => (
                "geometry.face-incomplete",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometryFaceOrientationUnstated => (
                "geometry.face-orientation-unstated",
                LossTaxonomy::TopologyGaugeSubstituted,
            ),
            Self::GeometryParameterizationAssumed => (
                "geometry.parameterization-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::GeometryLoopMalformed => (
                "geometry.loop-malformed",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::GeometryTopologyMalformed => (
                "geometry.topology-malformed",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::GeometryWireAdjusted => (
                "geometry.wire-adjusted",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::TreeUnitUnstated => ("tree.unit-unstated", LossTaxonomy::MetadataNotTransferred),
            Self::TreeReferenceUnresolved => (
                "tree.reference-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::TreeReferenceCycle => (
                "tree.reference-cycle",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::TreeTransformUnsupported => (
                "tree.transform-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::TreeOverrideUnsupported => (
                "tree.override-unsupported",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::TreeFilterNotApplied => (
                "tree.filter-not-applied",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::TreeItemRemoved => (
                "tree.item-removed",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::TreeConstructionItemNotGeometry => (
                "tree.construction-not-geometry",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::TreeAttributeUnsupported => (
                "tree.attribute-unsupported",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::TreeEntityMalformed => ("tree.entity-malformed", LossTaxonomy::DecodeDiagnostic),
            Self::StyleIndexUnresolved => (
                "look.style-index-unresolved",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::ColorOutOfRange => (
                "look.color-out-of-range",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::PictureUnreadable => (
                "look.picture-unreadable",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::PictureFormatUnsupported => (
                "look.picture-format-unsupported",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::PictureLimitExceeded => (
                "look.picture-limit-exceeded",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::TextureMappingNotApplied => (
                "look.texture-mapping-not-applied",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::TextureTransformApproximated => (
                "look.texture-transform-approximated",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::TextureChainTruncated => (
                "look.texture-chain-truncated",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::FillPatternNotTransferred => (
                "look.fill-pattern-not-transferred",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::SceneDisplayNotTransferred => (
                "look.scene-display-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::PrimitiveStyleNotTransferred => (
                "look.primitive-style-not-transferred",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::AppearanceLimitExceeded => (
                "look.appearance-limit-exceeded",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::MarkupTessIncomplete => ("pmi.markup-tess-incomplete", LossTaxonomy::PmiOmitted),
            Self::MarkupLinkUnresolved => (
                "pmi.markup-link-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            Self::MarkupFollowStateOmitted => (
                "pmi.follow-state-omitted",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MarkupValueUnitUnstated => ("pmi.value-unit-unstated", LossTaxonomy::PmiOmitted),
            Self::ViewMetadataOmitted => (
                "view.metadata-omitted",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::PdfXrefRebuilt => ("pdf.xref-rebuilt", LossTaxonomy::DecodeDiagnostic),
            Self::PdfStreamUnreadable => {
                ("pdf.stream-unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::PdfLinkUnresolved => {
                ("pdf.link-unresolved", LossTaxonomy::ReferenceGraphNotClosed)
            }
            Self::PmiSemanticsUnavailable => {
                ("pmi.semantics-unavailable", LossTaxonomy::PmiOmitted)
            }
            Self::MarkupScreenSpaceOnly => {
                ("pmi.markup-screen-space-only", LossTaxonomy::PmiOmitted)
            }
            Self::MarkupPrimitiveUnsupported => {
                ("pmi.markup-primitive-unsupported", LossTaxonomy::PmiOmitted)
            }
            Self::MarkupFaceOrderAssumed => {
                ("pmi.face-order-assumed", LossTaxonomy::DecodeDiagnostic)
            }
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
        note.code.namespace() == "prc" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_loss_code_keeps_its_name_and_taxonomy() {
        let cases = [
            (
                PrcLossCode::PdfStreamFilterUnsupported,
                "pdf.stream-filter-unsupported",
                LossTaxonomy::MissingGeometryStream,
            ),
            (
                PrcLossCode::PdfUnsupportedPayload,
                "pdf.unsupported-payload",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            (
                PrcLossCode::PdfViewIncomplete,
                "pdf.view-incomplete",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            (
                PrcLossCode::PdfAttachmentNotDecoded,
                "pdf.attachment-not-decoded",
                LossTaxonomy::AssetNotTransferred,
            ),
            (
                PrcLossCode::PdfScanCapped,
                "pdf.scan-capped",
                LossTaxonomy::DecodeDiagnostic,
            ),
            (
                PrcLossCode::SectionUnreadable,
                "section.unreadable",
                LossTaxonomy::DecodeDiagnostic,
            ),
            (
                PrcLossCode::TessellationInvalid,
                "tessellation.invalid",
                LossTaxonomy::GeometryNotTransferred,
            ),
            (
                PrcLossCode::TessellationVertexColorsUnsupported,
                "tessellation.vertex-colors-unsupported",
                LossTaxonomy::AttributesNotTransferred,
            ),
            (
                PrcLossCode::TessellationTextureIncomplete,
                "tessellation.texture-incomplete",
                LossTaxonomy::AttributesNotTransferred,
            ),
            (
                PrcLossCode::TessellationMarkupEntityUnsupported,
                "tessellation.markup-entity-unsupported",
                LossTaxonomy::PmiOmitted,
            ),
            (
                PrcLossCode::GeometryContextScaleInvalid,
                "geometry.context-scale-invalid",
                LossTaxonomy::DecodeDiagnostic,
            ),
            (
                PrcLossCode::GeometryCurveApproximated,
                "geometry.curve-approximated",
                LossTaxonomy::ProceduralReduced,
            ),
            (
                PrcLossCode::GeometryCurveUnsupported,
                "geometry.curve-unsupported",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            (
                PrcLossCode::GeometrySurfaceUnsupported,
                "geometry.surface-unsupported",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            (
                PrcLossCode::GeometryPcurveUnsupported,
                "geometry.pcurve-unsupported",
                LossTaxonomy::UnsupportedObjectFamily,
            ),
            (
                PrcLossCode::GeometryFaceIncomplete,
                "geometry.face-incomplete",
                LossTaxonomy::GeometryNotTransferred,
            ),
            (
                PrcLossCode::GeometryFaceOrientationUnstated,
                "geometry.face-orientation-unstated",
                LossTaxonomy::TopologyGaugeSubstituted,
            ),
            (
                PrcLossCode::GeometryParameterizationAssumed,
                "geometry.parameterization-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            (
                PrcLossCode::GeometryLoopMalformed,
                "geometry.loop-malformed",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            (
                PrcLossCode::GeometryTopologyMalformed,
                "geometry.topology-malformed",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            (
                PrcLossCode::GeometryWireAdjusted,
                "geometry.wire-adjusted",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            (
                PrcLossCode::TreeUnitUnstated,
                "tree.unit-unstated",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                PrcLossCode::TreeReferenceUnresolved,
                "tree.reference-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            (
                PrcLossCode::TreeReferenceCycle,
                "tree.reference-cycle",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            (
                PrcLossCode::TreeTransformUnsupported,
                "tree.transform-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            (
                PrcLossCode::TreeOverrideUnsupported,
                "tree.override-unsupported",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            (
                PrcLossCode::TreeFilterNotApplied,
                "tree.filter-not-applied",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            (
                PrcLossCode::TreeItemRemoved,
                "tree.item-removed",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            (
                PrcLossCode::TreeConstructionItemNotGeometry,
                "tree.construction-not-geometry",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            (
                PrcLossCode::TreeAttributeUnsupported,
                "tree.attribute-unsupported",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                PrcLossCode::TreeEntityMalformed,
                "tree.entity-malformed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            (
                PrcLossCode::StyleIndexUnresolved,
                "look.style-index-unresolved",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::ColorOutOfRange,
                "look.color-out-of-range",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::PictureUnreadable,
                "look.picture-unreadable",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::PictureFormatUnsupported,
                "look.picture-format-unsupported",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::PictureLimitExceeded,
                "look.picture-limit-exceeded",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::TextureMappingNotApplied,
                "look.texture-mapping-not-applied",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::TextureTransformApproximated,
                "look.texture-transform-approximated",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::TextureChainTruncated,
                "look.texture-chain-truncated",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::FillPatternNotTransferred,
                "look.fill-pattern-not-transferred",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::SceneDisplayNotTransferred,
                "look.scene-display-not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                PrcLossCode::PrimitiveStyleNotTransferred,
                "look.primitive-style-not-transferred",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::AppearanceLimitExceeded,
                "look.appearance-limit-exceeded",
                LossTaxonomy::MaterialNotTransferred,
            ),
            (
                PrcLossCode::MarkupTessIncomplete,
                "pmi.markup-tess-incomplete",
                LossTaxonomy::PmiOmitted,
            ),
            (
                PrcLossCode::MarkupLinkUnresolved,
                "pmi.markup-link-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            (
                PrcLossCode::MarkupFollowStateOmitted,
                "pmi.follow-state-omitted",
                LossTaxonomy::MetadataNotTransferred,
            ),
            (
                PrcLossCode::MarkupValueUnitUnstated,
                "pmi.value-unit-unstated",
                LossTaxonomy::PmiOmitted,
            ),
            (
                PrcLossCode::ViewMetadataOmitted,
                "view.metadata-omitted",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            (
                PrcLossCode::PdfXrefRebuilt,
                "pdf.xref-rebuilt",
                LossTaxonomy::DecodeDiagnostic,
            ),
            (
                PrcLossCode::PdfStreamUnreadable,
                "pdf.stream-unreadable",
                LossTaxonomy::MissingGeometryStream,
            ),
            (
                PrcLossCode::PdfLinkUnresolved,
                "pdf.link-unresolved",
                LossTaxonomy::ReferenceGraphNotClosed,
            ),
            (
                PrcLossCode::PmiSemanticsUnavailable,
                "pmi.semantics-unavailable",
                LossTaxonomy::PmiOmitted,
            ),
            (
                PrcLossCode::MarkupScreenSpaceOnly,
                "pmi.markup-screen-space-only",
                LossTaxonomy::PmiOmitted,
            ),
            (
                PrcLossCode::MarkupPrimitiveUnsupported,
                "pmi.markup-primitive-unsupported",
                LossTaxonomy::PmiOmitted,
            ),
            (
                PrcLossCode::MarkupFaceOrderAssumed,
                "pmi.face-order-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
        ];
        for (code, local, taxonomy) in cases {
            let note = code.note("detail");
            assert!(code.matches(&note));
            assert_eq!(note.code.namespace(), "prc");
            assert_eq!(note.code.local_code(), local);
            assert_eq!(note.code.taxonomy(), taxonomy);
        }
    }
}
