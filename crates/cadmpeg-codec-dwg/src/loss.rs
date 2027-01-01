// SPDX-License-Identifier: Apache-2.0
//! Stable `AutoCAD` `.dwg` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("dwg");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DwgLossCode {
    ContainerNoncanonical,
    SectionDirectoryUnreadable,
    SectionEncrypted,
    MetadataUnreadable,
    BodyScanCapped,
    ObjectsPending,
    AcisStoragePending,
    AcisStorageMalformed,
    AcisStorageOtherRecord,
    AcisDecodeFailed,
    AcisDecodePartial,
    AcisScaleUnapplied,
    SolidEmpty,
    SolidHistoryNotTransferred,
    AssocSurfaceNotTransferred,
    HeaderUnreadable,
    ClassesUnreadable,
    TextReplaced,
    HandleMapUnreadable,
    HandleMapFallback,
    ObjectRecordMalformed,
    ObjectRecordUnconsumed,
    ObjectTypeUnparsed,
    HandleDangling,
    OwnerCycle,
    UnitsUnstated,
    CurveOwnerUnmapped,
    CurveEntityInvalid,
    CurveRayUnbounded,
    CurveXlineUnbounded,
    CurveThicknessNotExtruded,
    CurveWidthNotTransferred,
    CurveSplineFitToleranceNotReplicated,
    MlineFillNotTransferred,
    WipeoutMaskNotTransferred,
    MeshSubdFallbackToTessellation,
    MeshFaceCutApproximated,
    MeshSubentOverridesNotTransferred,
    ColorBookUnresolved,
    HatchFillNotTransferred,
    XrefUnresolved,
    BlockCycle,
    ViewportLayerFreezeNotApplied,
    DimensionMeasurementMismatch,
    ProxyGraphicsMalformed,
    ProxyGraphicsUnsupported,
    PointCloudExternal,
}
}

impl DwgLossCode {
    const fn descriptor(self) -> (&'static str, LossTaxonomy) {
        match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::SectionDirectoryUnreadable => (
                "section-directory.unreadable",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::SectionEncrypted => ("section.encrypted", LossTaxonomy::AssetNotTransferred),
            Self::MetadataUnreadable => {
                ("metadata.unreadable", LossTaxonomy::MetadataNotTransferred)
            }
            Self::BodyScanCapped => ("body.scan-capped", LossTaxonomy::DecodeDiagnostic),
            Self::ObjectsPending => (
                "objects.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::AcisStoragePending => (
                "acis-storage.decode-pending",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::AcisStorageMalformed => (
                "acis-storage.malformed",
                LossTaxonomy::MissingGeometryStream,
            ),
            Self::AcisStorageOtherRecord => (
                "acis-storage.other-record",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AcisDecodeFailed => ("acis.decode-failed", LossTaxonomy::GeometryNotTransferred),
            Self::AcisDecodePartial => {
                ("acis.decode-partial", LossTaxonomy::GeometryNotTransferred)
            }
            Self::AcisScaleUnapplied => {
                ("acis.scale-unapplied", LossTaxonomy::GeometryNotTransferred)
            }
            Self::SolidEmpty => ("solid.empty", LossTaxonomy::GeometryNotTransferred),
            Self::SolidHistoryNotTransferred => (
                "solid-history.not-transferred",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::AssocSurfaceNotTransferred => (
                "assoc-surface.not-transferred",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::HeaderUnreadable => ("header.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::ClassesUnreadable => ("classes.unreadable", LossTaxonomy::MetadataNotTransferred),
            Self::TextReplaced => ("text.replaced", LossTaxonomy::MetadataNotTransferred),
            Self::HandleMapUnreadable => {
                ("handle-map.unreadable", LossTaxonomy::MissingGeometryStream)
            }
            Self::HandleMapFallback => ("handle-map.fallback", LossTaxonomy::DecodeDiagnostic),
            Self::ObjectRecordMalformed => (
                "object.record-malformed",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::ObjectRecordUnconsumed => {
                ("object.record-unconsumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::ObjectTypeUnparsed => (
                "object.type-unparsed",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::HandleDangling => ("handle.dangling", LossTaxonomy::DecodeDiagnostic),
            Self::OwnerCycle => ("owner.cycle", LossTaxonomy::DecodeDiagnostic),
            Self::UnitsUnstated => ("units.unstated", LossTaxonomy::MetadataNotTransferred),
            Self::CurveOwnerUnmapped => (
                "curves.owner-unmapped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::CurveEntityInvalid => {
                ("curves.entity-invalid", LossTaxonomy::SourceTopologyInvalid)
            }
            Self::CurveRayUnbounded => ("curves.ray-unbounded", LossTaxonomy::DecodeDiagnostic),
            Self::CurveXlineUnbounded => ("curves.xline-unbounded", LossTaxonomy::DecodeDiagnostic),
            Self::CurveThicknessNotExtruded => (
                "curves.thickness-not-extruded",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::CurveWidthNotTransferred => (
                "curves.width-not-transferred",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::CurveSplineFitToleranceNotReplicated => (
                "curves.spline-fit-tol-not-replicated",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::MlineFillNotTransferred => (
                "mline.fill-not-transferred",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::WipeoutMaskNotTransferred => (
                "wipeout.mask-not-transferred",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::MeshSubdFallbackToTessellation => {
                ("mesh.subd-fallback", LossTaxonomy::SubdOmitted)
            }
            Self::MeshFaceCutApproximated => {
                ("mesh.face-cut-approximated", LossTaxonomy::DecodeDiagnostic)
            }
            Self::MeshSubentOverridesNotTransferred => (
                "mesh.subent-overrides-not-transferred",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::ColorBookUnresolved => ("color-book.unresolved", LossTaxonomy::AppearanceReduced),
            Self::HatchFillNotTransferred => (
                "hatch.fill-not-transferred",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::XrefUnresolved => ("xref.unresolved", LossTaxonomy::AssemblyComponentsExternal),
            Self::BlockCycle => ("block.cycle", LossTaxonomy::DecodeDiagnostic),
            Self::ViewportLayerFreezeNotApplied => (
                "viewport.layer-freeze-not-applied",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::DimensionMeasurementMismatch => (
                "dimension.measurement-mismatch",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::ProxyGraphicsMalformed => (
                "proxy-graphics.malformed",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ProxyGraphicsUnsupported => (
                "proxy-graphics.unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::PointCloudExternal => (
                "point-cloud.external-unembedded",
                LossTaxonomy::AssetNotTransferred,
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
        note.code.namespace() == "dwg" && note.code.local_code() == code
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::DwgLossCode;

    #[test]
    fn loss_codes_match_contract() {
        let expected = [
            (DwgLossCode::ContainerNoncanonical, "container.noncanonical"),
            (
                DwgLossCode::SectionDirectoryUnreadable,
                "section-directory.unreadable",
            ),
            (DwgLossCode::SectionEncrypted, "section.encrypted"),
            (DwgLossCode::MetadataUnreadable, "metadata.unreadable"),
            (DwgLossCode::BodyScanCapped, "body.scan-capped"),
            (DwgLossCode::ObjectsPending, "objects.decode-pending"),
            (
                DwgLossCode::AcisStoragePending,
                "acis-storage.decode-pending",
            ),
            (DwgLossCode::AcisStorageMalformed, "acis-storage.malformed"),
            (
                DwgLossCode::AcisStorageOtherRecord,
                "acis-storage.other-record",
            ),
            (DwgLossCode::AcisDecodeFailed, "acis.decode-failed"),
            (DwgLossCode::AcisDecodePartial, "acis.decode-partial"),
            (DwgLossCode::AcisScaleUnapplied, "acis.scale-unapplied"),
            (DwgLossCode::SolidEmpty, "solid.empty"),
            (
                DwgLossCode::SolidHistoryNotTransferred,
                "solid-history.not-transferred",
            ),
            (
                DwgLossCode::AssocSurfaceNotTransferred,
                "assoc-surface.not-transferred",
            ),
            (DwgLossCode::HeaderUnreadable, "header.unreadable"),
            (DwgLossCode::ClassesUnreadable, "classes.unreadable"),
            (DwgLossCode::TextReplaced, "text.replaced"),
            (DwgLossCode::HandleMapUnreadable, "handle-map.unreadable"),
            (DwgLossCode::HandleMapFallback, "handle-map.fallback"),
            (
                DwgLossCode::ObjectRecordMalformed,
                "object.record-malformed",
            ),
            (
                DwgLossCode::ObjectRecordUnconsumed,
                "object.record-unconsumed",
            ),
            (DwgLossCode::ObjectTypeUnparsed, "object.type-unparsed"),
            (DwgLossCode::HandleDangling, "handle.dangling"),
            (DwgLossCode::OwnerCycle, "owner.cycle"),
            (DwgLossCode::UnitsUnstated, "units.unstated"),
            (DwgLossCode::CurveOwnerUnmapped, "curves.owner-unmapped"),
            (DwgLossCode::CurveEntityInvalid, "curves.entity-invalid"),
            (DwgLossCode::CurveRayUnbounded, "curves.ray-unbounded"),
            (DwgLossCode::CurveXlineUnbounded, "curves.xline-unbounded"),
            (
                DwgLossCode::CurveThicknessNotExtruded,
                "curves.thickness-not-extruded",
            ),
            (
                DwgLossCode::CurveWidthNotTransferred,
                "curves.width-not-transferred",
            ),
            (
                DwgLossCode::CurveSplineFitToleranceNotReplicated,
                "curves.spline-fit-tol-not-replicated",
            ),
            (
                DwgLossCode::MlineFillNotTransferred,
                "mline.fill-not-transferred",
            ),
            (
                DwgLossCode::WipeoutMaskNotTransferred,
                "wipeout.mask-not-transferred",
            ),
            (
                DwgLossCode::MeshSubdFallbackToTessellation,
                "mesh.subd-fallback",
            ),
            (
                DwgLossCode::MeshFaceCutApproximated,
                "mesh.face-cut-approximated",
            ),
            (
                DwgLossCode::MeshSubentOverridesNotTransferred,
                "mesh.subent-overrides-not-transferred",
            ),
            (DwgLossCode::ColorBookUnresolved, "color-book.unresolved"),
            (
                DwgLossCode::HatchFillNotTransferred,
                "hatch.fill-not-transferred",
            ),
            (DwgLossCode::XrefUnresolved, "xref.unresolved"),
            (DwgLossCode::BlockCycle, "block.cycle"),
            (
                DwgLossCode::ViewportLayerFreezeNotApplied,
                "viewport.layer-freeze-not-applied",
            ),
            (
                DwgLossCode::DimensionMeasurementMismatch,
                "dimension.measurement-mismatch",
            ),
            (
                DwgLossCode::ProxyGraphicsMalformed,
                "proxy-graphics.malformed",
            ),
            (
                DwgLossCode::ProxyGraphicsUnsupported,
                "proxy-graphics.unsupported",
            ),
            (
                DwgLossCode::PointCloudExternal,
                "point-cloud.external-unembedded",
            ),
        ];
        assert_eq!(DwgLossCode::ALL.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (variant, text) in expected {
            let note = variant.note("detail");
            assert_eq!(note.code.namespace(), "dwg");
            assert_eq!(note.code.local_code(), text);
            assert!(variant.matches(&note));
            assert!(seen.insert(text), "duplicate loss code {text}");
        }
    }
}
