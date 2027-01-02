// SPDX-License-Identifier: Apache-2.0
//! Stable `IronCAD` transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("ironcad");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IronCadLossCode {
    ContainerNoncanonical,
    FrameUnreadable,
    FrameTrailingBytes,
    RecordHeaderUnrecognized,
    KernelUnrecognized,
    KernelPrologueUnreadable,
    KernelDialectUnverified,
    HeaderMetadataUnresolved,
    HeaderToleranceUnresolved,
    DialectLayerCollision,
    ParasolidBodyPartial,
    ParasolidAttributeUnresolved,
    BodyRecordsRetained,
    BodyExtensionsRetained,
    BodyPartitionUnread,
    FeatureShapeRetained,
    LegacyResultAssumed,
    GeometryFramedWithoutCarriers,
    FaceBoundaryUnstated,
    FacesNotEmitted,
    FaceCutApproximated,
    SurfaceUntyped,
    SurfaceTorusSheetUnresolved,
    SurfaceTorusSheetAssumed,
    CurveUndecoded,
    CurveApproximated,
    PcurveUndecoded,
    UseCurveIntervalInvalid,
    HelixAxisAssumed,
    IntersectionWayAssumed,
    GeometrySupportChartUnresolved,
    GeometrySharedPcurveUnitConflict,
    PlacementBoundByOrder,
    PlacementBoundByIdentity,
    PlacementUnbound,
    PlacementMatrixSearched,
    PlacementRecordVersionUnrecognized,
    PlacementCopyPathUnmatched,
    AssemblyFlattened,
    AssemblyBoundByOrder,
    PropertyUnread,
    SketchCurveDegenerate,
    PaintValueRefused,
    UnitsUnrecognized,
    UnitsScaleConflict,
    SceneStreamsPending,
    DrawingSheetsNotTransferred,
    DrawingViewsNotTransferred,
    DrawingDimensionsNotTransferred,
    DrawingAnnotationsNotTransferred,
    DrawingReferencedScenesExternal,
    DrawingStreamsPending,
}
}

impl IronCadLossCode {
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = match self {
            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::FrameUnreadable => ("frame.unreadable", LossTaxonomy::MissingGeometryStream),
            Self::FrameTrailingBytes => ("frame.trailing-bytes", LossTaxonomy::DecodeDiagnostic),
            Self::RecordHeaderUnrecognized => {
                ("record.header-unrecognized", LossTaxonomy::DecodeDiagnostic)
            }
            Self::KernelUnrecognized => (
                "record.kernel-unrecognized",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::KernelPrologueUnreadable => (
                "record.prologue-unreadable",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::KernelDialectUnverified => (
                "source.kernel-dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::HeaderMetadataUnresolved => (
                "header.metadata-unresolved",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::HeaderToleranceUnresolved => (
                "header.tolerance-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::DialectLayerCollision => (
                "source.dialect-layer-collision",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::ParasolidBodyPartial => (
                "body.parasolid-partial",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::ParasolidAttributeUnresolved => (
                "metadata.attribute-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::BodyRecordsRetained => ("body.records-retained", LossTaxonomy::RecordNotTyped),
            Self::BodyExtensionsRetained => (
                "body.extensions-retained",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::BodyPartitionUnread => (
                "body.partition-unread",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::FeatureShapeRetained => (
                "body.feature-shape-retained",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::LegacyResultAssumed => {
                ("body.legacy-result-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::GeometryFramedWithoutCarriers => (
                "geometry.framed-without-carriers",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::FaceBoundaryUnstated => (
                "face.boundary-unstated",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::FacesNotEmitted => (
                "topology.faces-not-emitted",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::SurfaceUntyped => ("surface.untyped", LossTaxonomy::GeometryNotTransferred),
            Self::SurfaceTorusSheetUnresolved => (
                "surface.torus-sheet-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SurfaceTorusSheetAssumed => (
                "surface.torus-sheet-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FaceCutApproximated => (
                "tessellation.face-cut-approximated",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::CurveUndecoded => (
                "geometry.procedural-curve-undecoded",
                LossTaxonomy::ProceduralReduced,
            ),
            Self::CurveApproximated => (
                "geometry.procedural-curve-approximated",
                LossTaxonomy::ProceduralReduced,
            ),
            Self::PcurveUndecoded => (
                "geometry.pcurve-undecoded",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::UseCurveIntervalInvalid => (
                "geometry.use-curve-interval-invalid",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::HelixAxisAssumed => (
                "geometry.helix-axis-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::IntersectionWayAssumed => (
                "geometry.intersection-way-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::GeometrySupportChartUnresolved => (
                "geometry.support-chart-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::GeometrySharedPcurveUnitConflict => (
                "geometry.shared-pcurve-unit-conflict",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::PlacementBoundByOrder => {
                ("placement.bound-by-order", LossTaxonomy::DecodeDiagnostic)
            }
            Self::PlacementBoundByIdentity => (
                "placement.bound-by-identity",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::PlacementUnbound => (
                "placement.unbound",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::PlacementMatrixSearched => {
                ("placement.matrix-searched", LossTaxonomy::DecodeDiagnostic)
            }
            Self::PlacementRecordVersionUnrecognized => (
                "placement.record-version-unrecognized",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::PlacementCopyPathUnmatched => (
                "placement.copy-path-unmatched",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyFlattened => (
                "assembly.flattened",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::UnitsUnrecognized => ("units.unrecognized", LossTaxonomy::MetadataNotTransferred),
            Self::UnitsScaleConflict => ("units.scale-conflict", LossTaxonomy::DecodeDiagnostic),
            Self::PropertyUnread => ("property.unread", LossTaxonomy::MetadataNotTransferred),
            Self::PaintValueRefused => (
                "appearance.paint-value-refused",
                LossTaxonomy::MaterialNotTransferred,
            ),
            Self::SketchCurveDegenerate => (
                "sketch.curve-degenerate",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::AssemblyBoundByOrder => {
                ("assembly.bound-by-order", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SceneStreamsPending => (
                "scene.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DrawingSheetsNotTransferred => (
                "drawing.sheets-not-transferred",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DrawingViewsNotTransferred => (
                "drawing.views-not-transferred",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DrawingDimensionsNotTransferred => (
                "drawing.dimensions-not-transferred",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DrawingAnnotationsNotTransferred => (
                "drawing.annotations-not-transferred",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
            Self::DrawingReferencedScenesExternal => (
                "drawing.referenced-scenes-external",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::DrawingStreamsPending => (
                "drawing.decode-pending",
                LossTaxonomy::ObjectRecordsUntransferred,
            ),
        };
        let note = LossNote::new(
            NamespacedLossKind::new(NAMESPACE, code, taxonomy)
                .with_strict_floor(self.strict_floor()),
            message,
        );
        match self {
            Self::GeometryFramedWithoutCarriers => note.with_severity(Severity::Blocking),
            _ => note,
        }
    }

    /// The strict floor `ironcad.md` (Strict floors) states: a compound-file
    /// deviation that the reader recovers from pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerNoncanonical => Some(Severity::Warning),
            _ => None,
        }
    }
}
