// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `FreeCAD` `.fcstd` decoding and writing.
//!
//! Every fallback, approximation, and drop the codec reports carries a
//! stable machine-readable code from [`FreecadLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`FreecadLossCode::note`] is the single practical construction path for a
//! [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller.
//!
use cadmpeg_ir::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("fcstd");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum FreecadLossCode {
    TemplateNotTransferred,
    WriterRecordOmitted,
    WriterPlacementAssumed,
    WriterToleranceWidened,
    WriterHistoryOmitted,
    WriterHistoryFrozen,
    WriterIntervalAssumed,
    WriterFeatureNotTransferred,
    WriterEdgeReferencesUnresolved,
    WriterSketchEntityNotTransferred,
    WriterSketchConstraintNotTransferred,
    WriterDesignReadingAssumed,
    WriterParameterExpressionNotTransferred,
    WriterPlaneAssumed,
    WriterLineLengthAssumed,
    EdgePcurveAgreementSampled,
    EdgePcurveSampledToBspline,
    DrawingViewAxisNotTransferred,
    ViewGeometryNotStored,
    ViewGeometryNotTransferred,
    DrawingStyleNotTransferred,
    DrawingFactUnstated,
    DrawingSheetNotTransferred,
    DrawingTitleBlockNotTransferred,
    DrawingCosmeticEdgeNotTransferred,
    DrawingCosmeticVertexNotTransferred,
    DrawingCenterLineNotTransferred,
    DrawingGeometryFormatNotTransferred,
    DrawingDimensionGeometryNotTransferred,
    DrawingAnnotationPositionFrameAssumed,
    MeshPlacementNotTransferred,
    MeshPlacementBounded,
    PersistencePayloadUnresolved,
    PersistenceSideEntryUnresolved,
    PersistenceCountNoncanonical,
    PersistencePropertyRepeated,
    FeatureCyclicHistory,
    FeatureNativeKindRetained,
    FeatureOperandNotTransferred,
    FeatureAxisLineAssumed,
    FeatureArrayCopiesUnstated,
    FeatureArrayLayoutUnstated,
    FeatureNativeValueOmitted,
    FeatureSheetMetalNotTransferred,
    FeatureOutputNotStated,
    FeatureRevolutionNotTransferred,
    FeatureSheetMetalWallNotTransferred,
    FeatureCloneNotTransferred,
    FeatureSheetMetalCornerReliefNotTransferred,
    FeatureSheetMetalFlatPatternNotTransferred,
    FeatureSheetMetalUnfoldDerived,
    FeatureRemovalWithoutBase,
    FeaturePrimitivePlacementUnresolved,
    FeatureLinkPlacementUnresolved,
    FeatureLinkContentUnresolved,
    FeatureLinkContentAssumed,
    FeatureLinkSubelementUnresolved,
    FeatureJointUnresolved,
    FeatureJointDistanceUnresolved,
    FeatureJointDistanceFormAssumed,
    FeatureJointDistanceUnsatisfiable,
    FeatureJointValueUnbound,
    FeatureJointFlagUnread,
    AssemblyPlacementAliasNoncanonical,
    ParameterExpressionEmpty,
    ParameterKindUnread,
    ParameterIntegerAssumed,
    ParameterValueNonFinite,
    ParameterDependencyDropped,
    ParameterStageNotTransferred,
    ParameterConfigurationTableNotTransferred,
    ParameterBindingUnheld,
    ParameterExpressionDisagrees,
    SketchNativeGeometry,
    SketchNurbsNative,
    SketchConicNormalAssumed,
    SketchNativeConstraint,
    SketchConstraintBindingConflict,
    SketchExternalReferenceUnresolved,
    SketchExternalCacheUnresolved,
    AppearanceTopologyColorCountMismatch,
    AppearancePrimitiveSizeNotTransferred,
    AppearanceStateNotTransferred,
    AppearanceMaterialImageNotTransferred,
    AppearanceLineStyleNotTransferred,
    AppearanceLinkOverrideNotTransferred,
    AppearanceTipFaceColorsAssumed,
    SourceDialectUnverified,
    SourceGuiSchemaUnverified,
    ElementMapMetadataUnresolved,
    ElementMapStringReferenceDangling,
    PcurveNotTransferred,
    PcurveLocationAmbiguous,
    TopologyLocationIdentityBounded,
    TopologyNonBoundaryIncidenceRetained,
    TopologyFreeVertexIncidenceRetained,
    TopologyWireOwnershipRetained,
    TopologyFaceBoundaryUnstated,
    TopologyFaceSurfaceUnstated,
    TopologyZeroAreaSeamFace,
    TopologyRecordRepeated,
    ProgramVersionNoncanonical,
    FileVersionNoncanonical,
    FileVersionUnverified,
    ContainerDirectoryRecovered,
    ElementMapVersionUnresolved,
    DesignSketchSupportUnread,
    DesignComponentUnstated,
    DesignSketchSourceUnread,
    DesignSketchOffsetUnstated,
    DesignSketchOffsetUnbound,
    DesignSketchEntityNative,
    DesignSketchRelationNative,
    DesignSketchLocusUnplaced,
    DesignSketchLocusAssumed,
    DesignTextOutlineAsCurves,
    DesignTextOutlineUnstated,
    DesignDraftOutlineAsCurves,
    DesignDraftOutlineUnstated,
    DesignSprocketOutlineAsCurves,
    DesignSprocketOutlineUnstated,
    ProcessOperandNotTransferred,
}
}

impl FreecadLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::DrawingViewAxisNotTransferred => "drawing.view-axis-not-transferred",
            Self::WriterRecordOmitted => "writer.record-omitted",
            Self::WriterPlacementAssumed => "writer.placement-assumed",
            Self::WriterToleranceWidened => "writer.tolerance-widened",
            Self::WriterHistoryOmitted => "writer.history-omitted",
            Self::WriterHistoryFrozen => "writer.history-frozen",
            Self::WriterIntervalAssumed => "writer.interval-assumed",
            Self::WriterFeatureNotTransferred => "writer.feature-not-transferred",
            Self::WriterEdgeReferencesUnresolved => "writer.edge-references-unresolved",
            Self::WriterSketchEntityNotTransferred => "writer.sketch-entity-not-transferred",
            Self::WriterSketchConstraintNotTransferred => {
                "writer.sketch-constraint-not-transferred"
            }
            Self::WriterDesignReadingAssumed => "writer.design-reading-assumed",
            Self::WriterParameterExpressionNotTransferred => {
                "writer.parameter-expression-not-transferred"
            }
            Self::WriterPlaneAssumed => "writer.plane-assumed",
            Self::WriterLineLengthAssumed => "writer.line-length-assumed",
            Self::EdgePcurveAgreementSampled => "geometry.edge-pcurve-agreement-sampled",
            Self::EdgePcurveSampledToBspline => "geometry.edge-pcurve-sampled-to-bspline",
            Self::TemplateNotTransferred => "drawing.template-not-transferred",
            Self::ViewGeometryNotStored => "drawing.view-geometry-not-stored",
            Self::ViewGeometryNotTransferred => "drawing.view-geometry-not-transferred",
            Self::DrawingStyleNotTransferred => "drawing.style-not-transferred",
            Self::DrawingFactUnstated => "drawing.fact-unstated",
            Self::DrawingSheetNotTransferred => "drawing.sheet-not-transferred",
            Self::DrawingTitleBlockNotTransferred => "drawing.title-block-not-transferred",
            Self::DrawingCosmeticEdgeNotTransferred => "drawing.cosmetic-edge-not-transferred",
            Self::DrawingCosmeticVertexNotTransferred => "drawing.cosmetic-vertex-not-transferred",
            Self::DrawingCenterLineNotTransferred => "drawing.center-line-not-transferred",
            Self::DrawingGeometryFormatNotTransferred => "drawing.geometry-format-not-transferred",
            Self::DrawingAnnotationPositionFrameAssumed => {
                "drawing.annotation-position-frame-assumed"
            }
            Self::DrawingDimensionGeometryNotTransferred => {
                "drawing.dimension-geometry-not-transferred"
            }
            Self::MeshPlacementNotTransferred => "geometry.mesh-placement-not-transferred",
            Self::MeshPlacementBounded => "geometry.mesh-placement-bounded",
            Self::PersistencePayloadUnresolved => "metadata.persistence-payload-unresolved",
            Self::PersistenceSideEntryUnresolved => "metadata.persistence-side-entry-unresolved",
            Self::PersistenceCountNoncanonical => "metadata.persistence-count-noncanonical",
            Self::PersistencePropertyRepeated => "metadata.persistence-property-repeated",
            Self::FeatureCyclicHistory => "feature.cyclic-history",
            Self::FeaturePrimitivePlacementUnresolved => "feature.primitive-placement-unresolved",
            Self::FeatureLinkPlacementUnresolved => "feature.link-placement-unresolved",
            Self::FeatureLinkContentUnresolved => "feature.link-content-unresolved",
            Self::FeatureLinkContentAssumed => "feature.link-content-assumed",
            Self::FeatureLinkSubelementUnresolved => "feature.link-subelement-unresolved",
            Self::FeatureJointUnresolved => "feature.joint-unresolved",
            Self::FeatureJointDistanceUnresolved => "feature.joint-distance-unresolved",
            Self::FeatureJointDistanceFormAssumed => "feature.joint-distance-form-assumed",
            Self::FeatureJointDistanceUnsatisfiable => "feature.joint-distance-unsatisfiable",
            Self::FeatureJointValueUnbound => "feature.joint-value-unbound",
            Self::AssemblyPlacementAliasNoncanonical => "assembly.placement-alias-noncanonical",
            Self::FeatureNativeKindRetained => "feature.native-kind-retained",
            Self::FeatureOperandNotTransferred => "feature.operand-not-transferred",
            Self::FeatureAxisLineAssumed => "feature.axis-line-assumed",
            Self::FeatureArrayCopiesUnstated => "feature.array-copies-unstated",
            Self::FeatureArrayLayoutUnstated => "feature.array-layout-unstated",
            Self::FeatureNativeValueOmitted => "feature.native-value-omitted",
            Self::FeatureSheetMetalNotTransferred => "feature.sheet-metal-not-transferred",
            Self::FeatureOutputNotStated => "feature.output-not-stated",
            Self::FeatureRevolutionNotTransferred => "feature.revolution-not-transferred",
            Self::FeatureSheetMetalWallNotTransferred => "feature.sheet-metal-wall-not-transferred",
            Self::FeatureCloneNotTransferred => "feature.clone-not-transferred",
            Self::FeatureSheetMetalCornerReliefNotTransferred => {
                "feature.sheet-metal-corner-relief-not-transferred"
            }
            Self::FeatureSheetMetalFlatPatternNotTransferred => {
                "feature.sheet-metal-flat-pattern-not-transferred"
            }
            Self::FeatureSheetMetalUnfoldDerived => "feature.sheet-metal-unfold-derived",
            Self::FeatureJointFlagUnread => "feature.joint-flag-unread",
            Self::ParameterExpressionEmpty => "parameter.expression-empty",
            Self::ParameterKindUnread => "parameter.kind-unread",
            Self::ParameterIntegerAssumed => "parameter.integer-assumed",
            Self::ParameterValueNonFinite => "parameter.value-non-finite",
            Self::ParameterDependencyDropped => "parameter.dependency-dropped",
            Self::ParameterStageNotTransferred => "parameter.stage-not-transferred",
            Self::ParameterConfigurationTableNotTransferred => {
                "parameter.configuration-table-not-transferred"
            }
            Self::ParameterBindingUnheld => "parameter.binding-unheld",
            Self::ParameterExpressionDisagrees => "parameter.expression-disagrees",
            Self::FeatureRemovalWithoutBase => "feature.removal-without-base",
            Self::SketchNativeGeometry => "sketch.native-geometry",
            Self::SketchConicNormalAssumed => "sketch.conic-normal-assumed",
            Self::SketchNurbsNative => "sketch.nurbs-native",
            Self::SketchNativeConstraint => "sketch.native-constraint",
            Self::SketchConstraintBindingConflict => "sketch.constraint-binding-conflict",
            Self::SketchExternalReferenceUnresolved => "sketch.external-reference-unresolved",
            Self::SketchExternalCacheUnresolved => "sketch.external-cache-unresolved",
            Self::AppearanceTopologyColorCountMismatch => {
                "appearance.topology-color-count-mismatch"
            }
            Self::AppearanceStateNotTransferred => "appearance.state-not-transferred",
            Self::AppearancePrimitiveSizeNotTransferred => {
                "appearance.primitive-size-not-transferred"
            }
            Self::AppearanceMaterialImageNotTransferred => {
                "appearance.material-image-not-transferred"
            }
            Self::AppearanceLineStyleNotTransferred => "appearance.line-style-not-transferred",
            Self::AppearanceLinkOverrideNotTransferred => {
                "appearance.link-override-not-transferred"
            }
            Self::AppearanceTipFaceColorsAssumed => "appearance.tip-face-colors-assumed",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::SourceGuiSchemaUnverified => "source.gui-schema-unverified",
            Self::ElementMapMetadataUnresolved => "element-map.metadata-unresolved",
            Self::ElementMapStringReferenceDangling => "element-map.string-reference-dangling",
            Self::PcurveNotTransferred => "pcurve.not-transferred",
            Self::PcurveLocationAmbiguous => "pcurve.location-ambiguous",
            Self::TopologyLocationIdentityBounded => "topology.location-identity-bounded",
            Self::TopologyWireOwnershipRetained => "topology.wire-ownership-retained",
            Self::TopologyNonBoundaryIncidenceRetained => {
                "topology.non-boundary-incidence-retained"
            }
            Self::TopologyFreeVertexIncidenceRetained => "topology.free-vertex-incidence-retained",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyFaceSurfaceUnstated => "topology.face-surface-unstated",
            Self::TopologyZeroAreaSeamFace => "topology.zero-area-seam-face",
            Self::TopologyRecordRepeated => "topology.record-repeated",
            Self::ProgramVersionNoncanonical => "metadata.program-version-noncanonical",
            Self::FileVersionNoncanonical => "metadata.file-version-noncanonical",
            Self::FileVersionUnverified => "metadata.file-version-unverified",
            Self::ContainerDirectoryRecovered => "container.directory-recovered",
            Self::ElementMapVersionUnresolved => "element-map.version-unresolved",
            Self::DesignComponentUnstated => "design.component-unstated",
            Self::DesignSketchSupportUnread => "design.sketch-support-unread",
            Self::DesignSketchSourceUnread => "design.sketch-source-unread",
            Self::DesignSketchOffsetUnstated => "design.sketch-offset-unstated",
            Self::DesignSketchOffsetUnbound => "design.sketch-offset-unbound",
            Self::DesignSketchEntityNative => "design.sketch-entity-native",
            Self::DesignSketchRelationNative => "design.sketch-relation-native",
            Self::DesignSketchLocusUnplaced => "design.sketch-locus-unplaced",
            Self::DesignSketchLocusAssumed => "design.sketch-locus-assumed",
            Self::DesignTextOutlineAsCurves => "design.text-outline-as-curves",
            Self::DesignTextOutlineUnstated => "design.text-outline-unstated",
            Self::DesignDraftOutlineAsCurves => "design.draft-outline-as-curves",
            Self::DesignDraftOutlineUnstated => "design.draft-outline-unstated",
            Self::DesignSprocketOutlineAsCurves => "design.sprocket-outline-as-curves",
            Self::DesignSprocketOutlineUnstated => "design.sprocket-outline-unstated",
            Self::ProcessOperandNotTransferred => "process.operand-not-transferred",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::MeshPlacementNotTransferred
            | Self::MeshPlacementBounded
            | Self::FeatureCyclicHistory
            | Self::FeatureNativeKindRetained
            | Self::FeatureRevolutionNotTransferred
            | Self::FeatureSheetMetalWallNotTransferred
            | Self::FeatureCloneNotTransferred
            | Self::FeatureSheetMetalCornerReliefNotTransferred
            | Self::FeatureSheetMetalFlatPatternNotTransferred
            | Self::FeatureRemovalWithoutBase
            | Self::FeaturePrimitivePlacementUnresolved
            | Self::SketchNativeGeometry
            | Self::SketchNurbsNative
            | Self::SketchNativeConstraint
            | Self::SketchConstraintBindingConflict
            | Self::PcurveLocationAmbiguous
            | Self::FeatureSheetMetalNotTransferred
            | Self::TopologyLocationIdentityBounded => Severity::Blocking,
            Self::WriterToleranceWidened => Severity::Info,
            Self::WriterRecordOmitted
            | Self::WriterPlacementAssumed
            | Self::WriterHistoryOmitted
            | Self::WriterHistoryFrozen
            | Self::WriterIntervalAssumed
            | Self::WriterFeatureNotTransferred
            | Self::WriterEdgeReferencesUnresolved
            | Self::WriterSketchEntityNotTransferred
            | Self::WriterSketchConstraintNotTransferred
            | Self::WriterDesignReadingAssumed
            | Self::WriterParameterExpressionNotTransferred
            | Self::WriterPlaneAssumed
            | Self::WriterLineLengthAssumed
            | Self::EdgePcurveAgreementSampled
            | Self::EdgePcurveSampledToBspline
            | Self::DrawingViewAxisNotTransferred
            | Self::TemplateNotTransferred
            | Self::ViewGeometryNotStored
            | Self::ViewGeometryNotTransferred
            | Self::DrawingStyleNotTransferred
            | Self::DrawingFactUnstated
            | Self::DrawingSheetNotTransferred
            | Self::DrawingTitleBlockNotTransferred
            | Self::DrawingCosmeticEdgeNotTransferred
            | Self::DrawingCosmeticVertexNotTransferred
            | Self::DrawingCenterLineNotTransferred
            | Self::DrawingGeometryFormatNotTransferred
            | Self::DrawingDimensionGeometryNotTransferred
            | Self::DrawingAnnotationPositionFrameAssumed
            | Self::SketchConicNormalAssumed
            | Self::SketchExternalCacheUnresolved
            | Self::SketchExternalReferenceUnresolved
            | Self::ParameterExpressionEmpty
            | Self::ParameterKindUnread
            | Self::ParameterIntegerAssumed
            | Self::ParameterValueNonFinite
            | Self::ParameterDependencyDropped
            | Self::ParameterStageNotTransferred
            | Self::ParameterConfigurationTableNotTransferred
            | Self::ParameterBindingUnheld
            | Self::ParameterExpressionDisagrees
            | Self::FeatureLinkPlacementUnresolved
            | Self::FeatureLinkContentUnresolved
            | Self::FeatureLinkContentAssumed
            | Self::FeatureLinkSubelementUnresolved
            | Self::FeatureJointUnresolved
            | Self::FeatureJointDistanceUnresolved
            | Self::FeatureJointDistanceFormAssumed
            | Self::FeatureJointDistanceUnsatisfiable
            | Self::FeatureJointValueUnbound
            | Self::FeatureJointFlagUnread
            | Self::FeatureOperandNotTransferred
            | Self::FeatureAxisLineAssumed
            | Self::FeatureArrayCopiesUnstated
            | Self::FeatureArrayLayoutUnstated
            | Self::FeatureNativeValueOmitted
            | Self::FeatureOutputNotStated
            | Self::FeatureSheetMetalUnfoldDerived
            | Self::AssemblyPlacementAliasNoncanonical
            | Self::PersistencePayloadUnresolved
            | Self::PersistenceSideEntryUnresolved
            | Self::PersistenceCountNoncanonical
            | Self::PersistencePropertyRepeated
            | Self::AppearanceTopologyColorCountMismatch
            | Self::AppearancePrimitiveSizeNotTransferred
            | Self::AppearanceStateNotTransferred
            | Self::AppearanceMaterialImageNotTransferred
            | Self::AppearanceLineStyleNotTransferred
            | Self::AppearanceLinkOverrideNotTransferred
            | Self::AppearanceTipFaceColorsAssumed
            | Self::SourceDialectUnverified
            | Self::SourceGuiSchemaUnverified
            | Self::ElementMapMetadataUnresolved
            | Self::ElementMapStringReferenceDangling
            | Self::PcurveNotTransferred
            | Self::TopologyWireOwnershipRetained
            | Self::TopologyNonBoundaryIncidenceRetained
            | Self::TopologyFreeVertexIncidenceRetained
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyFaceSurfaceUnstated
            | Self::TopologyZeroAreaSeamFace
            | Self::TopologyRecordRepeated
            | Self::ProgramVersionNoncanonical
            | Self::FileVersionNoncanonical
            | Self::FileVersionUnverified
            | Self::ContainerDirectoryRecovered
            | Self::ElementMapVersionUnresolved
            | Self::DesignComponentUnstated
            | Self::DesignSketchSupportUnread
            | Self::DesignSketchSourceUnread
            | Self::DesignSketchOffsetUnstated
            | Self::DesignSketchOffsetUnbound
            | Self::DesignSketchEntityNative
            | Self::DesignSketchRelationNative
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAssumed
            | Self::DesignTextOutlineAsCurves
            | Self::DesignTextOutlineUnstated
            | Self::DesignDraftOutlineAsCurves
            | Self::DesignDraftOutlineUnstated
            | Self::DesignSprocketOutlineAsCurves
            | Self::DesignSprocketOutlineUnstated
            | Self::ProcessOperandNotTransferred => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::MeshPlacementNotTransferred | Self::MeshPlacementBounded => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::WriterRecordOmitted
            | Self::WriterIntervalAssumed
            | Self::WriterFeatureNotTransferred
            | Self::WriterEdgeReferencesUnresolved
            | Self::WriterSketchEntityNotTransferred
            | Self::WriterSketchConstraintNotTransferred
            | Self::WriterDesignReadingAssumed
            | Self::WriterParameterExpressionNotTransferred => LossTaxonomy::RecordNotTyped,
            Self::WriterPlaneAssumed => LossTaxonomy::CarrierAxisInferred,
            Self::WriterHistoryOmitted | Self::WriterHistoryFrozen => {
                LossTaxonomy::ParametricRecordOmitted
            }
            Self::WriterPlacementAssumed | Self::WriterLineLengthAssumed => {
                LossTaxonomy::RecordNotTyped
            }
            Self::EdgePcurveAgreementSampled | Self::EdgePcurveSampledToBspline => {
                LossTaxonomy::GeometryAgreementSampled
            }
            Self::DrawingViewAxisNotTransferred
            | Self::TemplateNotTransferred
            | Self::ViewGeometryNotStored
            | Self::ViewGeometryNotTransferred
            | Self::DrawingStyleNotTransferred
            | Self::DrawingFactUnstated
            | Self::DrawingSheetNotTransferred
            | Self::DrawingTitleBlockNotTransferred
            | Self::DrawingCosmeticEdgeNotTransferred
            | Self::DrawingCosmeticVertexNotTransferred
            | Self::DrawingCenterLineNotTransferred
            | Self::DrawingGeometryFormatNotTransferred
            | Self::DrawingDimensionGeometryNotTransferred
            | Self::PersistencePayloadUnresolved
            | Self::PersistenceSideEntryUnresolved => LossTaxonomy::RecordNotTyped,
            Self::DrawingAnnotationPositionFrameAssumed
            | Self::AppearanceTipFaceColorsAssumed
            | Self::FeatureLinkContentAssumed
            | Self::WriterToleranceWidened => LossTaxonomy::DecodeDiagnostic,
            Self::FeatureCyclicHistory
            | Self::FeatureNativeKindRetained
            | Self::FeatureRevolutionNotTransferred
            | Self::FeatureSheetMetalWallNotTransferred
            | Self::FeatureCloneNotTransferred
            | Self::FeatureSheetMetalCornerReliefNotTransferred
            | Self::FeatureSheetMetalFlatPatternNotTransferred
            | Self::FeatureRemovalWithoutBase
            | Self::FeaturePrimitivePlacementUnresolved
            | Self::FeatureLinkPlacementUnresolved
            | Self::FeatureLinkContentUnresolved
            | Self::FeatureLinkSubelementUnresolved
            | Self::FeatureJointUnresolved
            | Self::FeatureJointDistanceUnresolved
            | Self::FeatureJointDistanceFormAssumed
            | Self::FeatureJointDistanceUnsatisfiable
            | Self::FeatureJointValueUnbound
            | Self::FeatureJointFlagUnread
            | Self::FeatureOperandNotTransferred
            | Self::FeatureAxisLineAssumed
            | Self::FeatureArrayCopiesUnstated
            | Self::FeatureArrayLayoutUnstated
            | Self::FeatureNativeValueOmitted
            | Self::FeatureSheetMetalNotTransferred
            | Self::FeatureSheetMetalUnfoldDerived
            | Self::FeatureOutputNotStated => LossTaxonomy::FeatureHistoryRetained,
            Self::SketchConicNormalAssumed
            | Self::SketchExternalCacheUnresolved
            | Self::SketchExternalReferenceUnresolved
            | Self::SketchNativeGeometry
            | Self::SketchNurbsNative
            | Self::SketchNativeConstraint
            | Self::SketchConstraintBindingConflict
            | Self::ParameterExpressionEmpty
            | Self::ParameterKindUnread
            | Self::ParameterIntegerAssumed
            | Self::ParameterValueNonFinite
            | Self::ParameterDependencyDropped
            | Self::ParameterStageNotTransferred
            | Self::ParameterConfigurationTableNotTransferred
            | Self::ParameterBindingUnheld
            | Self::ParameterExpressionDisagrees
            | Self::ElementMapMetadataUnresolved
            | Self::ElementMapStringReferenceDangling
            | Self::PcurveNotTransferred
            | Self::PcurveLocationAmbiguous
            | Self::TopologyLocationIdentityBounded
            | Self::TopologyWireOwnershipRetained
            | Self::TopologyNonBoundaryIncidenceRetained
            | Self::TopologyFreeVertexIncidenceRetained
            | Self::TopologyRecordRepeated => LossTaxonomy::RecordNotTyped,
            Self::TopologyFaceBoundaryUnstated | Self::TopologyFaceSurfaceUnstated => {
                LossTaxonomy::TopologyNotTransferred
            }
            Self::TopologyZeroAreaSeamFace => LossTaxonomy::DecodeDiagnostic,
            Self::AppearanceTopologyColorCountMismatch
            | Self::AppearancePrimitiveSizeNotTransferred
            | Self::AppearanceStateNotTransferred
            | Self::AppearanceMaterialImageNotTransferred
            | Self::AppearanceLineStyleNotTransferred
            | Self::AppearanceLinkOverrideNotTransferred => LossTaxonomy::MaterialNotTransferred,
            Self::PersistenceCountNoncanonical
            | Self::PersistencePropertyRepeated
            | Self::ProgramVersionNoncanonical
            | Self::FileVersionNoncanonical
            | Self::FileVersionUnverified
            | Self::ContainerDirectoryRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::ElementMapVersionUnresolved => LossTaxonomy::RecordNotTyped,
            Self::DesignComponentUnstated
            | Self::DesignSketchSupportUnread
            | Self::DesignSketchSourceUnread
            | Self::DesignSketchOffsetUnstated
            | Self::DesignSketchOffsetUnbound
            | Self::DesignSketchEntityNative
            | Self::DesignSketchRelationNative
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAssumed
            | Self::DesignTextOutlineAsCurves
            | Self::DesignTextOutlineUnstated
            | Self::DesignDraftOutlineAsCurves
            | Self::DesignDraftOutlineUnstated
            | Self::DesignSprocketOutlineAsCurves
            | Self::DesignSprocketOutlineUnstated => LossTaxonomy::FeatureHistoryRetained,
            Self::ProcessOperandNotTransferred => LossTaxonomy::RecordNotTyped,
            Self::AssemblyPlacementAliasNoncanonical => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::SourceGuiSchemaUnverified => LossTaxonomy::SourceDialectUnverified,
        }
    }

    /// The strict floor `freecad_fcstd.md` §14 states: a persistence count
    /// or a root version attribute that breaks the `Document.xml` grammar, or
    /// a reference to a record that a table read in full lacks, which the
    /// decoder reads past, pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::PersistenceSideEntryUnresolved
            | Self::PersistenceCountNoncanonical
            | Self::ElementMapStringReferenceDangling
            | Self::ProgramVersionNoncanonical
            | Self::FileVersionNoncanonical
            | Self::ContainerDirectoryRecovered => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    fn kind(self) -> LossKind {
        NamespacedLossKind::new(NAMESPACE, self.code(), self.shared_taxonomy())
            .with_strict_floor(self.strict_floor())
            .into()
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::FreecadLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = FreecadLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "drawing.template-not-transferred",
                "writer.record-omitted",
                "writer.placement-assumed",
                "writer.tolerance-widened",
                "writer.history-omitted",
                "writer.history-frozen",
                "writer.interval-assumed",
                "writer.feature-not-transferred",
                "writer.edge-references-unresolved",
                "writer.sketch-entity-not-transferred",
                "writer.sketch-constraint-not-transferred",
                "writer.design-reading-assumed",
                "writer.parameter-expression-not-transferred",
                "writer.plane-assumed",
                "writer.line-length-assumed",
                "geometry.edge-pcurve-agreement-sampled",
                "geometry.edge-pcurve-sampled-to-bspline",
                "drawing.view-axis-not-transferred",
                "drawing.view-geometry-not-stored",
                "drawing.view-geometry-not-transferred",
                "drawing.style-not-transferred",
                "drawing.fact-unstated",
                "drawing.sheet-not-transferred",
                "drawing.title-block-not-transferred",
                "drawing.cosmetic-edge-not-transferred",
                "drawing.cosmetic-vertex-not-transferred",
                "drawing.center-line-not-transferred",
                "drawing.geometry-format-not-transferred",
                "drawing.dimension-geometry-not-transferred",
                "drawing.annotation-position-frame-assumed",
                "geometry.mesh-placement-not-transferred",
                "geometry.mesh-placement-bounded",
                "metadata.persistence-payload-unresolved",
                "metadata.persistence-side-entry-unresolved",
                "metadata.persistence-count-noncanonical",
                "metadata.persistence-property-repeated",
                "feature.cyclic-history",
                "feature.native-kind-retained",
                "feature.operand-not-transferred",
                "feature.axis-line-assumed",
                "feature.array-copies-unstated",
                "feature.array-layout-unstated",
                "feature.native-value-omitted",
                "feature.sheet-metal-not-transferred",
                "feature.output-not-stated",
                "feature.revolution-not-transferred",
                "feature.sheet-metal-wall-not-transferred",
                "feature.clone-not-transferred",
                "feature.sheet-metal-corner-relief-not-transferred",
                "feature.sheet-metal-flat-pattern-not-transferred",
                "feature.sheet-metal-unfold-derived",
                "feature.removal-without-base",
                "feature.primitive-placement-unresolved",
                "feature.link-placement-unresolved",
                "feature.link-content-unresolved",
                "feature.link-content-assumed",
                "feature.link-subelement-unresolved",
                "feature.joint-unresolved",
                "feature.joint-distance-unresolved",
                "feature.joint-distance-form-assumed",
                "feature.joint-distance-unsatisfiable",
                "feature.joint-value-unbound",
                "feature.joint-flag-unread",
                "assembly.placement-alias-noncanonical",
                "parameter.expression-empty",
                "parameter.kind-unread",
                "parameter.integer-assumed",
                "parameter.value-non-finite",
                "parameter.dependency-dropped",
                "parameter.stage-not-transferred",
                "parameter.configuration-table-not-transferred",
                "parameter.binding-unheld",
                "parameter.expression-disagrees",
                "sketch.native-geometry",
                "sketch.nurbs-native",
                "sketch.conic-normal-assumed",
                "sketch.native-constraint",
                "sketch.constraint-binding-conflict",
                "sketch.external-reference-unresolved",
                "sketch.external-cache-unresolved",
                "appearance.topology-color-count-mismatch",
                "appearance.primitive-size-not-transferred",
                "appearance.state-not-transferred",
                "appearance.material-image-not-transferred",
                "appearance.line-style-not-transferred",
                "appearance.link-override-not-transferred",
                "appearance.tip-face-colors-assumed",
                "source.dialect-unverified",
                "source.gui-schema-unverified",
                "element-map.metadata-unresolved",
                "element-map.string-reference-dangling",
                "pcurve.not-transferred",
                "pcurve.location-ambiguous",
                "topology.location-identity-bounded",
                "topology.non-boundary-incidence-retained",
                "topology.free-vertex-incidence-retained",
                "topology.wire-ownership-retained",
                "topology.face-boundary-unstated",
                "topology.face-surface-unstated",
                "topology.zero-area-seam-face",
                "topology.record-repeated",
                "metadata.program-version-noncanonical",
                "metadata.file-version-noncanonical",
                "metadata.file-version-unverified",
                "container.directory-recovered",
                "element-map.version-unresolved",
                "design.sketch-support-unread",
                "design.component-unstated",
                "design.sketch-source-unread",
                "design.sketch-offset-unstated",
                "design.sketch-offset-unbound",
                "design.sketch-entity-native",
                "design.sketch-relation-native",
                "design.sketch-locus-unplaced",
                "design.sketch-locus-assumed",
                "design.text-outline-as-curves",
                "design.text-outline-unstated",
                "design.draft-outline-as-curves",
                "design.draft-outline-unstated",
                "design.sprocket-outline-as-curves",
                "design.sprocket-outline-unstated",
                "process.operand-not-transferred",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            FreecadLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    /// The floor codes `freecad_fcstd.md` (Strict floors) lists pin
    /// Warning, and no other code pins a floor.
    #[test]
    fn strict_floors_are_the_listed_codes() {
        use cadmpeg_ir::report::Severity;
        let floored: Vec<_> = FreecadLossCode::ALL
            .iter()
            .filter_map(|code| code.kind().strict_floor().map(|floor| (code.code(), floor)))
            .collect();
        assert_eq!(
            floored,
            [
                (
                    "metadata.persistence-side-entry-unresolved",
                    Severity::Warning
                ),
                ("metadata.persistence-count-noncanonical", Severity::Warning),
                ("element-map.string-reference-dangling", Severity::Warning),
                ("metadata.program-version-noncanonical", Severity::Warning),
                ("metadata.file-version-noncanonical", Severity::Warning),
                ("container.directory-recovered", Severity::Warning),
            ]
        );
    }
}
