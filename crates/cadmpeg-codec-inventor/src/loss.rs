// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for Inventor IPT/IAM decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`InventorLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`InventorLossCode::note`] is the single practical construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller. Local codes appear on
//! [`LossNote::code`] under the `inventor` namespace.
//!
//! [`InventorLossCode::shared_taxonomy`] is an exhaustive match with no
//! fall-through arm. A default arm would silently assign a category to a code
//! added later, and the categories this codec spans have no honest common
//! default.

use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

cadmpeg_ir::loss_codes! {
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum InventorLossCode {
    GeometryKernelCarrierNotTransferred,
    GeometryProceduralSurfaceNotTransferred,
    GeometryProceduralSurfaceUntyped,
    GeometryProceduralSurfaceFieldsUnprojected,
    GeometryBlendSupportPartial,
    GeometryProceduralCurveUndecoded,
    GeometryProceduralCurveApproximated,
    GeometryPcurveUndecoded,
    GeometryUseCurveIntervalInvalid,
    GeometryVertexToleranceUnresolved,
    GeometryEdgeToleranceUnresolved,
    GeometrySupportChartUnresolved,
    SurfaceTorusSheetUnresolved,
    SurfaceTorusSheetAssumed,
    GeometryHelixAxisAssumed,
    GeometryIntersectionWayAssumed,
    GeometryTolerantCoedgeExtensionUnsettled,
    GeometryTolerantCoedgeExtensionTailUnread,
    TopologyFaceBoundaryUnstated,
    TopologyFacesNotEmitted,
    TopologyShellUnprojected,
    TopologyBodyOutsideFinalSolid,
    RseSegmentPairUntyped,
    RseAuxiliarySectionUntyped,
    FeatureRecordMalformed,
    FeatureOutputNotStated,
    DesignRecordsNotStated,
    FeatureDesignOperationNative,
    SketchDesignConstraintNative,
    FeatureLabelUnusable,
    SketchConstructionUnresolved,
    SketchConstructionCarrierConflict,
    SketchDegenerateLineNative,
    SketchLineEndpointsRoundingAssumed,
    SketchPairedAssociationUnprojected,
    SketchProjectionSourceUnresolved,
    SketchCurveNative,
    SketchMemberNative,
    SketchTextMemberNative,
    SketchTextStyleNative,
    SketchBoxMemberNative,
    SketchGroupMemberNative,
    SketchBoxRoleMismatch,
    SketchMemberCurveNative,
    SketchMemberCurveFitted,
    SketchMemberCurveWeightsNative,
    SketchPolygonControlVerticesDiffer,
    SketchCircleParameterNative,
    SketchSplinePointNative,
    SketchSplineCurveNative,
    SketchEllipseCurveNative,
    SketchMidpointCurveNative,
    SketchConstraintMapNative,
    SketchDimensionParameterNative,
    SketchSpatialMemberNative,
    SketchSpatialConstraintNative,
    SketchSpatialConstraintCurveUnevaluated,
    FeatureProfileBodyUndecoded,
    /// Splitting a composite loop region exceeded `SPLIT_LOOP_LIMIT`.
    FeatureProfileSplitLoopLimitReached,
    /// Splitting a composite loop region was refused because an unselected
    /// or incomplete curve touched or lay inside the selected material.
    FeatureProfileSplitRefused,
    /// A feature label name stores unpaired UTF-16 surrogates, which the
    /// neutral name replaces.
    FeatureLabelNameReplaced,
    /// Typed feature records have an operation graph that is not closed.
    /// A Tagging record that is the next feature after the segment's single
    /// derived stored-body feature, whose only collection member is that
    /// feature's slot-1 result wrapper, and whose history step is
    /// `no-part-solid-touched`, is omitted from this count.
    FeatureOperationGraphOpen,
    FeatureEdgeSelectionEmptyItemsNative,
    FeatureEdgeSelectionNative,
    FeatureFilletEmptyEdgeSetsOmitted,
    FeatureFilletEmptyEdgeItemsOmitted,
    FeatureChamferEmptyEdgeItemsOmitted,
    FeatureEdgeInputStatePieces,
    FeatureEdgeOwnerIdenticalGeometry,
    FeatureEdgeSampleFitted,
    FeatureEdgeMatchQualifierAssumed,
    FeatureEdgeSweepTailAssumed,
    FeatureMoveFaceSelectionNative,
    FeatureFaceJoinThreadRatioNonfinite,
    FeatureFaceJoinThreadToleranceAssumed,
    FeatureFaceJoinInputRevisionAssumed,
    FeatureFaceJoinRepeatedAttribute,
    FeatureFaceJoinUnsharedFamily,
    FeatureFaceJoinIdenticalOwners,
    FeatureFaceMatchQualifierAssumed,
    FeatureFaceJoinStateAssumed,
    FeatureExtrusionOperandsNative,
    FeatureExtrusionProfileNative,
    FeatureSheetMetalCutLayoutAssumed,
    FeatureSheetMetalReliefStyleAssumed,
    FeatureSheetMetalReliefWidthAssumed,
    FeatureSheetMetalCutControlsNative,
    FeatureSurfaceExtrusionSolidBoundAssumed,
    FeatureExtrusionTargetFaceNative,
    FeatureExtrusionStartControlUnread,
    FeatureExtrusionPlaneSideAssumed,
    FeatureRectangularPatternOperandsNative,
    FeatureRectangularPatternComputationAssumed,
    FeatureCircularPatternOperandsNative,
    FeatureCircularPatternCountCopyAssumed,
    FeatureCircularPatternAngleStepAssumed,
    FeatureCircularPatternModeUnread,
    FeatureCircularPatternOmissionsAssumed,
    FeatureRectangularPatternWholeLengthAssumed,
    FeatureThreadDefinitionPartial,
    FeatureHoleThreadPartial,
    FeatureThreadDefinitionLayoutNative,
    FeatureThreadDecimalCommaAssumed,
    FeatureThickenOperandsNative,
    FeatureThickenConstructionNative,
    FeatureThickenControlsNative,
    FeatureThickenAutomaticBlendingNative,
    FeatureThickenSurfaceOutputNative,
    /// A typed Stitch Surface keeps its Boolean controls as source properties
    /// and assumes the tolerance role of its slot-4 parameter.
    FeatureStitchControlsNative,
    FeatureBoundaryPatchOperandsNative,
    FeatureShellDefinitionPartial,
    FeatureShellDirectionAssumed,
    /// A typed Shell keeps its slot-10 extension only as a native record.
    FeatureShellExtensionNative,
    /// Attachment type-9 modes, Boolean controls, and states have no construction map.
    FeatureSheetMetalAttachmentControlsNative,
    FeatureSheetMetalBendControlsNative,
    FeatureCornerSeamNative,
    FeatureCornerSeamControlsAssumed,
    FeatureCornerSeamGapMeasureAssumed,
    FeatureCornerSeamPairingAssumed,
    FeatureCornerUnchangedEdgesAssumed,
    FeatureCornerTreatmentAssumed,
    FeatureSheetMetalCornerEffectNative,
    FeatureSheetMetalCornerRoundOperandsNative,
    FeatureSheetMetalCornerControlsRetained,
    FeatureSheetMetalAttachmentControlsRetained,
    FeatureSheetMetalAttachmentUnresolved,
    FeatureSheetMetalThicknessSideUnresolved,
    FeatureSheetMetalProfileUnresolved,
    FeatureSheetMetalBendLineUnresolved,
    FeatureSheetMetalBendControlsRetained,
    FeatureSheetMetalStyleFormsNative,
    FeatureSheetMetalUnfoldFactorNative,
    FeatureSheetMetalReliefNative,
    FeatureSheetMetalStyleFactorConflict,
    FeatureSheetMetalUnfoldRuleUnresolved,
    FeatureSheetMetalStyleFactorAssumed,
    FeatureSheetMetalPlateRefused,
    FeatureSheetMetalPlateAttachmentNotStored,
    FeatureSheetMetalWallAttachmentRefused,
    FeatureSheetMetalContourControlsRetained,
    FeatureSheetMetalContourSideAssumed,
    FeatureSheetMetalContourPositionUnresolved,
    FeatureSheetMetalContourFlangeRefused,
    FeatureSheetMetalFoldControlsRetained,
    FeatureSheetMetalRefoldSourceUnresolved,
    FeatureSheetMetalFoldRefused,
    FeatureSheetMetalFaceRefused,
    FeatureSheetMetalNativeUnexplained,
    FeatureEdgeInventoryUnavailable,
    FeatureNativeClassUnrecognized,
    FeatureFaceDraftOperandsNative,
    FeatureBendPartOperandsNative,
    FeatureHoleOperandsNative,
    FeatureShellOperandsNative,
    FeatureCombineOperandsNative,
    FeatureMotionOperandsNative,
    FeatureStitchOperandsNative,
    FeatureSheetMetalStyleVersionUnread,
    FeatureRevolveOperandsNative,
    FeatureDeleteFaceOperandsNative,
    FeatureDeleteFaceHealUnread,
    FeatureFilletOperandsNative,
    FeatureVariableFilletControlsAssumed,
    FeatureVariableFilletStationAssumed,
    FeatureChamferOperandsNative,
    FeatureMirrorOperandsNative,
    FeatureMirrorBooleanNative,
    FeatureMirrorInstanceMapNative,
    FeatureSplitOperandsNative,
    FeatureSplitModeOneNative,
    FeatureSplitModeTwoNative,
    FeatureSplitTrimSideNative,
    FeatureSplitTrimSideAssumed,
    FeatureSplitTrimVersionAssumed,
    FeatureSplitSketchToolAssumed,
    FeatureSplitResultCountAssumed,
    FeatureSplitFaceCountAssumed,
    FeatureSplitFaceSelectionNative,
    FeatureSplitFaceControlsAssumed,
    FeatureBodySelectionNative,
    FeatureWorkPlaneFrameNative,
    FeatureFlatPatternFixedFaceUnstated,
    FeatureFlatPatternDefinitionAssumed,
    FeatureWorkAxisSpanNative,
    FeatureWorkPointOriginNative,
    /// A user coordinate system's stored axes are not a right-handed
    /// orthonormal frame.
    FeatureWorkFrameAxesNative,
    FeatureRevolveExtentNative,
    FeatureRevolveDirectionNative,
    FeatureRevolveDirectionAssumed,
    FeatureRevolveControlUnresolved,
    FeatureSweepControlsUnresolved,
    FeatureSweepPathNative,
    FeatureSweepPathWireAssumed,
    FeatureLoftControlsUnresolved,
    FeatureLoftSectionScalarsNative,
    FeatureLoftOperandsNative,
    FeatureLoftResultOperandsNative,
    FeatureSurfaceLoftSectionsNative,
    FeatureSurfaceLoftFaceLoopNative,
    FeatureLoftFaceLoopNative,
    FeatureSurfaceLoftOperationAssumed,
    FeatureLoftFinalModelContradicts,
    FeatureStateUnresolved,
    FeatureDerivedSourceNative,
    FeatureDerivedResultNative,
    FeatureBaseResultStateNative,
    FeatureDerivedTaggingNative,
    FeatureTaggingNative,
    FeatureCompositeOperandsNative,
    FeatureCoilOperandsNative,
    /// Coil axis direction uses the slot-3 reversal reading.
    FeatureCoilAxisAssumed,
    FeatureCoilEndSpansAssumed,
    FeatureCoilEndsDropped,
    FeatureLoftDefinitionPartial,
    FeatureLoftGuideRailsNative,
    FeatureLoftGuideRailsEffectUnresolved,
    FeatureLoftCenterlineNative,
    FeatureLoftCenterlineEffectUnresolved,
    FeatureLoftClosedLoopAssumed,
    FeatureLoftPointMapNative,
    FeatureLoftPointMapPairingUnresolved,
    FeatureLoftSectionConditionNative,
    FeatureLoftInteriorConditionFreeAssumed,
    FeatureSweepDefinitionPartial,
    FeatureSweepGuideRailNative,
    FeatureSweepGuideRailEffectUnresolved,
    ParameterGraphOpen,
    ParameterExpressionBounded,
    ParameterExpressionNative,
    ParameterUnitLayoutAssumed,
    /// Parameter records whose parameter table has no established owning
    /// model. An assembly parameter whose table node does not name the
    /// segment's browser root is here (AS-05).
    ParameterScopeUnresolved,
    ParameterFormulaValueMismatch,
    ParameterDisplayUnitAssumed,
    ParameterDisplayUnitConflict,
    SketchGraphOpen,
    PropertySetStreamMalformed,
    PropertySetCodePageAssumed,
    MetadataPropertyUnmapped,
    /// Records of one document property disagree; the first stated value stays.
    MetadataPropertyConflict,
    HeaderControlsOmitted,
    ProteinAppearanceAbsent,
    AppearanceDefaultUnresolved,
    /// A Protein catalog GUID names different textures; its texture joins were
    /// refused.
    ProteinGuidAmbiguous,
    MaterialDistanceUnitUntyped,
    MaterialTextureUnresolved,
    MaterialTransparencyInvalid,
    MaterialDensityUnitUnrecognized,
    MaterialCatalogConflict,
    AppearanceFaceOverrideUnresolved,
    AppearanceAdditionalStyleNative,
    AppearanceAlphaRefused,
    UfrxTableMalformed,
    AssemblyComponentExternal,
    AssemblyPlacementNotTransferred,
    AssemblyVisibilityNestedNative,
    AssemblyVisibilityUnread,
    AssemblyDesignViewUnmatched,
    AssemblyInstanceStateUnlinked,
    AssemblyOccurrenceRecordUnread,
    /// A `UFRxDoc` record that stands for a document has an `AmDc` occurrence.
    AssemblyOccurrenceKindConflict,
    /// A `UFRxDoc` occurrence names no external reference.
    AssemblyOccurrenceWithoutReference,
    /// A family-member reference names no factory, or the factory flag of a
    /// reference does not agree with the members that name it.
    AssemblyFamilyMemberUnlinked,
    AssemblyLodTableUnattributed,
    /// The occurrence patterns of a `UFRxDoc` model state stay in the native
    /// records without a component pattern (AS-03).
    AssemblyOccurrencePatternNative,
    /// A `UFRxDoc` model state stores an occurrence-pattern count that is not
    /// zero, and the stream is read without a pattern table (AS-03).
    AssemblyOccurrencePatternCountAssumed,
    /// A retained occurrence pattern names a source or a copy that the read
    /// occurrence table does not have exactly once (AS-03).
    AssemblyOccurrencePatternIdUnlinked,
    /// The copies of a retained occurrence pattern do not fill the grid of its
    /// extents, the pattern has no source, or it names an occurrence more than
    /// once (AS-03).
    AssemblyOccurrencePatternGridUnmatched,
    /// A source of a retained occurrence pattern and its copies instantiate
    /// more than one external reference (AS-03).
    AssemblyOccurrencePatternPrototypeMismatch,
    /// Occurrence patterns are read in the layout of section-version entry 2
    /// of 17, and the entry has another value (AS-03).
    AssemblyOccurrencePatternVersionAssumed,
    /// A copy of a retained occurrence pattern stores a state word other than
    /// 1, whose meaning is unknown (AS-03).
    AssemblyOccurrencePatternStateUnattributed,
    /// The model-state count does not settle the form of the level-of-detail
    /// table, and a form that fits is assumed.
    AssemblyLodTableFormAssumed,
    /// An occurrence is read as suppressed from the occurrence state record's
    /// suppression bit, which no stored state of the document confirms.
    AssemblySuppressionAssumed,
    AssemblyOccurrenceWithoutBlock,
    /// An assembly constraint node stores a kind that has no neutral joint
    /// mapping, a rotational or rigid joint that stores no length value, or a
    /// rotational, rigid, or cylindrical joint whose copy is not a unit
    /// right-handed frame. A cylindrical joint states no separation, and a
    /// length value on its node stays unread. A projected reference charges
    /// its own loss. The constraint stays in the
    /// native records (AS-13).
    AssemblyConstraintKindNative,
    /// Kind 11 is a projected reference: two sides and no parameter, and its
    /// copies are not a decoded placement geometry. The node does not state a
    /// placement joint and stays in the native records (AS-13).
    AssemblyConstraintProjectionNative,
    AssemblyConstraintOperandsNative,
    AssemblyConstraintPathNative,
    AssemblyConstraintGeometryNative,
    AssemblyConstraintLimitsNative,
    AssemblyConstraintNotSatisfied,
    AssemblyFeatureNative,
    AssemblyFeatureOperandsNative,
    /// An assembly sketch that a face-placement record names is stated at its
    /// own stored frame. The face it sits on and the occurrence of that face
    /// stay in the native records, because the join to them is not
    /// established (AS-05).
    AssemblySketchFaceNative,
    /// The transform reference of a face-placement record names no transform of
    /// a sketch record of its segment (AS-05).
    AssemblySketchFaceUnresolved,
    AssemblyChangedSolidNative,
    /// The cosmetic welds of a weldment stay in the native records: their
    /// body descriptor states kind 4 and names no solid, so the wire geometry
    /// they store is not transferred while the changed solids and the weld
    /// bead body of the same stream are.
    AssemblyCosmeticWeldNative,
    SourceDialectUnverified,
    KernelDialectUnverified,
    KernelCarrierUnparseable,
    KernelRecordsUnread,
    KernelRecordNameUnresolved,
    KernelHeaderMetadataUnresolved,
    KernelHeaderToleranceUnresolved,
    ContainerNoncanonical,
    KernelHistoryUnclosed,
    KernelHistoryBounded,
    KernelHistoryTagSchemaAssumed,
    FeatureHistoryStateUnbound,
    FeatureHistoryBodyUndecoded,
    FeatureHistoryBodyNotClosed,
    FeatureHistoryBodyBounded,
    FeatureInputStateBounded,
    FeatureHistoryBodyUnlinked,
    FeatureHistoryBodyUnnamed,
    FeatureResultBodyAssumed,
    FeatureHistoryStateUnplaced,
    FeatureBaseSourceBounded,
    DrawingNativeOnly,
    /// 2D drawing views, sheets, dimensions, annotations, and title blocks in
    /// an Inventor `.idw` document are not modeled in neutral CADIR.
    DrawingViewsNotTransferred,
    /// External part, assembly, or presentation models referenced by an
    /// Inventor `.idw` drawing are not loaded from disk.
    DrawingModelsExternal,
    /// Exploded-view tweaks, tweak trails, camera paths, and storyboard
    /// timelines in an Inventor `.ipn` presentation are not modeled in CADIR.
    PresentationTweaksNotTransferred,
    /// External assembly or part models referenced by an Inventor `.ipn`
    /// presentation are not loaded from disk.
    PresentationModelsExternal,
    /// The bytes of a model file name in a reference stream allow more than one
    /// start, end or encoding. Its most likely reading is an external model.
    ReferenceNameAssumed,
    /// Text without a stored length in a reference stream ends as a model file
    /// name and is longer than a path. It gives no external model.
    ReferenceNameUnread,
    PmiTargetUnresolved,
    PmiToleranceUnresolved,
    PmiRecordMalformed,
    PmiFrameNative,
    PmiLeaderNative,
    PmiDatumSystemUnresolved,
    PmiHoleParametersAssumed,
    PmiThreadDiameterAssumed,
    PmiThreadDecimalCommaAssumed,
    /// A `PmDc` record of a segment major version with class-offset words has
    /// no class-offset layout, or does not parse without its words; its
    /// stored bytes are retained unread.
    RsePmDcRecordUnread,
    RsePmDcVersionUnread,
    /// An RSe record selector has no paged index in its type table, and its
    /// low byte is read as the type index.
    RseRecordSelectorAssumed,
}
}

impl InventorLossCode {
    #[must_use]
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::GeometryKernelCarrierNotTransferred => "geometry.kernel-carrier-not-transferred",
            Self::GeometryProceduralSurfaceNotTransferred => {
                "geometry.procedural-surface-not-transferred"
            }
            Self::GeometryProceduralSurfaceUntyped => "geometry.procedural-surface-untyped",
            Self::GeometryProceduralSurfaceFieldsUnprojected => {
                "geometry.procedural-surface-fields-unprojected"
            }
            Self::GeometryBlendSupportPartial => "geometry.blend-support-partial",
            Self::GeometryProceduralCurveUndecoded => "geometry.procedural-curve-undecoded",
            Self::GeometryProceduralCurveApproximated => "geometry.procedural-curve-approximated",
            Self::GeometryPcurveUndecoded => "geometry.pcurve-undecoded",
            Self::GeometryUseCurveIntervalInvalid => "geometry.use-curve-interval-invalid",
            Self::GeometryVertexToleranceUnresolved => "geometry.vertex-tolerance-unresolved",
            Self::GeometryEdgeToleranceUnresolved => "geometry.edge-tolerance-unresolved",
            Self::GeometrySupportChartUnresolved => "geometry.support-chart-unresolved",
            Self::SurfaceTorusSheetUnresolved => "surface.torus-sheet-unresolved",
            Self::SurfaceTorusSheetAssumed => "surface.torus-sheet-assumed",
            Self::GeometryHelixAxisAssumed => "geometry.helix-axis-assumed",
            Self::GeometryIntersectionWayAssumed => "geometry.intersection-way-assumed",
            Self::GeometryTolerantCoedgeExtensionUnsettled => {
                "geometry.tolerant-coedge-extension-unsettled"
            }
            Self::GeometryTolerantCoedgeExtensionTailUnread => {
                "geometry.tolerant-coedge-extension-tail-unread"
            }
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
            Self::TopologyShellUnprojected => "topology.shell-unprojected",
            Self::TopologyBodyOutsideFinalSolid => "topology.body-outside-final-solid",
            Self::RseSegmentPairUntyped => "rse.segment-pair-untyped",
            Self::RseAuxiliarySectionUntyped => "rse.auxiliary-section-untyped",
            Self::FeatureDesignOperationNative => "feature.design-operation-native",
            Self::FeatureOutputNotStated => "feature.output-not-stated",
            Self::DesignRecordsNotStated => "design.records-not-stated",
            Self::SketchDesignConstraintNative => "sketch.design-constraint-native",
            Self::FeatureRecordMalformed => "feature.record-malformed",
            Self::FeatureLabelUnusable => "feature.label-unusable",
            Self::SketchConstructionUnresolved => "sketch.construction-unresolved",
            Self::SketchConstructionCarrierConflict => "sketch.construction-carrier-conflict",
            Self::SketchDegenerateLineNative => "sketch.degenerate-line-native",
            Self::SketchLineEndpointsRoundingAssumed => "sketch.line-endpoints-rounding-assumed",
            Self::SketchPairedAssociationUnprojected => "sketch.paired-association-unprojected",
            Self::SketchProjectionSourceUnresolved => "sketch.projection-source-unresolved",
            Self::SketchCurveNative => "sketch.curve-native",
            Self::SketchMemberNative => "sketch.member-native",
            Self::SketchTextMemberNative => "sketch.text-member-native",
            Self::SketchTextStyleNative => "sketch.text-style-native",
            Self::SketchBoxMemberNative => "sketch.box-member-native",
            Self::SketchGroupMemberNative => "sketch.group-member-native",
            Self::SketchBoxRoleMismatch => "sketch.box-role-mismatch",
            Self::SketchMemberCurveNative => "sketch.member-curve-native",
            Self::SketchMemberCurveFitted => "sketch.member-curve-fitted",
            Self::SketchMemberCurveWeightsNative => "sketch.member-curve-weights-native",
            Self::SketchPolygonControlVerticesDiffer => "sketch.polygon-control-vertices-differ",
            Self::SketchCircleParameterNative => "sketch.circle-parameter-native",
            Self::SketchSplinePointNative => "sketch.spline-point-native",
            Self::SketchSplineCurveNative => "sketch.spline-curve-native",
            Self::SketchEllipseCurveNative => "sketch.ellipse-curve-native",
            Self::SketchMidpointCurveNative => "sketch.midpoint-curve-native",
            Self::SketchConstraintMapNative => "sketch.constraint-map-native",
            Self::SketchDimensionParameterNative => "sketch.dimension-parameter-native",
            Self::SketchSpatialMemberNative => "sketch.spatial-member-native",
            Self::SketchSpatialConstraintNative => "sketch.spatial-constraint-native",
            Self::SketchSpatialConstraintCurveUnevaluated => {
                "sketch.spatial-constraint-curve-unevaluated"
            }
            Self::FeatureProfileBodyUndecoded => "feature.profile-body-undecoded",
            Self::FeatureProfileSplitLoopLimitReached => "feature.profile-split-loop-limit-reached",
            Self::FeatureProfileSplitRefused => "feature.profile-split-refused",
            Self::FeatureLabelNameReplaced => "feature.label-name-replaced",
            Self::FeatureRectangularPatternOperandsNative => {
                "feature.rectangular-pattern-operands-native"
            }
            Self::FeatureRectangularPatternComputationAssumed => {
                "feature.rectangular-pattern-computation-assumed"
            }
            Self::FeatureCircularPatternOperandsNative => {
                "feature.circular-pattern-operands-native"
            }
            Self::FeatureCircularPatternAngleStepAssumed => {
                "feature.circular-pattern-angle-step-assumed"
            }
            Self::FeatureCircularPatternCountCopyAssumed => {
                "feature.circular-pattern-count-copy-assumed"
            }
            Self::FeatureCircularPatternModeUnread => "feature.circular-pattern-mode-unread",
            Self::FeatureCircularPatternOmissionsAssumed => {
                "feature.circular-pattern-omissions-assumed"
            }
            Self::FeatureRectangularPatternWholeLengthAssumed => {
                "feature.rectangular-pattern-whole-length-assumed"
            }
            Self::FeatureExtrusionOperandsNative => "feature.extrusion-operands-native",
            Self::FeatureExtrusionProfileNative => "feature.extrusion-profile-native",
            Self::FeatureSheetMetalReliefStyleAssumed => "feature.sheet-metal-relief-style-assumed",
            Self::FeatureSheetMetalReliefWidthAssumed => "feature.sheet-metal-relief-width-assumed",
            Self::FeatureSheetMetalCutLayoutAssumed => "feature.sheet-metal-cut-layout-assumed",
            Self::FeatureSheetMetalCutControlsNative => "feature.sheet-metal-cut-controls-native",
            Self::FeatureSurfaceExtrusionSolidBoundAssumed => {
                "feature.surface-extrusion-solid-bound-assumed"
            }
            Self::FeatureExtrusionTargetFaceNative => "feature.extrusion-target-face-native",
            Self::FeatureExtrusionStartControlUnread => "feature.extrusion-start-control-unread",
            Self::FeatureExtrusionPlaneSideAssumed => "feature.extrusion-plane-side-assumed",
            Self::FeatureOperationGraphOpen => "feature.operation-graph-open",
            Self::FeatureEdgeSelectionEmptyItemsNative => {
                "feature.edge-selection-empty-items-native"
            }
            Self::FeatureEdgeSelectionNative => "feature.edge-selection-native",
            Self::FeatureFilletEmptyEdgeSetsOmitted => "feature.fillet-empty-edge-sets-omitted",
            Self::FeatureFilletEmptyEdgeItemsOmitted => "feature.fillet-empty-edge-items-omitted",
            Self::FeatureChamferEmptyEdgeItemsOmitted => "feature.chamfer-empty-edge-items-omitted",
            Self::FeatureEdgeInputStatePieces => "feature.edge-input-state-pieces",
            Self::FeatureEdgeOwnerIdenticalGeometry => "feature.edge-owner-identical-geometry",
            Self::FeatureEdgeSampleFitted => "feature.edge-sample-fitted",
            Self::FeatureEdgeMatchQualifierAssumed => "feature.edge-match-qualifier-assumed",
            Self::FeatureEdgeSweepTailAssumed => "feature.edge-sweep-tail-assumed",
            Self::FeatureMoveFaceSelectionNative => "feature.move-face-selection-native",
            Self::FeatureFaceJoinThreadRatioNonfinite => "feature.face-join-thread-ratio-nonfinite",
            Self::FeatureFaceJoinThreadToleranceAssumed => {
                "feature.face-join-thread-tolerance-assumed"
            }
            Self::FeatureFaceJoinInputRevisionAssumed => "feature.face-join-input-revision-assumed",
            Self::FeatureFaceJoinRepeatedAttribute => "feature.face-join-repeated-attribute",
            Self::FeatureFaceJoinUnsharedFamily => "feature.face-join-unshared-family",
            Self::FeatureFaceJoinIdenticalOwners => "feature.face-join-identical-owners",
            Self::FeatureFaceMatchQualifierAssumed => "feature.face-match-qualifier-assumed",
            Self::FeatureFaceJoinStateAssumed => "feature.face-join-state-assumed",
            Self::FeatureThreadDefinitionPartial => "feature.thread-definition-partial",
            Self::FeatureHoleThreadPartial => "feature.hole-thread-partial",
            Self::FeatureThreadDefinitionLayoutNative => "feature.thread-definition-layout-native",
            Self::FeatureThreadDecimalCommaAssumed => "feature.thread-decimal-comma-assumed",
            Self::FeatureThickenOperandsNative => "feature.thicken-operands-native",
            Self::FeatureThickenAutomaticBlendingNative => {
                "feature.thicken-automatic-blending-native"
            }
            Self::FeatureThickenSurfaceOutputNative => "feature.thicken-surface-output-native",
            Self::FeatureThickenControlsNative => "feature.thicken-controls-native",
            Self::FeatureThickenConstructionNative => "feature.thicken-construction-native",
            Self::FeatureStitchControlsNative => "feature.stitch-controls-native",
            Self::FeatureBoundaryPatchOperandsNative => "feature.boundary-patch-operands-native",
            Self::FeatureShellDefinitionPartial => "feature.shell-definition-partial",
            Self::FeatureShellDirectionAssumed => "feature.shell-direction-assumed",
            Self::FeatureShellExtensionNative => "feature.shell-extension-native",
            Self::FeatureSheetMetalAttachmentControlsNative => {
                "feature.sheet-metal-attachment-controls-native"
            }
            Self::FeatureSheetMetalBendControlsNative => "feature.sheet-metal-bend-controls-native",
            Self::FeatureCornerSeamNative => "feature.corner-seam-native",
            Self::FeatureCornerSeamGapMeasureAssumed => "feature.corner-seam-gap-measure-assumed",
            Self::FeatureCornerSeamPairingAssumed => "feature.corner-seam-pairing-assumed",
            Self::FeatureCornerUnchangedEdgesAssumed => "feature.corner-unchanged-edges-assumed",
            Self::FeatureCornerTreatmentAssumed => "feature.corner-treatment-assumed",
            Self::FeatureCornerSeamControlsAssumed => "feature.corner-seam-controls-assumed",
            Self::FeatureSheetMetalCornerEffectNative => "feature.sheet-metal-corner-effect-native",
            Self::FeatureSheetMetalCornerRoundOperandsNative => {
                "feature.sheet-metal-corner-round-operands-native"
            }
            Self::FeatureSheetMetalCornerControlsRetained => {
                "feature.sheet-metal-corner-controls-retained"
            }
            Self::FeatureSheetMetalAttachmentControlsRetained => {
                "feature.sheet-metal-attachment-controls-retained"
            }
            Self::FeatureSheetMetalAttachmentUnresolved => {
                "feature.sheet-metal-attachment-unresolved"
            }
            Self::FeatureSheetMetalThicknessSideUnresolved => {
                "feature.sheet-metal-thickness-side-unresolved"
            }
            Self::FeatureSheetMetalProfileUnresolved => "feature.sheet-metal-profile-unresolved",
            Self::FeatureSheetMetalBendLineUnresolved => "feature.sheet-metal-bend-line-unresolved",
            Self::FeatureSheetMetalBendControlsRetained => {
                "feature.sheet-metal-bend-controls-retained"
            }
            Self::FeatureSheetMetalStyleFormsNative => "feature.sheet-metal-style-forms-native",
            Self::FeatureSheetMetalUnfoldFactorNative => "feature.sheet-metal-unfold-factor-native",
            Self::FeatureSheetMetalReliefNative => "feature.sheet-metal-relief-native",
            Self::FeatureSheetMetalStyleFactorConflict => {
                "feature.sheet-metal-style-factor-conflict"
            }
            Self::FeatureSheetMetalUnfoldRuleUnresolved => {
                "feature.sheet-metal-unfold-rule-unresolved"
            }
            Self::FeatureSheetMetalStyleFactorAssumed => "feature.sheet-metal-style-factor-assumed",
            Self::FeatureSheetMetalPlateRefused => "feature.sheet-metal-plate-refused",
            Self::FeatureSheetMetalPlateAttachmentNotStored => {
                "feature.sheet-metal-plate-attachment-not-stored"
            }
            Self::FeatureSheetMetalWallAttachmentRefused => {
                "feature.sheet-metal-wall-attachment-refused"
            }
            Self::FeatureSheetMetalContourControlsRetained => {
                "feature.sheet-metal-contour-controls-retained"
            }
            Self::FeatureSheetMetalContourSideAssumed => "feature.sheet-metal-contour-side-assumed",
            Self::FeatureSheetMetalContourPositionUnresolved => {
                "feature.sheet-metal-contour-position-unresolved"
            }
            Self::FeatureSheetMetalContourFlangeRefused => {
                "feature.sheet-metal-contour-flange-refused"
            }
            Self::FeatureSheetMetalFoldControlsRetained => {
                "feature.sheet-metal-fold-controls-retained"
            }
            Self::FeatureSheetMetalRefoldSourceUnresolved => {
                "feature.sheet-metal-refold-source-unresolved"
            }
            Self::FeatureSheetMetalFoldRefused => "feature.sheet-metal-fold-refused",
            Self::FeatureSheetMetalFaceRefused => "feature.sheet-metal-face-refused",
            Self::FeatureSheetMetalNativeUnexplained => "feature.sheet-metal-native-unexplained",
            Self::FeatureEdgeInventoryUnavailable => "feature.edge-inventory-unavailable",
            Self::FeatureBendPartOperandsNative => "feature.bend-part-operands-native",
            Self::FeatureHoleOperandsNative => "feature.hole-operands-native",
            Self::FeatureShellOperandsNative => "feature.shell-operands-native",
            Self::FeatureCombineOperandsNative => "feature.combine-operands-native",
            Self::FeatureMotionOperandsNative => "feature.motion-operands-native",
            Self::FeatureStitchOperandsNative => "feature.stitch-operands-native",
            Self::FeatureNativeClassUnrecognized => "feature.native-class-unrecognized",
            Self::FeatureFaceDraftOperandsNative => "feature.face-draft-operands-native",
            Self::FeatureSheetMetalStyleVersionUnread => "feature.sheet-metal-style-version-unread",
            Self::FeatureBodySelectionNative => "feature.body-selection-native",
            Self::FeatureMirrorOperandsNative => "feature.mirror-operands-native",
            Self::FeatureMirrorBooleanNative => "feature.mirror-boolean-native",
            Self::FeatureMirrorInstanceMapNative => "feature.mirror-instance-map-native",
            Self::FeatureSplitOperandsNative => "feature.split-operands-native",
            Self::FeatureSplitModeOneNative => "feature.split-mode-one-native",
            Self::FeatureSplitModeTwoNative => "feature.split-mode-two-native",
            Self::FeatureSplitTrimSideNative => "feature.split-trim-side-native",
            Self::FeatureSplitTrimSideAssumed => "feature.split-trim-side-assumed",
            Self::FeatureSplitTrimVersionAssumed => "feature.split-trim-version-assumed",
            Self::FeatureSplitSketchToolAssumed => "feature.split-sketch-tool-assumed",
            Self::FeatureSplitResultCountAssumed => "feature.split-result-count-assumed",
            Self::FeatureSplitFaceCountAssumed => "feature.split-face-count-assumed",
            Self::FeatureSplitFaceSelectionNative => "feature.split-face-selection-native",
            Self::FeatureSplitFaceControlsAssumed => "feature.split-face-controls-assumed",
            Self::FeatureFlatPatternFixedFaceUnstated => "feature.flat-pattern-fixed-face-unstated",
            Self::FeatureFlatPatternDefinitionAssumed => "feature.flat-pattern-definition-assumed",
            Self::FeatureWorkPlaneFrameNative => "feature.work-plane-frame-native",
            Self::FeatureWorkAxisSpanNative => "feature.work-axis-span-native",
            Self::FeatureWorkPointOriginNative => "feature.work-point-origin-native",
            Self::FeatureWorkFrameAxesNative => "feature.work-frame-axes-native",
            Self::FeatureVariableFilletControlsAssumed => {
                "feature.variable-fillet-controls-assumed"
            }
            Self::FeatureVariableFilletStationAssumed => "feature.variable-fillet-station-assumed",
            Self::FeatureFilletOperandsNative => "feature.fillet-operands-native",
            Self::FeatureChamferOperandsNative => "feature.chamfer-operands-native",
            Self::FeatureRevolveOperandsNative => "feature.revolve-operands-native",
            Self::FeatureDeleteFaceOperandsNative => "feature.delete-face-operands-native",
            Self::FeatureDeleteFaceHealUnread => "feature.delete-face-heal-unread",
            Self::FeatureRevolveExtentNative => "feature.revolve-extent-native",
            Self::FeatureRevolveDirectionNative => "feature.revolve-direction-native",
            Self::FeatureRevolveDirectionAssumed => "feature.revolve-direction-assumed",
            Self::FeatureRevolveControlUnresolved => "feature.revolve-control-unresolved",
            Self::FeatureSweepControlsUnresolved => "feature.sweep-controls-unresolved",
            Self::FeatureSweepPathNative => "feature.sweep-path-native",
            Self::FeatureSweepPathWireAssumed => "feature.sweep-path-wire-assumed",
            Self::FeatureLoftControlsUnresolved => "feature.loft-controls-unresolved",
            Self::FeatureLoftSectionScalarsNative => "feature.loft-section-scalars-native",
            Self::FeatureLoftOperandsNative => "feature.loft-operands-native",
            Self::FeatureLoftResultOperandsNative => "feature.loft-result-operands-native",
            Self::FeatureSurfaceLoftSectionsNative => "feature.surface-loft-sections-native",
            Self::FeatureSurfaceLoftFaceLoopNative => "feature.surface-loft-face-loop-native",
            Self::FeatureLoftFaceLoopNative => "feature.loft-face-loop-native",
            Self::FeatureSurfaceLoftOperationAssumed => "feature.surface-loft-operation-assumed",
            Self::FeatureLoftFinalModelContradicts => "feature.loft-final-model-contradicts",
            Self::FeatureStateUnresolved => "feature.state-unresolved",
            Self::FeatureDerivedSourceNative => "feature.derived-source-native",
            Self::FeatureDerivedResultNative => "feature.derived-result-native",
            Self::FeatureBaseResultStateNative => "feature.base-result-state-native",
            Self::FeatureDerivedTaggingNative => "feature.derived-tagging-native",
            Self::FeatureTaggingNative => "feature.tagging-native",
            Self::FeatureCompositeOperandsNative => "feature.composite-operands-native",
            Self::FeatureCoilEndSpansAssumed => "feature.coil-end-spans-assumed",
            Self::FeatureCoilAxisAssumed => "feature.coil-axis-assumed",
            Self::FeatureCoilEndsDropped => "feature.coil-ends-dropped",
            Self::FeatureCoilOperandsNative => "feature.coil-operands-native",
            Self::FeatureLoftDefinitionPartial => "feature.loft-definition-partial",
            Self::FeatureLoftGuideRailsNative => "feature.loft-guide-rails-native",
            Self::FeatureLoftGuideRailsEffectUnresolved => {
                "feature.loft-guide-rails-effect-unresolved"
            }
            Self::FeatureLoftCenterlineNative => "feature.loft-centerline-native",
            Self::FeatureLoftCenterlineEffectUnresolved => {
                "feature.loft-centerline-effect-unresolved"
            }
            Self::FeatureLoftClosedLoopAssumed => "feature.loft-closed-loop-assumed",
            Self::FeatureLoftPointMapNative => "feature.loft-point-map-native",
            Self::FeatureLoftPointMapPairingUnresolved => {
                "feature.loft-point-map-pairing-unresolved"
            }
            Self::FeatureLoftInteriorConditionFreeAssumed => {
                "feature.loft-interior-condition-free-assumed"
            }
            Self::FeatureLoftSectionConditionNative => "feature.loft-section-condition-native",
            Self::FeatureSweepDefinitionPartial => "feature.sweep-definition-partial",
            Self::FeatureSweepGuideRailNative => "feature.sweep-guide-rail-native",
            Self::FeatureSweepGuideRailEffectUnresolved => {
                "feature.sweep-guide-rail-effect-unresolved"
            }
            Self::ParameterGraphOpen => "parameter.graph-open",
            Self::ParameterExpressionBounded => "parameter.expression-bounded",
            Self::ParameterExpressionNative => "parameter.expression-native",
            Self::ParameterUnitLayoutAssumed => "parameter.unit-layout-assumed",
            Self::ParameterScopeUnresolved => "parameter.scope-unresolved",
            Self::ParameterFormulaValueMismatch => "parameter.formula-value-mismatch",
            Self::ParameterDisplayUnitAssumed => "parameter.display-unit-assumed",
            Self::ParameterDisplayUnitConflict => "parameter.display-unit-conflict",
            Self::SketchGraphOpen => "sketch.graph-open",
            Self::PropertySetCodePageAssumed => "property-set.code-page-assumed",
            Self::PropertySetStreamMalformed => "property-set.stream-malformed",
            Self::MetadataPropertyUnmapped => "metadata.property-unmapped",
            Self::MetadataPropertyConflict => "metadata.property-conflict",
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::ProteinAppearanceAbsent => "protein.appearance-absent",
            Self::AppearanceDefaultUnresolved => "appearance.default-unresolved",
            Self::ProteinGuidAmbiguous => "protein.guid-ambiguous",
            Self::MaterialDistanceUnitUntyped => "material.distance-unit-untyped",
            Self::MaterialTextureUnresolved => "material.texture-unresolved",
            Self::MaterialTransparencyInvalid => "material.transparency-invalid",
            Self::MaterialDensityUnitUnrecognized => "material.density-unit-unrecognized",
            Self::MaterialCatalogConflict => "material.catalog-conflict",
            Self::AppearanceFaceOverrideUnresolved => "appearance.face-override-unresolved",
            Self::AppearanceAdditionalStyleNative => "appearance.additional-style-native",
            Self::AppearanceAlphaRefused => "appearance.alpha-refused",
            Self::UfrxTableMalformed => "ufrx.table-malformed",
            Self::AssemblyComponentExternal => "assembly.component-external",
            Self::AssemblyPlacementNotTransferred => "assembly.placement-not-transferred",
            Self::AssemblyVisibilityNestedNative => "assembly.visibility-nested-native",
            Self::AssemblyVisibilityUnread => "assembly.visibility-unread",
            Self::AssemblyDesignViewUnmatched => "assembly.design-view-unmatched",
            Self::AssemblyInstanceStateUnlinked => "assembly.instance-state-unlinked",
            Self::AssemblyLodTableUnattributed => "assembly.lod-table-unattributed",
            Self::AssemblyOccurrencePatternNative => "assembly.occurrence-pattern-native",
            Self::AssemblyOccurrencePatternCountAssumed => {
                "assembly.occurrence-pattern-count-assumed"
            }
            Self::AssemblyOccurrencePatternIdUnlinked => "assembly.occurrence-pattern-id-unlinked",
            Self::AssemblyOccurrencePatternGridUnmatched => {
                "assembly.occurrence-pattern-grid-unmatched"
            }
            Self::AssemblyOccurrencePatternPrototypeMismatch => {
                "assembly.occurrence-pattern-prototype-mismatch"
            }
            Self::AssemblyOccurrencePatternVersionAssumed => {
                "assembly.occurrence-pattern-version-assumed"
            }
            Self::AssemblyOccurrencePatternStateUnattributed => {
                "assembly.occurrence-pattern-state-unattributed"
            }
            Self::AssemblyLodTableFormAssumed => "assembly.lod-table-form-assumed",
            Self::AssemblyOccurrenceRecordUnread => "assembly.occurrence-record-unread",
            Self::AssemblyOccurrenceKindConflict => "assembly.occurrence-kind-conflict",
            Self::AssemblyOccurrenceWithoutReference => "assembly.occurrence-without-reference",
            Self::AssemblyFamilyMemberUnlinked => "assembly.family-member-unlinked",
            Self::AssemblySuppressionAssumed => "assembly.suppression-assumed",
            Self::AssemblyOccurrenceWithoutBlock => "assembly.occurrence-without-block",
            Self::AssemblyConstraintKindNative => "assembly.constraint-kind-native",
            Self::AssemblyConstraintProjectionNative => "assembly.constraint-projection-native",
            Self::AssemblyConstraintOperandsNative => "assembly.constraint-operands-native",
            Self::AssemblyConstraintPathNative => "assembly.constraint-path-native",
            Self::AssemblyConstraintGeometryNative => "assembly.constraint-geometry-native",
            Self::AssemblyConstraintLimitsNative => "assembly.constraint-limits-native",
            Self::AssemblyConstraintNotSatisfied => "assembly.constraint-not-satisfied",
            Self::AssemblyFeatureNative => "assembly.feature-native",
            Self::AssemblyFeatureOperandsNative => "assembly.feature-operands-native",
            Self::AssemblySketchFaceNative => "assembly.sketch-face-native",
            Self::AssemblySketchFaceUnresolved => "assembly.sketch-face-unresolved",
            Self::AssemblyChangedSolidNative => "assembly.changed-solid-native",
            Self::AssemblyCosmeticWeldNative => "assembly.cosmetic-weld-native",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::KernelDialectUnverified => "source.kernel-dialect-unverified",
            Self::KernelCarrierUnparseable => "source.kernel-carrier-unparseable",
            Self::KernelRecordsUnread => "source.kernel-records-unread",
            Self::KernelRecordNameUnresolved => "source.kernel-record-name-unresolved",
            Self::KernelHeaderMetadataUnresolved => "source.kernel-header-metadata-unresolved",
            Self::KernelHeaderToleranceUnresolved => "source.kernel-header-tolerance-unresolved",
            Self::ContainerNoncanonical => "container.noncanonical",
            Self::KernelHistoryUnclosed => "source.kernel-history-unclosed",
            Self::KernelHistoryBounded => "source.kernel-history-bounded",
            Self::KernelHistoryTagSchemaAssumed => "source.kernel-history-tag-schema-assumed",
            Self::FeatureHistoryStateUnbound => "feature.history-state-unbound",
            Self::FeatureHistoryBodyUndecoded => "feature.history-body-undecoded",
            Self::FeatureHistoryBodyNotClosed => "feature.history-body-not-closed",
            Self::FeatureHistoryBodyBounded => "feature.history-body-bounded",
            Self::FeatureInputStateBounded => "feature.input-state-bounded",
            Self::FeatureHistoryBodyUnlinked => "feature.history-body-unlinked",
            Self::FeatureResultBodyAssumed => "feature.result-body-assumed",
            Self::FeatureHistoryBodyUnnamed => "feature.history-body-unnamed",
            Self::FeatureHistoryStateUnplaced => "feature.history-state-unplaced",
            Self::FeatureBaseSourceBounded => "feature.base-source-bounded",
            Self::DrawingNativeOnly => "drawing.native-only",
            Self::DrawingViewsNotTransferred => "drawing.views-not-transferred",
            Self::DrawingModelsExternal => "drawing.models-external",
            Self::PresentationTweaksNotTransferred => "presentation.tweaks-not-transferred",
            Self::PresentationModelsExternal => "presentation.models-external",
            Self::ReferenceNameAssumed => "reference.name-assumed",
            Self::ReferenceNameUnread => "reference.name-unread",
            Self::PmiTargetUnresolved => "pmi.target-unresolved",
            Self::PmiToleranceUnresolved => "pmi.tolerance-unresolved",
            Self::PmiRecordMalformed => "pmi.record-malformed",
            Self::PmiFrameNative => "pmi.frame-native",
            Self::PmiLeaderNative => "pmi.leader-native",
            Self::PmiDatumSystemUnresolved => "pmi.datum-system-unresolved",
            Self::PmiHoleParametersAssumed => "pmi.hole-parameters-assumed",
            Self::PmiThreadDiameterAssumed => "pmi.thread-diameter-assumed",
            Self::PmiThreadDecimalCommaAssumed => "pmi.thread-decimal-comma-assumed",
            Self::RsePmDcRecordUnread => "rse.pmdc-record-unread",
            Self::RsePmDcVersionUnread => "rse.pmdc-version-unread",
            Self::RseRecordSelectorAssumed => "rse.record-selector-assumed",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::GeometryKernelCarrierNotTransferred => Severity::Blocking,
            Self::TopologyFacesNotEmitted => Severity::Error,
            _ => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::PmiTargetUnresolved
            | Self::PmiToleranceUnresolved
            | Self::PmiRecordMalformed
            | Self::PmiLeaderNative
            | Self::PmiFrameNative
            | Self::PmiDatumSystemUnresolved => LossTaxonomy::PmiOmitted,
            Self::PmiHoleParametersAssumed
            | Self::PmiThreadDiameterAssumed
            | Self::PmiThreadDecimalCommaAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::GeometryKernelCarrierNotTransferred
            | Self::GeometryProceduralSurfaceNotTransferred
            | Self::GeometryPcurveUndecoded
            | Self::GeometryUseCurveIntervalInvalid
            | Self::GeometryVertexToleranceUnresolved
            | Self::GeometryEdgeToleranceUnresolved
            | Self::GeometrySupportChartUnresolved
            | Self::SurfaceTorusSheetUnresolved
            | Self::AssemblyChangedSolidNative
            | Self::AssemblyCosmeticWeldNative => LossTaxonomy::GeometryNotTransferred,
            Self::GeometryProceduralSurfaceUntyped
            | Self::GeometryProceduralSurfaceFieldsUnprojected
            | Self::GeometryBlendSupportPartial
            | Self::GeometryProceduralCurveUndecoded
            | Self::GeometryProceduralCurveApproximated => LossTaxonomy::ProceduralReduced,
            Self::TopologyFaceBoundaryUnstated
            | Self::TopologyFacesNotEmitted
            | Self::TopologyShellUnprojected
            | Self::TopologyBodyOutsideFinalSolid => LossTaxonomy::TopologyNotTransferred,
            Self::DrawingNativeOnly
            | Self::DrawingViewsNotTransferred
            | Self::PresentationTweaksNotTransferred
            | Self::RseSegmentPairUntyped
            | Self::RseAuxiliarySectionUntyped
            | Self::AssemblyLodTableUnattributed
            | Self::AssemblyOccurrencePatternStateUnattributed
            | Self::RsePmDcRecordUnread
            | Self::RsePmDcVersionUnread => LossTaxonomy::RecordNotTyped,
            Self::FeatureRecordMalformed
            | Self::PropertySetStreamMalformed
            | Self::KernelHistoryUnclosed
            | Self::UfrxTableMalformed
            | Self::AssemblyOccurrenceRecordUnread
            | Self::GeometryHelixAxisAssumed
            | Self::GeometryIntersectionWayAssumed
            | Self::GeometryTolerantCoedgeExtensionUnsettled
            | Self::GeometryTolerantCoedgeExtensionTailUnread
            | Self::SurfaceTorusSheetAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::KernelCarrierUnparseable | Self::KernelRecordsUnread => {
                LossTaxonomy::RecordNotTyped
            }
            Self::KernelHeaderMetadataUnresolved
            | Self::KernelRecordNameUnresolved
            | Self::ContainerNoncanonical
            | Self::PropertySetCodePageAssumed
            | Self::ReferenceNameAssumed
            | Self::RseRecordSelectorAssumed => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::KernelHeaderToleranceUnresolved => LossTaxonomy::GeometryNotTransferred,
            Self::FeatureOperationGraphOpen
            | Self::FeatureEdgeSelectionEmptyItemsNative
            | Self::FeatureEdgeSelectionNative
            | Self::FeatureFilletEmptyEdgeSetsOmitted
            | Self::FeatureFilletEmptyEdgeItemsOmitted
            | Self::FeatureChamferEmptyEdgeItemsOmitted
            | Self::FeatureEdgeInputStatePieces
            | Self::FeatureEdgeOwnerIdenticalGeometry
            | Self::FeatureEdgeSampleFitted
            | Self::FeatureEdgeMatchQualifierAssumed
            | Self::FeatureEdgeSweepTailAssumed
            | Self::FeatureMoveFaceSelectionNative
            | Self::FeatureFaceJoinThreadRatioNonfinite
            | Self::FeatureFaceJoinThreadToleranceAssumed
            | Self::FeatureFaceJoinInputRevisionAssumed
            | Self::FeatureFaceJoinRepeatedAttribute
            | Self::FeatureFaceJoinUnsharedFamily
            | Self::FeatureFaceJoinIdenticalOwners
            | Self::FeatureFaceMatchQualifierAssumed
            | Self::FeatureFaceJoinStateAssumed
            | Self::FeatureExtrusionOperandsNative
            | Self::FeatureExtrusionProfileNative
            | Self::FeatureSheetMetalReliefStyleAssumed
            | Self::FeatureSheetMetalReliefWidthAssumed
            | Self::FeatureSheetMetalCutLayoutAssumed
            | Self::FeatureSheetMetalCutControlsNative
            | Self::FeatureSurfaceExtrusionSolidBoundAssumed
            | Self::FeatureExtrusionTargetFaceNative
            | Self::FeatureExtrusionStartControlUnread
            | Self::FeatureExtrusionPlaneSideAssumed
            | Self::FeatureRectangularPatternOperandsNative
            | Self::FeatureRectangularPatternComputationAssumed
            | Self::FeatureCircularPatternCountCopyAssumed
            | Self::FeatureCircularPatternOperandsNative
            | Self::FeatureCircularPatternAngleStepAssumed
            | Self::FeatureCircularPatternModeUnread
            | Self::FeatureCircularPatternOmissionsAssumed
            | Self::FeatureRectangularPatternWholeLengthAssumed
            | Self::FeatureThreadDefinitionPartial
            | Self::FeatureHoleThreadPartial
            | Self::FeatureThreadDefinitionLayoutNative
            | Self::FeatureThreadDecimalCommaAssumed
            | Self::FeatureThickenOperandsNative
            | Self::FeatureThickenAutomaticBlendingNative
            | Self::FeatureThickenSurfaceOutputNative
            | Self::FeatureThickenControlsNative
            | Self::FeatureThickenConstructionNative
            | Self::FeatureStitchControlsNative
            | Self::FeatureBoundaryPatchOperandsNative
            | Self::FeatureDesignOperationNative
            | Self::FeatureOutputNotStated
            | Self::SketchDesignConstraintNative
            | Self::FeatureShellDefinitionPartial
            | Self::FeatureShellDirectionAssumed
            | Self::FeatureShellExtensionNative
            | Self::FeatureSheetMetalAttachmentControlsNative
            | Self::FeatureSheetMetalBendControlsNative
            | Self::FeatureCornerSeamNative
            | Self::FeatureCornerSeamGapMeasureAssumed
            | Self::FeatureCornerSeamPairingAssumed
            | Self::FeatureCornerUnchangedEdgesAssumed
            | Self::FeatureCornerTreatmentAssumed
            | Self::FeatureCornerSeamControlsAssumed
            | Self::FeatureSheetMetalCornerEffectNative
            | Self::FeatureSheetMetalCornerRoundOperandsNative
            | Self::FeatureSheetMetalCornerControlsRetained
            | Self::FeatureSheetMetalAttachmentControlsRetained
            | Self::FeatureSheetMetalAttachmentUnresolved
            | Self::FeatureSheetMetalThicknessSideUnresolved
            | Self::FeatureSheetMetalProfileUnresolved
            | Self::FeatureSheetMetalBendLineUnresolved
            | Self::FeatureSheetMetalBendControlsRetained
            | Self::FeatureSheetMetalStyleFormsNative
            | Self::FeatureSheetMetalUnfoldFactorNative
            | Self::FeatureSheetMetalReliefNative
            | Self::FeatureSheetMetalStyleFactorConflict
            | Self::FeatureSheetMetalUnfoldRuleUnresolved
            | Self::FeatureSheetMetalStyleFactorAssumed
            | Self::FeatureSheetMetalPlateRefused
            | Self::FeatureSheetMetalPlateAttachmentNotStored
            | Self::FeatureSheetMetalWallAttachmentRefused
            | Self::FeatureSheetMetalContourControlsRetained
            | Self::FeatureSheetMetalContourSideAssumed
            | Self::FeatureSheetMetalContourPositionUnresolved
            | Self::FeatureSheetMetalContourFlangeRefused
            | Self::FeatureSheetMetalFoldControlsRetained
            | Self::FeatureSheetMetalRefoldSourceUnresolved
            | Self::FeatureSheetMetalFoldRefused
            | Self::FeatureSheetMetalFaceRefused
            | Self::FeatureSheetMetalNativeUnexplained
            | Self::FeatureEdgeInventoryUnavailable
            | Self::FeatureBendPartOperandsNative
            | Self::FeatureHoleOperandsNative
            | Self::FeatureShellOperandsNative
            | Self::FeatureCombineOperandsNative
            | Self::FeatureMotionOperandsNative
            | Self::FeatureStitchOperandsNative
            | Self::FeatureNativeClassUnrecognized
            | Self::FeatureFaceDraftOperandsNative
            | Self::FeatureSheetMetalStyleVersionUnread
            | Self::FeatureBodySelectionNative
            | Self::FeatureMirrorOperandsNative
            | Self::FeatureMirrorBooleanNative
            | Self::FeatureMirrorInstanceMapNative
            | Self::FeatureSplitOperandsNative
            | Self::FeatureSplitModeOneNative
            | Self::FeatureSplitModeTwoNative
            | Self::FeatureSplitTrimSideNative
            | Self::FeatureSplitTrimSideAssumed
            | Self::FeatureSplitTrimVersionAssumed
            | Self::FeatureSplitSketchToolAssumed
            | Self::FeatureSplitResultCountAssumed
            | Self::FeatureSplitFaceCountAssumed
            | Self::FeatureSplitFaceControlsAssumed
            | Self::FeatureSplitFaceSelectionNative
            | Self::FeatureFlatPatternFixedFaceUnstated
            | Self::FeatureFlatPatternDefinitionAssumed
            | Self::FeatureWorkPlaneFrameNative
            | Self::FeatureWorkAxisSpanNative
            | Self::FeatureWorkPointOriginNative
            | Self::FeatureWorkFrameAxesNative
            | Self::FeatureVariableFilletControlsAssumed
            | Self::FeatureVariableFilletStationAssumed
            | Self::FeatureFilletOperandsNative
            | Self::FeatureChamferOperandsNative
            | Self::FeatureRevolveOperandsNative
            | Self::FeatureDeleteFaceOperandsNative
            | Self::FeatureDeleteFaceHealUnread
            | Self::FeatureRevolveExtentNative
            | Self::FeatureRevolveDirectionNative
            | Self::FeatureRevolveDirectionAssumed
            | Self::FeatureRevolveControlUnresolved
            | Self::FeatureSweepControlsUnresolved
            | Self::FeatureSweepPathNative
            | Self::FeatureSweepPathWireAssumed
            | Self::FeatureLoftControlsUnresolved
            | Self::FeatureLoftSectionScalarsNative
            | Self::FeatureLoftOperandsNative
            | Self::FeatureLoftResultOperandsNative
            | Self::FeatureSurfaceLoftSectionsNative
            | Self::FeatureSurfaceLoftFaceLoopNative
            | Self::FeatureLoftFaceLoopNative
            | Self::FeatureSurfaceLoftOperationAssumed
            | Self::FeatureLoftFinalModelContradicts
            | Self::FeatureProfileBodyUndecoded
            | Self::FeatureProfileSplitLoopLimitReached
            | Self::FeatureProfileSplitRefused
            | Self::SketchConstructionUnresolved
            | Self::SketchConstructionCarrierConflict
            | Self::SketchDegenerateLineNative
            | Self::SketchLineEndpointsRoundingAssumed
            | Self::SketchPairedAssociationUnprojected
            | Self::SketchProjectionSourceUnresolved
            | Self::SketchCurveNative
            | Self::SketchMemberNative
            | Self::SketchTextMemberNative
            | Self::SketchTextStyleNative
            | Self::SketchBoxMemberNative
            | Self::SketchGroupMemberNative
            | Self::SketchBoxRoleMismatch
            | Self::SketchMemberCurveWeightsNative
            | Self::SketchMemberCurveNative
            | Self::SketchMemberCurveFitted
            | Self::SketchPolygonControlVerticesDiffer
            | Self::SketchCircleParameterNative
            | Self::SketchSplinePointNative
            | Self::SketchSplineCurveNative
            | Self::SketchEllipseCurveNative
            | Self::SketchMidpointCurveNative
            | Self::SketchConstraintMapNative
            | Self::SketchDimensionParameterNative
            | Self::SketchSpatialMemberNative
            | Self::SketchSpatialConstraintNative
            | Self::SketchSpatialConstraintCurveUnevaluated
            | Self::FeatureStateUnresolved
            | Self::FeatureDerivedSourceNative
            | Self::FeatureDerivedResultNative
            | Self::FeatureBaseResultStateNative
            | Self::FeatureDerivedTaggingNative
            | Self::FeatureCompositeOperandsNative
            | Self::FeatureCoilEndSpansAssumed
            | Self::FeatureCoilAxisAssumed
            | Self::FeatureCoilEndsDropped
            | Self::FeatureCoilOperandsNative
            | Self::FeatureLoftDefinitionPartial
            | Self::FeatureLoftGuideRailsNative
            | Self::FeatureLoftGuideRailsEffectUnresolved
            | Self::FeatureLoftCenterlineNative
            | Self::FeatureLoftCenterlineEffectUnresolved
            | Self::FeatureLoftClosedLoopAssumed
            | Self::FeatureLoftPointMapNative
            | Self::FeatureLoftPointMapPairingUnresolved
            | Self::FeatureLoftInteriorConditionFreeAssumed
            | Self::FeatureLoftSectionConditionNative
            | Self::FeatureSweepDefinitionPartial
            | Self::FeatureSweepGuideRailNative
            | Self::FeatureSweepGuideRailEffectUnresolved
            | Self::FeatureTaggingNative
            | Self::KernelHistoryBounded
            | Self::KernelHistoryTagSchemaAssumed
            | Self::FeatureHistoryStateUnbound
            | Self::FeatureHistoryBodyUndecoded
            | Self::FeatureHistoryBodyNotClosed
            | Self::FeatureHistoryBodyBounded
            | Self::FeatureInputStateBounded
            | Self::FeatureBaseSourceBounded
            | Self::FeatureHistoryBodyUnlinked
            | Self::FeatureResultBodyAssumed
            | Self::FeatureHistoryBodyUnnamed
            | Self::FeatureHistoryStateUnplaced
            | Self::SketchGraphOpen => LossTaxonomy::FeatureHistoryRetained,
            Self::ParameterGraphOpen
            | Self::ParameterExpressionBounded
            | Self::ParameterExpressionNative
            | Self::ParameterUnitLayoutAssumed
            | Self::ParameterScopeUnresolved
            | Self::ParameterFormulaValueMismatch
            | Self::ParameterDisplayUnitAssumed
            | Self::ParameterDisplayUnitConflict
            | Self::DesignRecordsNotStated => LossTaxonomy::ParametricRecordOmitted,
            Self::MetadataPropertyUnmapped
            | Self::MetadataPropertyConflict
            | Self::HeaderControlsOmitted
            | Self::FeatureLabelUnusable
            | Self::FeatureLabelNameReplaced => LossTaxonomy::MetadataNotTransferred,
            Self::ProteinAppearanceAbsent
            | Self::AppearanceDefaultUnresolved
            | Self::ProteinGuidAmbiguous
            | Self::MaterialDistanceUnitUntyped
            | Self::MaterialTextureUnresolved
            | Self::MaterialTransparencyInvalid
            | Self::MaterialDensityUnitUnrecognized
            | Self::MaterialCatalogConflict
            | Self::AppearanceAdditionalStyleNative
            | Self::AppearanceAlphaRefused
            | Self::AppearanceFaceOverrideUnresolved => LossTaxonomy::MaterialNotTransferred,
            Self::AssemblyComponentExternal
            | Self::DrawingModelsExternal
            | Self::PresentationModelsExternal
            | Self::ReferenceNameUnread
            | Self::AssemblyVisibilityNestedNative
            | Self::AssemblyVisibilityUnread
            | Self::AssemblyDesignViewUnmatched
            | Self::AssemblyInstanceStateUnlinked
            | Self::AssemblyOccurrenceWithoutBlock
            | Self::AssemblyOccurrenceKindConflict
            | Self::AssemblyOccurrenceWithoutReference => LossTaxonomy::AssemblyComponentsExternal,
            Self::AssemblyConstraintPathNative => LossTaxonomy::AssemblyComponentsExternal,
            Self::AssemblyConstraintKindNative
            | Self::AssemblyConstraintProjectionNative
            | Self::AssemblyConstraintOperandsNative
            | Self::AssemblyConstraintLimitsNative
            | Self::AssemblyFeatureNative
            | Self::AssemblyOccurrencePatternNative
            | Self::AssemblyFeatureOperandsNative
            | Self::AssemblySketchFaceNative
            | Self::AssemblySketchFaceUnresolved => LossTaxonomy::FeatureHistoryRetained,
            Self::AssemblyConstraintGeometryNative => LossTaxonomy::RecordNotTyped,
            Self::AssemblyConstraintNotSatisfied => LossTaxonomy::DecodeDiagnostic,
            Self::AssemblySuppressionAssumed
            | Self::AssemblyLodTableFormAssumed
            | Self::AssemblyOccurrencePatternCountAssumed
            | Self::AssemblyOccurrencePatternIdUnlinked
            | Self::AssemblyFamilyMemberUnlinked
            | Self::AssemblyOccurrencePatternPrototypeMismatch
            | Self::AssemblyOccurrencePatternVersionAssumed
            | Self::AssemblyOccurrencePatternGridUnmatched => LossTaxonomy::DecodeDiagnostic,
            Self::AssemblyPlacementNotTransferred => LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::SourceDialectUnverified | Self::KernelDialectUnverified => {
                LossTaxonomy::SourceDialectUnverified
            }
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("inventor"),
            self.code(),
            self.shared_taxonomy(),
        )
        .with_strict_floor(self.strict_floor())
        .into()
    }

    /// The severity floor strict mode applies to this code (CADIR §3.2).
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerNoncanonical => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }

    /// The note of `count` like cases, or `None` when there are none.
    pub(crate) fn counted(
        self,
        count: usize,
        message: impl FnOnce(usize) -> String,
    ) -> Option<LossNote> {
        (count != 0).then(|| {
            self.note(message(count))
                .with_count(cadmpeg_core::decode::u64_from_index(count))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::InventorLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = InventorLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "geometry.kernel-carrier-not-transferred",
                "geometry.procedural-surface-not-transferred",
                "geometry.procedural-surface-untyped",
                "geometry.procedural-surface-fields-unprojected",
                "geometry.blend-support-partial",
                "geometry.procedural-curve-undecoded",
                "geometry.procedural-curve-approximated",
                "geometry.pcurve-undecoded",
                "geometry.use-curve-interval-invalid",
                "geometry.vertex-tolerance-unresolved",
                "geometry.edge-tolerance-unresolved",
                "geometry.support-chart-unresolved",
                "surface.torus-sheet-unresolved",
                "surface.torus-sheet-assumed",
                "geometry.helix-axis-assumed",
                "geometry.intersection-way-assumed",
                "geometry.tolerant-coedge-extension-unsettled",
                "geometry.tolerant-coedge-extension-tail-unread",
                "topology.face-boundary-unstated",
                "topology.faces-not-emitted",
                "topology.shell-unprojected",
                "topology.body-outside-final-solid",
                "rse.segment-pair-untyped",
                "rse.auxiliary-section-untyped",
                "feature.record-malformed",
                "feature.output-not-stated",
                "design.records-not-stated",
                "feature.design-operation-native",
                "sketch.design-constraint-native",
                "feature.label-unusable",
                "sketch.construction-unresolved",
                "sketch.construction-carrier-conflict",
                "sketch.degenerate-line-native",
                "sketch.line-endpoints-rounding-assumed",
                "sketch.paired-association-unprojected",
                "sketch.projection-source-unresolved",
                "sketch.curve-native",
                "sketch.member-native",
                "sketch.text-member-native",
                "sketch.text-style-native",
                "sketch.box-member-native",
                "sketch.group-member-native",
                "sketch.box-role-mismatch",
                "sketch.member-curve-native",
                "sketch.member-curve-fitted",
                "sketch.member-curve-weights-native",
                "sketch.polygon-control-vertices-differ",
                "sketch.circle-parameter-native",
                "sketch.spline-point-native",
                "sketch.spline-curve-native",
                "sketch.ellipse-curve-native",
                "sketch.midpoint-curve-native",
                "sketch.constraint-map-native",
                "sketch.dimension-parameter-native",
                "sketch.spatial-member-native",
                "sketch.spatial-constraint-native",
                "sketch.spatial-constraint-curve-unevaluated",
                "feature.profile-body-undecoded",
                "feature.profile-split-loop-limit-reached",
                "feature.profile-split-refused",
                "feature.label-name-replaced",
                "feature.operation-graph-open",
                "feature.edge-selection-empty-items-native",
                "feature.edge-selection-native",
                "feature.fillet-empty-edge-sets-omitted",
                "feature.fillet-empty-edge-items-omitted",
                "feature.chamfer-empty-edge-items-omitted",
                "feature.edge-input-state-pieces",
                "feature.edge-owner-identical-geometry",
                "feature.edge-sample-fitted",
                "feature.edge-match-qualifier-assumed",
                "feature.edge-sweep-tail-assumed",
                "feature.move-face-selection-native",
                "feature.face-join-thread-ratio-nonfinite",
                "feature.face-join-thread-tolerance-assumed",
                "feature.face-join-input-revision-assumed",
                "feature.face-join-repeated-attribute",
                "feature.face-join-unshared-family",
                "feature.face-join-identical-owners",
                "feature.face-match-qualifier-assumed",
                "feature.face-join-state-assumed",
                "feature.extrusion-operands-native",
                "feature.extrusion-profile-native",
                "feature.sheet-metal-cut-layout-assumed",
                "feature.sheet-metal-relief-style-assumed",
                "feature.sheet-metal-relief-width-assumed",
                "feature.sheet-metal-cut-controls-native",
                "feature.surface-extrusion-solid-bound-assumed",
                "feature.extrusion-target-face-native",
                "feature.extrusion-start-control-unread",
                "feature.extrusion-plane-side-assumed",
                "feature.rectangular-pattern-operands-native",
                "feature.rectangular-pattern-computation-assumed",
                "feature.circular-pattern-operands-native",
                "feature.circular-pattern-count-copy-assumed",
                "feature.circular-pattern-angle-step-assumed",
                "feature.circular-pattern-mode-unread",
                "feature.circular-pattern-omissions-assumed",
                "feature.rectangular-pattern-whole-length-assumed",
                "feature.thread-definition-partial",
                "feature.hole-thread-partial",
                "feature.thread-definition-layout-native",
                "feature.thread-decimal-comma-assumed",
                "feature.thicken-operands-native",
                "feature.thicken-construction-native",
                "feature.thicken-controls-native",
                "feature.thicken-automatic-blending-native",
                "feature.thicken-surface-output-native",
                "feature.stitch-controls-native",
                "feature.boundary-patch-operands-native",
                "feature.shell-definition-partial",
                "feature.shell-direction-assumed",
                "feature.shell-extension-native",
                "feature.sheet-metal-attachment-controls-native",
                "feature.sheet-metal-bend-controls-native",
                "feature.corner-seam-native",
                "feature.corner-seam-controls-assumed",
                "feature.corner-seam-gap-measure-assumed",
                "feature.corner-seam-pairing-assumed",
                "feature.corner-unchanged-edges-assumed",
                "feature.corner-treatment-assumed",
                "feature.sheet-metal-corner-effect-native",
                "feature.sheet-metal-corner-round-operands-native",
                "feature.sheet-metal-corner-controls-retained",
                "feature.sheet-metal-attachment-controls-retained",
                "feature.sheet-metal-attachment-unresolved",
                "feature.sheet-metal-thickness-side-unresolved",
                "feature.sheet-metal-profile-unresolved",
                "feature.sheet-metal-bend-line-unresolved",
                "feature.sheet-metal-bend-controls-retained",
                "feature.sheet-metal-style-forms-native",
                "feature.sheet-metal-unfold-factor-native",
                "feature.sheet-metal-relief-native",
                "feature.sheet-metal-style-factor-conflict",
                "feature.sheet-metal-unfold-rule-unresolved",
                "feature.sheet-metal-style-factor-assumed",
                "feature.sheet-metal-plate-refused",
                "feature.sheet-metal-plate-attachment-not-stored",
                "feature.sheet-metal-wall-attachment-refused",
                "feature.sheet-metal-contour-controls-retained",
                "feature.sheet-metal-contour-side-assumed",
                "feature.sheet-metal-contour-position-unresolved",
                "feature.sheet-metal-contour-flange-refused",
                "feature.sheet-metal-fold-controls-retained",
                "feature.sheet-metal-refold-source-unresolved",
                "feature.sheet-metal-fold-refused",
                "feature.sheet-metal-face-refused",
                "feature.sheet-metal-native-unexplained",
                "feature.edge-inventory-unavailable",
                "feature.native-class-unrecognized",
                "feature.face-draft-operands-native",
                "feature.bend-part-operands-native",
                "feature.hole-operands-native",
                "feature.shell-operands-native",
                "feature.combine-operands-native",
                "feature.motion-operands-native",
                "feature.stitch-operands-native",
                "feature.sheet-metal-style-version-unread",
                "feature.revolve-operands-native",
                "feature.delete-face-operands-native",
                "feature.delete-face-heal-unread",
                "feature.fillet-operands-native",
                "feature.variable-fillet-controls-assumed",
                "feature.variable-fillet-station-assumed",
                "feature.chamfer-operands-native",
                "feature.mirror-operands-native",
                "feature.mirror-boolean-native",
                "feature.mirror-instance-map-native",
                "feature.split-operands-native",
                "feature.split-mode-one-native",
                "feature.split-mode-two-native",
                "feature.split-trim-side-native",
                "feature.split-trim-side-assumed",
                "feature.split-trim-version-assumed",
                "feature.split-sketch-tool-assumed",
                "feature.split-result-count-assumed",
                "feature.split-face-count-assumed",
                "feature.split-face-selection-native",
                "feature.split-face-controls-assumed",
                "feature.body-selection-native",
                "feature.work-plane-frame-native",
                "feature.flat-pattern-fixed-face-unstated",
                "feature.flat-pattern-definition-assumed",
                "feature.work-axis-span-native",
                "feature.work-point-origin-native",
                "feature.work-frame-axes-native",
                "feature.revolve-extent-native",
                "feature.revolve-direction-native",
                "feature.revolve-direction-assumed",
                "feature.revolve-control-unresolved",
                "feature.sweep-controls-unresolved",
                "feature.sweep-path-native",
                "feature.sweep-path-wire-assumed",
                "feature.loft-controls-unresolved",
                "feature.loft-section-scalars-native",
                "feature.loft-operands-native",
                "feature.loft-result-operands-native",
                "feature.surface-loft-sections-native",
                "feature.surface-loft-face-loop-native",
                "feature.loft-face-loop-native",
                "feature.surface-loft-operation-assumed",
                "feature.loft-final-model-contradicts",
                "feature.state-unresolved",
                "feature.derived-source-native",
                "feature.derived-result-native",
                "feature.base-result-state-native",
                "feature.derived-tagging-native",
                "feature.tagging-native",
                "feature.composite-operands-native",
                "feature.coil-operands-native",
                "feature.coil-axis-assumed",
                "feature.coil-end-spans-assumed",
                "feature.coil-ends-dropped",
                "feature.loft-definition-partial",
                "feature.loft-guide-rails-native",
                "feature.loft-guide-rails-effect-unresolved",
                "feature.loft-centerline-native",
                "feature.loft-centerline-effect-unresolved",
                "feature.loft-closed-loop-assumed",
                "feature.loft-point-map-native",
                "feature.loft-point-map-pairing-unresolved",
                "feature.loft-section-condition-native",
                "feature.loft-interior-condition-free-assumed",
                "feature.sweep-definition-partial",
                "feature.sweep-guide-rail-native",
                "feature.sweep-guide-rail-effect-unresolved",
                "parameter.graph-open",
                "parameter.expression-bounded",
                "parameter.expression-native",
                "parameter.unit-layout-assumed",
                "parameter.scope-unresolved",
                "parameter.formula-value-mismatch",
                "parameter.display-unit-assumed",
                "parameter.display-unit-conflict",
                "sketch.graph-open",
                "property-set.stream-malformed",
                "property-set.code-page-assumed",
                "metadata.property-unmapped",
                "metadata.property-conflict",
                "metadata.header-controls-omitted",
                "protein.appearance-absent",
                "appearance.default-unresolved",
                "protein.guid-ambiguous",
                "material.distance-unit-untyped",
                "material.texture-unresolved",
                "material.transparency-invalid",
                "material.density-unit-unrecognized",
                "material.catalog-conflict",
                "appearance.face-override-unresolved",
                "appearance.additional-style-native",
                "appearance.alpha-refused",
                "ufrx.table-malformed",
                "assembly.component-external",
                "assembly.placement-not-transferred",
                "assembly.visibility-nested-native",
                "assembly.visibility-unread",
                "assembly.design-view-unmatched",
                "assembly.instance-state-unlinked",
                "assembly.occurrence-record-unread",
                "assembly.occurrence-kind-conflict",
                "assembly.occurrence-without-reference",
                "assembly.family-member-unlinked",
                "assembly.lod-table-unattributed",
                "assembly.occurrence-pattern-native",
                "assembly.occurrence-pattern-count-assumed",
                "assembly.occurrence-pattern-id-unlinked",
                "assembly.occurrence-pattern-grid-unmatched",
                "assembly.occurrence-pattern-prototype-mismatch",
                "assembly.occurrence-pattern-version-assumed",
                "assembly.occurrence-pattern-state-unattributed",
                "assembly.lod-table-form-assumed",
                "assembly.suppression-assumed",
                "assembly.occurrence-without-block",
                "assembly.constraint-kind-native",
                "assembly.constraint-projection-native",
                "assembly.constraint-operands-native",
                "assembly.constraint-path-native",
                "assembly.constraint-geometry-native",
                "assembly.constraint-limits-native",
                "assembly.constraint-not-satisfied",
                "assembly.feature-native",
                "assembly.feature-operands-native",
                "assembly.sketch-face-native",
                "assembly.sketch-face-unresolved",
                "assembly.changed-solid-native",
                "assembly.cosmetic-weld-native",
                "source.dialect-unverified",
                "source.kernel-dialect-unverified",
                "source.kernel-carrier-unparseable",
                "source.kernel-records-unread",
                "source.kernel-record-name-unresolved",
                "source.kernel-header-metadata-unresolved",
                "source.kernel-header-tolerance-unresolved",
                "container.noncanonical",
                "source.kernel-history-unclosed",
                "source.kernel-history-bounded",
                "source.kernel-history-tag-schema-assumed",
                "feature.history-state-unbound",
                "feature.history-body-undecoded",
                "feature.history-body-not-closed",
                "feature.history-body-bounded",
                "feature.input-state-bounded",
                "feature.history-body-unlinked",
                "feature.history-body-unnamed",
                "feature.result-body-assumed",
                "feature.history-state-unplaced",
                "feature.base-source-bounded",
                "drawing.native-only",
                "drawing.views-not-transferred",
                "drawing.models-external",
                "presentation.tweaks-not-transferred",
                "presentation.models-external",
                "reference.name-assumed",
                "reference.name-unread",
                "pmi.target-unresolved",
                "pmi.tolerance-unresolved",
                "pmi.record-malformed",
                "pmi.frame-native",
                "pmi.leader-native",
                "pmi.datum-system-unresolved",
                "pmi.hole-parameters-assumed",
                "pmi.thread-diameter-assumed",
                "pmi.thread-decimal-comma-assumed",
                "rse.pmdc-record-unread",
                "rse.pmdc-version-unread",
                "rse.record-selector-assumed",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            InventorLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    #[test]
    fn the_compound_deviation_alone_pins_a_strict_floor() {
        for code in InventorLossCode::ALL {
            let expected = (*code == InventorLossCode::ContainerNoncanonical)
                .then_some(cadmpeg_ir::report::Severity::Warning);
            assert_eq!(code.note("").code.strict_floor(), expected, "{code:?}");
        }
    }
}
