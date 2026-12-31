// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `.sldprt` decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`SldprtLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`SldprtLossCode::note`] is the single practical construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller.
//!
use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

cadmpeg_ir::loss_codes! {
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SldprtLossCode {
    MetadataPartRootUnsupported,
    CamMemberUnsupported,
    CamClassAnchorAssumed,
    CamStockValueUnsupported,
    CamStockRecordUnread,
    CamSetupFrameNative,
    CamPostNative,
    CamToolpathsNative,
    CamOperationsNative,
    CamToolsNative,
    CamCribNative,
    CamStockSideOrderAssumed,
    CamMachineSelectionAssumed,
    MetadataConfigurationManagerOpaque,
    MetadataDefaultCarrierUnsupported,
    MetadataDefaultOwnerAmbiguous,
    MetadataDefaultAliasAmbiguous,
    MetadataDefaultValueUnsupported,
    MetadataSummaryUnsupported,
    MetadataMassPropertiesNotCompared,
    /// A stored preview image has a header that does not read.
    MetadataPreviewUnreadable,
    /// A stored string holds a code unit that does not decode.
    MetadataTextReplaced,
    MetadataConfigurationPropertyOwnerAmbiguous,
    MetadataConfigurationPropertyCarrierUnsupported,
    MetadataConfigurationPropertyAliasAmbiguous,
    MetadataConfigurationPropertyValueUnsupported,

    ConfigActiveIdentityUnresolved,
    ConfigActivePartitionMismatch,
    ConfigActivePartitionUnread,
    ConfigInferredWithoutNative,
    ConfigLaneIdentityUnresolved,
    ConfigAmbiguousPartition,
    ConfigAmbiguousNaming,
    ConfigIncoherentBodyRefs,
    ConfigProjectionWorkCapped,
    ConfigStateUnstated,
    ConfigStateNotStored,
    ConfigStatePresentationUnstated,
    ConfigStateImportedBodiesNotTransferred,
    ParameterUnevaluated,
    ParameterAmbiguousIdentity,
    PmiDimensionUnbound,
    PmiSemanticParseCapped,
    PmiSwiftAnnotationUnsupported,
    PmiSwiftFeatureWalkCapped,
    PmiSwiftImplicitNominalUnresolved,
    PmiSwiftToleranceMagnitudeUnread,
    PmiSwiftDatumSystemUnresolved,
    PmiSwiftReversedDeviationsAssumed,
    PmiSwiftPositionTargetUnresolved,
    PmiSwiftSphericalDiameterTargetCountTextEqualRadiusAssumed,
    PmiSwiftSphericalDiameterTargetUnresolved,
    PmiSwiftPresentationUnresolved,
    PmiSwiftInternalFlatnessSymbolAssumed,
    PmiSwiftPresentationUnframed,
    PmiSwiftFaceDocumentLayoutAssumed,
    /// A SWIFT display selects faces through an in-place document whose tail length the file's `swVersion` does not establish.
    PmiSwiftFaceDocumentTailAssumed,
    HistoryIncompleteReferences,
    HistoryConstructionOrderAssumed,
    HistorySourceIdTagScoped,
    HistoryRollbackUnread,
    HistoryStatesUnread,
    HistoryRollbackMarkClassInferred,
    HistoryApplicationNotTransferred,
    HistoryApplicationNestingCut,
    HistoryXmlNormalised,
    HistorySummaryIgnored,
    SketchHandleUnresolved,
    SketchPlacementUnread,
    SketchLineDegenerate,
    SketchEdgeCurveUnplaced,
    SketchArcRecordConflict,
    SketchMarkerRecordUnread,
    SketchSecondReading,
    SketchMarkerReadingUnbound,
    SketchMarkerReadingDropped,
    SketchMarkerReadingUntested,
    SketchTextDropped,
    /// A relation point marker whose record form reads a coordinate pair
    /// that holds a nonzero subnormal value gives no relation point.
    SketchPointCoordinatesSubnormal,
    SketchRelationPointPlaceUnsettled,
    /// A curve marker that a relation names gives no line: its record names no
    /// two end points, or neither the fitted transforms of the sketch nor its
    /// frame place them.
    SketchRelationLineUnplaced,
    /// A profile sketch lies on a plane the decoder assumes (open item
    /// DI-73): the plane that the preceding object's or the lane's plane
    /// reference names where neither its own object nor the plane object that
    /// its `sgSketch` plane pointer names gives one, the Top plane its
    /// feature-input reference names, the only frame of its legacy
    /// configuration lane, or the Front lane fallback frame (SF-01).
    SketchPlaneBindingAssumed,
    SketchReuseContoursAssumed,
    SketchPointRecordIndexBasisAssumed,
    SketchPointSolverWorkCapped,
    SketchArcRecordOffChord,
    SketchProfileRejected,
    /// A closed compact line profile whose stored coordinates cross is kept as
    /// the record states it, in a sketch the document keeps (DI-112).
    SketchProfileCrossingKept,
    /// Sketch geometry uses the feature interval across a picture object (EV-165).
    SketchBitmapOwnershipAssumed,
    SketchSplineRecordUnread,
    SketchSplineListClassAssumed,
    SketchSplineValueAssumed,
    /// A curve record of an `sgSketch` object that no sketch marker stands on
    /// and that writes no object and is no helper gives no sketch curve: its
    /// selector has bit 0 set (open item EV-27), its form does not read, or a
    /// point record it indexes gives no point of the sketch.
    SketchCurveRecordUnread,
    SketchRecordsUnread,
    /// A curve record of a sketch's profile heads a word that no reader reads
    /// (`18 00`, `19 00` or `1b 00`): no curve list holds the record, so it is
    /// no helper either, and the curve it states joins no sketch curve (open
    /// item EV-16). The note names the lane, the words and the record offsets.
    SketchRecordHeadUnread,
    SketchRelationUnprojected,
    SketchRelationMultiplyProjected,
    /// A sketch dimension of a compound-file lane that no relation-class
    /// declaration claims has an unknown relation class and forms no
    /// relation instance (open item EV-05).
    SketchDimensionClassUnknown,
    /// A sketch dimension of a compound-file lane whose relation-class token
    /// gives it the family and the two sketch points of a kept relation
    /// forms no second relation instance (open item EV-05).
    SketchDimensionRepeated,
    /// A spatial sketch whose configuration lanes state different points, vertex
    /// lines, or framed curves leaves the disagreeing reading out.
    SketchSpatialLaneDisagreement,
    FeatureNativeKindRetained,
    FeatureSplitOperandsUnread,
    FeatureSplitSurfacePrefixAssumed,
    FeatureSplitSurfacePrefixConflict,
    FeatureImportedHeadLayoutAssumed,
    FeatureImportedTailUnread,
    FeatureImportedOptionsUnread,
    FeatureImportedSurfaceAssumed,
    FeatureMirroredPartLinkUnread,
    FeatureSavedBodyLinkUnread,
    FeatureInsertedPartLinkUnread,
    FeatureImportedHeadLaneDisagreement,
    FeatureAttributeNativeRetained,
    FeatureSketchPictureNativeRetained,
    FeatureAnnotationsNativeRetained,
    FeatureWeldmentNativeRetained,
    FeatureCoincidentNativeRetained,
    FeatureImportedSurfaceNativeRetained,
    FeatureWrapScalarRetained,
    FeatureWrapInputsUnread,
    FeatureNetBlendInputsUnresolved,
    FeatureClasslessRoleUnresolved,
    FeatureSceneRoleAssumed,
    /// A record takes its native class from other records of its kind or from
    /// the form of its dimensions.
    FeatureClassAssumed,
    SplitBodyOperandsUnread,
    SplitBodyHeadUnread,
    SplitBodyHeadInferred,
    SplitBodyDocumentsInferred,
    SplitBodySourceValueKept,
    FeatureThinRevolveRetained,
    FeatureThinCornerRadiusRetained,
    FeatureInputObjectUnbound,
    FeatureInputSolidBodyRetained,
    /// A support-face sheet transmit whose faces lie on no plane of a sketch of
    /// the part remains in its native feature-input section (open item DI-129).
    FeatureInputSupportFaceRetained,
    FeatureInputArchiveWalkStopped,
    /// The archive walk reads a length, angle, scaler or integer parameter
    /// that the scan of the named scalars does not take.
    FeatureInputParameterWithoutScalar,
    FeatureInputClassMapUnreconciled,
    FeatureInputMapCountUnstated,
    /// The file states no `swVersion` that selects the object layouts of a
    /// configuration's `ResolvedFeatures` stream, so the archive walk of the
    /// lane does not run.
    FeatureInputArchiveVersionUnstated,
    FeatureBoundingBoxBodyListNative,
    /// A bend table that gives a flange its bend radius stays in the native stream: its axes, its
    /// values and the path of its file.
    FeatureBendTableNative,
    /// A variable-pitch range table on a helix stays in the native stream.
    FeatureHelixRangeTableNative,
    /// A detail cabinet's tail holds a count of display identifiers and two
    /// reals of unread meaning (EV-105).
    FeatureDetailCabinetTailUnresolved,
    FeatureScaleBodiesUnread,
    FeatureScaleBodiesAssumed,
    FeatureScaleNameDuplicate,
    FeatureScaleTagAssumed,
    FeatureScaleIntervalAmbiguous,
    FeatureScaleConfigUnread,
    FeatureArchiveLayoutAssumed,
    FeatureBlendEdgeGeneratorUnstated,
    FeatureSurfaceClassCellAssumed,
    FeatureSweepPathRetained,
    FeatureSweepPathContactAssumed,
    FeatureSweepOptionsRetained,
    FeatureSweepPathRosterAssumed,
    FeatureSweepPathHeaderAssumed,
    FeatureSweepPathOrientationAssumed,
    /// The path of a sweep is the one of two chains of its sketch that ends on the section plane.
    FeatureSweepPathPieceAssumed,
    /// A sweep path in a spatial sketch reads the endpoint indices of a curve
    /// record of a curve list as point-record positions, the basis that the
    /// curve lists of a planar sketch establish. No stored result tests that
    /// basis in a spatial sketch (open item EV-27).
    FeatureSweepPathPointBasisAssumed,
    FeatureSweepMergeAssumed,
    /// A sweep cross-section comes from the source ID of a section component
    /// source record whose reference word at source +24 holds a feature
    /// identifier, not zero and not `ff ff ff ff` (open item DI-127).
    FeatureSweepSectionSourceAssumed,
    FeatureSweepSectionDeclarationPreferred,
    FeatureDraftAddressedRolesAssumed,
    FeatureLoftSectionsUnresolved,
    FeatureLoftSectionOrderAssumed,
    FeatureComponentSourceFormAssumed,
    FeatureChamferDistanceOrderAssumed,
    FeatureChamferReferenceAssumed,
    /// A chamfer whose one edge vector outside its mark records repeats a
    /// reference of the records takes the edge references of the records as
    /// its edges; those references also name edges that it does not blend
    /// (open item DI-132).
    FeatureChamferRecordEdgesAssumed,
    /// A chamfer the archive walk stopped inside, after a fillet of
    /// `swVersion` 6000 to 9000, keeps the edge vectors inside its mark
    /// records as operands.
    FeatureChamferStoppedOperandsKept,
    FeatureChamferSurfaceIdentityAssumed,
    FeatureLoftGuidesUnresolved,
    FeatureLoftGuideProfileAssumed,
    FeatureExtrudeReversalContradicted,
    FeatureExtrudeReversalAssumed,
    FeatureExtrudeCutAssumed,
    FeatureOffsetPlaneSideAssumed,
    FeatureStreamReadingAssumed,
    FeaturePlaneDataMatrixFormAssumed,
    FeatureOffsetPlaneFrameConflict,
    FeatureOffsetPlaneDistanceDisplayed,
    /// A revolution keeps a stored axis that lies outside the plane the
    /// decoder binds its profile sketch to (DI-85).
    FeatureRevolveAxisOffProfilePlane,
    /// A revolution reads its axis from the tail of an `moLineRef_w` record
    /// whose words before the scalar record are not read, or keeps no axis
    /// from such records (DI-86).
    FeatureRevolveAxisRecordPrefixUnread,
    FeatureEdgeTerminalUnresolved,
    FeatureSelectionDropped,
    FeatureBodyPathAmbiguous,
    GeometryFaceSupportSurfaceUntyped,
    SurfaceTorusSheetUnresolved,
    SurfaceTorusSheetAssumed,
    GeometryBlendCacheUnsolved,
    GeometryEdgeSupportCurveUntyped,
    GeometryChartSeamCrossingAssumed,
    GeometryTolerantEdgeCurveUnread,
    GeometryPointRecordAmbiguous,
    GeometryCurveMarkerConflict,
    GeometryPcurveAmbiguous,
    GeometrySurfaceSolverWorkCapped,
    GeometrySplineLanesUnpaired,
    GeometryFamilyNotTransferred,
    GeometryCarrierNotTransferred,
    GeometryCarrierAssumed,
    GeometryPcurveNotTransferred,
    GeometryCompletionBudgetExhausted,
    KernelSchemaBaseUnestablished,
    TopologyEdgeIntervalReanchored,
    TopologyEdgeIntervalOffChart,
    TopologyEdgeIntervalDropped,
    TopologyRingEdgeStartConflict,
    TopologyPcurveIntervalDropped,
    /// A neutral carrier uses an approximate intersection or fitted cache
    /// coarser than the linear resolution (`sldprt.md` §7).
    GeometryCarrierApproximated,
    GeometryIntersectionTerminatorAbsent,
    MetadataAttributeUnresolved,
    HeaderControlsOmitted,
    AppearanceFaceColorUnresolved,
    AppearanceAssignmentUnresolved,
    NativeAppearanceScopeUnresolved,
    AppearanceFaceTargetAssumed,
    TessellationFaceOwnershipUnresolved,
    TessellationOwnerWorkCapped,
    TessellationReusedTagAmbiguous,
    TessellationDisplayWithoutGeometry,
    TopologyBodyHierarchyDerived,
    TopologyLoopChainCut,
    TopologyOwnershipWithheld,
    TopologyFacesNotEmitted,
    TopologyFaceSenseInvalid,
    TopologyShellRoleUnstated,
    TopologyShellEdgeUnpaired,
    TopologyFinRecordAmbiguous,
    TopologyFinPartnerUnresolved,
    TopologyFinLinkUnpairedAssumed,
    TopologyLoopRecordAmbiguous,
    TopologyVertexRecordUnresolved,
    TopologyNotTransferred,
    TopologyFinPcurveIncidenceAssumed,
    TopologyPcurveCarrierOffSurface,
    GeometryParasolidNotTransferred,
    GeometryMeshBodyNotTransferred,
    GeometryImportedBodiesNotTransferred,
    /// Stored face-bearing BODY identities have no transferred body.
    GeometryBodiesNotTransferred,
    /// A body's stored `res_linear` states no linear precision
    /// (`parasolid.md` §4).
    BodyResolutionInvalid,
    /// A body whose BODY node does not read states no `res_linear`, and the
    /// part tolerance does not count it (`parasolid.md` §4).
    BodyResolutionUnread,
    TopologyGraphNotTransferred,
    MaterialMetadataNotTransferred,
    ContainerNoParasolidStream,
    /// The legacy Parasolid zlib probe stopped at its work limit in a section.
    ContainerParasolidProbeCapped,
    ContainerNoncanonical,
    /// The u32 count before the implode member of a configuration body
    /// stream differs from the length the member explodes to (spec §1).
    ContainerBodyCountMismatch,
    /// A UTF-16LE XML section had an odd trailing byte or unpaired surrogate;
    /// damaged units were replaced with U+FFFD and any trailing byte ignored.
    ContainerXmlUtf16Damaged,
    SourcePreservedImageUnavailable,
    SourceDialectUnverified,
    KernelDialectUnverified,
    KernelSchemaFieldsAssumed,
    DialectLayerCollision,
    WriterShellWireTopologyOmitted,
    WriterCoedgePcurveUsesOmitted,
    WriterSphereSeamCurvesOmitted,
    WriterAppearanceBindingsOmitted,
    WriterAttributesOmitted,
    WriterUnboundAppearancesOmitted,
    WriterMaterialsOmitted,
    WriterTessellationMetadataOmitted,
    WriterPmiMeshOmitted,
    WriterNativeEnvelopeAuxiliaryOmitted,
    WriterUnitsMemberGenerated,
    /// Export writes as zero bytes the native skeleton's byte runs whose fields `sldprt.md`
    /// does not lay out.
    WriterNativeSkeletonUnlaidRuns,
    WriterNativeSkeletonOmitted,
    WriterNativeStreamsOmitted,
    WriterNativeBodyIdentityOmitted,
    WriterProducerAttributesOmitted,
    WriterNativeSketchOriginRelationAdded,
    WriterConfigurationIdentityAssigned,
    WriterBodiesOmitted,
    WriterFacesOmitted,
    WriterEdgeCurvesOmitted,
    WriterEdgeCurvesFitted,
    WriterFaceNamesOmitted,
    WriterBodyNamesOmitted,
    WriterAppearanceFieldsOmitted,
    WriterSubdOmitted,
    WriterActiveConfigurationAssumed,
    WriterFeaturesOmitted,
    WriterDesignRecordsOmitted,
    WriterSketchConstraintsOmitted,
    WriterEdgeRangesOmitted,
    WriterPmiOmitted,
    WriterCacheTolerancesOmitted,
    WriterFaceLoopsUnchained,
    WriterFeatureFieldsOmitted,
    WriterKeywordsCharactersReplaced,
    WriterKeywordsTextTrimmed,
    WriterHistoryNameNotWritten,
    WriterHistoryRegenerationRefused,
    WriterExtrudeReversalConfigurationCleared,
    SourcePropertyKeyBlank,
    SourcePropertyKeyDuplicate,
    AssemblyStructureNotTransferred,
    AssemblyMatesNotTransferred,
    AssemblyMateUnread,
    AssemblyMateFlipAssumed,
    AssemblyJointFacesUnresolved,
    AssemblyMateConnectorUnresolved,
    AssemblyMateReadingAssumed,
    AssemblyMateLimitsUnread,
    AssemblyMateValueUnread,
    AssemblyComponentsExternal,
    AssemblyVirtualComponentsNotTransferred,
    AssemblyPlacementUnresolved,
    AssemblyComponentStateUnread,
    AssemblyComponentDocumentUnread,
    AssemblyComponentBomUnread,
    AssemblyConfigurationsNotTransferred,
    AssemblyFlexiblePlacementsNotTransferred,
    /// The assembly gives a flexible part a shape of its own, which is not
    /// transferred; the occurrence keeps the shape of the part document.
    AssemblyFlexiblePartShapeNotTransferred,
    /// The assembly hides or shows a component inside a sub-assembly, and the
    /// record of that choice is not resolved.
    AssemblyNestedVisibilityNotTransferred,
    AssemblyEmbeddedDocumentsNotTransferred,
    AssemblyMirrorNotTyped,
    AssemblyDocumentLinkNative,
    AssemblyDocumentLinkUnread,
    DesignFeatureUnresolved,
    DesignNativeValueOmitted,
    DesignFlatPatternFixedUnread,
    DesignSheetAllowanceUnread,
    DesignSheetTemplateFieldsUnread,
    DesignSheetWallUnread,
    /// A sheet-metal base flange is typed from its side word alone: its first
    /// tail flag word is unread (EV-23).
    DesignSheetWallFirstFlagUnread,
    /// A base flange without a template before it is taken as a wall of the existing sheet.
    DesignSheetWallAttachmentAssumed,
    /// A base flange picks its whole sketch, which is not compared to the stored profile loops.
    DesignSheetWallProfileUnchecked,
    DesignSheetFlangeUnread,
    DesignSheetFlangeReliefUnread,
    /// A flange over a part of its edge states the two setbacks of its bend
    /// faces from the ends of the edge in the final body. The stored extent
    /// option, a width from a corner or two offsets, is not read.
    DesignSheetFlangeExtentAssumed,
    /// The extent of a flange along the edges that its records name is not read.
    DesignSheetFlangeExtentUnread,
    /// A flange whose outer sharp lies at its edge has an angle other than 90°, for which no bend
    /// position states that rule.
    DesignSheetFlangePositionUnstated,
    /// A record without a class between the wall and the flange is read as one
    /// that does not change the sheet.
    DesignSheetFlangeSheetAssumed,
    DesignSheetThicknessNameConflict,
    DesignSheetConvertUnread,
    /// A Corner Relief stays native, or holds operands the decoder does not
    /// read.
    DesignSheetCornerReliefUnread,
    /// A Hem stays native, or holds operands the decoder does not read.
    DesignSheetHemUnread,
    DesignSheetKindNative,
    DesignSheetBreakCornerUnproven,
    DesignFlatPatternFolderSplit,
    DesignDatumUnresolved,
    /// A feature folder holds no timeline member, or its members do not
    /// remain in one run in regeneration order. CADIR states a folder over a
    /// run of members only (open item DI-134).
    DesignFolderDropped,
    DesignStateNameNative,
    DesignParameterDisplayRounded,
    DesignParameterValueUnread,
    /// Model parameters whose owner is a feature-tree node outside the
    /// timeline (the annotations node, a detail folder), which no design
    /// feature restates, state no design parameter. The record's own fields
    /// state no parameter and carry no note (open item DI-133).
    DesignParameterOwnerOutsideTimeline,
    DesignConfigurationActiveUnread,
    DesignConfigurationStateUnplaced,
    DesignConfigurationBodyUnplaced,
    /// The suppression of a feature in a configuration is not read: the
    /// configuration has no lane, the lane holds no feature object of the
    /// feature, the object's block holds an input written in place whose
    /// flag the archive walk does not read, or the flag is other than
    /// `0` or `1` (DI-110). The feature keeps the base
    /// suppression there: the active configuration's lane flag, else the
    /// feature tree's (spec §5.11).
    DesignConfigurationSuppressionUnread,
    DesignSuppressionLaneDisagreement,
    DesignConfigurationDefinitionUnstated,
    /// A body's last modifying feature (`LAST_BODY_MODIFYING_FEATURE_ID`),
    /// which no name of the body's faces states, is not stated: CADIR types
    /// no last modifying feature of a body (open item DI-135).
    DesignBodyModifierUnstated,
    DesignConfigurationParameterUnread,
    DesignFeatureOutsideTimeline,
    /// Reference-dimension parameters of the model that no sketch dimension
    /// of the design binds state no design parameter: a `Driven` parameter
    /// is bound by its dimension (§5.12).
    DesignParameterReferenceUnbound,
    DesignParameterReferenceAsText,
    DesignExtrudeDepthAssumed,
    DesignExtrudeOperationAssumed,
    DesignThinCutOperationAssumed,
    DesignExtrudeStartAssumed,
    DesignParameterClassAssumed,
    DesignParameterClassUnread,
    DesignHopClassJoinContradicted,
    DesignParameterClassesDisagree,
    DesignEquationUnread,
    DesignEquationSource,
    DesignSketchConstructionAssumed,
    DesignExtrudeProfileDiffers,
    DesignExtrudeDraftSenseUnread,
    /// Extrude face offsets whose sense is not established (open item DI-130).
    DesignExtrudeOffsetSenseUnread,
    DesignBodySelectionAssumed,
    /// Unread targets taken to be the one solid before the feature.
    DesignBodyTargetAssumed,
    DesignHoleBodyIdentifiersNative,
    DesignSweepLawAssumed,
    DesignHoleBodyChainAssumed,
    /// Wraps whose kind byte is `0`, taken to raise the sketch: the application
    /// has three kinds, and the other two have their own bytes.
    DesignWrapKindAssumed,
    DesignBodyRetentionAssumed,
    DesignExtrudeSecondDepthAssumed,
    DesignExtrudeReversalTravelDiffers,
    DesignExtrudeDirectionSideAssumed,
    DesignExtrudeStartOffsetNormal,
    DesignExtrudeTerminationUnread,
    DesignOperandUnread,
    DesignPatternSeedsUnread,
    DesignPatternAxisUnread,
    DesignPatternCountUnread,
    DesignPatternAngleUnread,
    DesignPatternSpacingNative,
    /// A fill pattern keeps its layout and the seed that it makes as native options.
    DesignPatternLayoutNative,
    /// A deform or a freeform states its faces, and its new shape stays native.
    DesignDeformationNative,
    /// A structural member keeps its profile placement, segment words and trims as native options.
    DesignMemberLayoutNative,
    /// A weld bead keeps its face sets, sizes and side words as native options.
    DesignWeldBeadNative,
    /// A mold feature keeps the operands that CADIR has no form for as native options.
    DesignMoldOperandNative,
    /// A gusset keeps the dimensions of its shape as native options.
    DesignGussetShapeNative,

    DesignExtrudeProfileUnresolved,
    DesignOperandNative,
    DesignInContextCopyUnread,
    DesignParameterOwnerAssumed,
    /// The mates of a body move do not tell which entity is on a moved body.
    DesignBodyMateSideAssumed,
    /// A dimension takes a parameter of its name that no feature object holds.
    DesignLooseParameterAssumed,
    /// A trim plane of a flex lies outside the bodies.
    DesignFlexTrimNative,
    DesignInContextConfigurationAssumed,
    DesignSplitPiecesAssumed,
    /// The own dimension of a projected split line is kept as a native option.
    DesignSplitLineLengthRetained,
    /// The angles of a body move do not make its stored transform.
    DesignBodyMoveAnglesDiffer,
    /// The closing words and the boxes of a surface feature are read by their agreement with the
    /// features that follow.
    DesignSurfaceWordsAssumed,
    /// The flags of a rib are read by the walls of ribs in a stored solid.
    DesignRibWordsAssumed,
    /// The side of a surface offset rests on the reversal flag of its object.
    DesignOffsetSideAssumed,
    /// A shell with zero closing bytes is taken to have its walls inside the body.
    DesignShellSideAssumed,
    DesignFilletRadiusFromRemaining,
    /// Hole starts that no stored result confirms as the start face: the datum
    /// plane that the placement sketch names, and a face reference of that
    /// sketch that the decoder cannot measure against the placement. A face
    /// that the decoder measures against the placement, and the face that the
    /// single surface selection of the sketch names, state no loss
    /// (`sldprt.md` §2).
    DesignHoleStartAssumed,
    DesignHoleStartLeastFace,
    DesignHoleStartCurrentFace,
    DesignHoleStartStateFace,
    DesignHoleStartPlaneFace,
    DesignHoleStartPointFace,
    DesignHolePositionsWitnessed,
    DesignHolePointTypeAssumed,
    DesignPatternSeedsFromCopies,
    DesignPatternSeedsPartlyNamed,
    DesignPatternSeedsFromCopyFaces,
    DesignPatternAxisContradicted,
    DesignPatternAxisFromCopies,
    DesignPlanarBoundaryDefiningPaths,
    /// The members of a composite curve come from the first of two different lists.
    DesignCompositeCurveListAssumed,
    DesignExtensionMethodAssumed,
    /// Fillets of two distances whose sides the decoder takes from the order of
    /// the distances.
    DesignFilletDistanceSideAssumed,
    /// Split lines whose projection the decoder takes to run both ways or one way
    /// along the normal of the sketch, by one byte.
    DesignSplitLineDirectionAssumed,
    /// A draft states its parting edges, and the word that can state the drafted side is native.
    DesignDraftSideNative,
    /// Drafts whose pull the decoder takes to run along the normal of the plane
    /// or the face that gives it.
    DesignDraftPullSenseAssumed,
    /// The start of a helix without a curve in the solid is taken from the x axis of its sketch.
    DesignHelixFrameAssumed,
    /// The side and the merge of a thicken are read by the plates of a stored solid.
    DesignThickenWordsAssumed,
    /// Domes that set none of their closing option bytes, which the decoder
    /// takes as a convex cap of the default form.
    DesignDomeFormAssumed,
    DesignScaleCenterAssumed,
    /// A sketch-driven pattern keeps two words of its object as native options.
    DesignSketchPatternWordNative,
    DesignSketchPatternCenterAssumed,
    DesignExtrudeSketchEmpty,
    DesignExtrudeProfileUnchecked,
    /// Sketch circles built from a dimension record that the design leaves
    /// out or states construction. A circle that exactly one stored circle or
    /// arc of its sketch states, which every relation naming the circle names
    /// instead, charges nothing (open item DI-83).
    DesignSketchDimensionCircle,
    DesignSketchLocusUnplaced,
    DesignSketchLocusAmbiguous,
    DesignSketchRelationSinglePoint,
    /// A relation-table row of row flag `1`, which the design leaves out.
    DesignSketchRelationNotApplied,
    /// A relation to an entity outside its sketch that the design does not name.
    DesignSketchReferenceUnnamed,
    /// A point or a tangent that a relation holds on an ellipse, past the ends of the arc.
    DesignSketchRelationPastArcAssumed,
    /// A dimension of a sketch object that no relation of the design states.
    DesignSketchDimensionUnstated,
    DesignSketchHelperLeftOut,
    DesignSketchHelperPointStated,
    DesignSketchHelperCurveStated,
    DesignSketchBuiltLineFolded,
    /// Sketch relations with no typed relation of their operands and value:
    /// the design states their native form, which keeps the type code or the
    /// dimension class, the flag, each operand's class tag, slot and record,
    /// and the stored value, and loses the typed relation. Open item EV-256
    /// states what settles the type table, and open item EV-258 what makes an
    /// operand resolve to no entity of its sketch.
    DesignSketchRelationNative,
    DesignSketchEntityNative,
    DesignSketchBlockInstanceNative,
    DesignSketchTextOutlineDropped,
    DesignSketchTextUnplaced,
    DesignSketchTextOffPlane,
    DesignSketchTextStyleUnread,
    DesignSketchDimensionUnbound,
    DesignRevolveAxisLineInferred,
    DesignRevolveAxisLineIndexDisagrees,
    /// Typed revolves whose axis is neither a reference record's nor the
    /// chord of the sketch's selected construction line: the decoder derived
    /// it from the sketch's origin, its profile's points or the solid's
    /// surfaces, and the axis states the line of the profile sketch that lies
    /// on it (open item DI-136).
    DesignRevolveAxisDerived,
    /// Revolves whose objects refer to different sketch lines, of which the
    /// first is read as the axis (open item DI-86).
    DesignRevolveAxisFirstLineAssumed,
    DesignRevolveProfileDiffers,
    DesignProfileContourUnmatched,
    DesignProfileContourPassedOver,
    DesignRevolveProfileUnchecked,
    DesignRevolveSenseAssumed,
    DesignRevolveSecondAngleAssumed,
    DesignDatumPlaneAxisConstructed,
    /// Typed reference planes with an angular `D1` whose x axis is the
    /// u-axis of their angular frame; offset planes on them can store
    /// another u-axis for it (open item DI-82).
    DesignDatumPlaneAxisAngled,
    DesignDatumSupportAssumed,
    DesignBlendEdgeGeometryUnavailable,
    /// 2D drawing views, projections, geometry, dimensions, annotations, and
    /// tables in a `.slddrw` document are not transferred.
    DrawingViewsNotTransferred,
    /// Part or assembly documents referenced by a `.slddrw` drawing are
    /// external and not decoded.
    DrawingModelsExternal,
    /// A `.slddrw` drawing sheet states no readable width and height.
    DrawingSheetSizeUnread,
    /// A sheet preview image section holds no PNG.
    DrawingSheetImageUnreadable,
}
}

impl SldprtLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::CamMemberUnsupported => "cam.member-unsupported",
            Self::CamClassAnchorAssumed => "cam.class-anchor-assumed",
            Self::CamStockValueUnsupported => "cam.stock-value-unsupported",
            Self::CamStockRecordUnread => "cam.stock-record-unread",
            Self::CamSetupFrameNative => "cam.setup-frame-native",
            Self::CamPostNative => "cam.post-native",
            Self::CamToolpathsNative => "cam.toolpaths-native",
            Self::CamOperationsNative => "cam.operations-native",
            Self::CamToolsNative => "cam.tools-native",
            Self::CamCribNative => "cam.crib-native",
            Self::CamStockSideOrderAssumed => "cam.stock-side-order-assumed",
            Self::CamMachineSelectionAssumed => "cam.machine-selection-assumed",
            Self::ConfigActiveIdentityUnresolved => "config.active-identity-unresolved",
            Self::ConfigActivePartitionMismatch => "config.active-partition-mismatch",
            Self::ConfigActivePartitionUnread => "config.active-partition-unread",
            Self::ConfigInferredWithoutNative => "config.inferred-without-native",
            Self::ConfigLaneIdentityUnresolved => "config.lane-identity-unresolved",
            Self::ConfigAmbiguousPartition => "config.ambiguous-partition",
            Self::ConfigAmbiguousNaming => "config.ambiguous-naming",
            Self::ConfigIncoherentBodyRefs => "config.incoherent-body-refs",
            Self::ConfigProjectionWorkCapped => "config.projection-work-capped",
            Self::ConfigStateUnstated => "config.state-unstated",
            Self::ConfigStateNotStored => "config.state-not-stored",
            Self::ConfigStatePresentationUnstated => "config.state-presentation-unstated",
            Self::ConfigStateImportedBodiesNotTransferred => {
                "config.state-imported-bodies-not-transferred"
            }
            Self::ParameterUnevaluated => "parameter.unevaluated",
            Self::ParameterAmbiguousIdentity => "parameter.ambiguous-identity",
            Self::PmiDimensionUnbound => "pmi.dimension-unbound",
            Self::PmiSemanticParseCapped => "pmi.semantic-parse-capped",
            Self::PmiSwiftAnnotationUnsupported => "pmi.swift-annotation-unsupported",
            Self::PmiSwiftFeatureWalkCapped => "pmi.swift-feature-walk-capped",
            Self::PmiSwiftImplicitNominalUnresolved => "pmi.swift-implicit-nominal-unresolved",
            Self::PmiSwiftToleranceMagnitudeUnread => "pmi.swift-tolerance-magnitude-unread",
            Self::PmiSwiftDatumSystemUnresolved => "pmi.swift-datum-system-unresolved",
            Self::PmiSwiftReversedDeviationsAssumed => "pmi.swift-reversed-deviations-assumed",
            Self::PmiSwiftPositionTargetUnresolved => "pmi.swift-position-target-unresolved",
            Self::PmiSwiftSphericalDiameterTargetCountTextEqualRadiusAssumed => {
                "pmi.swift-spherical-diameter-count-text-equal-radius-assumed"
            }
            Self::PmiSwiftSphericalDiameterTargetUnresolved => {
                "pmi.swift-spherical-diameter-target-unresolved"
            }
            Self::PmiSwiftPresentationUnresolved => "pmi.swift-presentation-unresolved",
            Self::PmiSwiftInternalFlatnessSymbolAssumed => {
                "pmi.swift-internal-flatness-symbol-assumed"
            }
            Self::PmiSwiftPresentationUnframed => "pmi.swift-presentation-unframed",
            Self::PmiSwiftFaceDocumentLayoutAssumed => "pmi.swift-face-document-layout-assumed",
            Self::PmiSwiftFaceDocumentTailAssumed => "pmi.swift-face-document-tail-assumed",
            Self::HistoryConstructionOrderAssumed => "history.construction-order-assumed",
            Self::HistoryIncompleteReferences => "history.incomplete-references",
            Self::HistorySourceIdTagScoped => "history.source-id-tag-scoped",
            Self::HistoryRollbackUnread => "history.rollback-unread",
            Self::HistoryStatesUnread => "history.states-unread",
            Self::HistoryRollbackMarkClassInferred => "history.rollback-mark-class-inferred",
            Self::HistoryApplicationNotTransferred => "history.application-not-transferred",
            Self::HistoryApplicationNestingCut => "history.application-nesting-cut",
            Self::HistoryXmlNormalised => "history.xml-normalised",
            Self::HistorySummaryIgnored => "history.summary-ignored",
            Self::SketchProfileRejected => "sketch.profile-rejected",
            Self::SketchProfileCrossingKept => "sketch.profile-crossing-kept",
            Self::SketchBitmapOwnershipAssumed => "sketch.bitmap-ownership-assumed",
            Self::SketchSplineRecordUnread => "sketch.spline-record-unread",
            Self::SketchSplineListClassAssumed => "sketch.spline-list-class-assumed",
            Self::SketchSplineValueAssumed => "sketch.spline-value-assumed",
            Self::SketchCurveRecordUnread => "sketch.curve-record-unread",
            Self::SketchRecordsUnread => "sketch.records-unread",
            Self::SketchRecordHeadUnread => "sketch.record-head-unread",
            Self::SketchHandleUnresolved => "sketch.handle-unresolved",
            Self::SketchPlacementUnread => "sketch.placement-unread",
            Self::SketchLineDegenerate => "sketch.line-degenerate",
            Self::SketchEdgeCurveUnplaced => "sketch.edge-curve-unplaced",
            Self::SketchArcRecordConflict => "sketch.arc-record-conflict",
            Self::SketchMarkerRecordUnread => "sketch.marker-record-unread",
            Self::SketchSecondReading => "sketch.second-reading",
            Self::SketchMarkerReadingUnbound => "sketch.marker-reading-unbound",
            Self::SketchMarkerReadingDropped => "sketch.marker-reading-dropped",
            Self::SketchMarkerReadingUntested => "sketch.marker-reading-untested",
            Self::SketchTextDropped => "sketch.text-dropped",
            Self::SketchPointCoordinatesSubnormal => "sketch.point-coordinates-subnormal",
            Self::SketchRelationPointPlaceUnsettled => "sketch.relation-point-place-unsettled",
            Self::SketchRelationLineUnplaced => "sketch.relation-line-unplaced",
            Self::SketchPlaneBindingAssumed => "sketch.plane-binding-assumed",
            Self::SketchReuseContoursAssumed => "sketch.reuse-contours-assumed",
            Self::SketchPointRecordIndexBasisAssumed => "sketch.point-record-index-basis-assumed",
            Self::SketchPointSolverWorkCapped => "sketch.point-solver-work-capped",
            Self::SketchArcRecordOffChord => "sketch.arc-record-off-chord",
            Self::SketchRelationUnprojected => "sketch.relation-unprojected",
            Self::SketchRelationMultiplyProjected => "sketch.relation-multiply-projected",
            Self::SketchDimensionClassUnknown => "sketch.dimension-class-unknown",
            Self::SketchDimensionRepeated => "sketch.dimension-repeated",
            Self::SketchSpatialLaneDisagreement => "sketch.spatial-lane-disagreement",
            Self::FeatureSplitSurfacePrefixAssumed => "feature.split-surface-prefix-assumed",
            Self::FeatureSplitSurfacePrefixConflict => "feature.split-surface-prefix-conflict",
            Self::FeatureSplitOperandsUnread => "feature.split-operands-unread",
            Self::FeatureWrapScalarRetained => "feature.wrap-scalar-retained",
            Self::FeatureWrapInputsUnread => "feature.wrap-inputs-unread",
            Self::FeatureNativeKindRetained => "feature.native-kind-retained",
            Self::FeatureImportedHeadLayoutAssumed => "feature.imported-head-layout-assumed",
            Self::FeatureImportedTailUnread => "feature.imported-tail-unread",
            Self::FeatureImportedOptionsUnread => "feature.imported-options-unread",
            Self::FeatureImportedSurfaceAssumed => "feature.imported-surface-assumed",
            Self::FeatureMirroredPartLinkUnread => "feature.mirrored-part-link-unread",
            Self::FeatureSavedBodyLinkUnread => "feature.saved-body-link-unread",
            Self::FeatureInsertedPartLinkUnread => "feature.inserted-part-link-unread",
            Self::FeatureImportedHeadLaneDisagreement => "feature.imported-head-lane-disagreement",
            Self::FeatureAttributeNativeRetained => "feature.attribute-native-retained",
            Self::FeatureSketchPictureNativeRetained => "feature.sketch-picture-native-retained",
            Self::FeatureAnnotationsNativeRetained => "feature.annotations-native-retained",
            Self::FeatureWeldmentNativeRetained => "feature.weldment-native-retained",
            Self::FeatureCoincidentNativeRetained => "feature.coincident-native-retained",
            Self::FeatureImportedSurfaceNativeRetained => {
                "feature.imported-surface-native-retained"
            }
            Self::FeatureNetBlendInputsUnresolved => "feature.net-blend-inputs-unresolved",
            Self::FeatureSceneRoleAssumed => "feature.scene-role-assumed",
            Self::FeatureClassAssumed => "feature.class-assumed",
            Self::FeatureClasslessRoleUnresolved => "feature.classless-role-unresolved",
            Self::SplitBodyOperandsUnread => "feature.split-body-operands-unread",
            Self::SplitBodyHeadUnread => "feature.split-body-head-unread",
            Self::SplitBodyHeadInferred => "feature.split-body-head-inferred",
            Self::SplitBodyDocumentsInferred => "feature.split-body-documents-inferred",
            Self::SplitBodySourceValueKept => "feature.split-body-source-value-kept",
            Self::FeatureThinRevolveRetained => "feature.thin-revolve-retained",
            Self::FeatureThinCornerRadiusRetained => "feature.thin-corner-radius-retained",
            Self::FeatureInputObjectUnbound => "feature.input-object-unbound",
            Self::FeatureInputSolidBodyRetained => "feature.input-solid-body-retained",
            Self::FeatureInputSupportFaceRetained => "feature.input-support-face-retained",
            Self::FeatureBoundingBoxBodyListNative => "feature.bounding-box-body-list-native",
            Self::FeatureBendTableNative => "feature.bend-table-native",
            Self::FeatureHelixRangeTableNative => "feature.helix-range-table-native",
            Self::FeatureArchiveLayoutAssumed => "feature.archive-layout-assumed",
            Self::FeatureScaleBodiesUnread => "feature.scale-bodies-unread",
            Self::FeatureScaleBodiesAssumed => "feature.scale-bodies-assumed",
            Self::FeatureScaleNameDuplicate => "feature.scale-name-duplicate",
            Self::FeatureScaleTagAssumed => "feature.scale-tag-assumed",
            Self::FeatureScaleIntervalAmbiguous => "feature.scale-interval-ambiguous",
            Self::FeatureScaleConfigUnread => "feature.scale-config-unread",
            Self::FeatureDetailCabinetTailUnresolved => "feature.detail-cabinet-tail-unresolved",
            Self::FeatureInputArchiveWalkStopped => "feature.input-archive-walk-stopped",
            Self::FeatureInputParameterWithoutScalar => "feature.input-parameter-without-scalar",
            Self::FeatureInputClassMapUnreconciled => "feature.input-class-map-unreconciled",
            Self::FeatureInputMapCountUnstated => "feature.input-map-count-unstated",
            Self::FeatureInputArchiveVersionUnstated => "feature.input-archive-version-unstated",
            Self::FeatureSurfaceClassCellAssumed => "feature.surface-class-cell-assumed",
            Self::FeatureBlendEdgeGeneratorUnstated => "feature.blend-edge-generator-unstated",
            Self::FeatureSweepPathRetained => "feature.sweep-path-retained",
            Self::FeatureSweepPathContactAssumed => "feature.sweep-path-contact-assumed",
            Self::FeatureSweepOptionsRetained => "feature.sweep-options-retained",
            Self::FeatureSweepPathRosterAssumed => "feature.sweep-path-roster-assumed",
            Self::FeatureSweepPathHeaderAssumed => "feature.sweep-path-header-assumed",
            Self::FeatureSweepPathOrientationAssumed => "feature.sweep-path-orientation-assumed",
            Self::FeatureSweepPathPieceAssumed => "feature.sweep-path-piece-assumed",
            Self::FeatureSweepPathPointBasisAssumed => "feature.sweep-path-point-basis-assumed",
            Self::FeatureSweepMergeAssumed => "feature.sweep-merge-assumed",
            Self::FeatureSweepSectionSourceAssumed => "feature.sweep-section-source-assumed",
            Self::FeatureSweepSectionDeclarationPreferred => {
                "feature.sweep-section-declaration-preferred"
            }
            Self::FeatureDraftAddressedRolesAssumed => "feature.draft-addressed-roles-assumed",
            Self::FeatureLoftSectionsUnresolved => "feature.loft-sections-unresolved",
            Self::FeatureLoftSectionOrderAssumed => "feature.loft-section-order-assumed",
            Self::FeatureComponentSourceFormAssumed => "feature.component-source-form-assumed",
            Self::FeatureChamferDistanceOrderAssumed => "feature.chamfer-distance-order-assumed",
            Self::FeatureChamferReferenceAssumed => "feature.chamfer-reference-assumed",
            Self::FeatureChamferRecordEdgesAssumed => "feature.chamfer-record-edges-assumed",
            Self::FeatureChamferStoppedOperandsKept => "feature.chamfer-stopped-operands-kept",
            Self::FeatureChamferSurfaceIdentityAssumed => {
                "feature.chamfer-surface-identity-assumed"
            }
            Self::FeatureLoftGuidesUnresolved => "feature.loft-guides-unresolved",
            Self::FeatureLoftGuideProfileAssumed => "feature.loft-guide-profile-assumed",
            Self::FeatureExtrudeReversalContradicted => "feature.extrude-reversal-contradicted",
            Self::FeatureExtrudeReversalAssumed => "feature.extrude-reversal-assumed",
            Self::FeatureExtrudeCutAssumed => "feature.extrude-cut-assumed",
            Self::FeatureOffsetPlaneSideAssumed => "feature.offset-plane-side-assumed",
            Self::FeatureStreamReadingAssumed => "feature.stream-reading-assumed",
            Self::FeaturePlaneDataMatrixFormAssumed => "feature.plane-data-matrix-form-assumed",
            Self::FeatureOffsetPlaneFrameConflict => "feature.offset-plane-frame-conflict",
            Self::FeatureOffsetPlaneDistanceDisplayed => "feature.offset-plane-distance-displayed",
            Self::FeatureRevolveAxisOffProfilePlane => "feature.revolve-axis-off-profile-plane",
            Self::FeatureRevolveAxisRecordPrefixUnread => {
                "feature.revolve-axis-record-prefix-unread"
            }
            Self::FeatureEdgeTerminalUnresolved => "feature.edge-terminal-unresolved",
            Self::FeatureSelectionDropped => "feature.selection-dropped",
            Self::FeatureBodyPathAmbiguous => "feature.body-path-ambiguous",
            Self::GeometryFaceSupportSurfaceUntyped => "geometry.face-support-surface-untyped",
            Self::SurfaceTorusSheetUnresolved => "surface.torus-sheet-unresolved",
            Self::SurfaceTorusSheetAssumed => "surface.torus-sheet-assumed",
            Self::GeometryBlendCacheUnsolved => "geometry.blend-cache-unsolved",
            Self::GeometryEdgeSupportCurveUntyped => "geometry.edge-support-curve-untyped",
            Self::GeometryChartSeamCrossingAssumed => "geometry.chart-seam-crossing-assumed",
            Self::GeometryTolerantEdgeCurveUnread => "geometry.tolerant-edge-curve-unread",
            Self::GeometryPointRecordAmbiguous => "geometry.point-record-ambiguous",
            Self::GeometryCurveMarkerConflict => "geometry.curve-marker-conflict",
            Self::GeometryPcurveAmbiguous => "geometry.pcurve-ambiguous",
            Self::GeometrySurfaceSolverWorkCapped => "geometry.surface-solver-work-capped",
            Self::GeometrySplineLanesUnpaired => "geometry.spline-lanes-unpaired",
            Self::GeometryFamilyNotTransferred => "geometry.family-not-transferred",
            Self::GeometryCarrierNotTransferred => "geometry.carrier-not-transferred",
            Self::GeometryCarrierAssumed => "geometry.carrier-assumed",
            Self::GeometryPcurveNotTransferred => "geometry.pcurve-not-transferred",
            Self::GeometryCompletionBudgetExhausted => "geometry.completion-budget-exhausted",
            Self::KernelSchemaBaseUnestablished => "kernel.schema-base-unestablished",
            Self::TopologyEdgeIntervalReanchored => "topology.edge-interval-reanchored",
            Self::TopologyEdgeIntervalOffChart => "topology.edge-interval-off-chart",
            Self::TopologyEdgeIntervalDropped => "topology.edge-interval-dropped",
            Self::TopologyRingEdgeStartConflict => "topology.ring-edge-start-conflict",
            Self::TopologyPcurveIntervalDropped => "topology.pcurve-interval-dropped",
            Self::GeometryCarrierApproximated => "geometry.carrier-approximated",
            Self::GeometryIntersectionTerminatorAbsent => "geometry.intersection-terminator-absent",
            Self::MetadataAttributeUnresolved => "metadata.attribute-unresolved",
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::AppearanceFaceColorUnresolved => "appearance.face-color-unresolved",
            Self::AppearanceAssignmentUnresolved => "appearance.assignment-unresolved",
            Self::NativeAppearanceScopeUnresolved => "appearance.native-scope-unresolved",
            Self::AppearanceFaceTargetAssumed => "appearance.face-target-assumed",
            Self::TessellationFaceOwnershipUnresolved => "tessellation.face-ownership-unresolved",
            Self::TessellationOwnerWorkCapped => "tessellation.owner-work-capped",
            Self::TessellationReusedTagAmbiguous => "tessellation.reused-tag-ambiguous",
            Self::TessellationDisplayWithoutGeometry => "tessellation.display-without-geometry",
            Self::TopologyBodyHierarchyDerived => "topology.body-hierarchy-derived",
            Self::TopologyOwnershipWithheld => "topology.ownership-withheld",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
            Self::TopologyFaceSenseInvalid => "topology.face-sense-invalid",
            Self::TopologyShellRoleUnstated => "topology.shell-role-unstated",
            Self::TopologyShellEdgeUnpaired => "topology.shell-edge-unpaired",
            Self::TopologyLoopChainCut => "topology.loop-chain-cut",
            Self::TopologyFinRecordAmbiguous => "topology.fin-record-ambiguous",
            Self::TopologyFinPartnerUnresolved => "topology.fin-partner-unresolved",
            Self::TopologyFinLinkUnpairedAssumed => "topology.fin-link-unpaired-assumed",
            Self::TopologyLoopRecordAmbiguous => "topology.loop-record-ambiguous",
            Self::TopologyVertexRecordUnresolved => "topology.vertex-record-unresolved",
            Self::TopologyNotTransferred => "topology.not-transferred",
            Self::TopologyFinPcurveIncidenceAssumed => "topology.fin-pcurve-incidence-assumed",
            Self::TopologyPcurveCarrierOffSurface => "topology.pcurve-carrier-off-surface",
            Self::GeometryParasolidNotTransferred => "geometry.parasolid-not-transferred",
            Self::GeometryMeshBodyNotTransferred => "geometry.mesh-body-not-transferred",
            Self::GeometryImportedBodiesNotTransferred => {
                "geometry.imported-bodies-not-transferred"
            }
            Self::GeometryBodiesNotTransferred => "geometry.bodies-not-transferred",
            Self::BodyResolutionInvalid => "body.resolution-invalid",
            Self::BodyResolutionUnread => "body.resolution-unread",
            Self::TopologyGraphNotTransferred => "topology.graph-not-transferred",
            Self::MaterialMetadataNotTransferred => "material.metadata-not-transferred",
            Self::ContainerNoParasolidStream => "container.no-parasolid-stream",
            Self::ContainerParasolidProbeCapped => "container.parasolid-probe-capped",
            Self::ContainerNoncanonical => "container.noncanonical",
            Self::ContainerBodyCountMismatch => "container.body-count-mismatch",
            Self::ContainerXmlUtf16Damaged => "container.xml-encoding-damaged",
            Self::SourcePreservedImageUnavailable => "source.preserved-image-unavailable",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::KernelDialectUnverified => "source.kernel-dialect-unverified",
            Self::KernelSchemaFieldsAssumed => "source.kernel-schema-fields-assumed",
            Self::DialectLayerCollision => "source.dialect-layer-collision",
            Self::WriterShellWireTopologyOmitted => "writer.shell-wire-topology-omitted",
            Self::WriterCoedgePcurveUsesOmitted => "writer.coedge-pcurve-uses-omitted",
            Self::WriterSphereSeamCurvesOmitted => "writer.sphere-seam-curves-omitted",
            Self::WriterAppearanceBindingsOmitted => "writer.appearance-bindings-omitted",
            Self::WriterAttributesOmitted => "writer.attributes-omitted",
            Self::WriterUnboundAppearancesOmitted => "writer.unbound-appearances-omitted",
            Self::WriterMaterialsOmitted => "writer.materials-omitted",
            Self::WriterTessellationMetadataOmitted => "writer.tessellation-metadata-omitted",
            Self::WriterPmiMeshOmitted => "writer.pmi-mesh-omitted",
            Self::WriterNativeEnvelopeAuxiliaryOmitted => {
                "writer.native-envelope-auxiliary-omitted"
            }
            Self::WriterUnitsMemberGenerated => "writer.units-member-generated",
            Self::WriterNativeSkeletonUnlaidRuns => "writer.native-skeleton-unlaid-runs",
            Self::WriterNativeSkeletonOmitted => "writer.native-skeleton-omitted",
            Self::WriterNativeStreamsOmitted => "writer.native-streams-omitted",
            Self::WriterNativeBodyIdentityOmitted => "writer.native-body-identity-omitted",
            Self::WriterProducerAttributesOmitted => "writer.producer-attributes-omitted",
            Self::WriterNativeSketchOriginRelationAdded => {
                "writer.native-sketch-origin-relation-added"
            }
            Self::WriterConfigurationIdentityAssigned => "writer.configuration-identity-assigned",
            Self::WriterBodiesOmitted => "writer.bodies-omitted",
            Self::WriterFacesOmitted => "writer.faces-omitted",
            Self::WriterEdgeCurvesOmitted => "writer.edge-curves-omitted",
            Self::WriterEdgeCurvesFitted => "writer.edge-curves-fitted",
            Self::WriterFaceNamesOmitted => "writer.face-names-omitted",
            Self::WriterBodyNamesOmitted => "writer.body-names-omitted",
            Self::WriterAppearanceFieldsOmitted => "writer.appearance-fields-omitted",
            Self::WriterSubdOmitted => "writer.subd-omitted",
            Self::WriterActiveConfigurationAssumed => "writer.active-configuration-assumed",
            Self::WriterFeaturesOmitted => "writer.features-omitted",
            Self::WriterDesignRecordsOmitted => "writer.design-records-omitted",
            Self::WriterSketchConstraintsOmitted => "writer.sketch-constraints-omitted",
            Self::WriterEdgeRangesOmitted => "writer.edge-ranges-omitted",
            Self::WriterPmiOmitted => "writer.pmi-omitted",
            Self::WriterCacheTolerancesOmitted => "writer.cache-tolerances-omitted",
            Self::WriterFaceLoopsUnchained => "writer.face-loops-unchained",
            Self::WriterFeatureFieldsOmitted => "writer.feature-fields-omitted",
            Self::WriterKeywordsCharactersReplaced => "writer.keywords-characters-replaced",
            Self::WriterKeywordsTextTrimmed => "writer.keywords-text-trimmed",
            Self::WriterHistoryNameNotWritten => "writer.history-name-not-written",
            Self::WriterHistoryRegenerationRefused => "writer.history-regeneration-refused",
            Self::WriterExtrudeReversalConfigurationCleared => {
                "writer.extrude-reversal-configuration-cleared"
            }
            Self::SourcePropertyKeyBlank => "source.property-key-blank",
            Self::SourcePropertyKeyDuplicate => "source.property-key-duplicate",
            Self::MetadataPartRootUnsupported => "metadata.part-root-unsupported",
            Self::MetadataConfigurationManagerOpaque => "metadata.configuration-manager-opaque",
            Self::MetadataDefaultCarrierUnsupported => "metadata.default-carrier-unsupported",
            Self::MetadataDefaultOwnerAmbiguous => "metadata.default-owner-ambiguous",
            Self::MetadataDefaultAliasAmbiguous => "metadata.default-alias-ambiguous",
            Self::MetadataDefaultValueUnsupported => "metadata.default-value-unsupported",
            Self::MetadataSummaryUnsupported => "metadata.summary-unsupported",
            Self::MetadataMassPropertiesNotCompared => "metadata.mass-properties-not-compared",
            Self::MetadataPreviewUnreadable => "metadata.preview-unreadable",
            Self::MetadataTextReplaced => "metadata.text-replaced",
            Self::MetadataConfigurationPropertyOwnerAmbiguous => {
                "metadata.configuration-property-owner-ambiguous"
            }
            Self::MetadataConfigurationPropertyCarrierUnsupported => {
                "metadata.configuration-property-carrier-unsupported"
            }
            Self::MetadataConfigurationPropertyAliasAmbiguous => {
                "metadata.configuration-property-alias-ambiguous"
            }
            Self::MetadataConfigurationPropertyValueUnsupported => {
                "metadata.configuration-property-value-unsupported"
            }
            Self::AssemblyStructureNotTransferred => "assembly.structure-not-transferred",
            Self::AssemblyMatesNotTransferred => "assembly.mates-not-transferred",
            Self::AssemblyMateUnread => "assembly.mate-unread",
            Self::AssemblyMateFlipAssumed => "assembly.mate-flip-assumed",
            Self::AssemblyJointFacesUnresolved => "assembly.joint-faces-unresolved",
            Self::AssemblyMateConnectorUnresolved => "assembly.mate-connector-unresolved",
            Self::AssemblyMateReadingAssumed => "assembly.mate-reading-assumed",
            Self::AssemblyMateLimitsUnread => "assembly.mate-limits-unread",
            Self::AssemblyMateValueUnread => "assembly.mate-value-unread",
            Self::AssemblyComponentsExternal => "assembly.components-external",
            Self::AssemblyVirtualComponentsNotTransferred => {
                "assembly.virtual-components-not-transferred"
            }
            Self::AssemblyPlacementUnresolved => "assembly.placement-unresolved",
            Self::AssemblyComponentStateUnread => "assembly.component-state-unread",
            Self::AssemblyComponentDocumentUnread => "assembly.component-document-unread",
            Self::AssemblyComponentBomUnread => "assembly.component-bom-unread",
            Self::AssemblyConfigurationsNotTransferred => "assembly.configurations-not-transferred",
            Self::AssemblyFlexiblePlacementsNotTransferred => {
                "assembly.flexible-placements-not-transferred"
            }
            Self::AssemblyFlexiblePartShapeNotTransferred => {
                "assembly.flexible-part-shape-not-transferred"
            }
            Self::AssemblyNestedVisibilityNotTransferred => {
                "assembly.nested-visibility-not-transferred"
            }
            Self::AssemblyEmbeddedDocumentsNotTransferred => {
                "assembly.embedded-documents-not-transferred"
            }
            Self::AssemblyMirrorNotTyped => "assembly.mirror-not-typed",
            Self::AssemblyDocumentLinkNative => "assembly.document-link-native",
            Self::AssemblyDocumentLinkUnread => "assembly.document-link-unread",
            Self::DesignFeatureUnresolved => "design.feature-unresolved",
            Self::DesignFlatPatternFolderSplit => "design.flat-pattern-folder-split",
            Self::DesignFlatPatternFixedUnread => "design.flat-pattern-fixed-unread",
            Self::DesignSheetTemplateFieldsUnread => "design.sheet-template-fields-unread",
            Self::DesignSheetAllowanceUnread => "design.sheet-allowance-unread",
            Self::DesignSheetWallUnread => "design.sheet-wall-unread",
            Self::DesignSheetWallFirstFlagUnread => "design.sheet-wall-first-flag-unread",
            Self::DesignSheetWallAttachmentAssumed => "design.sheet-wall-attachment-assumed",
            Self::DesignSheetWallProfileUnchecked => "design.sheet-wall-profile-unchecked",
            Self::DesignSheetFlangeUnread => "design.sheet-flange-unread",
            Self::DesignSheetFlangeReliefUnread => "design.sheet-flange-relief-unread",
            Self::DesignSheetFlangeExtentAssumed => "design.sheet-flange-extent-assumed",
            Self::DesignSheetFlangeExtentUnread => "design.sheet-flange-extent-unread",
            Self::DesignSheetFlangePositionUnstated => "design.sheet-flange-position-unstated",
            Self::DesignSheetFlangeSheetAssumed => "design.sheet-flange-sheet-assumed",
            Self::DesignSheetThicknessNameConflict => "design.sheet-thickness-name-conflict",
            Self::DesignSheetConvertUnread => "design.sheet-convert-unread",
            Self::DesignSheetCornerReliefUnread => "design.sheet-corner-relief-unread",
            Self::DesignSheetHemUnread => "design.sheet-hem-unread",
            Self::DesignSheetKindNative => "design.sheet-kind-native",
            Self::DesignSheetBreakCornerUnproven => "design.sheet-break-corner-unproven",
            Self::DesignNativeValueOmitted => "design.native-value-omitted",
            Self::DesignDatumUnresolved => "design.datum-unresolved",
            Self::DesignFolderDropped => "design.folder-dropped",
            Self::DesignStateNameNative => "design.state-name-native",
            Self::DesignParameterDisplayRounded => "design.parameter-display-rounded",
            Self::DesignParameterValueUnread => "design.parameter-value-unread",
            Self::DesignParameterOwnerOutsideTimeline => "design.parameter-owner-outside-timeline",
            Self::DesignConfigurationActiveUnread => "design.configuration-active-unread",
            Self::DesignConfigurationStateUnplaced => "design.configuration-state-unplaced",
            Self::DesignConfigurationBodyUnplaced => "design.configuration-body-unplaced",
            Self::DesignConfigurationSuppressionUnread => "design.configuration-suppression-unread",
            Self::DesignSuppressionLaneDisagreement => "design.suppression-lane-disagreement",
            Self::DesignConfigurationParameterUnread => "design.configuration-parameter-unread",
            Self::DesignBodyModifierUnstated => "design.body-modifier-unstated",
            Self::DesignConfigurationDefinitionUnstated => {
                "design.configuration-definition-unstated"
            }
            Self::DesignFeatureOutsideTimeline => "design.feature-outside-timeline",
            Self::DesignParameterReferenceUnbound => "design.parameter-reference-unbound",
            Self::DesignParameterReferenceAsText => "design.parameter-reference-as-text",
            Self::DesignExtrudeDepthAssumed => "design.extrude-depth-assumed",
            Self::DesignExtrudeOperationAssumed => "design.extrude-operation-assumed",
            Self::DesignThinCutOperationAssumed => "design.thin-cut-operation-assumed",
            Self::DesignExtrudeStartAssumed => "design.extrude-start-assumed",
            Self::DesignHopClassJoinContradicted => "design.hop-class-join-contradicted",
            Self::DesignParameterClassAssumed => "design.parameter-class-assumed",
            Self::DesignParameterClassUnread => "design.parameter-class-unread",
            Self::DesignParameterClassesDisagree => "design.parameter-classes-disagree",
            Self::DesignEquationUnread => "design.equation-unread",
            Self::DesignEquationSource => "design.equation-source",
            Self::DesignSketchConstructionAssumed => "design.sketch-construction-assumed",
            Self::DesignExtrudeProfileDiffers => "design.extrude-profile-differs",
            Self::DesignExtrudeDraftSenseUnread => "design.extrude-draft-sense-unread",
            Self::DesignExtrudeOffsetSenseUnread => "design.extrude-offset-sense-unread",
            Self::DesignBodySelectionAssumed => "design.body-selection-assumed",
            Self::DesignBodyTargetAssumed => "design.body-target-assumed",
            Self::DesignHoleBodyIdentifiersNative => "design.hole-body-identifiers-native",
            Self::DesignSweepLawAssumed => "design.sweep-law-assumed",
            Self::DesignHoleBodyChainAssumed => "design.hole-body-chain-assumed",
            Self::DesignWrapKindAssumed => "design.wrap-kind-assumed",
            Self::DesignBodyRetentionAssumed => "design.body-retention-assumed",
            Self::DesignExtrudeSecondDepthAssumed => "design.extrude-second-depth-assumed",
            Self::DesignExtrudeReversalTravelDiffers => "design.extrude-reversal-travel-differs",
            Self::DesignExtrudeDirectionSideAssumed => "design.extrude-direction-side-assumed",
            Self::DesignExtrudeStartOffsetNormal => "design.extrude-start-offset-normal",
            Self::DesignExtrudeTerminationUnread => "design.extrude-termination-unread",
            Self::DesignOperandUnread => "design.operand-unread",
            Self::DesignPatternSeedsUnread => "design.pattern-seeds-unread",
            Self::DesignPatternAxisUnread => "design.pattern-axis-unread",
            Self::DesignPatternCountUnread => "design.pattern-count-unread",
            Self::DesignPatternAngleUnread => "design.pattern-angle-unread",
            Self::DesignPatternSpacingNative => "design.pattern-spacing-native",
            Self::DesignPatternLayoutNative => "design.pattern-layout-native",
            Self::DesignDeformationNative => "design.deformation-native",
            Self::DesignMemberLayoutNative => "design.member-layout-native",
            Self::DesignWeldBeadNative => "design.weld-bead-native",
            Self::DesignMoldOperandNative => "design.mold-operand-native",
            Self::DesignGussetShapeNative => "design.gusset-shape-native",

            Self::DesignExtrudeProfileUnresolved => "design.extrude-profile-unresolved",
            Self::DesignOperandNative => "design.operand-native",
            Self::DesignInContextCopyUnread => "design.in-context-copy-unread",
            Self::DesignParameterOwnerAssumed => "design.parameter-owner-assumed",
            Self::DesignBodyMateSideAssumed => "design.body-mate-side-assumed",
            Self::DesignLooseParameterAssumed => "design.loose-parameter-assumed",
            Self::DesignFlexTrimNative => "design.flex-trim-native",
            Self::DesignInContextConfigurationAssumed => "design.in-context-configuration-assumed",
            Self::DesignSplitPiecesAssumed => "design.split-pieces-assumed",
            Self::DesignSplitLineLengthRetained => "design.split-line-length-retained",
            Self::DesignBodyMoveAnglesDiffer => "design.body-move-angles-differ",
            Self::DesignSurfaceWordsAssumed => "design.surface-words-assumed",
            Self::DesignRibWordsAssumed => "design.rib-words-assumed",
            Self::DesignOffsetSideAssumed => "design.offset-side-assumed",
            Self::DesignShellSideAssumed => "design.shell-side-assumed",
            Self::DesignFilletRadiusFromRemaining => "design.fillet-radius-from-remaining",
            Self::DesignHoleStartAssumed => "design.hole-start-assumed",
            Self::DesignHoleStartLeastFace => "design.hole-start-least-face",
            Self::DesignHoleStartCurrentFace => "design.hole-start-current-face",
            Self::DesignHoleStartStateFace => "design.hole-start-state-face",
            Self::DesignHoleStartPlaneFace => "design.hole-start-plane-face",
            Self::DesignHoleStartPointFace => "design.hole-start-point-face",
            Self::DesignHolePositionsWitnessed => "design.hole-positions-witnessed",
            Self::DesignHolePointTypeAssumed => "design.hole-point-type-assumed",
            Self::DesignPatternSeedsFromCopies => "design.pattern-seeds-from-copies",
            Self::DesignPatternSeedsPartlyNamed => "design.pattern-seeds-partly-named",
            Self::DesignPatternSeedsFromCopyFaces => "design.pattern-seeds-from-copy-faces",
            Self::DesignPatternAxisContradicted => "design.pattern-axis-contradicted",
            Self::DesignPatternAxisFromCopies => "design.pattern-axis-from-copies",
            Self::DesignPlanarBoundaryDefiningPaths => "design.planar-boundary-defining-paths",
            Self::DesignCompositeCurveListAssumed => "design.composite-curve-list-assumed",
            Self::DesignExtensionMethodAssumed => "design.extension-method-assumed",
            Self::DesignFilletDistanceSideAssumed => "design.fillet-distance-side-assumed",
            Self::DesignSplitLineDirectionAssumed => "design.split-line-direction-assumed",
            Self::DesignDraftSideNative => "design.draft-side-native",
            Self::DesignDraftPullSenseAssumed => "design.draft-pull-sense-assumed",
            Self::DesignHelixFrameAssumed => "design.helix-frame-assumed",
            Self::DesignThickenWordsAssumed => "design.thicken-words-assumed",
            Self::DesignDomeFormAssumed => "design.dome-form-assumed",
            Self::DesignScaleCenterAssumed => "design.scale-center-assumed",
            Self::DesignSketchPatternWordNative => "design.sketch-pattern-word-native",
            Self::DesignSketchPatternCenterAssumed => "design.sketch-pattern-center-assumed",
            Self::DesignExtrudeSketchEmpty => "design.extrude-sketch-empty",
            Self::DesignExtrudeProfileUnchecked => "design.extrude-profile-unchecked",
            Self::DesignRevolveAxisLineInferred => "design.revolve-axis-line-inferred",
            Self::DesignRevolveAxisLineIndexDisagrees => "design.revolve-axis-line-index-disagrees",
            Self::DesignRevolveAxisDerived => "design.revolve-axis-derived",
            Self::DesignRevolveAxisFirstLineAssumed => "design.revolve-axis-first-line-assumed",
            Self::DesignRevolveProfileDiffers => "design.revolve-profile-differs",
            Self::DesignProfileContourUnmatched => "design.profile-contour-unmatched",
            Self::DesignProfileContourPassedOver => "design.profile-contour-passed-over",
            Self::DesignRevolveProfileUnchecked => "design.revolve-profile-unchecked",
            Self::DesignRevolveSenseAssumed => "design.revolve-sense-assumed",
            Self::DesignRevolveSecondAngleAssumed => "design.revolve-second-angle-assumed",
            Self::DesignDatumPlaneAxisConstructed => "design.datum-plane-axis-constructed",
            Self::DesignDatumPlaneAxisAngled => "design.datum-plane-axis-angled",
            Self::DesignDatumSupportAssumed => "design.datum-support-assumed",
            Self::DesignBlendEdgeGeometryUnavailable => "design.blend-edge-geometry-unavailable",
            Self::DesignSketchDimensionCircle => "design.sketch-dimension-circle",
            Self::DesignSketchLocusUnplaced => "design.sketch-locus-unplaced",
            Self::DesignSketchLocusAmbiguous => "design.sketch-locus-ambiguous",
            Self::DesignSketchRelationSinglePoint => "design.sketch-relation-single-point",
            Self::DesignSketchRelationNotApplied => "design.sketch-relation-not-applied",
            Self::DesignSketchReferenceUnnamed => "design.sketch-reference-unnamed",
            Self::DesignSketchRelationPastArcAssumed => "design.sketch-relation-past-arc-assumed",
            Self::DesignSketchDimensionUnstated => "design.sketch-dimension-unstated",
            Self::DesignSketchHelperLeftOut => "design.sketch-helper-left-out",
            Self::DesignSketchHelperPointStated => "design.sketch-helper-point-stated",
            Self::DesignSketchHelperCurveStated => "design.sketch-helper-curve-stated",
            Self::DesignSketchBuiltLineFolded => "design.sketch-built-line-folded",
            Self::DesignSketchRelationNative => "design.sketch-relation-native",
            Self::DesignSketchEntityNative => "design.sketch-entity-native",
            Self::DesignSketchBlockInstanceNative => "design.sketch-block-instance-native",
            Self::DesignSketchTextOutlineDropped => "design.sketch-text-outline-dropped",
            Self::DesignSketchTextUnplaced => "design.sketch-text-unplaced",
            Self::DesignSketchTextOffPlane => "design.sketch-text-off-plane",
            Self::DesignSketchTextStyleUnread => "design.sketch-text-style-unread",
            Self::DesignSketchDimensionUnbound => "design.sketch-dimension-unbound",
            Self::DrawingViewsNotTransferred => "drawing.views-not-transferred",
            Self::DrawingModelsExternal => "drawing.models-external",
            Self::DrawingSheetSizeUnread => "drawing.sheet-size-unread",
            Self::DrawingSheetImageUnreadable => "drawing.sheet-image-unreadable",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::CamMemberUnsupported => Severity::Warning,
            Self::CamClassAnchorAssumed => Severity::Warning,
            Self::CamStockValueUnsupported => Severity::Warning,
            Self::CamStockRecordUnread => Severity::Warning,
            Self::CamSetupFrameNative => Severity::Warning,
            Self::CamPostNative => Severity::Warning,
            Self::CamToolpathsNative => Severity::Warning,
            Self::CamOperationsNative => Severity::Warning,
            Self::CamToolsNative => Severity::Warning,
            Self::CamCribNative => Severity::Warning,
            Self::CamStockSideOrderAssumed => Severity::Warning,
            Self::CamMachineSelectionAssumed => Severity::Warning,
            Self::WriterTessellationMetadataOmitted | Self::WriterPmiMeshOmitted => {
                Severity::Warning
            }
            Self::BodyResolutionInvalid | Self::BodyResolutionUnread => Severity::Warning,
            Self::WriterNativeEnvelopeAuxiliaryOmitted => Severity::Warning,
            Self::WriterUnitsMemberGenerated => Severity::Warning,
            Self::WriterNativeSkeletonUnlaidRuns => Severity::Warning,
            Self::WriterNativeSkeletonOmitted => Severity::Warning,
            Self::WriterNativeStreamsOmitted => Severity::Warning,
            Self::WriterNativeBodyIdentityOmitted => Severity::Warning,
            Self::WriterProducerAttributesOmitted => Severity::Warning,
            Self::WriterNativeSketchOriginRelationAdded => Severity::Warning,
            Self::WriterConfigurationIdentityAssigned => Severity::Warning,
            Self::WriterBodiesOmitted => Severity::Warning,
            Self::WriterFacesOmitted => Severity::Warning,
            Self::WriterEdgeCurvesOmitted | Self::WriterEdgeCurvesFitted => Severity::Warning,
            Self::WriterFaceNamesOmitted => Severity::Warning,
            Self::WriterBodyNamesOmitted => Severity::Warning,
            Self::WriterAppearanceFieldsOmitted => Severity::Warning,
            Self::WriterSubdOmitted => Severity::Warning,
            Self::WriterActiveConfigurationAssumed => Severity::Warning,
            Self::WriterFeaturesOmitted => Severity::Warning,
            Self::WriterDesignRecordsOmitted => Severity::Warning,
            Self::WriterSketchConstraintsOmitted => Severity::Warning,
            Self::WriterEdgeRangesOmitted => Severity::Warning,
            Self::WriterPmiOmitted => Severity::Warning,
            Self::WriterCacheTolerancesOmitted => Severity::Warning,
            Self::WriterFaceLoopsUnchained => Severity::Warning,
            Self::WriterFeatureFieldsOmitted => Severity::Warning,
            Self::WriterKeywordsCharactersReplaced => Severity::Warning,
            Self::WriterKeywordsTextTrimmed => Severity::Warning,
            Self::WriterHistoryNameNotWritten => Severity::Warning,
            Self::WriterHistoryRegenerationRefused => Severity::Error,
            Self::WriterExtrudeReversalConfigurationCleared => Severity::Warning,
            Self::WriterUnboundAppearancesOmitted => Severity::Warning,
            Self::WriterMaterialsOmitted => Severity::Warning,
            Self::WriterAttributesOmitted => Severity::Warning,
            Self::WriterAppearanceBindingsOmitted => Severity::Warning,
            Self::WriterSphereSeamCurvesOmitted => Severity::Warning,
            Self::WriterCoedgePcurveUsesOmitted => Severity::Warning,
            Self::WriterShellWireTopologyOmitted => Severity::Warning,
            Self::GeometryParasolidNotTransferred
            | Self::TopologyGraphNotTransferred
            | Self::SourcePreservedImageUnavailable => Severity::Blocking,
            Self::ContainerNoParasolidStream
            | Self::TopologyFacesNotEmitted
            | Self::GeometryMeshBodyNotTransferred
            | Self::GeometryImportedBodiesNotTransferred
            | Self::GeometryBodiesNotTransferred => Severity::Error,
            Self::HistoryConstructionOrderAssumed
            | Self::HistoryApplicationNotTransferred
            | Self::HistoryApplicationNestingCut => Severity::Warning,
            Self::ConfigActiveIdentityUnresolved
            | Self::ConfigActivePartitionMismatch
            | Self::ConfigActivePartitionUnread
            | Self::ConfigInferredWithoutNative
            | Self::ConfigLaneIdentityUnresolved
            | Self::ConfigAmbiguousPartition
            | Self::ConfigAmbiguousNaming
            | Self::ConfigIncoherentBodyRefs
            | Self::ConfigProjectionWorkCapped
            | Self::ConfigStateUnstated
            | Self::ConfigStateNotStored
            | Self::ConfigStatePresentationUnstated
            | Self::ConfigStateImportedBodiesNotTransferred
            | Self::ParameterUnevaluated
            | Self::ParameterAmbiguousIdentity
            | Self::PmiDimensionUnbound
            | Self::PmiSemanticParseCapped
            | Self::PmiSwiftAnnotationUnsupported
            | Self::PmiSwiftFeatureWalkCapped
            | Self::PmiSwiftImplicitNominalUnresolved
            | Self::PmiSwiftToleranceMagnitudeUnread
            | Self::PmiSwiftDatumSystemUnresolved
            | Self::PmiSwiftReversedDeviationsAssumed
            | Self::PmiSwiftPositionTargetUnresolved
            | Self::PmiSwiftSphericalDiameterTargetCountTextEqualRadiusAssumed
            | Self::PmiSwiftSphericalDiameterTargetUnresolved
            | Self::PmiSwiftPresentationUnresolved
            | Self::PmiSwiftInternalFlatnessSymbolAssumed
            | Self::PmiSwiftPresentationUnframed
            | Self::PmiSwiftFaceDocumentLayoutAssumed
            | Self::PmiSwiftFaceDocumentTailAssumed
            | Self::HistoryIncompleteReferences
            | Self::HistorySourceIdTagScoped
            | Self::HistoryRollbackUnread
            | Self::HistoryStatesUnread
            | Self::SketchHandleUnresolved
            | Self::SketchPlacementUnread
            | Self::SketchLineDegenerate
            | Self::SketchEdgeCurveUnplaced
            | Self::SketchArcRecordConflict
            | Self::SketchMarkerRecordUnread
            | Self::SketchMarkerReadingUnbound
            | Self::SketchMarkerReadingDropped
            | Self::SketchMarkerReadingUntested
            | Self::SketchTextDropped
            | Self::SketchPointCoordinatesSubnormal
            | Self::SketchRelationPointPlaceUnsettled
            | Self::SketchRelationLineUnplaced
            | Self::SketchPointSolverWorkCapped
            | Self::SketchArcRecordOffChord
            | Self::SketchPlaneBindingAssumed
            | Self::SketchReuseContoursAssumed
            | Self::SketchPointRecordIndexBasisAssumed
            | Self::SketchProfileRejected
            | Self::SketchProfileCrossingKept
            | Self::SketchBitmapOwnershipAssumed
            | Self::SketchSplineRecordUnread
            | Self::SketchSplineListClassAssumed
            | Self::SketchSplineValueAssumed
            | Self::SketchCurveRecordUnread
            | Self::SketchRecordsUnread
            | Self::SketchRecordHeadUnread
            | Self::SketchRelationUnprojected
            | Self::SketchDimensionClassUnknown
            | Self::SketchRelationMultiplyProjected
            | Self::FeatureSplitSurfacePrefixAssumed
            | Self::FeatureSplitSurfacePrefixConflict
            | Self::FeatureSplitOperandsUnread
            | Self::FeatureWrapScalarRetained
            | Self::FeatureWrapInputsUnread
            | Self::FeatureNativeKindRetained
            | Self::FeatureImportedHeadLayoutAssumed
            | Self::FeatureImportedTailUnread
            | Self::FeatureImportedOptionsUnread
            | Self::FeatureImportedSurfaceAssumed
            | Self::FeatureMirroredPartLinkUnread
            | Self::FeatureSavedBodyLinkUnread
            | Self::FeatureInsertedPartLinkUnread
            | Self::FeatureImportedHeadLaneDisagreement
            | Self::FeatureAttributeNativeRetained
            | Self::FeatureSketchPictureNativeRetained
            | Self::FeatureAnnotationsNativeRetained
            | Self::FeatureWeldmentNativeRetained
            | Self::FeatureCoincidentNativeRetained
            | Self::FeatureImportedSurfaceNativeRetained
            | Self::FeatureNetBlendInputsUnresolved
            | Self::FeatureSceneRoleAssumed
            | Self::FeatureClassAssumed
            | Self::FeatureClasslessRoleUnresolved
            | Self::SplitBodyOperandsUnread
            | Self::SplitBodyHeadUnread
            | Self::SplitBodyHeadInferred
            | Self::SplitBodyDocumentsInferred
            | Self::SplitBodySourceValueKept
            | Self::FeatureThinRevolveRetained
            | Self::FeatureThinCornerRadiusRetained
            | Self::FeatureInputSolidBodyRetained
            | Self::FeatureInputSupportFaceRetained
            | Self::FeatureInputObjectUnbound
            | Self::FeatureBoundingBoxBodyListNative
            | Self::FeatureBendTableNative
            | Self::FeatureHelixRangeTableNative
            | Self::FeatureArchiveLayoutAssumed
            | Self::FeatureScaleBodiesUnread
            | Self::FeatureScaleBodiesAssumed
            | Self::FeatureScaleNameDuplicate
            | Self::FeatureScaleTagAssumed
            | Self::FeatureScaleIntervalAmbiguous
            | Self::FeatureScaleConfigUnread
            | Self::FeatureDetailCabinetTailUnresolved
            | Self::FeatureInputArchiveWalkStopped
            | Self::FeatureInputParameterWithoutScalar
            | Self::FeatureInputClassMapUnreconciled
            | Self::FeatureInputMapCountUnstated
            | Self::FeatureInputArchiveVersionUnstated
            | Self::FeatureSurfaceClassCellAssumed
            | Self::FeatureBlendEdgeGeneratorUnstated
            | Self::FeatureSweepOptionsRetained
            | Self::FeatureSweepPathRetained
            | Self::FeatureSweepPathContactAssumed
            | Self::FeatureSweepPathRosterAssumed
            | Self::FeatureSweepPathHeaderAssumed
            | Self::FeatureSweepPathOrientationAssumed
            | Self::FeatureSweepPathPieceAssumed
            | Self::FeatureSweepPathPointBasisAssumed
            | Self::FeatureSweepMergeAssumed
            | Self::FeatureSweepSectionSourceAssumed
            | Self::FeatureSweepSectionDeclarationPreferred
            | Self::FeatureDraftAddressedRolesAssumed
            | Self::FeatureLoftSectionsUnresolved
            | Self::FeatureLoftSectionOrderAssumed
            | Self::FeatureComponentSourceFormAssumed
            | Self::FeatureChamferDistanceOrderAssumed
            | Self::FeatureChamferReferenceAssumed
            | Self::FeatureChamferRecordEdgesAssumed
            | Self::FeatureChamferStoppedOperandsKept
            | Self::FeatureChamferSurfaceIdentityAssumed
            | Self::FeatureLoftGuidesUnresolved
            | Self::FeatureLoftGuideProfileAssumed
            | Self::FeatureExtrudeReversalContradicted
            | Self::FeatureExtrudeReversalAssumed
            | Self::FeatureExtrudeCutAssumed
            | Self::FeatureOffsetPlaneSideAssumed
            | Self::FeatureStreamReadingAssumed
            | Self::FeaturePlaneDataMatrixFormAssumed
            | Self::FeatureOffsetPlaneFrameConflict
            | Self::FeatureOffsetPlaneDistanceDisplayed
            | Self::FeatureRevolveAxisOffProfilePlane
            | Self::FeatureRevolveAxisRecordPrefixUnread
            | Self::FeatureEdgeTerminalUnresolved
            | Self::FeatureSelectionDropped
            | Self::FeatureBodyPathAmbiguous
            | Self::GeometryFaceSupportSurfaceUntyped
            | Self::SurfaceTorusSheetUnresolved
            | Self::SurfaceTorusSheetAssumed
            | Self::GeometryBlendCacheUnsolved
            | Self::GeometryEdgeSupportCurveUntyped
            | Self::GeometryChartSeamCrossingAssumed
            | Self::GeometryTolerantEdgeCurveUnread
            | Self::GeometryPointRecordAmbiguous
            | Self::GeometryCurveMarkerConflict
            | Self::GeometryPcurveAmbiguous
            | Self::GeometrySurfaceSolverWorkCapped
            | Self::GeometrySplineLanesUnpaired
            | Self::GeometryFamilyNotTransferred
            | Self::GeometryCarrierNotTransferred
            | Self::GeometryCarrierAssumed
            | Self::GeometryPcurveNotTransferred
            | Self::GeometryCompletionBudgetExhausted
            | Self::KernelSchemaBaseUnestablished
            | Self::TopologyEdgeIntervalReanchored
            | Self::TopologyEdgeIntervalOffChart
            | Self::TopologyEdgeIntervalDropped
            | Self::TopologyRingEdgeStartConflict
            | Self::TopologyPcurveIntervalDropped
            | Self::GeometryCarrierApproximated
            | Self::GeometryIntersectionTerminatorAbsent
            | Self::MetadataAttributeUnresolved
            | Self::HeaderControlsOmitted
            | Self::AppearanceFaceColorUnresolved
            | Self::AppearanceAssignmentUnresolved
            | Self::NativeAppearanceScopeUnresolved
            | Self::AppearanceFaceTargetAssumed
            | Self::TessellationFaceOwnershipUnresolved
            | Self::TessellationOwnerWorkCapped
            | Self::TessellationReusedTagAmbiguous
            | Self::TessellationDisplayWithoutGeometry
            | Self::TopologyBodyHierarchyDerived
            | Self::TopologyFaceSenseInvalid
            | Self::TopologyOwnershipWithheld
            | Self::TopologyShellEdgeUnpaired
            | Self::TopologyShellRoleUnstated
            | Self::TopologyLoopChainCut
            | Self::TopologyFinRecordAmbiguous
            | Self::TopologyFinPartnerUnresolved
            | Self::TopologyFinLinkUnpairedAssumed
            | Self::TopologyLoopRecordAmbiguous
            | Self::TopologyVertexRecordUnresolved
            | Self::TopologyNotTransferred
            | Self::TopologyFinPcurveIncidenceAssumed
            | Self::TopologyPcurveCarrierOffSurface
            | Self::MaterialMetadataNotTransferred
            | Self::ContainerNoncanonical
            | Self::ContainerBodyCountMismatch
            | Self::ContainerXmlUtf16Damaged
            | Self::ContainerParasolidProbeCapped
            | Self::SourceDialectUnverified
            | Self::KernelDialectUnverified
            | Self::KernelSchemaFieldsAssumed
            | Self::DialectLayerCollision
            | Self::SourcePropertyKeyBlank
            | Self::SourcePropertyKeyDuplicate
            | Self::MetadataPartRootUnsupported
            | Self::MetadataConfigurationManagerOpaque
            | Self::MetadataDefaultCarrierUnsupported
            | Self::MetadataDefaultOwnerAmbiguous
            | Self::MetadataDefaultAliasAmbiguous
            | Self::MetadataConfigurationPropertyOwnerAmbiguous
            | Self::MetadataConfigurationPropertyCarrierUnsupported
            | Self::MetadataConfigurationPropertyAliasAmbiguous
            | Self::MetadataConfigurationPropertyValueUnsupported
            | Self::MetadataDefaultValueUnsupported
            | Self::MetadataSummaryUnsupported => Severity::Warning,
            Self::MetadataMassPropertiesNotCompared
            | Self::MetadataPreviewUnreadable
            | Self::MetadataTextReplaced => Severity::Warning,
            Self::AssemblyMatesNotTransferred
            | Self::AssemblyMateUnread
            | Self::AssemblyMateFlipAssumed
            | Self::AssemblyJointFacesUnresolved
            | Self::AssemblyMateConnectorUnresolved
            | Self::AssemblyMateReadingAssumed
            | Self::AssemblyMateLimitsUnread
            | Self::AssemblyMateValueUnread
            | Self::AssemblyVirtualComponentsNotTransferred
            | Self::AssemblyEmbeddedDocumentsNotTransferred
            | Self::AssemblyMirrorNotTyped
            | Self::AssemblyDocumentLinkUnread
            | Self::DesignFolderDropped
            | Self::DesignStateNameNative
            | Self::DesignParameterDisplayRounded
            | Self::DesignParameterValueUnread
            | Self::DesignParameterOwnerOutsideTimeline
            | Self::DesignConfigurationActiveUnread
            | Self::DesignConfigurationStateUnplaced
            | Self::DesignConfigurationBodyUnplaced
            | Self::DesignConfigurationSuppressionUnread
            | Self::DesignSuppressionLaneDisagreement
            | Self::DesignConfigurationDefinitionUnstated
            | Self::DesignBodyModifierUnstated
            | Self::DesignConfigurationParameterUnread
            | Self::DesignFeatureOutsideTimeline
            | Self::DesignParameterReferenceUnbound
            | Self::DesignParameterReferenceAsText
            | Self::DesignExtrudeDepthAssumed
            | Self::DesignExtrudeOperationAssumed
            | Self::DesignThinCutOperationAssumed
            | Self::DesignExtrudeStartAssumed
            | Self::DesignHopClassJoinContradicted
            | Self::DesignParameterClassAssumed
            | Self::DesignParameterClassesDisagree
            | Self::DesignEquationUnread
            | Self::DesignEquationSource
            | Self::DesignSketchConstructionAssumed
            | Self::DesignExtrudeProfileDiffers
            | Self::DesignExtrudeDraftSenseUnread
            | Self::DesignExtrudeOffsetSenseUnread
            | Self::DesignBodySelectionAssumed
            | Self::DesignBodyTargetAssumed
            | Self::DesignHoleBodyIdentifiersNative
            | Self::DesignSweepLawAssumed
            | Self::DesignHoleBodyChainAssumed
            | Self::DesignWrapKindAssumed
            | Self::DesignBodyRetentionAssumed
            | Self::DesignExtrudeSecondDepthAssumed
            | Self::DesignExtrudeReversalTravelDiffers
            | Self::DesignExtrudeDirectionSideAssumed
            | Self::DesignExtrudeStartOffsetNormal
            | Self::DesignExtrudeTerminationUnread
            | Self::DesignOperandUnread
            | Self::DesignPatternSeedsUnread
            | Self::DesignPatternAxisUnread
            | Self::DesignPatternCountUnread
            | Self::DesignPatternAngleUnread
            | Self::DesignPatternSpacingNative
            | Self::DesignPatternLayoutNative
            | Self::DesignDeformationNative
            | Self::DesignMemberLayoutNative
            | Self::DesignWeldBeadNative
            | Self::DesignMoldOperandNative
            | Self::DesignGussetShapeNative
            | Self::DesignExtrudeProfileUnresolved
            | Self::DesignOperandNative
            | Self::DesignInContextCopyUnread
            | Self::DesignParameterOwnerAssumed
            | Self::DesignBodyMateSideAssumed
            | Self::DesignLooseParameterAssumed
            | Self::DesignFlexTrimNative
            | Self::DesignInContextConfigurationAssumed
            | Self::DesignSplitPiecesAssumed
            | Self::DesignSplitLineLengthRetained
            | Self::DesignBodyMoveAnglesDiffer
            | Self::DesignSurfaceWordsAssumed
            | Self::DesignRibWordsAssumed
            | Self::DesignOffsetSideAssumed
            | Self::DesignShellSideAssumed
            | Self::DesignFilletRadiusFromRemaining
            | Self::DesignHoleStartAssumed
            | Self::DesignHoleStartLeastFace
            | Self::DesignHoleStartCurrentFace
            | Self::DesignHoleStartStateFace
            | Self::DesignHoleStartPlaneFace
            | Self::DesignHoleStartPointFace
            | Self::DesignHolePositionsWitnessed
            | Self::DesignHolePointTypeAssumed
            | Self::DesignPatternSeedsFromCopies
            | Self::DesignPatternSeedsPartlyNamed
            | Self::DesignPatternSeedsFromCopyFaces
            | Self::DesignPatternAxisContradicted
            | Self::DesignPatternAxisFromCopies
            | Self::DesignPlanarBoundaryDefiningPaths
            | Self::DesignCompositeCurveListAssumed
            | Self::DesignExtensionMethodAssumed
            | Self::DesignFilletDistanceSideAssumed
            | Self::DesignSplitLineDirectionAssumed
            | Self::DesignDraftSideNative
            | Self::DesignDraftPullSenseAssumed
            | Self::DesignHelixFrameAssumed
            | Self::DesignThickenWordsAssumed
            | Self::DesignDomeFormAssumed
            | Self::DesignScaleCenterAssumed
            | Self::DesignSketchPatternWordNative
            | Self::DesignSketchPatternCenterAssumed
            | Self::DesignFeatureUnresolved
            | Self::DesignNativeValueOmitted
            | Self::DesignDatumUnresolved
            | Self::DesignExtrudeSketchEmpty
            | Self::DesignSketchDimensionCircle
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAmbiguous
            | Self::DesignSketchRelationSinglePoint
            | Self::DesignSketchRelationNotApplied
            | Self::DesignSketchReferenceUnnamed
            | Self::DesignSketchRelationPastArcAssumed
            | Self::DesignSketchDimensionUnstated
            | Self::DesignSketchHelperLeftOut
            | Self::DesignSketchHelperPointStated
            | Self::DesignSketchHelperCurveStated
            | Self::DesignSketchBuiltLineFolded
            | Self::DesignSketchRelationNative
            | Self::DesignSketchBlockInstanceNative
            | Self::DesignSketchTextOutlineDropped
            | Self::DesignSketchTextUnplaced
            | Self::DesignSketchTextOffPlane
            | Self::DesignSketchTextStyleUnread
            | Self::DesignSketchEntityNative
            | Self::DesignSketchDimensionUnbound
            | Self::DesignRevolveAxisDerived
            | Self::DesignRevolveAxisFirstLineAssumed
            | Self::DesignRevolveAxisLineIndexDisagrees
            | Self::DesignRevolveProfileDiffers
            | Self::DesignProfileContourUnmatched
            | Self::DesignProfileContourPassedOver
            | Self::DesignRevolveSenseAssumed
            | Self::DesignRevolveSecondAngleAssumed
            | Self::DesignDatumPlaneAxisConstructed
            | Self::DesignDatumPlaneAxisAngled
            | Self::DesignDatumSupportAssumed
            | Self::DesignBlendEdgeGeometryUnavailable
            | Self::AssemblyComponentStateUnread
            | Self::AssemblyComponentBomUnread
            | Self::DrawingViewsNotTransferred
            | Self::DrawingSheetSizeUnread
            | Self::DrawingSheetImageUnreadable
            | Self::AssemblyNestedVisibilityNotTransferred
            | Self::AssemblyFlexiblePlacementsNotTransferred => Severity::Warning,
            Self::AssemblyStructureNotTransferred => Severity::Blocking,
            Self::AssemblyPlacementUnresolved
            | Self::AssemblyComponentDocumentUnread
            | Self::AssemblyFlexiblePartShapeNotTransferred => Severity::Error,
            Self::AssemblyComponentsExternal
            | Self::DrawingModelsExternal
            | Self::AssemblyConfigurationsNotTransferred
            | Self::AssemblyDocumentLinkNative
            | Self::DesignFlatPatternFolderSplit
            | Self::DesignFlatPatternFixedUnread
            | Self::DesignSheetTemplateFieldsUnread
            | Self::DesignSheetAllowanceUnread
            | Self::DesignSheetWallUnread
            | Self::DesignSheetWallFirstFlagUnread
            | Self::DesignSheetWallAttachmentAssumed
            | Self::DesignSheetWallProfileUnchecked
            | Self::DesignSheetFlangeUnread
            | Self::DesignSheetFlangeReliefUnread
            | Self::DesignSheetFlangeExtentAssumed
            | Self::DesignSheetFlangeExtentUnread
            | Self::DesignSheetFlangePositionUnstated
            | Self::DesignSheetFlangeSheetAssumed
            | Self::DesignSheetThicknessNameConflict
            | Self::DesignSheetConvertUnread
            | Self::DesignSheetCornerReliefUnread
            | Self::DesignSheetHemUnread
            | Self::DesignSheetKindNative
            | Self::DesignSheetBreakCornerUnproven
            | Self::SketchSecondReading
            | Self::SketchDimensionRepeated
            | Self::SketchSpatialLaneDisagreement
            | Self::DesignExtrudeProfileUnchecked
            | Self::DesignRevolveAxisLineInferred
            | Self::DesignRevolveProfileUnchecked
            | Self::DesignParameterClassUnread
            | Self::HistoryRollbackMarkClassInferred
            | Self::HistoryXmlNormalised
            | Self::HistorySummaryIgnored => Severity::Info,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::CamMemberUnsupported => LossTaxonomy::ProcessRecordOmitted,
            Self::CamClassAnchorAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CamStockValueUnsupported => LossTaxonomy::ProcessRecordOmitted,
            Self::CamStockRecordUnread => LossTaxonomy::ProcessRecordOmitted,
            Self::CamSetupFrameNative => LossTaxonomy::ProcessRecordOmitted,
            Self::CamPostNative => LossTaxonomy::ProcessRecordOmitted,
            Self::CamToolpathsNative => LossTaxonomy::ProcessRecordOmitted,
            Self::CamOperationsNative => LossTaxonomy::ProcessRecordOmitted,
            Self::CamToolsNative => LossTaxonomy::ProcessRecordOmitted,
            Self::CamCribNative => LossTaxonomy::ProcessRecordOmitted,
            Self::CamStockSideOrderAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CamMachineSelectionAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::MetadataAttributeUnresolved => LossTaxonomy::AttributesNotTransferred,
            Self::HeaderControlsOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::WriterTessellationMetadataOmitted => LossTaxonomy::AttributesNotTransferred,
            Self::WriterPmiMeshOmitted => LossTaxonomy::TessellationOmitted,
            Self::BodyResolutionInvalid => LossTaxonomy::SourceTopologyInvalid,
            Self::BodyResolutionUnread => LossTaxonomy::DecodeDiagnostic,
            Self::WriterNativeEnvelopeAuxiliaryOmitted
            | Self::WriterHistoryNameNotWritten
            | Self::WriterHistoryRegenerationRefused => LossTaxonomy::MetadataNotTransferred,
            Self::WriterUnitsMemberGenerated => LossTaxonomy::MetadataNotTransferred,
            Self::WriterNativeSkeletonUnlaidRuns => LossTaxonomy::MetadataNotTransferred,
            Self::WriterNativeSkeletonOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::WriterNativeStreamsOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::WriterNativeBodyIdentityOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterProducerAttributesOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterNativeSketchOriginRelationAdded => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterConfigurationIdentityAssigned => LossTaxonomy::MetadataNotTransferred,
            Self::WriterBodiesOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::WriterFacesOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::WriterEdgeCurvesOmitted | Self::WriterEdgeCurvesFitted => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::WriterFaceNamesOmitted => LossTaxonomy::AttributesNotTransferred,
            Self::WriterBodyNamesOmitted => LossTaxonomy::AttributesNotTransferred,
            Self::WriterAppearanceFieldsOmitted => LossTaxonomy::AppearanceReduced,
            Self::WriterSubdOmitted => LossTaxonomy::SubdOmitted,
            Self::WriterActiveConfigurationAssumed => LossTaxonomy::MetadataNotTransferred,
            Self::WriterFeaturesOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterDesignRecordsOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterSketchConstraintsOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterEdgeRangesOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::WriterPmiOmitted => LossTaxonomy::PmiOmitted,
            Self::WriterCacheTolerancesOmitted => LossTaxonomy::ProceduralReduced,
            Self::WriterFaceLoopsUnchained => LossTaxonomy::TopologyNotTransferred,
            Self::WriterFeatureFieldsOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterKeywordsCharactersReplaced => LossTaxonomy::AttributesNotTransferred,
            Self::WriterKeywordsTextTrimmed => LossTaxonomy::AttributesNotTransferred,
            Self::WriterExtrudeReversalConfigurationCleared => LossTaxonomy::FeatureHistoryRetained,
            Self::WriterUnboundAppearancesOmitted => LossTaxonomy::AppearanceReduced,
            Self::WriterMaterialsOmitted => LossTaxonomy::MaterialNotTransferred,
            Self::WriterAttributesOmitted => LossTaxonomy::AttributesNotTransferred,
            Self::WriterAppearanceBindingsOmitted => LossTaxonomy::AppearanceReduced,
            Self::WriterSphereSeamCurvesOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::WriterCoedgePcurveUsesOmitted => LossTaxonomy::TopologyNotTransferred,
            Self::WriterShellWireTopologyOmitted => LossTaxonomy::TopologyNotTransferred,
            Self::ContainerNoParasolidStream => LossTaxonomy::MissingGeometryStream,
            Self::SourcePreservedImageUnavailable => LossTaxonomy::PreservedSourceUnavailable,
            Self::SourceDialectUnverified
            | Self::KernelDialectUnverified
            | Self::KernelSchemaFieldsAssumed => LossTaxonomy::SourceDialectUnverified,
            Self::DialectLayerCollision => LossTaxonomy::DecodeDiagnostic,
            Self::SourcePropertyKeyBlank
            | Self::SourcePropertyKeyDuplicate
            | Self::MetadataPartRootUnsupported
            | Self::MetadataConfigurationManagerOpaque
            | Self::MetadataDefaultCarrierUnsupported
            | Self::MetadataDefaultOwnerAmbiguous
            | Self::MetadataDefaultAliasAmbiguous
            | Self::MetadataConfigurationPropertyOwnerAmbiguous
            | Self::MetadataConfigurationPropertyCarrierUnsupported
            | Self::MetadataConfigurationPropertyAliasAmbiguous
            | Self::MetadataConfigurationPropertyValueUnsupported
            | Self::MetadataDefaultValueUnsupported
            | Self::MetadataSummaryUnsupported => LossTaxonomy::AttributesNotTransferred,
            Self::MetadataMassPropertiesNotCompared
            | Self::MetadataPreviewUnreadable
            | Self::MetadataTextReplaced => LossTaxonomy::AttributesNotTransferred,
            Self::AssemblyComponentsExternal
            | Self::DrawingModelsExternal
            | Self::AssemblyVirtualComponentsNotTransferred
            | Self::AssemblyEmbeddedDocumentsNotTransferred
            | Self::AssemblyDocumentLinkNative
            | Self::AssemblyDocumentLinkUnread => LossTaxonomy::AssemblyComponentsExternal,
            Self::AssemblyStructureNotTransferred
            | Self::AssemblyMatesNotTransferred
            | Self::AssemblyMateUnread
            | Self::AssemblyMateFlipAssumed
            | Self::AssemblyJointFacesUnresolved
            | Self::AssemblyMateConnectorUnresolved
            | Self::AssemblyMateReadingAssumed
            | Self::AssemblyMateLimitsUnread
            | Self::AssemblyMateValueUnread
            | Self::AssemblyPlacementUnresolved
            | Self::AssemblyComponentStateUnread
            | Self::AssemblyComponentDocumentUnread
            | Self::AssemblyComponentBomUnread
            | Self::AssemblyConfigurationsNotTransferred
            | Self::AssemblyFlexiblePlacementsNotTransferred
            | Self::AssemblyNestedVisibilityNotTransferred
            | Self::AssemblyFlexiblePartShapeNotTransferred => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
            Self::AssemblyMirrorNotTyped
            | Self::DesignFeatureUnresolved
            | Self::DesignDatumUnresolved
            | Self::DesignEquationUnread => LossTaxonomy::RecordNotTyped,
            Self::DesignFolderDropped => LossTaxonomy::MetadataNotTransferred,
            Self::DesignStateNameNative => LossTaxonomy::AttributesNotTransferred,
            Self::DesignParameterReferenceAsText
            | Self::DesignParameterOwnerOutsideTimeline
            | Self::DesignConfigurationActiveUnread
            | Self::DesignConfigurationStateUnplaced
            | Self::DesignConfigurationSuppressionUnread
            | Self::DesignSuppressionLaneDisagreement
            | Self::DesignConfigurationDefinitionUnstated
            | Self::DesignBodyModifierUnstated
            | Self::DesignConfigurationParameterUnread
            | Self::DesignFeatureOutsideTimeline
            | Self::DesignFlatPatternFolderSplit
            | Self::DesignFlatPatternFixedUnread
            | Self::DesignSheetTemplateFieldsUnread
            | Self::DesignSheetAllowanceUnread
            | Self::DesignSheetWallUnread
            | Self::DesignSheetWallFirstFlagUnread
            | Self::DesignSheetWallAttachmentAssumed
            | Self::DesignSheetWallProfileUnchecked
            | Self::DesignSheetFlangeUnread
            | Self::DesignSheetFlangeReliefUnread
            | Self::DesignSheetFlangeExtentAssumed
            | Self::DesignSheetFlangeExtentUnread
            | Self::DesignSheetFlangePositionUnstated
            | Self::DesignSheetFlangeSheetAssumed
            | Self::DesignSheetThicknessNameConflict
            | Self::DesignSheetConvertUnread
            | Self::DesignSheetCornerReliefUnread
            | Self::DesignSheetHemUnread
            | Self::DesignSheetKindNative
            | Self::DesignSheetBreakCornerUnproven
            | Self::DesignNativeValueOmitted
            | Self::DesignParameterReferenceUnbound => LossTaxonomy::ParametricRecordOmitted,
            Self::DesignConfigurationBodyUnplaced
            | Self::DesignParameterDisplayRounded
            | Self::DesignParameterValueUnread
            | Self::DesignExtrudeDepthAssumed
            | Self::DesignExtrudeOperationAssumed
            | Self::DesignThinCutOperationAssumed
            | Self::DesignExtrudeStartAssumed
            | Self::DesignHopClassJoinContradicted
            | Self::DesignParameterClassAssumed
            | Self::DesignParameterClassUnread
            | Self::DesignParameterClassesDisagree
            | Self::DesignEquationSource
            | Self::DesignSketchConstructionAssumed
            | Self::DesignExtrudeProfileDiffers
            | Self::DesignExtrudeDraftSenseUnread
            | Self::DesignExtrudeOffsetSenseUnread
            | Self::DesignBodySelectionAssumed
            | Self::DesignBodyTargetAssumed
            | Self::DesignHoleBodyIdentifiersNative
            | Self::DesignSweepLawAssumed
            | Self::DesignHoleBodyChainAssumed
            | Self::DesignWrapKindAssumed
            | Self::DesignBodyRetentionAssumed
            | Self::DesignExtrudeSecondDepthAssumed
            | Self::DesignExtrudeReversalTravelDiffers
            | Self::DesignExtrudeDirectionSideAssumed
            | Self::DesignExtrudeStartOffsetNormal
            | Self::DesignExtrudeTerminationUnread
            | Self::DesignOperandUnread
            | Self::DesignPatternSeedsUnread
            | Self::DesignPatternAxisUnread
            | Self::DesignPatternCountUnread
            | Self::DesignPatternAngleUnread
            | Self::DesignPatternSpacingNative
            | Self::DesignPatternLayoutNative
            | Self::DesignDeformationNative
            | Self::DesignMemberLayoutNative
            | Self::DesignWeldBeadNative
            | Self::DesignMoldOperandNative
            | Self::DesignGussetShapeNative
            | Self::DesignExtrudeProfileUnresolved
            | Self::DesignOperandNative
            | Self::DesignInContextCopyUnread
            | Self::DesignParameterOwnerAssumed
            | Self::DesignBodyMateSideAssumed
            | Self::DesignLooseParameterAssumed
            | Self::DesignFlexTrimNative
            | Self::DesignInContextConfigurationAssumed
            | Self::DesignSplitPiecesAssumed
            | Self::DesignSplitLineLengthRetained
            | Self::DesignBodyMoveAnglesDiffer
            | Self::DesignSurfaceWordsAssumed
            | Self::DesignRibWordsAssumed
            | Self::DesignOffsetSideAssumed
            | Self::DesignShellSideAssumed
            | Self::DesignFilletRadiusFromRemaining
            | Self::DesignHoleStartAssumed
            | Self::DesignHoleStartLeastFace
            | Self::DesignHoleStartCurrentFace
            | Self::DesignHoleStartStateFace
            | Self::DesignHoleStartPlaneFace
            | Self::DesignHoleStartPointFace
            | Self::DesignHolePositionsWitnessed
            | Self::DesignHolePointTypeAssumed
            | Self::DesignPatternSeedsFromCopies
            | Self::DesignPatternSeedsPartlyNamed
            | Self::DesignPatternSeedsFromCopyFaces
            | Self::DesignPatternAxisContradicted
            | Self::DesignPatternAxisFromCopies
            | Self::DesignPlanarBoundaryDefiningPaths
            | Self::DesignCompositeCurveListAssumed
            | Self::DesignExtensionMethodAssumed
            | Self::DesignFilletDistanceSideAssumed
            | Self::DesignSplitLineDirectionAssumed
            | Self::DesignDraftSideNative
            | Self::DesignDraftPullSenseAssumed
            | Self::DesignHelixFrameAssumed
            | Self::DesignThickenWordsAssumed
            | Self::DesignDomeFormAssumed
            | Self::DesignScaleCenterAssumed
            | Self::DesignSketchPatternWordNative
            | Self::DesignSketchPatternCenterAssumed
            | Self::DesignExtrudeSketchEmpty
            | Self::DesignExtrudeProfileUnchecked
            | Self::DesignSketchDimensionCircle
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAmbiguous
            | Self::DesignSketchRelationSinglePoint
            | Self::DesignSketchRelationNotApplied
            | Self::DesignSketchReferenceUnnamed
            | Self::DesignSketchRelationPastArcAssumed
            | Self::DesignSketchDimensionUnstated
            | Self::DesignSketchHelperLeftOut
            | Self::DesignSketchHelperPointStated
            | Self::DesignSketchHelperCurveStated
            | Self::DesignSketchBuiltLineFolded
            | Self::DesignSketchRelationNative
            | Self::DesignSketchBlockInstanceNative
            | Self::DesignSketchTextOutlineDropped
            | Self::DesignSketchTextUnplaced
            | Self::DesignSketchTextOffPlane
            | Self::DesignSketchTextStyleUnread
            | Self::DesignSketchEntityNative
            | Self::DesignSketchDimensionUnbound
            | Self::DesignRevolveAxisLineInferred
            | Self::DesignRevolveAxisLineIndexDisagrees
            | Self::DesignRevolveAxisDerived
            | Self::DesignRevolveAxisFirstLineAssumed
            | Self::DesignRevolveProfileDiffers
            | Self::DesignProfileContourUnmatched
            | Self::DesignProfileContourPassedOver
            | Self::DesignRevolveProfileUnchecked
            | Self::DesignRevolveSenseAssumed
            | Self::DesignRevolveSecondAngleAssumed
            | Self::DesignDatumPlaneAxisConstructed
            | Self::DesignDatumPlaneAxisAngled
            | Self::DesignDatumSupportAssumed
            | Self::DesignBlendEdgeGeometryUnavailable
            | Self::TopologyFaceSenseInvalid => LossTaxonomy::DecodeDiagnostic,
            Self::TopologyBodyHierarchyDerived | Self::TopologyFinLinkUnpairedAssumed => {
                LossTaxonomy::TopologyGaugeSubstituted
            }
            Self::TopologyOwnershipWithheld
            | Self::TopologyFacesNotEmitted
            | Self::TopologyShellRoleUnstated
            | Self::TopologyLoopChainCut
            | Self::TopologyFinRecordAmbiguous
            | Self::TopologyFinPartnerUnresolved
            | Self::TopologyLoopRecordAmbiguous
            | Self::TopologyVertexRecordUnresolved
            | Self::TopologyNotTransferred
            | Self::TopologyFinPcurveIncidenceAssumed => LossTaxonomy::TopologyNotTransferred,
            Self::TopologyPcurveCarrierOffSurface => LossTaxonomy::PcurveOmitted,
            Self::GeometryCarrierApproximated | Self::GeometryIntersectionTerminatorAbsent => {
                LossTaxonomy::ProceduralReduced
            }
            Self::GeometryBlendCacheUnsolved | Self::SurfaceTorusSheetAssumed => {
                LossTaxonomy::DecodeDiagnostic
            }
            Self::TopologyGraphNotTransferred => LossTaxonomy::TopologyNotTransferred,
            Self::GeometryFaceSupportSurfaceUntyped
            | Self::SurfaceTorusSheetUnresolved
            | Self::GeometryEdgeSupportCurveUntyped
            | Self::GeometryChartSeamCrossingAssumed
            | Self::GeometryTolerantEdgeCurveUnread
            | Self::GeometryPointRecordAmbiguous
            | Self::GeometryCurveMarkerConflict
            | Self::GeometrySplineLanesUnpaired
            | Self::GeometryFamilyNotTransferred
            | Self::GeometryCarrierNotTransferred
            | Self::GeometryCarrierAssumed
            | Self::GeometryPcurveNotTransferred
            | Self::GeometryCompletionBudgetExhausted
            | Self::KernelSchemaBaseUnestablished
            | Self::TopologyEdgeIntervalReanchored
            | Self::TopologyEdgeIntervalOffChart
            | Self::TopologyEdgeIntervalDropped
            | Self::TopologyRingEdgeStartConflict
            | Self::TopologyPcurveIntervalDropped
            | Self::GeometryParasolidNotTransferred
            | Self::GeometryMeshBodyNotTransferred
            | Self::GeometryBodiesNotTransferred
            | Self::GeometryImportedBodiesNotTransferred
            | Self::ContainerParasolidProbeCapped => LossTaxonomy::GeometryNotTransferred,
            Self::GeometryPcurveAmbiguous | Self::GeometrySurfaceSolverWorkCapped => {
                LossTaxonomy::PcurveOmitted
            }
            Self::AppearanceFaceColorUnresolved
            | Self::AppearanceAssignmentUnresolved
            | Self::NativeAppearanceScopeUnresolved
            | Self::AppearanceFaceTargetAssumed => LossTaxonomy::MaterialNotTransferred,
            Self::TopologyShellEdgeUnpaired
            | Self::TessellationFaceOwnershipUnresolved
            | Self::TessellationOwnerWorkCapped
            | Self::TessellationReusedTagAmbiguous
            | Self::TessellationDisplayWithoutGeometry => LossTaxonomy::ReferenceGraphNotClosed,
            Self::MaterialMetadataNotTransferred => LossTaxonomy::MaterialNotTransferred,
            Self::PmiSwiftImplicitNominalUnresolved
            | Self::PmiSwiftToleranceMagnitudeUnread
            | Self::PmiSwiftDatumSystemUnresolved
            | Self::PmiSwiftReversedDeviationsAssumed
            | Self::PmiSwiftPositionTargetUnresolved
            | Self::PmiSwiftSphericalDiameterTargetCountTextEqualRadiusAssumed
            | Self::PmiSwiftSphericalDiameterTargetUnresolved
            | Self::PmiSwiftPresentationUnresolved
            | Self::PmiSwiftInternalFlatnessSymbolAssumed
            | Self::PmiSwiftPresentationUnframed
            | Self::PmiSwiftFaceDocumentLayoutAssumed
            | Self::PmiSwiftFaceDocumentTailAssumed
            | Self::ContainerNoncanonical
            | Self::ContainerBodyCountMismatch
            | Self::ContainerXmlUtf16Damaged
            | Self::HistoryRollbackMarkClassInferred => LossTaxonomy::DecodeDiagnostic,
            Self::HistoryApplicationNotTransferred
            | Self::HistoryApplicationNestingCut
            | Self::HistoryXmlNormalised
            | Self::HistorySummaryIgnored => LossTaxonomy::MetadataNotTransferred,
            Self::DrawingViewsNotTransferred
            | Self::DrawingSheetSizeUnread
            | Self::DrawingSheetImageUnreadable => LossTaxonomy::DecodeDiagnostic,
            Self::ConfigActiveIdentityUnresolved
            | Self::ConfigActivePartitionMismatch
            | Self::ConfigActivePartitionUnread
            | Self::ConfigInferredWithoutNative
            | Self::ConfigLaneIdentityUnresolved
            | Self::ConfigAmbiguousPartition
            | Self::ConfigAmbiguousNaming
            | Self::ConfigIncoherentBodyRefs
            | Self::ConfigProjectionWorkCapped
            | Self::ConfigStateUnstated
            | Self::ConfigStateNotStored
            | Self::ConfigStatePresentationUnstated
            | Self::ConfigStateImportedBodiesNotTransferred
            | Self::ParameterUnevaluated
            | Self::ParameterAmbiguousIdentity
            | Self::PmiDimensionUnbound
            | Self::PmiSemanticParseCapped
            | Self::PmiSwiftAnnotationUnsupported
            | Self::PmiSwiftFeatureWalkCapped
            | Self::HistoryConstructionOrderAssumed
            | Self::HistoryIncompleteReferences
            | Self::HistorySourceIdTagScoped
            | Self::HistoryRollbackUnread
            | Self::HistoryStatesUnread
            | Self::SketchHandleUnresolved
            | Self::SketchPlacementUnread
            | Self::SketchLineDegenerate
            | Self::SketchEdgeCurveUnplaced
            | Self::SketchArcRecordConflict
            | Self::SketchMarkerRecordUnread
            | Self::SketchSecondReading
            | Self::SketchMarkerReadingUnbound
            | Self::SketchMarkerReadingDropped
            | Self::SketchMarkerReadingUntested
            | Self::SketchTextDropped
            | Self::SketchPointCoordinatesSubnormal
            | Self::SketchRelationPointPlaceUnsettled
            | Self::SketchRelationLineUnplaced
            | Self::SketchPointSolverWorkCapped
            | Self::SketchArcRecordOffChord
            | Self::SketchPlaneBindingAssumed
            | Self::SketchReuseContoursAssumed
            | Self::SketchPointRecordIndexBasisAssumed
            | Self::SketchProfileRejected
            | Self::SketchProfileCrossingKept
            | Self::SketchBitmapOwnershipAssumed
            | Self::SketchSplineRecordUnread
            | Self::SketchSplineListClassAssumed
            | Self::SketchSplineValueAssumed
            | Self::SketchCurveRecordUnread
            | Self::SketchRecordsUnread
            | Self::SketchRecordHeadUnread
            | Self::SketchRelationUnprojected
            | Self::SketchDimensionClassUnknown
            | Self::SketchDimensionRepeated
            | Self::SketchSpatialLaneDisagreement
            | Self::SketchRelationMultiplyProjected
            | Self::FeatureSplitSurfacePrefixAssumed
            | Self::FeatureSplitSurfacePrefixConflict
            | Self::FeatureSplitOperandsUnread
            | Self::FeatureWrapScalarRetained
            | Self::FeatureWrapInputsUnread
            | Self::FeatureNativeKindRetained
            | Self::FeatureImportedHeadLayoutAssumed
            | Self::FeatureImportedTailUnread
            | Self::FeatureImportedOptionsUnread
            | Self::FeatureImportedSurfaceAssumed
            | Self::FeatureMirroredPartLinkUnread
            | Self::FeatureSavedBodyLinkUnread
            | Self::FeatureInsertedPartLinkUnread
            | Self::FeatureImportedHeadLaneDisagreement
            | Self::FeatureAttributeNativeRetained
            | Self::FeatureSketchPictureNativeRetained
            | Self::FeatureAnnotationsNativeRetained
            | Self::FeatureWeldmentNativeRetained
            | Self::FeatureCoincidentNativeRetained
            | Self::FeatureImportedSurfaceNativeRetained
            | Self::FeatureNetBlendInputsUnresolved
            | Self::FeatureSceneRoleAssumed
            | Self::FeatureClassAssumed
            | Self::FeatureClasslessRoleUnresolved
            | Self::SplitBodyOperandsUnread
            | Self::SplitBodyHeadUnread
            | Self::SplitBodyHeadInferred
            | Self::SplitBodyDocumentsInferred
            | Self::SplitBodySourceValueKept
            | Self::FeatureThinRevolveRetained
            | Self::FeatureThinCornerRadiusRetained
            | Self::FeatureInputSolidBodyRetained
            | Self::FeatureInputSupportFaceRetained
            | Self::FeatureInputObjectUnbound
            | Self::FeatureBoundingBoxBodyListNative
            | Self::FeatureBendTableNative
            | Self::FeatureHelixRangeTableNative
            | Self::FeatureArchiveLayoutAssumed
            | Self::FeatureScaleBodiesUnread
            | Self::FeatureScaleBodiesAssumed
            | Self::FeatureScaleNameDuplicate
            | Self::FeatureScaleTagAssumed
            | Self::FeatureScaleIntervalAmbiguous
            | Self::FeatureScaleConfigUnread
            | Self::FeatureDetailCabinetTailUnresolved
            | Self::FeatureInputArchiveWalkStopped
            | Self::FeatureInputParameterWithoutScalar
            | Self::FeatureInputClassMapUnreconciled
            | Self::FeatureInputMapCountUnstated
            | Self::FeatureInputArchiveVersionUnstated
            | Self::FeatureSurfaceClassCellAssumed
            | Self::FeatureBlendEdgeGeneratorUnstated
            | Self::FeatureSweepOptionsRetained
            | Self::FeatureSweepPathRetained
            | Self::FeatureSweepPathContactAssumed
            | Self::FeatureSweepPathRosterAssumed
            | Self::FeatureSweepPathHeaderAssumed
            | Self::FeatureSweepPathOrientationAssumed
            | Self::FeatureSweepPathPieceAssumed
            | Self::FeatureSweepPathPointBasisAssumed
            | Self::FeatureSweepMergeAssumed
            | Self::FeatureSweepSectionSourceAssumed
            | Self::FeatureSweepSectionDeclarationPreferred
            | Self::FeatureDraftAddressedRolesAssumed
            | Self::FeatureLoftSectionsUnresolved
            | Self::FeatureLoftSectionOrderAssumed
            | Self::FeatureComponentSourceFormAssumed
            | Self::FeatureChamferDistanceOrderAssumed
            | Self::FeatureChamferReferenceAssumed
            | Self::FeatureChamferRecordEdgesAssumed
            | Self::FeatureChamferStoppedOperandsKept
            | Self::FeatureChamferSurfaceIdentityAssumed
            | Self::FeatureLoftGuidesUnresolved
            | Self::FeatureLoftGuideProfileAssumed
            | Self::FeatureExtrudeReversalContradicted
            | Self::FeatureExtrudeReversalAssumed
            | Self::FeatureExtrudeCutAssumed
            | Self::FeatureOffsetPlaneSideAssumed
            | Self::FeatureStreamReadingAssumed
            | Self::FeaturePlaneDataMatrixFormAssumed
            | Self::FeatureOffsetPlaneFrameConflict
            | Self::FeatureOffsetPlaneDistanceDisplayed
            | Self::FeatureRevolveAxisOffProfilePlane
            | Self::FeatureRevolveAxisRecordPrefixUnread
            | Self::FeatureEdgeTerminalUnresolved
            | Self::FeatureSelectionDropped
            | Self::FeatureBodyPathAmbiguous => LossTaxonomy::FeatureHistoryRetained,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("sldprt"),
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
}

pub(crate) fn spline_lane_refusal(record: impl std::fmt::Display) -> LossNote {
    let message = format!(
        "{record}; the carrier is not emitted and the entities that reference it fall back \
     to an untyped support."
    );
    SldprtLossCode::GeometrySplineLanesUnpaired.note(message)
}

/// `names`, each between backticks, as one loss message lists them.
pub(crate) fn named<S: AsRef<str>>(names: &[S]) -> NamedCount {
    NamedCount::of(names.iter().map(|name| format!("`{}`", name.as_ref())))
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::report::Severity;

    use super::SldprtLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = SldprtLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "metadata.part-root-unsupported",
                "cam.member-unsupported",
                "cam.class-anchor-assumed",
                "cam.stock-value-unsupported",
                "cam.stock-record-unread",
                "cam.setup-frame-native",
                "cam.post-native",
                "cam.toolpaths-native",
                "cam.operations-native",
                "cam.tools-native",
                "cam.crib-native",
                "cam.stock-side-order-assumed",
                "cam.machine-selection-assumed",
                "metadata.configuration-manager-opaque",
                "metadata.default-carrier-unsupported",
                "metadata.default-owner-ambiguous",
                "metadata.default-alias-ambiguous",
                "metadata.default-value-unsupported",
                "metadata.summary-unsupported",
                "metadata.mass-properties-not-compared",
                "metadata.preview-unreadable",
                "metadata.text-replaced",
                "metadata.configuration-property-owner-ambiguous",
                "metadata.configuration-property-carrier-unsupported",
                "metadata.configuration-property-alias-ambiguous",
                "metadata.configuration-property-value-unsupported",
                "config.active-identity-unresolved",
                "config.active-partition-mismatch",
                "config.active-partition-unread",
                "config.inferred-without-native",
                "config.lane-identity-unresolved",
                "config.ambiguous-partition",
                "config.ambiguous-naming",
                "config.incoherent-body-refs",
                "config.projection-work-capped",
                "config.state-unstated",
                "config.state-not-stored",
                "config.state-presentation-unstated",
                "config.state-imported-bodies-not-transferred",
                "parameter.unevaluated",
                "parameter.ambiguous-identity",
                "pmi.dimension-unbound",
                "pmi.semantic-parse-capped",
                "pmi.swift-annotation-unsupported",
                "pmi.swift-feature-walk-capped",
                "pmi.swift-implicit-nominal-unresolved",
                "pmi.swift-tolerance-magnitude-unread",
                "pmi.swift-datum-system-unresolved",
                "pmi.swift-reversed-deviations-assumed",
                "pmi.swift-position-target-unresolved",
                "pmi.swift-spherical-diameter-count-text-equal-radius-assumed",
                "pmi.swift-spherical-diameter-target-unresolved",
                "pmi.swift-presentation-unresolved",
                "pmi.swift-internal-flatness-symbol-assumed",
                "pmi.swift-presentation-unframed",
                "pmi.swift-face-document-layout-assumed",
                "pmi.swift-face-document-tail-assumed",
                "history.incomplete-references",
                "history.construction-order-assumed",
                "history.source-id-tag-scoped",
                "history.rollback-unread",
                "history.states-unread",
                "history.rollback-mark-class-inferred",
                "history.application-not-transferred",
                "history.application-nesting-cut",
                "history.xml-normalised",
                "history.summary-ignored",
                "sketch.handle-unresolved",
                "sketch.placement-unread",
                "sketch.line-degenerate",
                "sketch.edge-curve-unplaced",
                "sketch.arc-record-conflict",
                "sketch.marker-record-unread",
                "sketch.second-reading",
                "sketch.marker-reading-unbound",
                "sketch.marker-reading-dropped",
                "sketch.marker-reading-untested",
                "sketch.text-dropped",
                "sketch.point-coordinates-subnormal",
                "sketch.relation-point-place-unsettled",
                "sketch.relation-line-unplaced",
                "sketch.plane-binding-assumed",
                "sketch.reuse-contours-assumed",
                "sketch.point-record-index-basis-assumed",
                "sketch.point-solver-work-capped",
                "sketch.arc-record-off-chord",
                "sketch.profile-rejected",
                "sketch.profile-crossing-kept",
                "sketch.bitmap-ownership-assumed",
                "sketch.spline-record-unread",
                "sketch.spline-list-class-assumed",
                "sketch.spline-value-assumed",
                "sketch.curve-record-unread",
                "sketch.records-unread",
                "sketch.record-head-unread",
                "sketch.relation-unprojected",
                "sketch.relation-multiply-projected",
                "sketch.dimension-class-unknown",
                "sketch.dimension-repeated",
                "sketch.spatial-lane-disagreement",
                "feature.native-kind-retained",
                "feature.split-operands-unread",
                "feature.split-surface-prefix-assumed",
                "feature.split-surface-prefix-conflict",
                "feature.imported-head-layout-assumed",
                "feature.imported-tail-unread",
                "feature.imported-options-unread",
                "feature.imported-surface-assumed",
                "feature.mirrored-part-link-unread",
                "feature.saved-body-link-unread",
                "feature.inserted-part-link-unread",
                "feature.imported-head-lane-disagreement",
                "feature.attribute-native-retained",
                "feature.sketch-picture-native-retained",
                "feature.annotations-native-retained",
                "feature.weldment-native-retained",
                "feature.coincident-native-retained",
                "feature.imported-surface-native-retained",
                "feature.wrap-scalar-retained",
                "feature.wrap-inputs-unread",
                "feature.net-blend-inputs-unresolved",
                "feature.classless-role-unresolved",
                "feature.scene-role-assumed",
                "feature.class-assumed",
                "feature.split-body-operands-unread",
                "feature.split-body-head-unread",
                "feature.split-body-head-inferred",
                "feature.split-body-documents-inferred",
                "feature.split-body-source-value-kept",
                "feature.thin-revolve-retained",
                "feature.thin-corner-radius-retained",
                "feature.input-object-unbound",
                "feature.input-solid-body-retained",
                "feature.input-support-face-retained",
                "feature.input-archive-walk-stopped",
                "feature.input-parameter-without-scalar",
                "feature.input-class-map-unreconciled",
                "feature.input-map-count-unstated",
                "feature.input-archive-version-unstated",
                "feature.bounding-box-body-list-native",
                "feature.bend-table-native",
                "feature.helix-range-table-native",
                "feature.detail-cabinet-tail-unresolved",
                "feature.scale-bodies-unread",
                "feature.scale-bodies-assumed",
                "feature.scale-name-duplicate",
                "feature.scale-tag-assumed",
                "feature.scale-interval-ambiguous",
                "feature.scale-config-unread",
                "feature.archive-layout-assumed",
                "feature.blend-edge-generator-unstated",
                "feature.surface-class-cell-assumed",
                "feature.sweep-path-retained",
                "feature.sweep-path-contact-assumed",
                "feature.sweep-options-retained",
                "feature.sweep-path-roster-assumed",
                "feature.sweep-path-header-assumed",
                "feature.sweep-path-orientation-assumed",
                "feature.sweep-path-piece-assumed",
                "feature.sweep-path-point-basis-assumed",
                "feature.sweep-merge-assumed",
                "feature.sweep-section-source-assumed",
                "feature.sweep-section-declaration-preferred",
                "feature.draft-addressed-roles-assumed",
                "feature.loft-sections-unresolved",
                "feature.loft-section-order-assumed",
                "feature.component-source-form-assumed",
                "feature.chamfer-distance-order-assumed",
                "feature.chamfer-reference-assumed",
                "feature.chamfer-record-edges-assumed",
                "feature.chamfer-stopped-operands-kept",
                "feature.chamfer-surface-identity-assumed",
                "feature.loft-guides-unresolved",
                "feature.loft-guide-profile-assumed",
                "feature.extrude-reversal-contradicted",
                "feature.extrude-reversal-assumed",
                "feature.extrude-cut-assumed",
                "feature.offset-plane-side-assumed",
                "feature.stream-reading-assumed",
                "feature.plane-data-matrix-form-assumed",
                "feature.offset-plane-frame-conflict",
                "feature.offset-plane-distance-displayed",
                "feature.revolve-axis-off-profile-plane",
                "feature.revolve-axis-record-prefix-unread",
                "feature.edge-terminal-unresolved",
                "feature.selection-dropped",
                "feature.body-path-ambiguous",
                "geometry.face-support-surface-untyped",
                "surface.torus-sheet-unresolved",
                "surface.torus-sheet-assumed",
                "geometry.blend-cache-unsolved",
                "geometry.edge-support-curve-untyped",
                "geometry.chart-seam-crossing-assumed",
                "geometry.tolerant-edge-curve-unread",
                "geometry.point-record-ambiguous",
                "geometry.curve-marker-conflict",
                "geometry.pcurve-ambiguous",
                "geometry.surface-solver-work-capped",
                "geometry.spline-lanes-unpaired",
                "geometry.family-not-transferred",
                "geometry.carrier-not-transferred",
                "geometry.carrier-assumed",
                "geometry.pcurve-not-transferred",
                "geometry.completion-budget-exhausted",
                "kernel.schema-base-unestablished",
                "topology.edge-interval-reanchored",
                "topology.edge-interval-off-chart",
                "topology.edge-interval-dropped",
                "topology.ring-edge-start-conflict",
                "topology.pcurve-interval-dropped",
                "geometry.carrier-approximated",
                "geometry.intersection-terminator-absent",
                "metadata.attribute-unresolved",
                "metadata.header-controls-omitted",
                "appearance.face-color-unresolved",
                "appearance.assignment-unresolved",
                "appearance.native-scope-unresolved",
                "appearance.face-target-assumed",
                "tessellation.face-ownership-unresolved",
                "tessellation.owner-work-capped",
                "tessellation.reused-tag-ambiguous",
                "tessellation.display-without-geometry",
                "topology.body-hierarchy-derived",
                "topology.loop-chain-cut",
                "topology.ownership-withheld",
                "topology.faces-not-emitted",
                "topology.face-sense-invalid",
                "topology.shell-role-unstated",
                "topology.shell-edge-unpaired",
                "topology.fin-record-ambiguous",
                "topology.fin-partner-unresolved",
                "topology.fin-link-unpaired-assumed",
                "topology.loop-record-ambiguous",
                "topology.vertex-record-unresolved",
                "topology.not-transferred",
                "topology.fin-pcurve-incidence-assumed",
                "topology.pcurve-carrier-off-surface",
                "geometry.parasolid-not-transferred",
                "geometry.mesh-body-not-transferred",
                "geometry.imported-bodies-not-transferred",
                "geometry.bodies-not-transferred",
                "body.resolution-invalid",
                "body.resolution-unread",
                "topology.graph-not-transferred",
                "material.metadata-not-transferred",
                "container.no-parasolid-stream",
                "container.parasolid-probe-capped",
                "container.noncanonical",
                "container.body-count-mismatch",
                "container.xml-encoding-damaged",
                "source.preserved-image-unavailable",
                "source.dialect-unverified",
                "source.kernel-dialect-unverified",
                "source.kernel-schema-fields-assumed",
                "source.dialect-layer-collision",
                "writer.shell-wire-topology-omitted",
                "writer.coedge-pcurve-uses-omitted",
                "writer.sphere-seam-curves-omitted",
                "writer.appearance-bindings-omitted",
                "writer.attributes-omitted",
                "writer.unbound-appearances-omitted",
                "writer.materials-omitted",
                "writer.tessellation-metadata-omitted",
                "writer.pmi-mesh-omitted",
                "writer.native-envelope-auxiliary-omitted",
                "writer.units-member-generated",
                "writer.native-skeleton-unlaid-runs",
                "writer.native-skeleton-omitted",
                "writer.native-streams-omitted",
                "writer.native-body-identity-omitted",
                "writer.producer-attributes-omitted",
                "writer.native-sketch-origin-relation-added",
                "writer.configuration-identity-assigned",
                "writer.bodies-omitted",
                "writer.faces-omitted",
                "writer.edge-curves-omitted",
                "writer.edge-curves-fitted",
                "writer.face-names-omitted",
                "writer.body-names-omitted",
                "writer.appearance-fields-omitted",
                "writer.subd-omitted",
                "writer.active-configuration-assumed",
                "writer.features-omitted",
                "writer.design-records-omitted",
                "writer.sketch-constraints-omitted",
                "writer.edge-ranges-omitted",
                "writer.pmi-omitted",
                "writer.cache-tolerances-omitted",
                "writer.face-loops-unchained",
                "writer.feature-fields-omitted",
                "writer.keywords-characters-replaced",
                "writer.keywords-text-trimmed",
                "writer.history-name-not-written",
                "writer.history-regeneration-refused",
                "writer.extrude-reversal-configuration-cleared",
                "source.property-key-blank",
                "source.property-key-duplicate",
                "assembly.structure-not-transferred",
                "assembly.mates-not-transferred",
                "assembly.mate-unread",
                "assembly.mate-flip-assumed",
                "assembly.joint-faces-unresolved",
                "assembly.mate-connector-unresolved",
                "assembly.mate-reading-assumed",
                "assembly.mate-limits-unread",
                "assembly.mate-value-unread",
                "assembly.components-external",
                "assembly.virtual-components-not-transferred",
                "assembly.placement-unresolved",
                "assembly.component-state-unread",
                "assembly.component-document-unread",
                "assembly.component-bom-unread",
                "assembly.configurations-not-transferred",
                "assembly.flexible-placements-not-transferred",
                "assembly.flexible-part-shape-not-transferred",
                "assembly.nested-visibility-not-transferred",
                "assembly.embedded-documents-not-transferred",
                "assembly.mirror-not-typed",
                "assembly.document-link-native",
                "assembly.document-link-unread",
                "design.feature-unresolved",
                "design.native-value-omitted",
                "design.flat-pattern-fixed-unread",
                "design.sheet-allowance-unread",
                "design.sheet-template-fields-unread",
                "design.sheet-wall-unread",
                "design.sheet-wall-first-flag-unread",
                "design.sheet-wall-attachment-assumed",
                "design.sheet-wall-profile-unchecked",
                "design.sheet-flange-unread",
                "design.sheet-flange-relief-unread",
                "design.sheet-flange-extent-assumed",
                "design.sheet-flange-extent-unread",
                "design.sheet-flange-position-unstated",
                "design.sheet-flange-sheet-assumed",
                "design.sheet-thickness-name-conflict",
                "design.sheet-convert-unread",
                "design.sheet-corner-relief-unread",
                "design.sheet-hem-unread",
                "design.sheet-kind-native",
                "design.sheet-break-corner-unproven",
                "design.flat-pattern-folder-split",
                "design.datum-unresolved",
                "design.folder-dropped",
                "design.state-name-native",
                "design.parameter-display-rounded",
                "design.parameter-value-unread",
                "design.parameter-owner-outside-timeline",
                "design.configuration-active-unread",
                "design.configuration-state-unplaced",
                "design.configuration-body-unplaced",
                "design.configuration-suppression-unread",
                "design.suppression-lane-disagreement",
                "design.configuration-definition-unstated",
                "design.body-modifier-unstated",
                "design.configuration-parameter-unread",
                "design.feature-outside-timeline",
                "design.parameter-reference-unbound",
                "design.parameter-reference-as-text",
                "design.extrude-depth-assumed",
                "design.extrude-operation-assumed",
                "design.thin-cut-operation-assumed",
                "design.extrude-start-assumed",
                "design.parameter-class-assumed",
                "design.parameter-class-unread",
                "design.hop-class-join-contradicted",
                "design.parameter-classes-disagree",
                "design.equation-unread",
                "design.equation-source",
                "design.sketch-construction-assumed",
                "design.extrude-profile-differs",
                "design.extrude-draft-sense-unread",
                "design.extrude-offset-sense-unread",
                "design.body-selection-assumed",
                "design.body-target-assumed",
                "design.hole-body-identifiers-native",
                "design.sweep-law-assumed",
                "design.hole-body-chain-assumed",
                "design.wrap-kind-assumed",
                "design.body-retention-assumed",
                "design.extrude-second-depth-assumed",
                "design.extrude-reversal-travel-differs",
                "design.extrude-direction-side-assumed",
                "design.extrude-start-offset-normal",
                "design.extrude-termination-unread",
                "design.operand-unread",
                "design.pattern-seeds-unread",
                "design.pattern-axis-unread",
                "design.pattern-count-unread",
                "design.pattern-angle-unread",
                "design.pattern-spacing-native",
                "design.pattern-layout-native",
                "design.deformation-native",
                "design.member-layout-native",
                "design.weld-bead-native",
                "design.mold-operand-native",
                "design.gusset-shape-native",
                "design.extrude-profile-unresolved",
                "design.operand-native",
                "design.in-context-copy-unread",
                "design.parameter-owner-assumed",
                "design.body-mate-side-assumed",
                "design.loose-parameter-assumed",
                "design.flex-trim-native",
                "design.in-context-configuration-assumed",
                "design.split-pieces-assumed",
                "design.split-line-length-retained",
                "design.body-move-angles-differ",
                "design.surface-words-assumed",
                "design.rib-words-assumed",
                "design.offset-side-assumed",
                "design.shell-side-assumed",
                "design.fillet-radius-from-remaining",
                "design.hole-start-assumed",
                "design.hole-start-least-face",
                "design.hole-start-current-face",
                "design.hole-start-state-face",
                "design.hole-start-plane-face",
                "design.hole-start-point-face",
                "design.hole-positions-witnessed",
                "design.hole-point-type-assumed",
                "design.pattern-seeds-from-copies",
                "design.pattern-seeds-partly-named",
                "design.pattern-seeds-from-copy-faces",
                "design.pattern-axis-contradicted",
                "design.pattern-axis-from-copies",
                "design.planar-boundary-defining-paths",
                "design.composite-curve-list-assumed",
                "design.extension-method-assumed",
                "design.fillet-distance-side-assumed",
                "design.split-line-direction-assumed",
                "design.draft-side-native",
                "design.draft-pull-sense-assumed",
                "design.helix-frame-assumed",
                "design.thicken-words-assumed",
                "design.dome-form-assumed",
                "design.scale-center-assumed",
                "design.sketch-pattern-word-native",
                "design.sketch-pattern-center-assumed",
                "design.extrude-sketch-empty",
                "design.extrude-profile-unchecked",
                "design.sketch-dimension-circle",
                "design.sketch-locus-unplaced",
                "design.sketch-locus-ambiguous",
                "design.sketch-relation-single-point",
                "design.sketch-relation-not-applied",
                "design.sketch-reference-unnamed",
                "design.sketch-relation-past-arc-assumed",
                "design.sketch-dimension-unstated",
                "design.sketch-helper-left-out",
                "design.sketch-helper-point-stated",
                "design.sketch-helper-curve-stated",
                "design.sketch-built-line-folded",
                "design.sketch-relation-native",
                "design.sketch-entity-native",
                "design.sketch-block-instance-native",
                "design.sketch-text-outline-dropped",
                "design.sketch-text-unplaced",
                "design.sketch-text-off-plane",
                "design.sketch-text-style-unread",
                "design.sketch-dimension-unbound",
                "design.revolve-axis-line-inferred",
                "design.revolve-axis-line-index-disagrees",
                "design.revolve-axis-derived",
                "design.revolve-axis-first-line-assumed",
                "design.revolve-profile-differs",
                "design.profile-contour-unmatched",
                "design.profile-contour-passed-over",
                "design.revolve-profile-unchecked",
                "design.revolve-sense-assumed",
                "design.revolve-second-angle-assumed",
                "design.datum-plane-axis-constructed",
                "design.datum-plane-axis-angled",
                "design.datum-support-assumed",
                "design.blend-edge-geometry-unavailable",
                "drawing.views-not-transferred",
                "drawing.models-external",
                "drawing.sheet-size-unread",
                "drawing.sheet-image-unreadable",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            SldprtLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    #[test]
    fn the_compound_deviation_alone_pins_a_strict_floor() {
        for code in SldprtLossCode::ALL {
            let expected =
                (*code == SldprtLossCode::ContainerNoncanonical).then_some(Severity::Warning);
            assert_eq!(code.note("").code.strict_floor(), expected, "{code:?}");
        }
    }
}
