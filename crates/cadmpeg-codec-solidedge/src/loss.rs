// SPDX-License-Identifier: Apache-2.0
//! Stable Solid Edge transfer-loss vocabulary.

use cadmpeg_ir::report::loss::{LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("solidedge");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SolidEdgeLossCode {
    ContainerNoncanonical,
    ContainerClusterTableAssumed,
    ContainerStreamsUndecoded,
    DrawingSheetFramingAssumed,
    DrawingSheetReferenceUnresolved,
    DrawingSheetPrefixUnread,
    DrawingSheetNameUnread,
    DrawingSheetDimensionsUnread,
    DrawingContentUnread,
    DrawingCurveUnread,
    DrawingCurveSegmentsUnread,
    DrawingCurveEdgeUnread,
    DrawingCurveAssumed,
    DrawingCurveOwnerUnread,
    DrawingCurveOwnerAssumed,

    DrawingNoteUnread,
    DrawingBalloonUnread,
    DrawingAnnotationAssumed,
    DrawingMemberListUnread,
    DrawingDimensionUnread,
    DrawingDimensionAssumed,
    DrawingDimensionOwnerUnread,
    DrawingDimensionViewUnread,
    DrawingDimensionTargetUnread,
    DrawingDimensionTargetAssumed,
    DrawingDimensionTextOffsetAssumed,
    DrawingViewFormUnread,
    DrawingViewPrefixAssumed,
    DrawingViewDirectionUnread,
    DrawingViewXDirectionUnread,
    DrawingViewDerivationUnread,
    DrawingViewProjectionUnread,
    DrawingViewProjectionAssumed,
    DrawingViewModelUnread,
    DrawingViewOwnerUnread,
    DrawingViewScaleUnread,
    DrawingViewPositionUnread,
    DrawingViewRotationUnread,


    BodiesPending,
    UnitsUnread,
    SettingsNotTransferred,
    UnitCodeUnknown,
    UnitNotNeutral,
    ParametersUnread,
    ParameterValueUnread,
    ParameterExpressionUnread,
    ParameterLinkMismatch,
    ParameterDiameterAssumed,
    ParameterDoubledDistanceAssumed,
    ObjectReadsCapped,
    FeatureStorageUnread,
    FeatureChainAssumed,
    FeatureLegacyOperandsAssumed,
    AssemblyCopyHeaderUnread,
    AssemblyCopyOperandsPending,
    AssemblyCopyAssumed,
    FeatureTypeRelationUnread,
    FeatureNavigatorAbsent,
    FeatureNavigatorTailUnread,
    FeatureUnlisted,
    FeatureFlatSectionUnread,
    FeatureSynchronousEmptyAssumed,
    FeatureSheetCutoutAssumed,
    FeatureBodySourceUnread,
    FeatureOperandsPending,
    FeatureKindUnknown,
    FeatureStoredBodyUnread,
    FeatureStoredBodyAssumed,
    FeaturePartCopyAssumed,
    FeaturePartCopyUnread,
    FeatureBooleanTargetAssumed,
    FeatureBooleanTargetUnread,
    FeatureRollbackUnread,
    FeatureFolderUnread,
    FeatureFolderNameUnread,
    FeatureSuppressionUnread,
    SketchUnread,
    SketchStandaloneAssumed,
    SketchRelationsUnread,
    SketchRelationDisagrees,
    SketchFixedPointAssumed,
    SketchProjectionEndsDiffer,
    SketchDimensionDrivingAssumed,
    SketchDimensionPointsAssumed,
    SketchDimensionKindAssumed,
    SketchDimensionReferenceAssumed,
    SketchExtremePointAssumed,
    SketchDimensionFormulaUnread,
    SketchProxyTagAssumed,
    SketchProjectedOperandAssumed,
    SketchExternalProjectionUnchecked,
    SketchPolynomialAssumed,
    SketchArcDirectionAssumed,
    SketchArcFieldAssumed,
    SketchEllipticalArcAssumed,
    SketchDeletedMemberAssumed,
    SketchPatternProfileAssumed,
    SketchPatternLinkNotTransferred,
    SketchCurrentMemberAssumed,
    SketchSharedCurveLinkNotTransferred,
    FeatureExtentUnread,
    FeatureAxisSourceUnread,
    FeatureRevolveSenseAssumed,
    FeatureRevolveAngleAssumed,
    FeatureLoftGuidesAssumed,
    FeatureLoftCutoutAssumed,
    FeatureLoftProxySectionAssumed,
    FeatureHelixCutoutAssumed,
    FeatureHelixHandAssumed,
    FeatureSpatialSketchAssumed,
    FeatureCurveByTableAssumed,
    FeatureProfileSideAssumed,
    FeatureOpenProfileSideUnread,
    FeatureOpenProfileSideAssumed,
    FeatureBodyBoxAssumed,
    FeatureOpenProfileClosureAssumed,
    FeatureOpenProfileClosureUnread,
    FeatureExternalVertexAssumed,
    FeatureConstructionStateAssumed,
    FeatureKeyPointPickAssumed,
    FeatureKeyPointSidesAssumed,
    FeatureLimitPlanesAssumed,
    FeatureLimitOrderAssumed,
    FeatureLimitBodyAssumed,
    FeatureProfileCombinationAssumed,
    FeaturePlaneConstructionAssumed,
    FeaturePlaneOriginAssumed,
    FeaturePlaneUnread,
    FeatureCsysConstructionAssumed,
    FeatureCsysUnread,
    FeatureHelixThinWallNative,
    FeatureHelixPitchInvalid,
    FeatureHelixTaperSideAssumed,
    FeatureHelixTaperSideUnread,
    FeatureSweepScaleUnread,
    FeatureDressupUnread,
    FeatureDraftAssumed,
    FeatureMoveFaceAssumed,
    FeatureThreadUnread,
    FeatureThreadAssumed,
    FeatureThreadDepthAssumed,
    FeatureSelectionUnread,
    FeaturePickFaceMissing,
    FeaturePickNameAmbiguous,
    FeaturePickUnresolved,
    FaceProducerUnlinked,
    FacePatternCopyUnstated,
    FeaturePatternUnread,
    FeaturePatternOccurrencesUnread,
    FeaturePatternSeedsAssumed,
    FeaturePatternCurveAssumed,
    FeatureConstructionOffsetAssumed,
    FeatureConstructionOffsetUnread,
    FeatureConstructionExtrudeAssumed,
    FeatureConstructionExtrudeUnread,
    FeatureConstructionLoftUnread,
    FeatureConstructionLoftAssumed,
    FeatureConstructionIntersectionAssumed,
    FeatureConstructionIntersectionUnread,
    FeatureSweepCurvePathAssumed,
    FeatureMirrorLayoutAssumed,
    FeatureBodyPatternAssumed,
    FeaturePatternSenseAssumed,
    FamilyMemberUnread,
    FamilyReplacementAssumed,
    FamilyOccurrenceMismatch,
    AssemblyGroundingUnread,
    AssemblyStorageUnread,
    AssemblyOccurrenceUnread,
    AssemblyOccurrenceNameUnread,
    AssemblyReferenceTailShifted,
    AssemblyOccurrenceOrderAssumed,
    AssemblyCollectionFormAssumed,
    AssemblyReferenceUnread,
    AssemblyComponentsExternal,
    AssemblyInstanceBodyAssumed,
    AssemblyEmbeddedBodyUnlinked,
    AssemblyVisibilityUnread,
    AssemblyVisibilityFormAssumed,
    AssemblyPatternUnread,
    SheetMetalRuleUnread,
    SheetMetalBendMethodUnread,
    SheetMetalBendValueUnstated,
    SheetMetalReliefUnstated,
    SheetMetalBaseTabUnread,
    SheetMetalTabAssumed,
    SheetMetalInsertBendAssumed,
    SheetMetalFlangeFieldUnread,
    SheetMetalHemFieldUnread,
    SheetMetalContourFlangeUnread,
    SheetMetalLoftedFlangeUnread,
    SheetMetalLoftedFlangeAssumed,
    SheetMetalLoftedFlangeNotTransferred,
    SheetMetalContourFlangeAttachmentAssumed,
    SheetMetalContourThicknessAssumed,
    SheetMetalBendOperandUnread,
    SheetMetalCornerFieldUnread,
    SheetMetalCornerUnstated,
    SheetMetalCornerAssumed,
    AssemblyRelationUnread,
    AssemblyOldRelationPrefixAssumed,
    AssemblyOldListAssumed,
    AssemblyRefPlanePickAssumed,
    AssemblyRefPlaneWordAssumed,
    AssemblyRatioUnread,
    AssemblyAngularThirdPickAssumed,
    AssemblyRelationNotTyped,
    AssemblyGroundDisagrees,
    PartitionIncomplete,
    PartitionOtherUnread,
    PrimaryStateAssumed,
    SurfaceTorusSheetUnresolved,
    SurfaceTorusSheetAssumed,
    SurfaceUnsupported,
    SurfaceSpunUnsupported,
    SurfaceBlendSubtypeAssumed,
    SurfaceSpunLimitsAssumed,
    SurfaceSweptScaleAssumed,
    SurfaceSweptScaleUnsupported,
    SurfaceSweptSectionUnsupported,
    SurfaceSweptVectorUnsupported,
    CurveUnsupported,
    EdgeTrimUnresolved,
    CurveIntersectionTrimAssumed,
    DialectLayerCollision,
    KernelUnverified,
    KernelSchemaFieldsAssumed,
    AttributesPending,
    AttributesNameConflict,
    MaterialRecordUnread,
    MaterialDensityUnread,
    MaterialDensityDisagrees,
    MaterialPropertyUnread,
    MaterialPropertyUntyped,
    EdgePcurveUnattached,
    EdgePcurveUnchecked,
    IntersectionChartCountAssumed,
    IntersectionChartReduced,
    IntersectionSupportDropped,
    EdgeCarrierSampled,
    EdgeBlendParameterAssumed,
    IntersectionFrameFromSupportsAssumed,
    TopologyToleranceInvalid,
    BodyResolutionInvalid,
    BodyResolutionUnread,
    IntersectionPlanarSupportAssumed,
    IntersectionNurbsBoundaryAssumed,
    IntersectionNurbsIsolineAssumed,
    EdgeToleranceWidened,
    SurfaceUnresolved,
    CurveUnresolved,
    TopologyFaceBoundaryUnstated,
    TopologyFinLinkUnpairedAssumed,
    ChainTruncated,
    VertexUnresolved,
    CurveConstructionDropped,
    RegionFacesUntransferred,
    BodyPlacementUnread,
    BodyConstruction,
    FeatureHoleExtentAssumed,
    FeatureHoleSideAssumed,
    FeatureHolePositionsResolved,
    FeatureSecondExtentAssumed,
    FeatureHoleThreadAssumed,
    ScaleBodyUnread,
    ScaleOriginUnread,
    ScaleFactorInvalid,
    BodyRoleAssumed,
    BodyDisplayUnread,
    BodyNameAssumed,
    BodyDisplayAssumed,
    FeatureRoundRadiusAssumed,
    DisplayStreamUnread,
    DisplayPackedTrailerExtra,
    DisplayBodyStyleAssumed,
    DisplayFaceStyleAssumed,
    DisplayStyleFieldUnread,
    DisplayMeshVertexColorUnread,
    DisplayMeshFaceUnbound,
    DisplayMeshSizeOverstated,
    FeatureEdgeStopAssumed,
    FeatureNotAppliedAssumed,
}
}

impl SolidEdgeLossCode {
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let (code, taxonomy) = match self {
            Self::DrawingNoteUnread => {
                ("drawing.note-unread", LossTaxonomy::MetadataNotTransferred)
            }
            Self::DrawingBalloonUnread => (
                "drawing.balloon-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingAnnotationAssumed => {
                ("drawing.annotation-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingDimensionUnread => (
                "drawing.dimension-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingDimensionAssumed => {
                ("drawing.dimension-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingDimensionOwnerUnread => (
                "drawing.dimension-owner-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingDimensionViewUnread => (
                "drawing.dimension-view-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingMemberListUnread => (
                "drawing.member-list-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingDimensionTargetUnread => (
                "drawing.dimension-target-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DrawingDimensionTargetAssumed => (
                "drawing.dimension-target-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingDimensionTextOffsetAssumed => (
                "drawing.dimension-text-offset-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingSheetFramingAssumed => (
                "drawing.sheet-framing-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingSheetReferenceUnresolved => (
                "drawing.sheet-reference-unresolved",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingSheetPrefixUnread => (
                "drawing.sheet-prefix-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingSheetNameUnread => {
                ("drawing.sheet-name-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingSheetDimensionsUnread => (
                "drawing.sheet-dimensions-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingViewPrefixAssumed => (
                "drawing.view-prefix-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingViewFormUnread => {
                ("drawing.view-form-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingViewDirectionUnread => (
                "drawing.view-direction-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingViewXDirectionUnread => (
                "drawing.view-x-direction-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingViewDerivationUnread => (
                "drawing.view-derivation-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingViewProjectionAssumed => (
                "drawing.view-projection-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingViewProjectionUnread => (
                "drawing.view-projection-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingViewModelUnread => {
                ("drawing.view-model-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingViewOwnerUnread => {
                ("drawing.view-owner-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingViewScaleUnread => {
                ("drawing.view-scale-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingViewPositionUnread => (
                "drawing.view-position-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingCurveUnread => ("drawing.curve-unread", LossTaxonomy::DecodeDiagnostic),
            Self::DrawingCurveSegmentsUnread => (
                "drawing.curve-segments-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingCurveEdgeUnread => {
                ("drawing.curve-edge-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingCurveAssumed => ("drawing.curve-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::DrawingCurveOwnerAssumed => (
                "drawing.curve-owner-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingCurveOwnerUnread => {
                ("drawing.curve-owner-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DrawingViewRotationUnread => (
                "drawing.view-rotation-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DrawingContentUnread => {
                ("drawing.content-unread", LossTaxonomy::DecodeDiagnostic)
            }

            Self::ContainerNoncanonical => (
                "container.noncanonical",
                LossTaxonomy::NoncanonicalSourceSyntax,
            ),
            Self::ContainerClusterTableAssumed => (
                "container.cluster-table-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::ContainerStreamsUndecoded => (
                "container.streams-undecoded",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FamilyReplacementAssumed => {
                ("family.replacement-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FamilyMemberUnread => ("family.member-unread", LossTaxonomy::DecodeDiagnostic),
            Self::FamilyOccurrenceMismatch => {
                ("family.occurrence-mismatch", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SettingsNotTransferred => (
                "settings.not-transferred",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::UnitsUnread => ("units.unread", LossTaxonomy::MetadataNotTransferred),
            Self::UnitCodeUnknown => ("units.code-unknown", LossTaxonomy::MetadataNotTransferred),
            Self::UnitNotNeutral => ("units.not-neutral", LossTaxonomy::MetadataNotTransferred),
            Self::ParametersUnread => ("parameters.unread", LossTaxonomy::MetadataNotTransferred),
            Self::ParameterValueUnread => (
                "parameters.value-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ParameterExpressionUnread => (
                "parameters.expression-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::ParameterLinkMismatch => {
                ("parameters.link-mismatch", LossTaxonomy::DecodeDiagnostic)
            }
            Self::ParameterDiameterAssumed => (
                "parameters.diameter-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::ParameterDoubledDistanceAssumed => (
                "parameters.doubled-distance-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyCopyHeaderUnread => (
                "assembly.copy-header-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyCopyOperandsPending => (
                "assembly.copy-operands-pending",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::AssemblyCopyAssumed => ("assembly.copy-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::FeatureLegacyOperandsAssumed => (
                "feature.legacy-operands-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureChainAssumed => ("feature.chain-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::ObjectReadsCapped => {
                ("storage.object-reads-capped", LossTaxonomy::RecordNotTyped)
            }
            Self::FeatureStorageUnread => {
                ("feature.storage-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureTypeRelationUnread => (
                "feature.type-relation-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FeatureNavigatorAbsent => {
                ("feature.navigator-absent", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureNavigatorTailUnread => (
                "feature.navigator-tail-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureSynchronousEmptyAssumed => (
                "feature.synchronous-empty-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureSheetCutoutAssumed => (
                "feature.sheet-cutout-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureUnlisted => ("feature.unlisted", LossTaxonomy::RecordNotTyped),
            Self::FeatureFlatSectionUnread => {
                ("feature.flat-section-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::FeatureBodySourceUnread => {
                ("feature.body-source-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureOperandsPending => {
                ("feature.operands-pending", LossTaxonomy::RecordNotTyped)
            }
            Self::FeaturePartCopyAssumed => {
                ("feature.part-copy-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureBooleanTargetAssumed => (
                "feature.boolean-target-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureBooleanTargetUnread => (
                "feature.boolean-target-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeaturePartCopyUnread => {
                ("feature.part-copy-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::FeatureKindUnknown => ("feature.kind-unknown", LossTaxonomy::RecordNotTyped),
            Self::FeatureStoredBodyUnread => {
                ("feature.stored-body-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::FeatureStoredBodyAssumed => (
                "feature.stored-body-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureFolderUnread => (
                "feature.folder-unread",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchUnread => ("sketch.unread", LossTaxonomy::FeatureHistoryRetained),
            Self::SketchRelationsUnread => {
                ("sketch.relations-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::SketchRelationDisagrees => {
                ("sketch.relation-disagrees", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SketchFixedPointAssumed => {
                ("sketch.fixed-point-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SketchProjectionEndsDiffer => (
                "sketch.projection-ends-differ",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchDimensionDrivingAssumed => (
                "sketch.dimension-driving-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchDimensionPointsAssumed => (
                "sketch.dimension-points-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchDimensionKindAssumed => (
                "sketch.dimension-kind-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchDimensionReferenceAssumed => (
                "sketch.dimension-reference-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchExtremePointAssumed => (
                "sketch.extreme-point-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchDimensionFormulaUnread => (
                "sketch.dimension-formula-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::SketchProxyTagAssumed => {
                ("sketch.proxy-tag-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SketchProjectedOperandAssumed => (
                "sketch.projected-operand-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchExternalProjectionUnchecked => (
                "sketch.external-projection-unchecked",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureFolderNameUnread => (
                "feature.folder-name-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FeatureSuppressionUnread => (
                "feature.suppression-unread",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::FeatureProfileCombinationAssumed => (
                "feature.profile-combination-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureOpenProfileSideUnread => (
                "feature.open-profile-side-unread",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureOpenProfileSideAssumed => (
                "feature.open-profile-side-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureOpenProfileClosureAssumed => (
                "feature.open-profile-closure-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureOpenProfileClosureUnread => (
                "feature.open-profile-closure-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FeatureBodyBoxAssumed => {
                ("feature.body-box-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureProfileSideAssumed => (
                "feature.profile-side-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::FeatureAxisSourceUnread => (
                "feature.axis-source-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FeatureRevolveSenseAssumed => (
                "feature.revolve-sense-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::FeatureRevolveAngleAssumed => (
                "feature.revolve-angle-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureLoftGuidesAssumed => (
                "feature.loft-guides-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureLoftCutoutAssumed => (
                "feature.loft-cutout-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureLoftProxySectionAssumed => (
                "feature.loft-proxy-section-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureHelixCutoutAssumed => (
                "feature.helix-cutout-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureHelixHandAssumed => {
                ("feature.helix-hand-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureSpatialSketchAssumed => (
                "feature.spatial-sketch-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureCurveByTableAssumed => (
                "feature.curve-by-table-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureKeyPointSidesAssumed => (
                "feature.key-point-sides-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureLimitPlanesAssumed => (
                "feature.limit-planes-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureLimitOrderAssumed => (
                "feature.limit-order-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureLimitBodyAssumed => {
                ("feature.limit-body-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureKeyPointPickAssumed => (
                "feature.key-point-pick-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureHelixThinWallNative => (
                "feature.helix-thin-wall-native",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureHelixPitchInvalid => (
                "feature.helix-pitch-invalid",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::FeatureHelixTaperSideAssumed => (
                "feature.helix-taper-side-assumed",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureHelixTaperSideUnread => (
                "feature.helix-taper-side-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureSweepScaleUnread => {
                ("feature.sweep-scale-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::FeatureExtentUnread => ("feature.extent-unread", LossTaxonomy::RecordNotTyped),
            Self::FeatureDressupUnread => ("feature.dressup-unread", LossTaxonomy::RecordNotTyped),
            Self::FeatureDraftAssumed => ("feature.draft-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::FeatureMoveFaceAssumed => {
                ("feature.move-face-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureThreadUnread => ("feature.thread-unread", LossTaxonomy::RecordNotTyped),
            Self::FeatureThreadAssumed => {
                ("feature.thread-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureHolePositionsResolved => (
                "feature.hole-positions-resolved",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureSecondExtentAssumed => (
                "feature.second-extent-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureHoleThreadAssumed => (
                "feature.hole-thread-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureHoleSideAssumed => {
                ("feature.hole-side-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureHoleExtentAssumed => (
                "feature.hole-extent-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureThreadDepthAssumed => (
                "feature.thread-depth-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureSelectionUnread => {
                ("feature.selection-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::FeaturePickFaceMissing => (
                "feature.pick-face-missing",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FeaturePickNameAmbiguous => (
                "feature.pick-name-ambiguous",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FeaturePickUnresolved => (
                "feature.pick-unresolved",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FaceProducerUnlinked => (
                "face.producer-unlinked",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FacePatternCopyUnstated => (
                "face.pattern-copy-unstated",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::FeatureMirrorLayoutAssumed => (
                "feature.mirror-layout-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureBodyPatternAssumed => (
                "feature.body-pattern-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeaturePatternSenseAssumed => (
                "feature.pattern-sense-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::FeaturePlaneConstructionAssumed => (
                "feature.plane-construction-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeaturePlaneOriginAssumed => (
                "feature.plane-origin-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeaturePlaneUnread => ("feature.plane-unread", LossTaxonomy::RecordNotTyped),
            Self::FeatureCsysConstructionAssumed => (
                "feature.csys-construction-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureCsysUnread => ("feature.csys-unread", LossTaxonomy::RecordNotTyped),
            Self::FeatureExternalVertexAssumed => (
                "feature.external-vertex-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureConstructionStateAssumed => (
                "feature.construction-state-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureConstructionOffsetAssumed => (
                "feature.construction-offset-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureConstructionOffsetUnread => (
                "feature.construction-offset-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureConstructionExtrudeAssumed => (
                "feature.construction-extrude-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureConstructionExtrudeUnread => (
                "feature.construction-extrude-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureConstructionIntersectionAssumed => (
                "feature.construction-intersection-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureConstructionIntersectionUnread => (
                "feature.construction-intersection-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureSweepCurvePathAssumed => (
                "feature.sweep-curve-path-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeaturePatternOccurrencesUnread => (
                "feature.pattern-occurrences-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeaturePatternSeedsAssumed => (
                "feature.pattern-seeds-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeaturePatternCurveAssumed => (
                "feature.pattern-curve-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeaturePatternUnread => ("feature.pattern-unread", LossTaxonomy::RecordNotTyped),
            Self::AssemblyOccurrenceOrderAssumed => (
                "assembly.occurrence-order-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyCollectionFormAssumed => (
                "assembly.collection-form-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyReferenceTailShifted => (
                "assembly.reference-tail-shifted",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyGroundingUnread => {
                ("assembly.grounding-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::AssemblyStorageUnread => {
                ("assembly.storage-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::AssemblyOccurrenceUnread => {
                ("assembly.occurrence-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::AssemblyOccurrenceNameUnread => (
                "assembly.occurrence-name-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyReferenceUnread => {
                ("assembly.reference-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::AssemblyComponentsExternal => (
                "assembly.components-external",
                LossTaxonomy::AssemblyComponentsExternal,
            ),
            Self::AssemblyInstanceBodyAssumed => (
                "assembly.instance-body-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyEmbeddedBodyUnlinked => (
                "assembly.embedded-body-unlinked",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::AssemblyVisibilityUnread => (
                "assembly.visibility-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyVisibilityFormAssumed => (
                "assembly.visibility-form-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyOldListAssumed => {
                ("assembly.old-list-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::AssemblyRefPlaneWordAssumed => (
                "assembly.ref-plane-word-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyRefPlanePickAssumed => (
                "assembly.ref-plane-pick-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyOldRelationPrefixAssumed => (
                "assembly.old-relation-prefix-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyPatternUnread => {
                ("assembly.pattern-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::SheetMetalRuleUnread => ("sheet-metal.rule-unread", LossTaxonomy::RecordNotTyped),
            Self::SheetMetalBendMethodUnread => (
                "sheet-metal.bend-method-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SheetMetalBendValueUnstated => (
                "sheet-metal.bend-value-unstated",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SheetMetalReliefUnstated => (
                "sheet-metal.relief-unstated",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SheetMetalBaseTabUnread => {
                ("sheet-metal.base-tab-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::SheetMetalTabAssumed => {
                ("sheet-metal.tab-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SheetMetalInsertBendAssumed => (
                "sheet-metal.insert-bend-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SheetMetalFlangeFieldUnread => (
                "sheet-metal.flange-field-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::SheetMetalHemFieldUnread => {
                ("sheet-metal.hem-field-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::SheetMetalContourThicknessAssumed => (
                "sheet-metal.contour-thickness-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SheetMetalLoftedFlangeUnread => (
                "sheet-metal.lofted-flange-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::SheetMetalLoftedFlangeAssumed => (
                "sheet-metal.lofted-flange-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SheetMetalLoftedFlangeNotTransferred => (
                "sheet-metal.lofted-flange-not-transferred",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureConstructionLoftUnread => (
                "feature.construction-loft-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::FeatureConstructionLoftAssumed => (
                "feature.construction-loft-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SheetMetalContourFlangeAttachmentAssumed => (
                "sheet-metal.contour-flange-attachment-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SheetMetalContourFlangeUnread => (
                "sheet-metal.contour-flange-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::SheetMetalCornerFieldUnread => (
                "sheet-metal.corner-field-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::SheetMetalCornerUnstated => (
                "sheet-metal.corner-unstated",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::SheetMetalCornerAssumed => {
                ("sheet-metal.corner-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SheetMetalBendOperandUnread => (
                "sheet-metal.bend-operand-unread",
                LossTaxonomy::RecordNotTyped,
            ),
            Self::AssemblyRelationUnread => {
                ("assembly.relation-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::AssemblyRatioUnread => (
                "assembly.ratio-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::AssemblyAngularThirdPickAssumed => (
                "assembly.angular-third-pick-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::AssemblyRelationNotTyped => {
                ("assembly.relation-not-typed", LossTaxonomy::RecordNotTyped)
            }
            Self::AssemblyGroundDisagrees => {
                ("assembly.ground-disagrees", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureRollbackUnread => (
                "feature.rollback-unread",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchPolynomialAssumed => {
                ("sketch.polynomial-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SketchDeletedMemberAssumed => (
                "sketch.deleted-member-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchCurrentMemberAssumed => (
                "sketch.current-member-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchArcDirectionAssumed => (
                "sketch.arc-direction-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchArcFieldAssumed => {
                ("sketch.arc-field-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::SketchEllipticalArcAssumed => (
                "sketch.elliptical-arc-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchPatternProfileAssumed => (
                "sketch.pattern-profile-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SketchPatternLinkNotTransferred => (
                "sketch.pattern-link-not-transferred",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchSharedCurveLinkNotTransferred => (
                "sketch.shared-curve-link-not-transferred",
                LossTaxonomy::FeatureHistoryRetained,
            ),
            Self::SketchStandaloneAssumed => {
                ("sketch.standalone-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::PrimaryStateAssumed => (
                "partition.primary-state-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::PartitionIncomplete => {
                ("partition.incomplete", LossTaxonomy::GeometryNotTransferred)
            }
            Self::PartitionOtherUnread => ("partition.other-unread", LossTaxonomy::RecordNotTyped),
            Self::SurfaceTorusSheetUnresolved => (
                "surface.torus-sheet-unresolved",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SurfaceTorusSheetAssumed => (
                "surface.torus-sheet-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::SurfaceUnsupported => {
                ("surface.unsupported", LossTaxonomy::GeometryNotTransferred)
            }
            Self::SurfaceBlendSubtypeAssumed => (
                "surface.blend-subtype-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::SurfaceSpunLimitsAssumed => (
                "surface.spun-limits-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::SurfaceSpunUnsupported => (
                "surface.spun-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SurfaceSweptScaleAssumed => (
                "surface.swept-scale-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::SurfaceSweptScaleUnsupported => (
                "surface.swept-scale-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SurfaceSweptSectionUnsupported => (
                "surface.swept-section-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SurfaceSweptVectorUnsupported => (
                "surface.swept-vector-unsupported",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::CurveUnsupported => ("curve.unsupported", LossTaxonomy::GeometryNotTransferred),
            Self::EdgeTrimUnresolved => {
                ("edge.trim-unresolved", LossTaxonomy::GeometryNotTransferred)
            }
            Self::CurveIntersectionTrimAssumed => (
                "curve.intersection-trim-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DialectLayerCollision => (
                "source.dialect-layer-collision",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::KernelUnverified => (
                "source.kernel-dialect-unverified",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::KernelSchemaFieldsAssumed => (
                "kernel.schema-fields-assumed",
                LossTaxonomy::SourceDialectUnverified,
            ),
            Self::AttributesPending => (
                "attributes.decode-pending",
                LossTaxonomy::AttributesNotTransferred,
            ),
            Self::AttributesNameConflict => (
                "attributes.name-conflict",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MaterialRecordUnread => (
                "material.record-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MaterialDensityUnread => (
                "material.density-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MaterialDensityDisagrees => {
                ("material.density-disagrees", LossTaxonomy::DecodeDiagnostic)
            }
            Self::MaterialPropertyUnread => (
                "material.property-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::MaterialPropertyUntyped => (
                "material.property-untyped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::IntersectionPlanarSupportAssumed => (
                "curve.intersection-planar-support-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::IntersectionNurbsBoundaryAssumed => (
                "curve.intersection-nurbs-boundary-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::IntersectionNurbsIsolineAssumed => (
                "curve.intersection-nurbs-isoline-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::BodyResolutionInvalid => (
                "body.resolution-invalid",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::BodyResolutionUnread => {
                ("body.resolution-unread", LossTaxonomy::DecodeDiagnostic)
            }
            Self::TopologyToleranceInvalid => (
                "topology.tolerance-invalid",
                LossTaxonomy::SourceTopologyInvalid,
            ),
            Self::IntersectionFrameFromSupportsAssumed => (
                "curve.intersection-frame-from-supports-assumed",
                LossTaxonomy::CarrierAxisInferred,
            ),
            Self::EdgeToleranceWidened => (
                "edge.tolerance-widened",
                LossTaxonomy::GeometryAgreementSampled,
            ),
            Self::EdgeBlendParameterAssumed => (
                "curve.blend-parameter-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::EdgeCarrierSampled => (
                "curve.edge-carrier-sampled",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::IntersectionSupportDropped => (
                "curve.intersection-support-dropped",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::IntersectionChartReduced => (
                "curve.intersection-chart-reduced",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::IntersectionChartCountAssumed => (
                "curve.intersection-chart-count-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::EdgePcurveUnattached => (
                "edge.pcurve-unattached",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::EdgePcurveUnchecked => (
                "edge.pcurve-unchecked",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::SurfaceUnresolved => ("surface.unresolved", LossTaxonomy::GeometryNotTransferred),
            Self::CurveUnresolved => ("curve.unresolved", LossTaxonomy::GeometryNotTransferred),
            Self::TopologyFaceBoundaryUnstated => (
                "topology.face-boundary-unstated",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::TopologyFinLinkUnpairedAssumed => (
                "topology.fin-link-unpaired-assumed",
                LossTaxonomy::TopologyGaugeSubstituted,
            ),
            Self::ChainTruncated => (
                "topology.chain-truncated",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::VertexUnresolved => ("vertex.unresolved", LossTaxonomy::SourceTopologyInvalid),
            Self::CurveConstructionDropped => (
                "curve.construction-dropped",
                LossTaxonomy::GeometryNotTransferred,
            ),
            Self::RegionFacesUntransferred => (
                "region.faces-untransferred",
                LossTaxonomy::TopologyNotTransferred,
            ),
            Self::BodyPlacementUnread => (
                "body.placement-unread",
                LossTaxonomy::AssemblyPlacementsNotTransferred,
            ),
            Self::BodyRoleAssumed => ("body.role-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::BodyDisplayUnread => {
                ("body.display-unread", LossTaxonomy::MetadataNotTransferred)
            }
            Self::BodyNameAssumed => ("body.name-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::BodyDisplayAssumed => ("body.display-assumed", LossTaxonomy::DecodeDiagnostic),
            Self::BodyConstruction => ("body.construction", LossTaxonomy::MetadataNotTransferred),
            Self::ScaleBodyUnread => ("feature.scale-body-unread", LossTaxonomy::RecordNotTyped),
            Self::ScaleOriginUnread => {
                ("feature.scale-origin-unread", LossTaxonomy::RecordNotTyped)
            }
            Self::ScaleFactorInvalid => {
                ("feature.scale-factor-invalid", LossTaxonomy::RecordNotTyped)
            }
            Self::BodiesPending => ("body.decode-pending", LossTaxonomy::MissingGeometryStream),
            Self::FeatureRoundRadiusAssumed => (
                "feature.round-radius-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DisplayStreamUnread => (
                "display.stream-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DisplayPackedTrailerExtra => (
                "display.packed-trailer-extra",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::DisplayBodyStyleAssumed => {
                ("display.body-style-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DisplayStyleFieldUnread => (
                "display.style-field-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DisplayFaceStyleAssumed => {
                ("display.face-style-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::DisplayMeshVertexColorUnread => (
                "display.mesh-vertex-color-unread",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DisplayMeshFaceUnbound => (
                "display.mesh-face-unbound",
                LossTaxonomy::MetadataNotTransferred,
            ),
            Self::DisplayMeshSizeOverstated => (
                "display.mesh-size-overstated",
                LossTaxonomy::DecodeDiagnostic,
            ),
            Self::FeatureEdgeStopAssumed => {
                ("feature.edge-stop-assumed", LossTaxonomy::DecodeDiagnostic)
            }
            Self::FeatureNotAppliedAssumed => (
                "feature.not-applied-assumed",
                LossTaxonomy::DecodeDiagnostic,
            ),
        };
        LossNote::new(
            NamespacedLossKind::new(NAMESPACE, code, taxonomy)
                .with_strict_floor(self.strict_floor()),
            message,
        )
    }

    /// The strict floor `solidedge.md` §1 states: a compound-file deviation
    /// that the reader recovers from pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerNoncanonical => Some(Severity::Warning),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SolidEdgeLossCode;
    use cadmpeg_ir::report::Severity;

    #[test]
    fn the_compound_deviation_alone_pins_a_strict_floor() {
        assert_eq!(
            SolidEdgeLossCode::ContainerNoncanonical
                .note("")
                .code
                .strict_floor(),
            Some(Severity::Warning)
        );
        for code in [
            SolidEdgeLossCode::BodiesPending,
            SolidEdgeLossCode::PartitionIncomplete,
            SolidEdgeLossCode::ChainTruncated,
            SolidEdgeLossCode::CurveUnsupported,
            SolidEdgeLossCode::FeaturePickFaceMissing,
            SolidEdgeLossCode::FeaturePickNameAmbiguous,
            SolidEdgeLossCode::FaceProducerUnlinked,
            SolidEdgeLossCode::FacePatternCopyUnstated,
            SolidEdgeLossCode::ParametersUnread,
            SolidEdgeLossCode::ParameterValueUnread,
            SolidEdgeLossCode::ParameterExpressionUnread,
            SolidEdgeLossCode::ParameterLinkMismatch,
            SolidEdgeLossCode::ParameterDiameterAssumed,
            SolidEdgeLossCode::ParameterDoubledDistanceAssumed,
            SolidEdgeLossCode::SketchRelationDisagrees,
            SolidEdgeLossCode::SketchFixedPointAssumed,
            SolidEdgeLossCode::SketchProjectionEndsDiffer,
            SolidEdgeLossCode::SketchExternalProjectionUnchecked,
            SolidEdgeLossCode::FeatureLoftCutoutAssumed,
            SolidEdgeLossCode::FeatureLoftProxySectionAssumed,
            SolidEdgeLossCode::FeatureHelixCutoutAssumed,
            SolidEdgeLossCode::FeatureHelixHandAssumed,
            SolidEdgeLossCode::FeatureSpatialSketchAssumed,
            SolidEdgeLossCode::FeatureCurveByTableAssumed,
            SolidEdgeLossCode::SheetMetalTabAssumed,
            SolidEdgeLossCode::SheetMetalInsertBendAssumed,
            SolidEdgeLossCode::FeaturePatternCurveAssumed,
        ] {
            assert_eq!(code.note("").code.strict_floor(), None, "{code:?}");
        }
        for (code, expected) in [
            (
                SolidEdgeLossCode::SketchProjectionEndsDiffer,
                "sketch.projection-ends-differ",
            ),
            (
                SolidEdgeLossCode::SketchExternalProjectionUnchecked,
                "sketch.external-projection-unchecked",
            ),
            (
                SolidEdgeLossCode::FeatureLoftCutoutAssumed,
                "feature.loft-cutout-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureLoftProxySectionAssumed,
                "feature.loft-proxy-section-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureHelixCutoutAssumed,
                "feature.helix-cutout-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureHelixHandAssumed,
                "feature.helix-hand-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureSpatialSketchAssumed,
                "feature.spatial-sketch-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureCurveByTableAssumed,
                "feature.curve-by-table-assumed",
            ),
            (
                SolidEdgeLossCode::FeaturePatternCurveAssumed,
                "feature.pattern-curve-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureAxisSourceUnread,
                "feature.axis-source-unread",
            ),
            (
                SolidEdgeLossCode::SheetMetalTabAssumed,
                "sheet-metal.tab-assumed",
            ),
            (
                SolidEdgeLossCode::SheetMetalInsertBendAssumed,
                "sheet-metal.insert-bend-assumed",
            ),
            (
                SolidEdgeLossCode::SheetMetalCornerAssumed,
                "sheet-metal.corner-assumed",
            ),
        ] {
            assert_eq!(code.note("").code.local_code(), expected);
        }
        assert_eq!(
            SolidEdgeLossCode::FeaturePickFaceMissing
                .note("")
                .code
                .local_code(),
            "feature.pick-face-missing"
        );
        assert_eq!(
            SolidEdgeLossCode::FeaturePickNameAmbiguous
                .note("")
                .code
                .local_code(),
            "feature.pick-name-ambiguous"
        );
        assert_eq!(
            SolidEdgeLossCode::FaceProducerUnlinked
                .note("")
                .code
                .local_code(),
            "face.producer-unlinked"
        );
        assert_eq!(
            SolidEdgeLossCode::FacePatternCopyUnstated
                .note("")
                .code
                .local_code(),
            "face.pattern-copy-unstated"
        );
        assert_eq!(
            SolidEdgeLossCode::ParametersUnread
                .note("")
                .code
                .local_code(),
            "parameters.unread"
        );
        assert_eq!(
            SolidEdgeLossCode::ParameterValueUnread
                .note("")
                .code
                .local_code(),
            "parameters.value-unread"
        );
        assert_eq!(
            SolidEdgeLossCode::ParameterExpressionUnread
                .note("")
                .code
                .local_code(),
            "parameters.expression-unread"
        );
        assert_eq!(
            SolidEdgeLossCode::ParameterLinkMismatch
                .note("")
                .code
                .local_code(),
            "parameters.link-mismatch"
        );
        assert_eq!(
            SolidEdgeLossCode::SketchRelationDisagrees
                .note("")
                .code
                .local_code(),
            "sketch.relation-disagrees"
        );
        assert_eq!(
            SolidEdgeLossCode::SketchFixedPointAssumed
                .note("")
                .code
                .local_code(),
            "sketch.fixed-point-assumed"
        );
        assert_eq!(
            SolidEdgeLossCode::FeatureBodyPatternAssumed
                .note("")
                .code
                .local_code(),
            "feature.body-pattern-assumed"
        );
        assert_eq!(
            SolidEdgeLossCode::FeaturePatternSenseAssumed
                .note("")
                .code
                .local_code(),
            "feature.pattern-sense-assumed"
        );
        assert_eq!(
            SolidEdgeLossCode::FeaturePatternSenseAssumed
                .note("")
                .code
                .strict_floor(),
            None
        );
        for (code, expected) in [
            (
                SolidEdgeLossCode::FeatureStoredBodyUnread,
                "feature.stored-body-unread",
            ),
            (
                SolidEdgeLossCode::FeatureStoredBodyAssumed,
                "feature.stored-body-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureCsysConstructionAssumed,
                "feature.csys-construction-assumed",
            ),
            (SolidEdgeLossCode::FeatureCsysUnread, "feature.csys-unread"),
            (
                SolidEdgeLossCode::FeatureDraftAssumed,
                "feature.draft-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureMoveFaceAssumed,
                "feature.move-face-assumed",
            ),
            (
                SolidEdgeLossCode::FeatureThreadUnread,
                "feature.thread-unread",
            ),
            (
                SolidEdgeLossCode::FeatureThreadAssumed,
                "feature.thread-assumed",
            ),
            (
                SolidEdgeLossCode::FeaturePickUnresolved,
                "feature.pick-unresolved",
            ),
            (
                SolidEdgeLossCode::ContainerClusterTableAssumed,
                "container.cluster-table-assumed",
            ),
        ] {
            assert_eq!(code.note("").code.local_code(), expected);
            assert_eq!(code.note("").code.strict_floor(), None, "{code:?}");
        }
    }
}
