// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for Fusion `.f3d` decoding and writing.
//!
//! Every fallback, approximation, and drop the codec reports carries a stable
//! machine-readable code from [`F3dLossCode`]. Codes are the gating surface:
//! harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`F3dLossCode::note`] is the single practical construction path for a
//! [`LossNote`] in this crate: it fixes the loss category and severity from
//! the code so the two cannot drift apart across sites, and it leaves only
//! the per-instance message to the caller. Local codes appear on
//! [`LossNote::code`] under the `f3d` namespace.

pub(crate) mod named_records;

use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum F3dLossCode {
    CamToolNumberReferenceAssumed,
    CamStructureAssumed,
    CamSetupAssumed,
    CamToolReferenceLastAssumed,
    CamNativeOnly,
    CamDocumentUnreadable,
    CamSetupScopeUnresolved,
    CamSetupUnreadable,
    CamOperationUnreadable,
    CamToolUnreadable,
    CamSelectionUnresolved,
    CamStockOffsetModeUnread,
    CamRecordFormUnread,
    CamParameterUnitUnread,
    CamToolUnitAssumed,
    CamToolUnitUnread,
    CamParameterConflict,
    SceneOverrideRefused,
    SettingsUpAxisUnrecognized,
    SettingsUpAxisCopyAssumed,
    /// Record 0 is present in a design stream but closes no `AssetSettings`
    /// form and holds no agreeing stored pairs at the offsets of the 494-byte
    /// form, or holds another key; the document states no up axis.
    /// Where the type table registers another record as `AssetSettings`, that
    /// record is missing or unreadable and record 0 states no form.
    SettingsUpAxisRecordUnreadable,
    /// The design stores display unit settings that state no length unit the
    /// decoder reads.
    SettingsLengthUnitUnread,
    SceneVisibilityNative,
    /// The record that the type table registers as `AssetSettings` holds no
    /// readable direction pairs, and record 0 supplies the up axis.
    SettingsUpAxisRecordZeroAssumed,
    DraftPartingControlsPartial,
    DraftNeutralAnchorAssumed,
    /// The flip and the mode of a `Draft` are not read, and it is stated without
    /// a flip and with one angle.
    DraftSidesAssumed,
    /// A `Draft` of an earlier type version sets the flipped Boolean or a
    /// two-sided mode, which are read as in the later versions.
    DraftEarlierControlAssumed,
    ContourVectorOwnerDistanceRoleAssumed,
    ContourOwnerVectorDirectionAssumed,
    ContourSettingsRuleReferenceAssumed,
    ContourRuleRadiusAssumed,
    ContourMaterialScalarFactorAssumed,
    SettingsLengthUnitCustomAssumed,
    /// The registered `AssetSettings` record names no unit system whose
    /// display length unit the decoder reads, and record 0 supplies it.
    SettingsLengthUnitRecordZeroAssumed,
    /// The preset unit-system record that record 0 names does not hold ten
    /// zero bytes after its header, and its key supplies the unit.
    SettingsLengthUnitPrefixAssumed,
    ContourInlineThicknessAssumed,
    ContourDistanceDatabaseUnitAssumed,
    ContourCachedOwnerDistanceAssumed,
    UnfoldAllBendsFlagAssumed,
    FilletCachedParameterAssumed,
    FilletParameterUnitAssumed,
    FeatureCachedParameterAssumed,
    FeatureParameterUnitAssumed,
    EdgeCachedParameterAssumed,
    EdgeParameterUnitAssumed,
    EdgeStoredRadiusInsideAssumed,
    EdgeSignedOffsetsAssumed,
    EdgeTangentDatumAssumed,
    UnfoldMaterialScalarFactorAssumed,
    UnfoldSettingsRuleReferenceAssumed,
    BendStationaryRoleAssumed,
    BendLineOwnerOrderAssumed,
    ConvertFaceOrderAssumed,
    ConvertRuleAssumed,
    SceneOverrideAmbiguous,
    SceneOverrideUnbound,
    SceneOverrideDocumentUnread,
    OperationPoseApplied,
    OperationPoseVersionAssumed,
    OperationPoseFrameAssumed,
    /// An operation-table entry with the flag pair `00 00`, whose meaning is not settled, gives a state between timeline items its pose.
    OperationPoseFlagsAssumed,
    ScopeOwnerUnresolved,
    ScopeOwnerPositionAssumed,
    ScopeOutputOwnerMismatch,
    ScopeOutputOwnerUnresolved,
    ScopeSketchOwnerMismatch,
    OperationPoseDisagrees,
    OperationPoseNative,
    OperationPoseSuperseded,
    DimensionCompanionUntyped,
    DimensionPairedFlagAssumed,
    DimensionCompanionRelationAssumed,
    DimensionFrameRelationAssumed,
    BodyReferenceTailUntyped,
    BodyRecipeSerializationFormAssumed,
    PlacementConstructionUntyped,
    WorkPlaneFrameUnbound,
    WorkPlaneInferredAxisAssumed,
    JointOriginInferredAxisAssumed,
    WorkPlaneConstructionUnread,
    WorkPlaneThreePointUnchecked,
    WorkPlaneOffsetParentUnread,
    WorkPlaneOffsetParentInferred,
    WorkPlaneInputRolesUnchecked,
    WorkPlaneEdgeListAssumed,
    CylinderPlacementUnbound,
    CylinderLocalFrameAssumed,
    CylinderBodiesUnparsed,
    SpherePrefixFramingAssumed,
    SpherePlacementFlagsAssumed,
    SphereLocalMatrixFramingAssumed,
    SphereLocalFrameAssumed,
    SpherePlacementFrameAssumed,
    SphereDiameterOwnerAssumed,
    SphereDiameterSourceAssumed,
    TorusPlacementFrameAssumed,
    TorusPlacementFlagsAssumed,
    TorusLocalFrameAssumed,
    TorusPositionAssumed,

    ConstructionTrackingPathUntyped,
    ConstructionClosingFlagAssumed,
    SketchFixedPointAssumed,
    SketchCurveTailConstructionAssumed,
    /// Sketch splines whose references, or whose u32 after the fit tolerance, no
    /// settled form has, or that hold a value that is not usable at its place, are
    /// read in the form that their other values fit.
    SketchSplineLayoutAssumed,
    /// Sketch lines, circles, arcs, and ellipses with an inline-typed reference after
    /// their identity properties take their values from the bytes after it.
    SketchTypedReferenceCurveAssumed,
    SketchFixedLineAssumed,
    SketchFixedArcAssumed,
    SketchOriginAssumed,
    SketchPlacementUnitAssumed,
    SketchOffsetOneOperandAssumed,
    ChamferEdgeRoleAssumed,
    /// A fixed Chamfer scalar is applied to the face-role groups beside the
    /// scope's one edge-role group (DR-891).
    ChamferFixedFaceGroupAssumed,
    ChamferReferenceFaceAssumed,
    ChamferAngleReferenceAssumed,
    ChamferTangentChainAssumed,
    ChamferParameterValueAssumed,
    ChamferParameterUnitAssumed,
    CoilTargetMembersAssumed,
    CoilShortControlsAssumed,
    CoilSupportSelectionAssumed,
    CoilInferredAxisAssumed,
    CoilSupportRefusedAssumed,
    ConfigurationMemberUnassigned,
    ConfigurationRuleUnbound,
    ConfigurationActiveRowUnbound,
    ActComponentLinkUnresolved,
    LocalOccurrenceUnplaced,
    LocalOccurrenceOwnerUnbound,
    ComponentBodyOwnerUnresolved,
    ComponentBodyOwnerRosterAssumed,
    ComponentBodyOwnerFallback,
    ComponentBodyOwnerPlacementAgreed,
    StoredFrameOccurrence,
    LocalOccurrenceInstanceNameAssumed,
    /// A fixed local occurrence frame with a source reference states the
    /// occurrence key or places a component of a frame of another form, places
    /// the owner of a posed external occurrence, or stands in the occurrence
    /// chain of a component path. The other frame, the pose and the path are
    /// assumed to hold.
    LocalOccurrenceCarrierAssumed,
    /// Fixed local occurrence frames are assumed to store a source reference
    /// before their repeated component reference.
    LocalOccurrenceSourceFrameAssumed,
    LocalOccurrenceOwnerCycle,
    LocalOccurrenceExpansionLimit,
    FeatureOccurrencePathUnresolved,
    SketchOwnerUnresolved,
    SketchNameComposedFromFeatureOrdinal,
    FeatureConstructionNameComposed,
    SketchMembershipConflict,
    SketchFolderClosingReference,
    SketchFolderUnprojected,
    SketchContainerHeaderUnrecognized,
    SketchGeometryGroupMemberUnlisted,
    SketchGeometryGroupMemberUnbacklinked,
    ComponentInsertUnplaced,
    ComponentInsertCurrentPoseAssumed,
    ComponentInsertOrderUnknown,
    ComponentInsertContainerAssumed,
    ComponentInsertLegacyFrameAssumed,
    ComponentDefinitionRevised,
    ComponentPropertiesUnread,
    ComponentPropertyUnassigned,
    ComponentPropertiesUnplaced,
    ComponentNamingSpaceUnbound,
    ComponentReferenceContextAssumed,
    RootInstanceDefinitionUnbound,
    LocalOccurrenceEnvelopeSuperseded,
    LocalOccurrenceEnvelopeNative,
    /// Occurrences that a Remove takes out of the design, stated as suppressed.
    RemovedOccurrenceSuppressed,
    /// The same, where the effect, the timeline membership or the stored form
    /// of the Remove is assumed.
    RemovedOccurrenceAssumed,
    /// A Remove record that suppresses no occurrence, although no state of it
    /// is read as inactive.
    RemovedOccurrenceNative,
    OccurrenceVisibilityNative,
    LocalComponentPathNative,
    LocalOccurrenceTypeUnregistered,
    LocalOccurrenceSourceUnregistered,
    SavedFreeEdgeBodyUnowned,
    AssemblyJointUnprojected,
    AssemblyLinkedMemberUnjoined,
    AssemblyAlignmentPartial,
    AssemblyJointOriginEnvelopeMatrixDiscarded,
    AssemblyJointOriginFramesDisagree,
    AssemblyJointOriginIdentityMarkerDiscarded,
    AssemblyJointMotionUndecoded,
    AssemblyJointRestUnprojected,
    AssemblyDesignJointUnprojected,
    AssemblyJointActivationAssumed,
    AssemblyMotionLinkDirectionAssumed,
    AssemblyRigidGroupMajorityAssumed,
    AssemblyRigidGroupMemberUnplaced,
    /// An `As-built` scope of two members stated as a rigid joint, whose joint
    /// record has version 3.
    AssemblyRigidJointAssumed,
    AssemblyRigidGroupAssumed,
    AssemblyJointOwnerUnread,
    AssemblyRigidGroupComponentOmitted,
    AssemblyRigidGroupOriginUnplaced,
    AssemblyJointStateNative,
    AssemblyRigidGroupLightBulbAssumed,
    AssemblyOccurrencePinNative,
    AssemblyOccurrencePinStateAssumed,
    /// A hidden path names the occurrence that it hides before one that contains it.
    OccurrenceVisibilityOrderAssumed,
    AssemblyOccurrencePinFrameNative,
    AssemblyJointSuppressionConflict,
    AssemblyJointSuppressionAssumed,
    AssemblyTailMarkerAssumed,
    AssemblyNoResultPathsAssumed,
    AssemblyJointMotionAssumedRigid,
    AssemblyJointAngularLimitsNative,
    AssemblyJointLimitsUnread,
    /// than the joint record, and which state the range of the joint record.
    /// Also joint features with a range or a rest whose coordinate depends on
    /// the angle offset or on another freedom, stated as stored, or whose
    /// frames have no known sense, stated for aligned frames.
    AssemblyJointLimitsAssumed,
    AssemblyJointOffsetAssumed,
    AssemblyJointDriveNative,
    AssemblyJointMotionRecordAssumed,
    AssemblyJointMotionRecordUnbound,
    AssemblyOperandPathPairsNative,
    AssemblyRootPathIdentitiesNative,
    AssemblyOperandDescentAmbiguous,
    AssemblyOperandDescentUnresolved,
    AssemblyMemberJointPlacementBound,
    AssemblyJointSourceBindingAssumed,
    AssemblyConnectorOperandsAssumed,
    AssemblyMotionBindingAssumed,
    AssemblyGeometricLinearAssumed,
    AssemblyGeometricAlignmentNative,
    /// An angular GeometricRelationship joint whose angle is assumed to be
    /// measured from the pose with opposed directions. That pose is settled for
    /// a zero angle between planar faces, which the decoder does not tell from
    /// cylindrical ones.
    AssemblyGeometricAngleSenseAssumed,
    /// A GeometricRelationship operand whose locators store another pose than
    /// its operation table gives before the scope. The table selects the
    /// occurrence.
    AssemblyGeometricOperandPoseAssumed,
    AssemblyAdditionalOwnerMotionAssumed,
    AssemblyTailSlotUnverified,
    AssemblyScopeGrammarUnread,
    AssemblyJointClaimedTwice,
    AssemblyOperandNestedPathRetained,
    AssemblyOperandPathWordAssumed,
    AssemblyLocatorPrefixFrameAssumed,
    DrawingDocumentOmitted,
    HistoryBindingBudgetExceeded,
    HistoryBindingWorkExceeded,
    RecipeSideSearchBudgetExceeded,
    FaceRecipeMatchWorkExceeded,
    FeatureFaceRecipePriorFeatureAssumed,
    FeatureFaceRecipeDesignReferenceStaleAssumed,
    FeatureOffsetFacesCandidatesAssumed,
    FeatureSurfaceDeleteFaceFirstOperandAssumed,
    FeatureSurfaceDeleteFaceUnconfirmed,
    FeatureDeleteFaceKeptCandidateDropped,
    FeatureDeleteFaceUnconfirmed,
    FeatureDeleteFaceTransitionFacesAssumed,
    FeatureFaceRecipeFeatureSideAssumed,
    FeatureExtrudeTerminationChangedSupportAssumed,
    FeatureExtrudeFaceRecipeEveryNameAssumed,
    FeatureExtrudeFaceRecipeBoundFaceAssumed,
    FeatureFaceRecipeOwnNameAssumed,
    FeatureExtrudeTargetCandidateAssumed,
    FeatureExtrudeLimitFaceUnresolved,
    FeatureShellRemovedFaceUnresolved,
    FeatureDatumElementUnresolved,
    FeatureDatumRecipeAssumed,
    FeatureDatumReferencedFaceAssumed,
    FeatureDecalTargetAssumed,
    HistoryRecordFramingFailed,
    DesignBodyBindingUnresolved,
    HistoryOnlyBodyOmitted,
    ConsumedBodyEndAssumed,
    FlaggedBaseFeatureBodySelected,
    ReferenceImageFlagAssumed,
    DecalPlacementLayoutAssumed,
    DecalPlacementNormalAssumed,
    DecalPlacementOrientationAssumed,
    DecalImageUnresolved,
    CanvasImageUnresolved,
    DecalDefinitionUnresolved,
    BodyOpacityNative,
    BodyDisplayAssumed,
    BodyOverridePrecedenceAssumed,
    OccurrenceAppearanceNative,
    OccurrenceAppearanceAssumed,
    ExtrudeScopeColorOmitted,
    VisualTokenAssumed,
    BodyOverrideSuperseded,
    EdgeReferenceLostUnrepaired,
    FeatureEdgeGroupMembersLost,
    FeatureDefinitionIncomplete,
    ThreadFullLengthAssumed,
    ThreadEndAssumed,
    ThreadModeledFlagAssumed,
    ThreadModeledEntriesAbsent,
    ThreadDetailNative,
    ThreadFaceRadiusAboveMajorAssumed,
    ThreadHoleNative,
    ThreadConstructionUnresolved,
    FeatureHistoryBodyBounded,
    FeatureHistoryBodyUndecoded,
    FeatureBodyHistoryIncomplete,
    FeatureBodyHistoryOwnerUnresolved,
    FeatureBodyHistoryUnread,
    FeatureOwnedBodyPairingAssumed,
    FeatureMeshImportStateAssumed,
    FeatureDerivedInstanceComponentInsertAssumed,
    FeatureComponentInsertMembershipAssumed,
    FeatureComponentInsertAmbiguous,
    FeatureComponentInsertFrameFormAssumed,
    FeatureComponentInsertKeyAssumed,
    FeatureDerivedInstanceSourcesUnresolved,
    FeatureDerivedInstanceCarrierPlacementAssumed,
    FeatureDerivedInstanceUnplacedSuppressed,
    /// The suppression of an occurrence follows its creating item by an
    /// assumed reading, or the item or its state is not joined to the
    /// occurrence.
    FeatureOccurrenceSuppressionAssumed,
    FeatureDerivedInstanceScopePlacementAssumed,
    FeatureDerivedInstanceContextTransformAssumed,
    FeatureDerivedInstancePlacementUnrepresentable,
    FeatureDerivedInstanceDefinitionUnresolved,
    FeaturePasteSourcesUnresolved,
    FeatureTimelineOwnerCompeting,
    FeatureTimelineNullSlotAssumed,
    FeatureTimelineOwnerUnpaired,
    FeatureOrderUnread,
    FeaturePatternFeatureSeedSubstituted,
    /// The axis selection of a Revolve identifies no line, or an entity that does
    /// not state the stored line, so the axis is the line that the selection stores.
    FeatureRevolveAxisStoredLineAssumed,
    FeatureRevolvePlaneWorkPlaneAssumed,
    FeatureRevolveAxisSenseAssumed,
    /// The axis selection of a Revolve resolves to no line, so the axis is that of
    /// the new body.
    FeatureRevolveAxisTransitionAssumed,
    FeatureMirrorPlaneWorkPlaneAssumed,
    /// The plane of a component mirror is read in the component that contains
    /// the seed, and the axes of seed and copy do not confirm it, or that
    /// component is placed in the component of the feature.
    FeatureMirrorPlaneFrameAssumed,
    FeatureMirrorOriginPlaneFrameAssumed,
    FeatureMirrorWorkPlaneFrameAssumed,
    /// The plane selection of a Mirror binds no plane that is read, so the plane
    /// is the frame that the selection stores.
    FeatureMirrorPlaneStoredFrameAssumed,
    /// The plane faces that a Mirror adds select its plane among the planes of the
    /// faces that its selection names.
    FeatureMirrorPlaneResultAssumed,
    /// The plane of a Mirror is not resolved.
    FeatureMirrorPlaneUnresolved,
    /// A circular pattern assumes equal spacing and, on a partial turn or a
    /// suppressed full turn with a 130-byte axis record, a separator byte that
    /// does not reverse the direction of travel. It also assumes the order of
    /// the suppressed keys and the sides of a negative angle of a symmetric
    /// pattern, and the sense of travel about an axis that no 220-byte or
    /// 221-byte record stores.
    FeatureCircularPatternControlsAssumed,
    FeaturePatternAxisComponentAssumed,
    FeaturePatternPayloadSeedUnconfirmed,
    FeatureRectangularPatternDistanceFormAssumed,
    FeaturePatternOptimizedComputeAssumed,
    FeatureRectangularPatternDirectionTwoRecordAssumed,
    /// The auxiliary selection links of a 215-, 216-, or 495-byte direction remain native.
    FeatureRectangularPatternDirectionLinksNative,
    FeatureCircularPatternAxisLinksNative,
    FeatureRectangularPatternConstructionNative,
    FeatureDesignOperandOmitted,
    FeatureParameterValueUnbound,
    FeatureDesignOperandNative,
    /// The status record of a selection names a lost reference, and its pick
    /// stays native.
    FeatureSelectionReferenceLost,
    FeatureDeriveSourceVersionAssumed,
    FeatureBodyTailUnbound,
    /// An operand group selects a set that differs from what its members state
    /// each, and the stored input state does not hold every entity of that
    /// set, so the selection states no resolved set.
    FeatureOperandSetIncomplete,
    FeaturePickStateUnstored,
    FeatureBodyTailSlotAssumed,
    FeatureConsumedBodySlotAssumed,
    FeatureWorkingBodySlotAssumed,
    FeatureBodyDesignLinkAssumed,
    FeatureNativeValueOmitted,
    FeatureExtrudePrologueUnparsed,
    FeatureExtrudeWallBlockUnparsed,
    FeatureRectangularPatternDirectionRecordDisagrees,
    FeatureOutputStateChainUnbound,
    /// An affected body slot has no unique active body in the selected BREP. A
    /// slot whose body the state directly after the feature holds is not
    /// reported, unless that state is an inference.
    FeatureOutputBodyUnbound,
    FeatureSweepPathUnresolved,
    FeatureSweepResultModeInferred,
    FeatureSweepRailTurnAssumed,
    FeaturePipePathParameterizationAssumed,
    SurfacePatchInteriorConstraintAssumed,
    SurfacePatchUnnamedGroupsAssumedInactive,
    SurfacePatchUnorderedReferenceRunsAssumed,
    FeatureBoxOffsetFrameAssumed,
    FeatureBoxSupportFrameAssumed,
    FeatureBoxSupportFlagsAssumed,
    SheetThicknessUnruled,
    SheetMetalRuleControlsNative,
    SheetMetalRuleValuesAssumed,
    SheetMetalRuleReliefAssumed,
    SheetMetalSettingsMaskOrderAssumed,
    SheetMetalSettingsSlotRoleAssumed,
    SheetMetalScopeScalarNotThickness,
    HemEarlierFrameAssumed,
    HemFormAssumed,
    BaseFlangeSideAssumed,
    FeatureScopeUnprojected,
    FeaturePointDirectionInputsUnrepresented,
    HoleParametersIndependentAssumed,
    HoleExtentLeadingWordAssumed,
    HoleThroughAllBodyFaceAssumed,
    HoleParticipantBodyUnverified,
    HoleThroughAllAssumed,
    HoleTerminationUnresolved,
    HoleStartFaceAssumed,
    HoleEdgeFractionAssumed,
    /// Direction control `1` of a Hole of type version 3 or 4 is read as in the
    /// later versions, as travel along the carrier normal.
    HoleDirectionControlAssumed,
    HoleTappedDiameterStored,
    HoleThreadMinorDiameterAssumed,
    HoleTaperTappedBoreCylindrical,
    FeatureBaseFeatureNullFlagAssumed,
    FeatureBaseFeatureSuffixRunOrderAssumed,
    FeatureBaseFeatureStateBodyAssumed,
    FeatureFilletPaddingAssumed,
    /// A Fillet set list has a set form, a type version, a flag run, an inline type, or an order whose reading is assumed, or a set that names no tangency weight.
    FeatureFilletSetVersionAssumed,
    FeatureFilletRunFlagUnread,
    /// A full-round Fillet retains identity references, a tail reference, a word, and a scalar whose meaning is open.
    FeatureFilletFullRoundFieldsOpen,
    /// A construction group that the prefix of a full-round Fillet does not list is read as a superseded pick.
    FeatureFilletFullRoundGroupUnlistedAssumed,
    /// The center face of a full-round Fillet is the deleted face that holds the stored center point.
    FeatureFilletFullRoundCenterPointAssumed,
    FeatureFilletMidpointOrderAssumed,
    FeatureFilletOffsetSideAssumed,
    FeatureFilletSetFlagAssumed,
    FeatureFilletMemberEdgeOrderAssumed,
    FeatureFilletSetInputUnresolved,
    HoleStandardSizingAssumed,
    AlignOperandsUnresolved,
    AlignEnvelopeUnparsed,
    AlignConstructionUnparsed,
    FeatureScopePayloadUninterpreted,
    FeatureFilletSetConflict,
    FeatureChamferSetConflict,
    /// A Chamfer set list is read with an assumption on its layout: class versions that select no known layout that fits it, or another assumed part of DR-460 or DR-1125.
    FeatureChamferSetLayoutAssumed,
    FeatureChamferSetListUnread,
    EmbossControlsNative,
    FeatureShellAuxiliaryReferencesNative,
    EmbossPrefixUnparsed,
    EmbossDepthSignAssumed,
    EmbossScalarOwnerAssumed,
    MeshSourceWholeBodyAssumed,
    MeshCutSideAssumed,
    /// The operation and the kept tools of a version-1 mesh combine read as
    /// those of version 2.
    MeshCombineVersionAssumed,
    FeatureScopeEnvelopeSuperseded,
    /// A record of a registered feature type has no admitted scope frame.
    FeatureScopeEnvelopeUnparsed,
    ParameterUnprojected,
    ParameterTrailerFlagUninterpreted,
    /// Decoded parameters set the uninterpreted header flag at offset 21.
    ParameterHeaderFlagUninterpreted,
    ParameterDrivenFlagAssumed,
    ParameterRoleAssumed,
    ParameterCompanionPayloadAssumed,
    ParameterCompanionUnread,
    DimensionFrameIntervalAssumed,
    DimensionFrameUnread,
    DimensionAngleSectorUnread,
    DimensionAngleQuadrantAssumed,
    FeatureEdgeOperandIntervalAssumed,
    FeaturePositionOrderAssumed,
    ParameterOwnerTrailerFlagUninterpreted,
    ParameterOwnerUnstored,
    ParameterOwnerUnrecognized,
    ParameterOwnerUnparsed,
    ParameterUnitUntyped,
    MaterialDistanceUnitUntyped,
    MaterialTextureUnresolved,
    MaterialTextureAmbiguous,
    MaterialGuidAmbiguous,
    MaterialTransparencyInvalid,
    FaceAppearanceAmbiguous,
    FaceAppearanceUnresolved,
    FaceAppearanceUnread,
    BodyAppearanceUnread,
    BodyPresentationVersionAssumed,
    BodyAppearanceOwnerAssumed,
    SnapshotBodyMapOwnerAssumed,
    ParameterExpressionUnbound,
    ParameterDependencyCycleBroken,
    ParameterReferencedDesignUnscoped,
    ParameterOwnerOutsideTimeline,
    DesignSketchLocusUnplaced,
    DesignSketchLocusAmbiguous,
    DesignSketchRelationSinglePoint,
    DesignSketchRelationNative,
    DesignSketchEntityNative,
    DesignSketchDerivationSourceNative,
    DesignSketchDerivationSourceAssumed,
    DesignSketchDerivationHistoryAssumed,
    DesignSketchDerivationOperandAssumed,
    DesignSketchDerivationComponentAssumed,
    DesignSketchDerivationModeNative,
    SketchDerivationUndecoded,
    /// Derivation records with different content claim one sketch entity; the
    /// first record states its derivation.
    SketchDerivationConflict,
    SketchSpatialConstructionAssumed,
    /// A relation of a spatial sketch follows an axis of the sketch; the
    /// principal axis of its definition with that direction is stated.
    SketchSpatialAxisAssumed,
    DesignScopeBodyUnspanned,
    DesignSketchDimensionUnbound,
    ParameterOwnerUnresolvedOmitted,
    ParameterJointOriginOwnerAssumed,
    ParameterNameBlank,
    ConfigurationReferencedDesignUnscoped,
    ConfigurationOverrideUnstated,
    ConfigurationOverrideValueUnprojected,
    ConfigurationScopeWithoutActiveRow,
    ConfigurationPropertyUnprojected,
    ConfigurationPartNumberNameAssumed,
    HistoryRollbackUnread,
    HistoryRollbackBoundUnread,
    HistoryTimelineGroupUnread,
    HistoryTimelineGroupNestingAssumed,
    HistoryNewComponentUnread,
    HistoryNewComponentStepFlagAssumed,
    HistoryNewComponentFormAssumed,
    HistoryExternalDeriveLayoutAssumed,
    HistoryStateUnread,
    HistoryStatesUnread,
    HistoryStateBodyOmitted,
    HistoryKernelWorkingBodyOmitted,
    HistoryStateBodyConsumerUnresolved,
    HistoricalFaceSlotIdentityAssumed,
    HistoryStateTailAssumed,
    HistoryHoleThreadStateAssumed,
    HistoryStateOwnerAssumed,
    HistoryStateBodyInherited,
    HistoryStateMemberBodyInherited,
    HistoryStateNameInherited,
    /// An evaluation before an item that moves, creates, removes, or re-owns
    /// occurrences takes the current poses and occurrence membership,
    /// or an evaluation takes the current pose of an occurrence whose operation
    /// table is read but not shown to agree with that pose at the saved timeline
    /// position.
    HistoryStatePosesAssumed,
    HistoryStateHeld,
    HistoryStateInferred,
    HistorySketchOwnerAssumed,
    HistoryMemberComponentUnstated,
    CoordinateSystemConstructionNative,
    CoordinateSystemInputCountAssumed,
    CoordinateSystemFrameUnresolved,
    HistoricalFilletEdgeInferred,
    HistoricalEdgeSelectionInferred,
    HistoricalSweepWireReferenceAssumed,
    HistoricalEdgeFirstNameAssumed,
    HistoricalEdgeOneSideBaseAssumed,
    HistoricalEdgeSelectionDeletedSetAssumed,
    HistoricalEdgeSelectionLeftoverAssumed,
    /// share, or members that share their candidate edges take all of them.
    HistoricalEdgeSelectionFirstSidePairAssumed,
    /// A member whose recipe names several edges takes each one that the step treats.
    HistoricalEdgeSelectionTreatedPiecesAssumed,
    HistoricalEdgeSelectionSideNeighborAssumed,
    HistoricalEdgeSelectionTwoClauseTailAssumed,
    HistoricalEdgeSelectionUpdatedEdgeAssumed,
    HistoricalEdgeContinuityAssumedSharp,
    HistoricalEdgeFaceMemberChangedFaceAssumed,
    HistoricalEdgeHistoryInferred,
    DerivedBaseHistoryAssumed,
    HistoricalEdgeRecipeHistoryInferred,
    HistoricalBodyRecipeHistoryInferred,
    HistoricalFilletEdgeAmbiguous,
    HistoricalFilletEdgeCovering,
    HistoricalFilletEdgeOverlapAssumed,
    SketchRelationNativeRetained,
    SketchEqualEllipsesNative,
    SketchDimensionNativeRetained,
    SketchPlacementUnprojected,
    SketchPointUnprojected,
    SketchCurveUndecoded,
    SketchContainerUndecoded,
    ConfigurationProjectionNative,
    SketchOwnerConflict,
    SketchRelationOwnerUnresolved,
    SketchRelationFinalByteAssumed,
    SketchCurveUnprojected,
    SketchSurfaceUnprojected,
    SketchTextUnprojected,
    SketchTextStyleUnprojected,
    SketchRelationUnprojected,
    SketchPatternStateUnprojected,
    SketchGeometryFlagUnprojected,
    SketchFixedLineUnprojected,
    SketchProfileSearchCapped,
    SketchFixedPointUnprojected,
    SketchFixedLaneUnassigned,
    SketchCurveUnprofiled,
    SketchCurveUnprofiledSelected,
    SketchCurveRegionBoundary,
    DimensionUnprojected,
    FeatureExtrudeProfileGroupNative,
    FeatureExtrudeSketchTextSkipped,
    /// Several region operands of one Extrude are composed as the union of their regions.
    FeatureExtrudeProfileGroupUnionAssumed,
    /// The profile of an Extrude whose Sketch is absent is read from its end
    /// faces, from the loops of its walls in the body, or from an Extrude whose
    /// selection stores the same rings.
    FeatureExtrudeProfileCapAssumed,
    FeatureExtrudeProfileSketchAbsent,
    FeatureExtrudeSurfaceProfileAssumed,
    FeatureExtrudeSymmetricMeasureUnstated,
    FeatureExtrudeAuxiliarySelectionNative,
    FeatureExtrudeFaceControlAssumed,
    /// The place that an unsettled target word selects is assumed (DR-329).
    FeatureExtrudeTargetWordAssumed,
    /// The faces that the face-extend option selects as the end of an Extrude
    /// are assumed (DR-4774).
    FeatureExtrudeFaceExtendAssumed,
    FeatureExtrudeTargetOptionAssumed,
    /// The through-all control reading assumes independent side taper laws (DR-1197).
    FeatureExtrudeThroughAllControlsAssumed,
    /// A control field of a side whose value the specification does not settle is
    /// assumed to keep the extent (DR-4208, DR-4683).
    FeatureExtrudeSideControlAssumed,
    /// The prefix byte `1` before the operation of an Extrude is assumed to
    /// keep the fields behind it (DR-4586).
    FeatureExtrudePrefixByteAssumed,
    /// The byte `1` before the measurement word of a thin Extrude is assumed to
    /// keep the thin-wall block behind it (DR-4208B).
    FeatureExtrudeWallBlockFlagAssumed,
    FeatureExtrudeShapeTargetOrdinalAssumed,
    FeatureExtrudeOpaqueDistanceWordAssumed,
    FeatureExtrudeStartFaceAbsentAssumed,
    /// An Extrude starts in the plane through the vertex or the sketch point
    /// that its start group selects (DR-480).
    FeatureExtrudeStartPointAssumed,
    FeatureExtrudeStartOffsetDirectionAssumed,
    /// An Extrude whose stored profile normal is opposite to its Sketch runs to
    /// the side of its stored caps, against its signed distance (DR-4697).
    FeatureExtrudeDirectionByCapsAssumed,
    /// An Extrude whose stored profile normal is opposite to its Sketch is read
    /// along the Sketch: its caps decide no side, or the Sketch is not known to
    /// belong to its component (DR-4697).
    FeatureExtrudeOpposedNormalAssumed,
    FeatureExtrudeTargetOffsetAssumed,
    /// The places of the start and the targets of an Extrude do not settle its direction (DR-461).
    FeatureExtrudeTargetDirectionAssumed,
    /// The taper and the wall of each side of an Extrude whose two targets lie on
    /// one side of its start run to the target of that side (DR-4564).
    FeatureExtrudeSameSideShapeAssumed,
    FeatureExtrudeZeroSideTaperIgnored,
    FeatureExtrudeToolTaperAssumed,
    /// A member of an Extrude profile group beside a Sketch-profile operand is
    /// read as a source of the profile, or a wall location is read as a side of
    /// the Sketch regions or curves where the profile has further members.
    FeatureExtrudeProfileMemberAssumed,
    FeatureExtrudeProfileFaceOrderAssumed,
    FeatureExtrudeProfileFaceSearchCapped,
    FeatureExtrudeProfileCapFacesInferred,
    FeatureExtrudeProfileFaceSideAssumed,
    FeatureExtrudeProfileDeletedFacesInferred,
    FeatureExtrudeProfileFaceSetDisputed,
    FeatureExtrudeProfileFaceCurved,
    FeatureSketchProfileFlagsAssumed,
    FeatureUnevaluatedStateAssumed,
    FeatureNoResultActiveAssumed,
    FeatureStateByteAboveOne,
    FeatureHoleSuppressionConflict,
    FeatureHolePositionUnread,
    FeatureThreadSuppressionConflict,
    FeatureThreadSuppressionUnbound,
    FeatureThreadFlagFormAssumed,
    FeatureThreadFlagMarkedFormAssumed,
    FeatureProfileArrangementCapped,
    FeatureProfileJoinEnvelopeCapped,
    FeatureProfileCrossingRunsCapped,
    FeatureProfileDensificationCapped,
    FeatureProfileCrossingLoopCapped,
    FeatureProfileArrangementRegionAssumed,
    FeatureProfileAfterStateCapAssumed,
    FeatureProfileCrossingLoopAssumed,
    FeatureProfileCoincidentDirectionAssumed,
    FeatureProfileCoincidentBoundaryAssumed,
    FeatureProfileUnnamedSplitIgnored,
    FeatureProfileCrossingRunsAssumed,
    FeatureProfilePartialEntryAssumed,
    FeatureProfileArcBridgeAssumed,
    FeatureProfileLoopFlagsAssumed,
    FeatureProfileCutRegionsAssumed,
    FeatureProfileRegionIdentitiesStale,
    FeatureProfileRegionUnresolved,
    FeatureProfileWholeSketchAssumed,
    FeatureProfileMemberReferenceLost,
    FeatureProfileEntryKindAssumed,
    FeatureProfileTextGlyphsAssumed,
    FeatureProfileTextGlyphsNative,
    FeatureProfileIslandAbsenceAssumed,
    FeatureProfilePiecePartitionAssumed,
    FeatureProfileLaterCurveBoundaryAssumed,
    FeatureProfileRevolveAxisSideAssumed,
    FeatureProfileCoincidentCirclePieceAssumed,
    FeatureProfilePolylineSideAssumed,
    FeatureProfileCapOutlineAssumed,
    FeatureProfileCapCarrierAssumed,
    FeatureProfileCutFaceUnread,
    FeatureProfileShortestLoopAssumed,
    FeatureProfileHalfLineSpanAssumed,
    FeatureProfileHoleBoundaryInferred,
    FeatureProfileRegionHoleInferred,
    FeatureProfileRegionDivisionAssumed,
    FeatureProfileRegionDivisionSkipped,
    FeatureProfileUntypedLocalIdAssumed,
    FeatureProfileTransitionRegionAssumed,
    FeatureProfilePartsOutlineAssumed,
    FeatureProfileLengthenedLineAssumed,
    FeatureProfileLineDirectionAssumed,
    /// Extrude profile selections took the only area that the stored rings close
    /// when curves with another piece count bound it with other pieces or not
    /// at all, or the only area that every curve of a Sketch loop bounds when
    /// the curves run past their crossings.
    FeatureProfileChangedCurveAssumed,
    FeatureProfileBodyCircleRingsAssumed,
    /// An Extrude states the stored profiles of a spatial Sketch that its
    FeatureSpatialProfileTransitionAssumed,
    DeleteFaceFrameControlsAssumed,
    SurfaceDeleteFaceWidePrologueAssumed,
    FeatureSurfaceOffsetGroupOrdinalsAssumed,
    FeatureFormSourceUnavailable,
    FeatureFormDefinitionUnavailable,
    FeatureFormMembershipUnresolved,
    FeatureFormEmptyMembershipAssumed,
    FeatureFormLegacySerializerMembershipAssumed,
    FeatureFormLegacySerializerOrderAssumed,
    FeatureFormCageBindingAmbiguous,
    FeatureFormBodyReferencesPartialAssumed,
    FeatureFormBodyRegistrationUnsupported,
    FeatureFormReferenceTypeConflict,
    FeatureFormForeignReferenceUnresolved,
    FeatureFormTrackingOwnerConflict,
    FeatureFormTrackingRunUnresolved,
    FeatureFormTrackingFixedSlotsAssumed,
    FeatureFormSerializerReferenceUnresolved,
    FeatureFormMembershipConflict,
    /// A Scale scope stores what the specification states for no uniform or
    /// per-axis record; its members are read in the order of the stated records.
    FeatureScaleLayoutAssumed,
    FeatureScaleMatrixWordAssumed,
    FeatureScaleUnlistedGroupsAssumed,
    FeatureWorkAxisInputRolesUnchecked,
    FeatureWorkAxisRuleUnassigned,
    FeatureWorkAxisNormalAtPointRolesAssumed,
    FeatureWorkAxisEndpointToleranceAssumed,
    FeatureWorkAxisNonzeroParametersSolvedAssumed,
    FeatureWorkAxisPartialCarrierSolvedAssumed,
    FeatureWorkAxisTwoPointOperandsUnresolvedSolvedAssumed,
    FeatureWorkAxisTwoPointConflictSolvedAssumed,
    FeatureWorkAxisGeometryUnrepresentable,
    FeatureWorkAxisBindingUnresolved,
    FeatureWorkAxisLeadingBlockLayoutAssumed,
    FeatureWorkAxisUnsupportedVersionLegacyLayoutAssumed,
    FeatureWorkAxisLegacyLayoutAssumed,
    FeatureWorkAxisCandidatesUnresolved,
    FeatureWorkAxisInputNull,
    FeatureWorkAxisPartialLineNative,
    FeatureReverseNormalBodyUnverified,
    FeatureExtrudeParticipantBodyUnverified,
    FeatureReverseNormalLinkUnplaced,
    FeatureReverseNormalLinkShared,
    FeatureCombineToolExternalFinalStateAssumed,
    FeatureSilhouetteSplitPrefixUnparsed,
    /// A Rib or Web whose nonzero or unevaluated draft angle or root fillet
    /// radius stays in its native options (DR-1250).
    FeatureRibWallFinishNative,
    /// A Rib or Web with a set wall-control byte or a curve entry with flag `0`,
    /// whose effect is not established, reads as if the byte were `0` and the
    /// flag `1` (DR-1250).
    FeatureRibWallControlAssumed,
    ReplaceFaceFrameAssumed,
    ReplaceFaceIdentityAssumed,
    ReplaceFaceFlaggedPrefixWordAssumed,
    SurfaceUntrimFrameAssumed,
    SurfaceUntrimStoredLoopGroupsAssumed,
    SurfaceUntrimExtensionUnresolved,
    SurfaceUntrimNegativeExtensionAssumed,
    SurfaceUntrimPaddingAssumed,
    SurfaceUntrimTrailingIdentityAssumed,
    UnstitchFrameAssumed,
    UnstitchPrologueControlsAssumed,
    #[doc = "A Combine lacks a complete Boolean construction and remains typed as an unresolved Combine."]
    FeatureCombineMiddleListOmittedAssumed,
    FeatureCombineComponentDestinationAssumed,
    FeatureCombineNamedTailPrologueAssumed,
    FeatureCombineToolExternalBodyUnbound,
    FeatureCombineToolEntityUnbound,
    FeatureCombinePrologueAssumed,
    FeatureCombineOperationEntriesAssumed,
    FeatureCombineKeptToolsJoinAssumed,
    FeatureCombineKeptToolsCutAssumed,
    FeatureCombineOperandListRefused,
    FeatureCombineToolConsumptionAssumed,
    FeatureSplitFaceGroupsUnresolved,
    FeatureSplitFaceCarrierTypeAssumed,
    FeatureDirectionFrameAssumed,
    FeatureSplitFaceIndexedOperandAssumed,
    FeatureFixedFilletAssignmentNative,
    #[doc = "A Fillet selection has no decoded radius law or dimension."]
    #[doc = "Fillet source references do not establish complete dimensional bindings."]
    #[doc = "A structurally identified full-round Fillet has an unresolved center."]
    FeatureFilletSetListNative,
    FeatureExtrudeExtentNative,
    FeatureExtrudeTerminationMissing,
    FeatureRevolveLayoutAssumed,
    FeatureRevolveFrameUnmatched,
    FeatureMoveTransformAssumed,
    FeatureMoveTransformReferencesAssumed,
    FeatureMoveScopeReferencesAssumed,
    FeatureMoveFaceScopeReferencesAssumed,
    FeatureMoveFaceSelectionUnbound,
    FeatureMoveFaceTypeAssumed,
    FeatureMoveFaceTypeConflict,
    FeatureMoveFacePrologueAssumed,
    FeatureMoveFaceMatrixAssumed,
    FeatureMoveTransformModeAssumed,
    FeatureMoveTransformPrefixAssumed,
    FeatureMoveTransformIdentityAssumed,
    PositionEnvelopeUnparsed,
    PositionFrameAssumed,
    FeatureAlignMotionAssumed,
    FeatureAlignIdentityAssumed,
    FeatureModifyUnlistedGroupsAssumed,
    FeatureModifyTableAssumed,
    FeatureModifyStateAssumed,
    FeatureLoftSettingsAssumed,
    FeatureLoftListsUnresolved,
    FeatureLoftRailRoleAssumed,
    /// The merge flag of a four-flag `Loft` scope is read at the place that scope type version 9 gives it, in another version.
    FeatureLoftMergeFlagAssumed,
    /// The end conditions of a `Loft` scope are read at the place that scope type version 9 gives them, in another version.
    FeatureLoftEndConditionAssumed,
    FeatureLoftSectionAmbiguous,
    FeatureLoftSectionUnresolved,
    FeatureLoftPointUnresolved,
    FeatureSurfaceExtendMethodUnresolved,
    FeatureSplitToolExtensionUnresolved,
    FeatureSplitBodyFaceToolGroupAssumed,
    FeatureSplitToolFaceUnresolved,
    FeatureSplitSketchNormalAssumed,
    FeatureSelectionSketchOrBodyAssumed,
    /// A derive record that a feature links is read in the form that the
    /// version of its type, or of its base type, is assumed to select. The
    /// document that it names is read as the source of its derive, and a body
    /// element with the source identity of the root component element as a
    /// body in it. Records are read as naming one
    /// document, one of several definitions as that document, or none.
    FeatureDerivedSourceAssumed,
    FeatureSurfaceExtendDistanceNonpositive,
    FeatureSurfaceBoundaryFlagRecordAssumed,
    FeaturePathPatternFeatureSeedAssumed,
    FeaturePathPatternReorderedSettingsAssumed,
    FeaturePathPatternSettingsFrameAssumed,
    FeaturePathPatternStartPlacementAssumed,
    SurfaceRuledHeaderAssumed,
    SurfaceRuledInputAssumed,
    ThickenFrameAssumed,
    ThickenThicknessUnresolved,
    FeatureShellThicknessUnresolved,
    FeatureShellTableMembersAssumed,
    FeatureShellRemovedFacesAssumed,
    FeatureShellGroupRolesAssumed,
    FeatureTrimMemberTypeAssumed,
    FeatureBoundaryFillToolsAssumed,
    FeatureFaceOperandFallbackContradicted,
    FeatureFaceOperandFallbackReplacedByRecipeEdge,
    FeatureExtrudeTargetDisputed,
    FeaturePatternInstanceSearchCapped,
    BrepBlobUndecoded,
    MeshContainerUnjoined,
    MeshContainerUndecoded,
    MeshContainerMissing,
    MeshTextureUnresolved,
    MeshBodyUnjoined,
    MeshRecordUnjoined,
    MeshInlineFrameAssumed,
    MeshInlineCurrentAssumed,
    MeshInlineUndecoded,
    MeshAttributeNotTransferred,
    MeshGuidBytesUninterpreted,
    MeshComponentFlagUninterpreted,
    MeshOperationRecordsNative,
    MeshFaceGroupsAssumed,
    MeshBodyWordsNative,
    MeshCollectionWordsNative,
    MeshBodyBytesUninterpreted,
    MeshWrapperBytesUninterpreted,
    MeshOwnerBytesUninterpreted,
    MeshScopePrefixUninterpreted,
    XrefLineageDisagrees,
    XrefIdentityBlank,
    XrefPropertyUninterpreted,
    XrefArchiveIdentityDisagrees,
    XrefRedirectionFromLineage,
    XrefLineageAmbiguous,

    XrefPlacementUndecoded,
    XrefPlacementLeadingNullDiscriminatorAssumed,
    XrefPlacementLeadingTargetDiffersAssumed,
    XrefPlacementOrdinalPrefixOneAssumed,
    XrefPlacementPoseUnstated,
    XrefPlacementIdentityAssumed,
    XrefPlacementMetadataNative,
    XrefPlacementRoleUnbound,
    XrefPlacementCurrentPose,
    XrefCurrentPoseNative,
    XrefCurrentPoseAmbiguous,
    LocalOccurrenceCurrentPose,
    LocalOccurrenceCurrentPoseNative,
    LocalOccurrenceCurrentPoseAmbiguous,
    LocalOccurrencePathPose,
    LocalOccurrencePathPoseUnresolved,
    LocalOccurrencePathPoseDisagrees,
    LocalOccurrencePathPoseSuperseded,
    LocalOccurrencePathChainUnresolved,
    LocalOccurrencePathPoseInferred,
    LocalOccurrenceMarkedPreludeAssumed,
    LocalOccurrenceObjectPreludeAssumed,
    LocalOccurrencePathlessPreludeAssumed,
    LocalOccurrenceOrdinalPrefixOneAssumed,
    PlacementChildrenDiffer,
    InstanceReferenceShared,
    XrefContainedPose,
    XrefContainedPoseDisagrees,
    XrefContainedPoseNative,
    XrefOwnedPose,
    XrefOwnedPoseDisagrees,
    XrefOwnedPoseNative,
    XrefPlacementMetadataMissing,
    XrefPlacementSuperseded,
    XrefOwnerUnresolved,
    JointPlacedOccurrenceUnsolved,
    MeshVertexPrecisionReduced,
    BodylessDesignCarrier,
    EmptyDesign,
    DesignRecordsUntransferred,
    MeshOnlyDesignUntransferred,
    AssemblyComponentsExternal,
    DocumentTypeAssumed,
    NurbsSurfaceCarrier,
    SketchRegionBodyOmitted,
    NurbsCurveCarrier,
    SurfaceShapeNotDecoded,
    MeshSurfaceSentinel,
    ProceduralCurveUndecoded,
    ProceduralCurveApproximated,
    VertexToleranceWidened,
    SpringSupportPcurveUnresolved,
    LineEndpointOffCarrier,
    ProceduralSupportChartUnresolved,
    PcurveUndecoded,
    BlendSupportPartial,
    HelixAxisAssumed,
    IntersectionWayAssumed,
    BodyMapSelectorsOrdinalAssumed,
    BodyLinkLengthAssumed,
    PersistentSubentityTagUnreadable,
    BodyMembersUnreadable,
    SolvedRecordUntyped,
    MaterialNotTransferred,
    GeometryNotTransferred,
    TopologyNotTransferred,
    TopologyFaceBoundaryUnstated,
    TopologyFacesNotEmitted,
    MissingGeometryStream,
    XrefCycle,
    XrefMemberMissing,
    XrefMemberUndecoded,
    TsplineRecordUntyped,
    TsplineRadialMapUnresolved,
    TsplineSharpListAssumed,
    TsplineVertexWeightUntransferred,
    SourceDialectUnverified,
    WriterAppearancePropertiesOmitted,
    WriterProceduralReduced,
    WriterEdgeCurvesFitted,
    WriterPcurveOmitted,
    WriterSubdOmitted,
    WriterAssetOmitted,
    WriterParameterOmitted,
    WriterParameterToleranceOmitted,
    WriterSketchContentOmitted,
    WriterSketchSupportSubstituted,
    WriterConfigurationOmitted,
    WriterConfigurationReadBackUnread,
    WriterTessellationOmitted,
    WriterSourceAssociationOmitted,
    WriterBodyOmitted,
    WriterFaceOmitted,
    WriterGeometryOmitted,
    WriterEdgeRangeAssumed,
    WriterRollbackAssumed,
    WriterBodyDisplayAssumed,
    WriterAppearanceOmitted,
    WriterAppearanceGuidAllocated,
    KernelDialectUnverified,
    KernelCarrierUnparseable,
    KernelRecordsUnread,
    GeometrySharedPcurveUnitConflict,
    DialectLayerCollision,
    TextHeaderNoncanonical,
    KernelHeaderToleranceUnresolved,
    KernelHeaderMetadataUnresolved,
    ManifestMetadataUnresolved,
    ManifestAssetFolderInferred,
    ContainerDirectoryRecovered,
    UnindexedRecordsRetained,
    DesignIntentUndecoded,
    DesignIntentUnreadable,
    BodyDisplayNameAmbiguous,
    BodyMapUnread,
    BodyMapBlobUnmatched,
    BodySelectorAmbiguous,
    BodyOwnersUnread,
    BodyPresentationUnread,
    BodyVisibilityAmbiguous,
    BodyDisplayNameAssumed,
    BodyPresentationOwnerUnresolved,
    BodyPhysicalMaterialUnresolved,
    WorkPlaneDisplayNameAmbiguous,
    WorkPlaneDisplayNameUndecoded,
    ScopeTableUnread,
    WriterIntegerAsReal,
    WriterDesignRecordOmitted,
}
}

impl F3dLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::CamToolNumberReferenceAssumed => "cam.tool-number-reference-assumed",
            Self::CamStructureAssumed => "cam.structure-assumed",
            Self::CamSetupAssumed => "cam.setup-assumed",
            Self::CamToolReferenceLastAssumed => "cam.tool-reference-last-assumed",
            Self::CamNativeOnly => "cam.native-only",
            Self::CamDocumentUnreadable => "cam.document-unreadable",
            Self::CamSetupScopeUnresolved => "cam.setup-scope-unresolved",
            Self::CamSetupUnreadable => "cam.setup-unreadable",
            Self::CamOperationUnreadable => "cam.operation-unreadable",
            Self::CamToolUnreadable => "cam.tool-unreadable",
            Self::CamSelectionUnresolved => "cam.selection-unresolved",
            Self::CamStockOffsetModeUnread => "cam.stock-offset-mode-unread",
            Self::CamRecordFormUnread => "cam.record-form-unread",
            Self::CamParameterUnitUnread => "cam.parameter-unit-unread",
            Self::CamToolUnitAssumed => "cam.tool-unit-assumed",
            Self::CamToolUnitUnread => "cam.tool-unit-unread",
            Self::CamParameterConflict => "cam.parameter-conflict",
            Self::SceneOverrideRefused => "scene.override-refused",
            Self::SettingsUpAxisCopyAssumed => "settings.up-axis-copy-assumed",
            Self::SettingsUpAxisUnrecognized => "settings.up-axis-unrecognized",
            Self::SettingsUpAxisRecordUnreadable => "settings.up-axis-record-unreadable",
            Self::SettingsLengthUnitUnread => "settings.length-unit-unread",
            Self::SceneVisibilityNative => "scene.visibility-native",
            Self::SettingsUpAxisRecordZeroAssumed => "settings.up-axis-record-zero-assumed",
            Self::DraftPartingControlsPartial => "feature.draft-parting-controls-partial",
            Self::DraftNeutralAnchorAssumed => "feature.draft-neutral-anchor-assumed",
            Self::DraftSidesAssumed => "feature.draft-sides-assumed",
            Self::DraftEarlierControlAssumed => "feature.draft-earlier-control-assumed",
            Self::ContourVectorOwnerDistanceRoleAssumed => {
                "feature.contour-vector-owner-distance-role-assumed"
            }
            Self::ContourOwnerVectorDirectionAssumed => {
                "feature.contour-owner-vector-direction-assumed"
            }
            Self::ContourSettingsRuleReferenceAssumed => {
                "feature.contour-settings-rule-reference-assumed"
            }
            Self::ContourRuleRadiusAssumed => "feature.contour-rule-radius-assumed",
            Self::ContourMaterialScalarFactorAssumed => {
                "feature.contour-material-scalar-factor-assumed"
            }
            Self::SettingsLengthUnitCustomAssumed => "settings.length-unit-custom-assumed",
            Self::SettingsLengthUnitRecordZeroAssumed => "settings.length-unit-record-zero-assumed",
            Self::SettingsLengthUnitPrefixAssumed => "settings.length-unit-prefix-assumed",
            Self::ContourInlineThicknessAssumed => "feature.contour-inline-thickness-assumed",
            Self::ContourDistanceDatabaseUnitAssumed => {
                "feature.contour-distance-database-unit-assumed"
            }
            Self::ContourCachedOwnerDistanceAssumed => {
                "feature.contour-cached-owner-distance-assumed"
            }
            Self::UnfoldAllBendsFlagAssumed => "feature.unfold-all-bends-flag-assumed",
            Self::UnfoldMaterialScalarFactorAssumed => {
                "feature.unfold-material-scalar-factor-assumed"
            }
            Self::UnfoldSettingsRuleReferenceAssumed => {
                "feature.unfold-settings-rule-reference-assumed"
            }
            Self::BendStationaryRoleAssumed => "feature.bend-stationary-role-assumed",
            Self::BendLineOwnerOrderAssumed => "feature.bend-line-owner-order-assumed",
            Self::ConvertFaceOrderAssumed => "feature.convert-face-order-assumed",
            Self::ConvertRuleAssumed => "feature.convert-rule-assumed",
            Self::FilletCachedParameterAssumed => "feature.fillet-cached-parameter-assumed",
            Self::FilletParameterUnitAssumed => "feature.fillet-parameter-unit-assumed",
            Self::FeatureCachedParameterAssumed => "feature.cached-parameter-assumed",
            Self::FeatureParameterUnitAssumed => "feature.parameter-unit-assumed",
            Self::EdgeCachedParameterAssumed => "feature.edge-flange-cached-parameter-assumed",
            Self::EdgeParameterUnitAssumed => "feature.edge-flange-parameter-unit-assumed",
            Self::EdgeStoredRadiusInsideAssumed => {
                "feature.edge-flange-stored-radius-inside-assumed"
            }
            Self::EdgeSignedOffsetsAssumed => "feature.edge-flange-signed-offsets-assumed",
            Self::EdgeTangentDatumAssumed => "feature.edge-flange-tangent-datum-assumed",
            Self::SceneOverrideAmbiguous => "scene.override-ambiguous",
            Self::SceneOverrideUnbound => "scene.override-unbound",
            Self::SceneOverrideDocumentUnread => "scene.override-document-unread",
            Self::ScopeOwnerUnresolved => "scope.owner-unresolved",
            Self::ScopeOwnerPositionAssumed => "scope.owner-position-assumed",
            Self::ScopeOutputOwnerMismatch => "scope.output-owner-mismatch",
            Self::ScopeOutputOwnerUnresolved => "scope.output-owner-unresolved",
            Self::ScopeSketchOwnerMismatch => "scope.sketch-owner-mismatch",
            Self::OperationPoseApplied => "assembly.operation-table-pose",
            Self::OperationPoseVersionAssumed => "assembly.operation-table-version-assumed",
            Self::OperationPoseFrameAssumed => "assembly.operation-table-frame-assumed",
            Self::OperationPoseFlagsAssumed => "assembly.operation-table-flags-assumed",
            Self::OperationPoseDisagrees => "assembly.operation-table-pose-disagrees",
            Self::OperationPoseNative => "assembly.operation-table-pose-native",
            Self::OperationPoseSuperseded => "assembly.operation-table-pose-superseded",
            Self::DimensionCompanionUntyped => "dimension.companion-untyped",
            Self::DimensionPairedFlagAssumed => "dimension.paired-flag-assumed",
            Self::DimensionCompanionRelationAssumed => "dimension.companion-relation-assumed",
            Self::DimensionFrameRelationAssumed => "dimension.frame-relation-assumed",
            Self::BodyReferenceTailUntyped => "body-reference.tail-untyped",
            Self::BodyRecipeSerializationFormAssumed => "body-recipe.serialization-form-assumed",
            Self::PlacementConstructionUntyped => "placement.construction-untyped",
            Self::WorkPlaneFrameUnbound => "work-plane.frame-unbound",
            Self::WorkPlaneInferredAxisAssumed => "work-plane.inferred-axis-assumed",
            Self::JointOriginInferredAxisAssumed => "joint-origin.inferred-axis-assumed",
            Self::WorkPlaneConstructionUnread => "work-plane.construction-unread",
            Self::WorkPlaneThreePointUnchecked => "work-plane.three-point-unchecked",
            Self::WorkPlaneOffsetParentUnread => "work-plane.offset-parent-unread",
            Self::WorkPlaneOffsetParentInferred => "work-plane.offset-parent-inferred",
            Self::WorkPlaneInputRolesUnchecked => "work-plane.input-roles-unchecked",
            Self::WorkPlaneEdgeListAssumed => "work-plane.edge-list-assumed",
            Self::CylinderPlacementUnbound => "feature.cylinder-placement-unbound",
            Self::CylinderLocalFrameAssumed => "feature.cylinder-local-frame-assumed",
            Self::CylinderBodiesUnparsed => "feature.cylinder-bodies-unparsed",
            Self::SpherePrefixFramingAssumed => "feature.sphere-prefix-framing-assumed",
            Self::SpherePlacementFlagsAssumed => "feature.sphere-placement-flags-assumed",
            Self::SphereLocalMatrixFramingAssumed => "feature.sphere-local-matrix-framing-assumed",
            Self::SphereLocalFrameAssumed => "feature.sphere-local-frame-assumed",
            Self::SpherePlacementFrameAssumed => "feature.sphere-placement-frame-assumed",
            Self::SphereDiameterOwnerAssumed => "feature.sphere-diameter-owner-assumed",
            Self::SphereDiameterSourceAssumed => "feature.sphere-diameter-source-assumed",
            Self::TorusPlacementFrameAssumed => "feature.torus-placement-frame-assumed",
            Self::TorusPlacementFlagsAssumed => "feature.torus-placement-flags-assumed",
            Self::TorusLocalFrameAssumed => "feature.torus-local-frame-assumed",
            Self::TorusPositionAssumed => "feature.torus-position-assumed",

            Self::ConstructionTrackingPathUntyped => "feature.tracking-path-untyped",
            Self::ConstructionClosingFlagAssumed => "feature.construction-closing-flag-assumed",
            Self::SketchFixedPointAssumed => "sketch.fixed-point-assumed",
            Self::SketchCurveTailConstructionAssumed => "sketch.curve-tail-construction-assumed",
            Self::SketchSplineLayoutAssumed => "sketch.spline-layout-assumed",
            Self::SketchTypedReferenceCurveAssumed => "sketch.typed-reference-curve-assumed",
            Self::SketchFixedLineAssumed => "sketch.fixed-line-assumed",
            Self::SketchFixedArcAssumed => "sketch.fixed-arc-assumed",
            Self::SketchOriginAssumed => "sketch.origin-assumed",
            Self::SketchPlacementUnitAssumed => "sketch.placement-unit-assumed",
            Self::SketchOffsetOneOperandAssumed => "sketch.offset-one-operand-assumed",
            Self::ChamferEdgeRoleAssumed => "feature.chamfer-edge-role-assumed",
            Self::ChamferFixedFaceGroupAssumed => "feature.chamfer-fixed-face-group-assumed",
            Self::ChamferReferenceFaceAssumed => "feature.chamfer-reference-face-assumed",
            Self::ChamferAngleReferenceAssumed => "feature.chamfer-angle-reference-assumed",
            Self::ChamferTangentChainAssumed => "feature.chamfer-tangent-chain-assumed",
            Self::ChamferParameterValueAssumed => "feature.chamfer-parameter-value-assumed",
            Self::ChamferParameterUnitAssumed => "feature.chamfer-parameter-unit-assumed",
            Self::CoilTargetMembersAssumed => "feature.coil-target-members-assumed",
            Self::CoilShortControlsAssumed => "feature.coil-short-controls-assumed",
            Self::CoilSupportSelectionAssumed => "feature.coil-support-selection-assumed",
            Self::CoilInferredAxisAssumed => "feature.coil-inferred-axis-assumed",
            Self::CoilSupportRefusedAssumed => "feature.coil-support-refused-assumed",
            Self::ConfigurationMemberUnassigned => "configuration.member-unassigned",
            Self::ConfigurationRuleUnbound => "configuration.rule-unbound",
            Self::ConfigurationActiveRowUnbound => "configuration.active-row-unbound",
            Self::ActComponentLinkUnresolved => "assembly.act-component-link-unresolved",
            Self::LocalOccurrenceUnplaced => "assembly.local-occurrence-unplaced",
            Self::LocalOccurrenceOwnerUnbound => "assembly.local-occurrence-owner-unbound",
            Self::ComponentBodyOwnerFallback => "assembly.component-body-owner-fallback",
            Self::ComponentBodyOwnerPlacementAgreed => {
                "assembly.component-body-owner-placement-agreed"
            }
            Self::StoredFrameOccurrence => "assembly.stored-frame-occurrence",
            Self::LocalOccurrenceInstanceNameAssumed => {
                "assembly.local-occurrence-instance-name-assumed"
            }
            Self::LocalOccurrenceCarrierAssumed => "assembly.local-occurrence-carrier-assumed",
            Self::LocalOccurrenceSourceFrameAssumed => {
                "assembly.local-occurrence-source-frame-assumed"
            }
            Self::ComponentBodyOwnerUnresolved => "assembly.component-body-owner-unresolved",
            Self::ComponentBodyOwnerRosterAssumed => "assembly.component-body-owner-roster-assumed",
            Self::LocalOccurrenceOwnerCycle => "assembly.local-occurrence-owner-cycle",
            Self::LocalOccurrenceExpansionLimit => "assembly.local-occurrence-expansion-limit",
            Self::FeatureOccurrencePathUnresolved => "feature.occurrence-path-unresolved",
            Self::SketchOwnerUnresolved => "sketch.component-owner-unresolved",
            Self::SketchNameComposedFromFeatureOrdinal => {
                "sketch.name-composed-from-feature-ordinal"
            }
            Self::FeatureConstructionNameComposed => "feature.construction-name-composed",
            Self::SketchMembershipConflict => "sketch.membership-conflict",
            Self::SketchFolderClosingReference => "sketch.folder-closing-reference",
            Self::SketchFolderUnprojected => "sketch.folder-unprojected",
            Self::SketchContainerHeaderUnrecognized => "sketch.container-header-unrecognized",
            Self::SketchGeometryGroupMemberUnlisted => "sketch.geometry-group-member-unlisted",
            Self::SketchGeometryGroupMemberUnbacklinked => {
                "sketch.geometry-group-member-unbacklinked"
            }
            Self::ComponentInsertUnplaced => "assembly.component-insert-unplaced",
            Self::ComponentInsertCurrentPoseAssumed => {
                "assembly.component-insert-current-pose-assumed"
            }
            Self::ComponentInsertOrderUnknown => "assembly.component-insert-order-unknown",
            Self::ComponentInsertContainerAssumed => "assembly.component-insert-container-assumed",
            Self::ComponentDefinitionRevised => "assembly.component-definition-revised",
            Self::ComponentPropertiesUnread => "assembly.component-properties-unread",
            Self::ComponentPropertyUnassigned => "assembly.component-property-unassigned",
            Self::ComponentPropertiesUnplaced => "assembly.component-properties-unplaced",
            Self::ComponentNamingSpaceUnbound => "assembly.component-naming-space-unbound",
            Self::ComponentReferenceContextAssumed => {
                "assembly.component-reference-context-assumed"
            }
            Self::RootInstanceDefinitionUnbound => "assembly.root-instance-definition-unbound",
            Self::SavedFreeEdgeBodyUnowned => "assembly.saved-free-edge-body-unowned",
            Self::LocalOccurrenceEnvelopeNative => "assembly.local-occurrence-envelope-native",
            Self::OccurrenceVisibilityNative => "assembly.occurrence-visibility-native",
            Self::RemovedOccurrenceSuppressed => "assembly.removed-occurrence-suppressed",
            Self::RemovedOccurrenceAssumed => "assembly.removed-occurrence-assumed",
            Self::RemovedOccurrenceNative => "assembly.removed-occurrence-native",
            Self::LocalComponentPathNative => "assembly.local-component-path-native",
            Self::LocalOccurrenceSourceUnregistered => {
                "assembly.local-occurrence-source-unregistered"
            }
            Self::LocalOccurrenceEnvelopeSuperseded => {
                "assembly.local-occurrence-envelope-superseded"
            }
            Self::LocalOccurrenceTypeUnregistered => "assembly.local-occurrence-type-unregistered",
            Self::AssemblyAlignmentPartial => "assembly.alignment-partial",
            Self::AssemblyJointOriginEnvelopeMatrixDiscarded => {
                "assembly.joint-origin-envelope-matrix-discarded"
            }
            Self::AssemblyJointOriginFramesDisagree => "assembly.joint-origin-frames-disagree",
            Self::AssemblyJointOriginIdentityMarkerDiscarded => {
                "assembly.joint-origin-identity-marker-discarded"
            }
            Self::AssemblyLinkedMemberUnjoined => "assembly.linked-member-unjoined",
            Self::AssemblyJointUnprojected => "assembly.joint-unprojected",
            Self::AssemblyJointMotionUndecoded => "assembly.joint-motion-undecoded",
            Self::AssemblyJointRestUnprojected => "assembly.joint-rest-unprojected",
            Self::AssemblyDesignJointUnprojected => "assembly.design-joint-unprojected",
            Self::AssemblyRigidGroupMajorityAssumed => "assembly.rigid-group-majority-assumed",
            Self::AssemblyRigidGroupMemberUnplaced => "assembly.rigid-group-member-unplaced",
            Self::AssemblyRigidJointAssumed => "assembly.rigid-joint-assumed",
            Self::AssemblyRigidGroupAssumed => "assembly.rigid-group-assumed",
            Self::AssemblyJointOwnerUnread => "assembly.joint-owner-unread",
            Self::AssemblyRigidGroupComponentOmitted => "assembly.rigid-group-component-omitted",
            Self::AssemblyRigidGroupOriginUnplaced => "assembly.rigid-group-origin-unplaced",
            Self::AssemblyJointActivationAssumed => "assembly.joint-activation-assumed",
            Self::AssemblyMotionLinkDirectionAssumed => "assembly.motion-link-direction-assumed",
            Self::AssemblyJointStateNative => "assembly.joint-state-native",
            Self::AssemblyRigidGroupLightBulbAssumed => "assembly.rigid-group-light-bulb-assumed",
            Self::AssemblyOccurrencePinNative => "assembly.occurrence-pin-native",
            Self::AssemblyOccurrencePinStateAssumed => "assembly.occurrence-pin-state-assumed",
            Self::OccurrenceVisibilityOrderAssumed => {
                "assembly.occurrence-visibility-order-assumed"
            }
            Self::AssemblyOccurrencePinFrameNative => "assembly.occurrence-pin-frame-native",
            Self::AssemblyJointSuppressionConflict => "assembly.joint-suppression-conflict",
            Self::AssemblyJointSuppressionAssumed => "assembly.joint-suppression-assumed",
            Self::AssemblyTailMarkerAssumed => "assembly.tail-marker-assumed",
            Self::AssemblyNoResultPathsAssumed => "assembly.no-result-paths-assumed",
            Self::AssemblyJointMotionAssumedRigid => "assembly.joint-motion-assumed-rigid",
            Self::AssemblyJointAngularLimitsNative => "assembly.joint-angular-limits-native",
            Self::AssemblyJointLimitsUnread => "assembly.joint-limits-unread",
            Self::AssemblyJointLimitsAssumed => "assembly.joint-limits-assumed",
            Self::AssemblyJointOffsetAssumed => "assembly.joint-offset-assumed",
            Self::AssemblyJointDriveNative => "assembly.joint-drive-native",
            Self::AssemblyJointMotionRecordAssumed => "assembly.joint-motion-record-assumed",
            Self::AssemblyJointMotionRecordUnbound => "assembly.joint-motion-record-unbound",
            Self::AssemblyOperandPathPairsNative => "assembly.operand-path-pairs-native",
            Self::AssemblyRootPathIdentitiesNative => "assembly.root-path-identities-native",
            Self::AssemblyOperandDescentAmbiguous => "assembly.operand-descent-ambiguous",
            Self::AssemblyOperandDescentUnresolved => "assembly.operand-descent-unresolved",
            Self::AssemblyMemberJointPlacementBound => "assembly.member-joint-placement-bound",
            Self::AssemblyJointSourceBindingAssumed => "assembly.joint-source-binding-assumed",
            Self::AssemblyConnectorOperandsAssumed => "assembly.connector-operands-assumed",
            Self::AssemblyGeometricLinearAssumed => "assembly.geometric-linear-assumed",
            Self::AssemblyGeometricAlignmentNative => "assembly.geometric-alignment-native",
            Self::AssemblyGeometricAngleSenseAssumed => "assembly.geometric-angle-sense-assumed",
            Self::AssemblyGeometricOperandPoseAssumed => "assembly.geometric-operand-pose-assumed",
            Self::AssemblyMotionBindingAssumed => "assembly.motion-binding-assumed",
            Self::AssemblyAdditionalOwnerMotionAssumed => {
                "assembly.additional-owner-motion-assumed"
            }
            Self::AssemblyTailSlotUnverified => "assembly.tail-slot-unverified",
            Self::AssemblyScopeGrammarUnread => "assembly.scope-grammar-unread",
            Self::AssemblyJointClaimedTwice => "assembly.joint-claimed-twice",
            Self::AssemblyOperandNestedPathRetained => "assembly.operand-nested-path-retained",
            Self::AssemblyLocatorPrefixFrameAssumed => "assembly.locator-prefix-frame-assumed",
            Self::AssemblyOperandPathWordAssumed => "assembly.operand-path-word-assumed",
            Self::DrawingDocumentOmitted => "drawing.document-omitted",
            Self::HistoryBindingBudgetExceeded => "history.binding-budget-exceeded",
            Self::HistoryBindingWorkExceeded => "history.binding-work-exceeded",
            Self::RecipeSideSearchBudgetExceeded => "feature.recipe-search-budget-exceeded",
            Self::FeatureFaceRecipeDesignReferenceStaleAssumed => {
                "feature.face-recipe-design-reference-stale-assumed"
            }
            Self::FeatureOffsetFacesCandidatesAssumed => "feature.offset-faces-candidates-assumed",
            Self::FeatureSurfaceDeleteFaceFirstOperandAssumed => {
                "feature.surface-delete-face-first-operand-assumed"
            }
            Self::FeatureSurfaceDeleteFaceUnconfirmed => "feature.surface-delete-face-unconfirmed",
            Self::FeatureDeleteFaceKeptCandidateDropped => {
                "feature.delete-face-kept-candidate-dropped"
            }
            Self::FeatureDeleteFaceUnconfirmed => "feature.delete-face-unconfirmed",
            Self::FeatureDeleteFaceTransitionFacesAssumed => {
                "feature.delete-face-transition-faces-assumed"
            }
            Self::FeatureFaceRecipePriorFeatureAssumed => {
                "feature.face-recipe-prior-feature-assumed"
            }
            Self::FeatureFaceRecipeFeatureSideAssumed => "feature.face-recipe-feature-side-assumed",
            Self::FeatureExtrudeTerminationChangedSupportAssumed => {
                "feature.extrude-termination-changed-support-assumed"
            }
            Self::FeatureExtrudeFaceRecipeEveryNameAssumed => {
                "feature.extrude-face-recipe-every-name-assumed"
            }
            Self::FeatureExtrudeFaceRecipeBoundFaceAssumed => {
                "feature.extrude-face-recipe-bound-face-assumed"
            }
            Self::FeatureFaceRecipeOwnNameAssumed => "feature.face-recipe-own-name-assumed",
            Self::FeatureExtrudeTargetCandidateAssumed => {
                "feature.extrude-target-candidate-assumed"
            }
            Self::FeatureExtrudeLimitFaceUnresolved => "feature.extrude-limit-face-unresolved",
            Self::FeatureShellRemovedFaceUnresolved => "feature.shell-removed-face-unresolved",
            Self::FeatureDatumElementUnresolved => "feature.datum-element-unresolved",
            Self::FeatureDatumRecipeAssumed => "feature.datum-recipe-assumed",
            Self::FeatureDatumReferencedFaceAssumed => "feature.datum-referenced-face-assumed",
            Self::FeatureDecalTargetAssumed => "feature.decal-target-assumed",
            Self::FaceRecipeMatchWorkExceeded => "feature.face-recipe-work-exceeded",
            Self::HistoryRecordFramingFailed => "history.record-framing-failed",
            Self::DesignBodyBindingUnresolved => "design.body-binding-unresolved",
            Self::HistoryOnlyBodyOmitted => "design.history-only-body-omitted",
            Self::ConsumedBodyEndAssumed => "design.consumed-body-end-assumed",
            Self::FlaggedBaseFeatureBodySelected => "design.flagged-base-feature-body-selected",
            Self::ReferenceImageFlagAssumed => "appearance.reference-image-flag-assumed",
            Self::DecalPlacementLayoutAssumed => "appearance.decal-placement-layout-assumed",
            Self::DecalPlacementNormalAssumed => "appearance.decal-placement-normal-assumed",
            Self::DecalPlacementOrientationAssumed => {
                "appearance.decal-placement-orientation-assumed"
            }
            Self::DecalImageUnresolved => "appearance.decal-image-unresolved",
            Self::CanvasImageUnresolved => "appearance.canvas-image-unresolved",
            Self::DecalDefinitionUnresolved => "appearance.decal-definition-unresolved",
            Self::BodyOpacityNative => "appearance.body-opacity-native",
            Self::BodyDisplayAssumed => "appearance.body-display-assumed",
            Self::BodyOverridePrecedenceAssumed => "appearance.body-override-precedence-assumed",
            Self::OccurrenceAppearanceNative => "appearance.occurrence-appearance-native",
            Self::OccurrenceAppearanceAssumed => "appearance.occurrence-appearance-assumed",
            Self::ExtrudeScopeColorOmitted => "appearance.extrude-scope-color-omitted",
            Self::VisualTokenAssumed => "appearance.visual-token-assumed",
            Self::BodyOverrideSuperseded => "appearance.body-override-superseded",
            Self::EdgeReferenceLostUnrepaired => "feature.edge-reference-lost",
            Self::FeatureEdgeGroupMembersLost => "feature.edge-group-members-lost",
            Self::FeatureHistoryBodyBounded => "feature.history-body-bounded",
            Self::FeatureHistoryBodyUndecoded => "feature.history-body-undecoded",
            Self::FeatureBodyHistoryIncomplete => "feature.body-history-incomplete",
            Self::FeatureBodyHistoryOwnerUnresolved => "feature.body-history-owner-unresolved",
            Self::FeatureBodyHistoryUnread => "feature.body-history-unread",
            Self::FeatureOwnedBodyPairingAssumed => "feature.owned-body-pairing-assumed",
            Self::FeatureMeshImportStateAssumed => "feature.mesh-import-state-assumed",
            Self::FeatureDerivedInstanceComponentInsertAssumed => {
                "feature.derived-instance-component-insert-assumed"
            }
            Self::ComponentInsertLegacyFrameAssumed => "assembly.legacy-insert-frame-assumed",
            Self::FeatureComponentInsertMembershipAssumed => {
                "feature.component-insert-membership-assumed"
            }
            Self::FeatureComponentInsertAmbiguous => "feature.component-insert-ambiguous",
            Self::FeatureComponentInsertFrameFormAssumed => {
                "feature.component-insert-frame-form-assumed"
            }
            Self::FeatureComponentInsertKeyAssumed => "feature.component-insert-key-assumed",
            Self::FeatureDerivedInstanceSourcesUnresolved => {
                "feature.derived-instance-sources-unresolved"
            }
            Self::FeatureDerivedInstanceCarrierPlacementAssumed => {
                "feature.derived-instance-carrier-placement-assumed"
            }
            Self::FeatureDerivedInstanceUnplacedSuppressed => {
                "feature.derived-instance-unplaced-suppressed"
            }
            Self::FeatureOccurrenceSuppressionAssumed => "feature.occurrence-suppression-assumed",
            Self::FeatureDerivedInstanceScopePlacementAssumed => {
                "feature.derived-instance-scope-placement-assumed"
            }
            Self::FeatureDerivedInstanceContextTransformAssumed => {
                "feature.derived-instance-context-transform-assumed"
            }
            Self::FeatureDerivedInstancePlacementUnrepresentable => {
                "feature.derived-instance-placement-unrepresentable"
            }
            Self::FeatureDerivedInstanceDefinitionUnresolved => {
                "feature.derived-instance-definition-unresolved"
            }
            Self::FeaturePasteSourcesUnresolved => "feature.paste-sources-unresolved",
            Self::FeatureTimelineOwnerCompeting => "feature.timeline-owner-competing",
            Self::FeatureTimelineNullSlotAssumed => "feature.timeline-null-slot-assumed",
            Self::FeatureTimelineOwnerUnpaired => "feature.timeline-owner-unpaired",
            Self::FeatureOrderUnread => "feature.order-unread",
            Self::FeaturePatternFeatureSeedSubstituted => {
                "feature.pattern-feature-seed-substituted"
            }
            Self::FeatureMirrorPlaneWorkPlaneAssumed => "feature.mirror-plane-work-plane-assumed",
            Self::FeatureMirrorPlaneFrameAssumed => "feature.mirror-plane-frame-assumed",
            Self::FeatureMirrorOriginPlaneFrameAssumed => {
                "feature.mirror-origin-plane-frame-assumed"
            }
            Self::FeatureMirrorWorkPlaneFrameAssumed => "feature.mirror-work-plane-frame-assumed",
            Self::FeatureMirrorPlaneStoredFrameAssumed => {
                "feature.mirror-plane-stored-frame-assumed"
            }
            Self::FeatureMirrorPlaneResultAssumed => "feature.mirror-plane-result-assumed",
            Self::FeatureMirrorPlaneUnresolved => "feature.mirror-plane-unresolved",
            Self::FeatureRevolveAxisStoredLineAssumed => "feature.revolve-axis-stored-line-assumed",
            Self::FeatureRevolvePlaneWorkPlaneAssumed => "feature.revolve-plane-work-plane-assumed",
            Self::FeatureRevolveAxisSenseAssumed => "feature.revolve-axis-sense-assumed",
            Self::FeatureRevolveAxisTransitionAssumed => "feature.revolve-axis-transition-assumed",
            Self::FeatureCircularPatternControlsAssumed => {
                "feature.circular-pattern-controls-assumed"
            }
            Self::FeaturePatternAxisComponentAssumed => "feature.pattern-axis-component-assumed",
            Self::FeaturePatternPayloadSeedUnconfirmed => {
                "feature.pattern-payload-seed-unconfirmed"
            }
            Self::FeatureRectangularPatternDistanceFormAssumed => {
                "feature.rectangular-pattern-distance-form-assumed"
            }
            Self::FeaturePatternOptimizedComputeAssumed => {
                "feature.pattern-optimized-compute-assumed"
            }
            Self::FeatureRectangularPatternDirectionTwoRecordAssumed => {
                "feature.rectangular-pattern-direction-two-record-assumed"
            }
            Self::FeatureCircularPatternAxisLinksNative => {
                "feature.circular-pattern-axis-links-native"
            }
            Self::FeatureRectangularPatternDirectionLinksNative => {
                "feature.rectangular-pattern-direction-links-native"
            }
            Self::FeatureRectangularPatternConstructionNative => {
                "feature.rectangular-pattern-construction-native"
            }
            Self::FeatureDesignOperandOmitted => "feature.design-operand-omitted",
            Self::FeatureParameterValueUnbound => "feature.parameter-value-unbound",
            Self::FeatureDesignOperandNative => "feature.design-operand-native",
            Self::FeatureSelectionReferenceLost => "feature.selection-reference-lost",
            Self::FeatureDeriveSourceVersionAssumed => "feature.derive-source-version-assumed",
            Self::FeatureBodyTailUnbound => "feature.body-tail-unbound",
            Self::FeatureOperandSetIncomplete => "feature.operand-set-incomplete",
            Self::FeaturePickStateUnstored => "feature.pick-state-unstored",
            Self::FeatureBodyTailSlotAssumed => "feature.body-tail-slot-assumed",
            Self::FeatureConsumedBodySlotAssumed => "feature.consumed-body-slot-assumed",
            Self::FeatureWorkingBodySlotAssumed => "feature.working-body-slot-assumed",
            Self::FeatureBodyDesignLinkAssumed => "feature.body-design-link-assumed",
            Self::FeatureNativeValueOmitted => "feature.native-value-omitted",
            Self::FeatureExtrudePrologueUnparsed => "feature.extrude-prologue-unparsed",
            Self::FeatureExtrudeWallBlockUnparsed => "feature.extrude-wall-block-unparsed",
            Self::FeatureRectangularPatternDirectionRecordDisagrees => {
                "feature.rectangular-pattern-direction-record-disagrees"
            }
            Self::FeatureOutputStateChainUnbound => "feature.output-state-chain-unbound",
            Self::FeatureOutputBodyUnbound => "feature.output-body-unbound",
            Self::FeatureSweepPathUnresolved => "feature.sweep-path-unresolved",
            Self::FeatureSweepResultModeInferred => "feature.sweep-result-mode-inferred",
            Self::FeatureSweepRailTurnAssumed => "feature.sweep-rail-turn-assumed",
            Self::FeaturePipePathParameterizationAssumed => {
                "feature.pipe-path-parameterization-assumed"
            }
            Self::SurfacePatchInteriorConstraintAssumed => {
                "feature.surface-patch-interior-constraint-assumed"
            }
            Self::SurfacePatchUnnamedGroupsAssumedInactive => {
                "feature.surface-patch-unnamed-groups-assumed-inactive"
            }
            Self::SurfacePatchUnorderedReferenceRunsAssumed => {
                "feature.surface-patch-unordered-reference-runs-assumed"
            }
            Self::FeatureBoxOffsetFrameAssumed => "feature.box-offset-frame-assumed",
            Self::FeatureBoxSupportFrameAssumed => "feature.box-support-frame-assumed",
            Self::FeatureBoxSupportFlagsAssumed => "feature.box-support-flags-assumed",
            Self::FeatureDefinitionIncomplete => "feature.definition-incomplete",
            Self::ThreadFullLengthAssumed => "feature.thread-full-length-assumed",
            Self::ThreadEndAssumed => "feature.thread-end-assumed",
            Self::ThreadModeledFlagAssumed => "feature.thread-modeled-flag-assumed",
            Self::ThreadModeledEntriesAbsent => "feature.thread-modeled-entries-absent",
            Self::ThreadDetailNative => "feature.thread-detail-native",
            Self::ThreadFaceRadiusAboveMajorAssumed => {
                "feature.thread-face-radius-above-major-assumed"
            }
            Self::ThreadHoleNative => "feature.thread-hole-native",
            Self::ThreadConstructionUnresolved => "feature.thread-construction-unresolved",
            Self::SheetThicknessUnruled => "feature.sheet-thickness-unruled",
            Self::SheetMetalRuleControlsNative => "feature.sheet-metal-rule-controls-native",
            Self::SheetMetalRuleValuesAssumed => "feature.sheet-metal-rule-values-assumed",
            Self::SheetMetalRuleReliefAssumed => "feature.sheet-metal-rule-relief-assumed",
            Self::SheetMetalSettingsMaskOrderAssumed => {
                "feature.sheet-metal-settings-mask-order-assumed"
            }
            Self::SheetMetalSettingsSlotRoleAssumed => {
                "feature.sheet-metal-settings-slot-role-assumed"
            }
            Self::SheetMetalScopeScalarNotThickness => {
                "feature.sheet-metal-scope-scalar-not-thickness"
            }
            Self::HemEarlierFrameAssumed => "feature.hem-earlier-frame-assumed",
            Self::HemFormAssumed => "feature.hem-form-assumed",
            Self::BaseFlangeSideAssumed => "feature.base-flange-side-assumed",
            Self::EmbossControlsNative => "feature.emboss-controls-native",
            Self::FeatureShellAuxiliaryReferencesNative => {
                "feature.shell-auxiliary-references-native"
            }
            Self::EmbossPrefixUnparsed => "feature.emboss-prefix-unparsed",
            Self::EmbossDepthSignAssumed => "feature.emboss-depth-sign-assumed",
            Self::EmbossScalarOwnerAssumed => "feature.emboss-scalar-owner-assumed",
            Self::MeshSourceWholeBodyAssumed => "feature.mesh-source-whole-body-assumed",
            Self::MeshCutSideAssumed => "feature.mesh-cut-side-assumed",
            Self::MeshCombineVersionAssumed => "feature.mesh-combine-version-assumed",
            Self::AlignOperandsUnresolved => "feature.align-operands-unresolved",
            Self::AlignEnvelopeUnparsed => "feature.align-envelope-unparsed",
            Self::AlignConstructionUnparsed => "feature.align-construction-unparsed",
            Self::FeatureScopePayloadUninterpreted => "feature.scope-payload-uninterpreted",
            Self::FeatureFilletSetConflict => "feature.fillet-set-conflict",
            Self::FeatureChamferSetConflict => "feature.chamfer-set-conflict",
            Self::FeatureChamferSetLayoutAssumed => "feature.chamfer-set-layout-assumed",
            Self::FeatureChamferSetListUnread => "feature.chamfer-set-list-unread",
            Self::FeatureScopeEnvelopeSuperseded => "feature.scope-envelope-superseded",
            Self::FeatureScopeEnvelopeUnparsed => "feature.scope-envelope-unparsed",
            Self::FeaturePointDirectionInputsUnrepresented => {
                "feature.point-direction-inputs-unrepresented"
            }
            Self::HoleParametersIndependentAssumed => "feature.hole-parameters-independent-assumed",
            Self::HoleExtentLeadingWordAssumed => "feature.hole-extent-leading-word-assumed",
            Self::HoleThroughAllBodyFaceAssumed => "feature.hole-through-all-body-face-assumed",
            Self::HoleParticipantBodyUnverified => "feature.hole-participant-body-unverified",
            Self::HoleThroughAllAssumed => "feature.hole-through-all-assumed",
            Self::HoleTerminationUnresolved => "feature.hole-termination-unresolved",
            Self::HoleStartFaceAssumed => "feature.hole-start-face-assumed",
            Self::HoleEdgeFractionAssumed => "feature.hole-edge-fraction-assumed",
            Self::HoleDirectionControlAssumed => "feature.hole-direction-control-assumed",
            Self::HoleThreadMinorDiameterAssumed => "feature.hole-thread-minor-diameter-assumed",
            Self::HoleTappedDiameterStored => "feature.hole-tapped-diameter-stored",
            Self::HoleTaperTappedBoreCylindrical => "feature.hole-taper-tapped-bore-cylindrical",
            Self::FeatureBaseFeatureNullFlagAssumed => "feature.base-feature-null-flag-assumed",
            Self::FeatureBaseFeatureSuffixRunOrderAssumed => {
                "feature.base-feature-suffix-run-order-assumed"
            }
            Self::FeatureBaseFeatureStateBodyAssumed => "feature.base-feature-state-body-assumed",
            Self::FeatureFilletPaddingAssumed => "feature.fillet-padding-assumed",
            Self::FeatureFilletSetVersionAssumed => "feature.fillet-set-version-assumed",
            Self::FeatureFilletRunFlagUnread => "feature.fillet-run-flag-unread",
            Self::FeatureFilletFullRoundFieldsOpen => "feature.fillet-full-round-fields-open",
            Self::FeatureFilletFullRoundGroupUnlistedAssumed => {
                "feature.fillet-full-round-group-unlisted-assumed"
            }
            Self::FeatureFilletFullRoundCenterPointAssumed => {
                "feature.fillet-full-round-center-point-assumed"
            }
            Self::FeatureFilletMidpointOrderAssumed => "feature.fillet-midpoint-order-assumed",
            Self::FeatureFilletOffsetSideAssumed => "feature.fillet-offset-side-assumed",
            Self::FeatureFilletSetFlagAssumed => "feature.fillet-set-flag-assumed",
            Self::FeatureFilletMemberEdgeOrderAssumed => "feature.fillet-member-edge-order-assumed",
            Self::FeatureFilletSetInputUnresolved => "feature.fillet-set-input-unresolved",
            Self::HoleStandardSizingAssumed => "feature.hole-standard-sizing-assumed",
            Self::FeatureScopeUnprojected => "feature.scope-unprojected",
            Self::ParameterUnprojected => "parameter.unprojected",
            Self::ParameterTrailerFlagUninterpreted => "parameter.trailer-flag-uninterpreted",
            Self::ParameterHeaderFlagUninterpreted => "parameter.header-flag-uninterpreted",
            Self::ParameterDrivenFlagAssumed => "parameter.driven-flag-assumed",
            Self::ParameterRoleAssumed => "parameter.role-assumed",
            Self::ParameterCompanionPayloadAssumed => "parameter.companion-payload-assumed",
            Self::ParameterCompanionUnread => "parameter.companion-unread",
            Self::DimensionFrameIntervalAssumed => "dimension.frame-interval-assumed",
            Self::DimensionFrameUnread => "dimension.frame-unread",
            Self::DimensionAngleSectorUnread => "dimension.angle-sector-unread",
            Self::DimensionAngleQuadrantAssumed => "dimension.angle-quadrant-assumed",
            Self::FeatureEdgeOperandIntervalAssumed => "feature.edge-operand-interval-assumed",
            Self::FeaturePositionOrderAssumed => "feature.position-order-assumed",
            Self::ParameterOwnerTrailerFlagUninterpreted => {
                "parameter.owner-trailer-flag-uninterpreted"
            }
            Self::ParameterOwnerUnstored => "parameter.owner-unstored",
            Self::ParameterOwnerUnrecognized => "parameter.owner-unrecognized",
            Self::ParameterOwnerUnparsed => "parameter.owner-unparsed",
            Self::ParameterUnitUntyped => "parameter.unit-untyped",
            Self::MaterialDistanceUnitUntyped => "material.distance-unit-untyped",
            Self::MaterialTextureUnresolved => "material.texture-unresolved",
            Self::MaterialTextureAmbiguous => "material.texture-ambiguous",
            Self::MaterialGuidAmbiguous => "material.guid-ambiguous",
            Self::MaterialTransparencyInvalid => "material.transparency-invalid",
            Self::FaceAppearanceAmbiguous => "material.face-appearance-ambiguous",
            Self::FaceAppearanceUnresolved => "material.face-appearance-unresolved",
            Self::FaceAppearanceUnread => "material.face-appearance-unread",
            Self::BodyAppearanceUnread => "material.body-appearance-unread",
            Self::BodyPresentationVersionAssumed => "material.body-presentation-version-assumed",
            Self::BodyAppearanceOwnerAssumed => "material.body-appearance-owner-assumed",
            Self::SnapshotBodyMapOwnerAssumed => "material.snapshot-body-map-owner-assumed",
            Self::ParameterExpressionUnbound => "parameter.expression-unbound",
            Self::ParameterDependencyCycleBroken => "parameter.dependency-cycle-broken",
            Self::ParameterReferencedDesignUnscoped => "parameter.referenced-design-unscoped",
            Self::ParameterOwnerOutsideTimeline => "parameter.owner-outside-timeline",
            Self::DesignSketchLocusUnplaced => "design.sketch-locus-unplaced",
            Self::DesignSketchLocusAmbiguous => "design.sketch-locus-ambiguous",
            Self::DesignSketchRelationSinglePoint => "design.sketch-relation-single-point",
            Self::DesignSketchRelationNative => "design.sketch-relation-native",
            Self::SketchSpatialConstructionAssumed => "sketch.spatial-construction-assumed",
            Self::SketchSpatialAxisAssumed => "sketch.spatial-axis-assumed",
            Self::DesignSketchEntityNative => "design.sketch-entity-native",
            Self::DesignSketchDerivationSourceNative => "design.sketch-derivation-source-native",
            Self::DesignSketchDerivationSourceAssumed => "design.sketch-derivation-source-assumed",
            Self::DesignSketchDerivationHistoryAssumed => {
                "design.sketch-derivation-history-assumed"
            }
            Self::DesignSketchDerivationOperandAssumed => {
                "design.sketch-derivation-operand-assumed"
            }
            Self::DesignSketchDerivationComponentAssumed => {
                "design.sketch-derivation-component-assumed"
            }
            Self::DesignSketchDerivationModeNative => "design.sketch-derivation-mode-native",
            Self::SketchDerivationUndecoded => "sketch.derivation-undecoded",
            Self::SketchDerivationConflict => "sketch.derivation-conflict",
            Self::DesignScopeBodyUnspanned => "design.scope-body-unspanned",
            Self::DesignSketchDimensionUnbound => "design.sketch-dimension-unbound",
            Self::ParameterOwnerUnresolvedOmitted => "parameter.owner-unresolved-omitted",
            Self::ParameterJointOriginOwnerAssumed => "parameter.joint-origin-owner-assumed",
            Self::ParameterNameBlank => "parameter.name-blank",
            Self::ConfigurationReferencedDesignUnscoped => {
                "configuration.referenced-design-unscoped"
            }
            Self::ConfigurationOverrideUnstated => "configuration.override-unstated",
            Self::ConfigurationOverrideValueUnprojected => {
                "configuration.override-value-unprojected"
            }
            Self::ConfigurationScopeWithoutActiveRow => "configuration.scope-without-active-row",
            Self::ConfigurationPropertyUnprojected => "configuration.property-unprojected",
            Self::ConfigurationPartNumberNameAssumed => "configuration.part-number-name-assumed",
            Self::HistoryRollbackUnread => "history.rollback-unread",
            Self::HistoryRollbackBoundUnread => "history.rollback-bound-unread",
            Self::HistoryTimelineGroupUnread => "history.timeline-group-unread",
            Self::HistoryTimelineGroupNestingAssumed => "history.timeline-group-nesting-assumed",
            Self::HistoryNewComponentUnread => "history.new-component-unread",
            Self::HistoryNewComponentStepFlagAssumed => "history.new-component-step-flag-assumed",
            Self::HistoryNewComponentFormAssumed => "history.new-component-form-assumed",
            Self::HistoryExternalDeriveLayoutAssumed => "history.external-derive-layout-assumed",
            Self::HistoryStateUnread => "history.state-unread",
            Self::HistoryStatesUnread => "history.states-unread",
            Self::HistoryStateBodyOmitted => "history.state-body-omitted",
            Self::HistoryKernelWorkingBodyOmitted => "history.kernel-working-body-omitted",
            Self::HistoryStateBodyConsumerUnresolved => "history.state-body-consumer-unresolved",
            Self::HistoricalFaceSlotIdentityAssumed => "history.face-slot-identity-assumed",
            Self::HistoryStateTailAssumed => "history.state-tail-assumed",
            Self::HistoryHoleThreadStateAssumed => "history.hole-thread-state-assumed",
            Self::HistoryStateOwnerAssumed => "history.state-owner-assumed",
            Self::HistoryStateBodyInherited => "history.state-body-inherited",
            Self::HistoryStateMemberBodyInherited => "history.state-member-body-inherited",
            Self::HistoryStateNameInherited => "history.state-name-inherited",
            Self::HistoryStatePosesAssumed => "history.state-poses-assumed",
            Self::HistoryStateHeld => "history.state-held",
            Self::HistoryStateInferred => "history.state-inferred",
            Self::HistorySketchOwnerAssumed => "history.sketch-owner-assumed",
            Self::HistoryMemberComponentUnstated => "history.member-component-unstated",
            Self::CoordinateSystemInputCountAssumed => {
                "feature.coordinate-system-input-count-assumed"
            }
            Self::CoordinateSystemConstructionNative => {
                "feature.coordinate-system-construction-native"
            }
            Self::CoordinateSystemFrameUnresolved => "feature.coordinate-system-frame-unresolved",
            Self::HistoricalFilletEdgeInferred => "history.fillet-edge-inferred",
            Self::HistoricalEdgeSelectionInferred => "history.edge-selection-inferred",
            Self::HistoricalSweepWireReferenceAssumed => "history.sweep-wire-reference-assumed",
            Self::HistoricalEdgeFirstNameAssumed => "history.edge-first-name-assumed",
            Self::HistoricalEdgeOneSideBaseAssumed => {
                "feature.edge-recipe-one-side-zero-based-assumed"
            }
            Self::HistoricalEdgeSelectionDeletedSetAssumed => {
                "history.edge-selection-deleted-set-assumed"
            }
            Self::HistoricalEdgeSelectionLeftoverAssumed => {
                "history.edge-selection-leftover-assumed"
            }
            Self::HistoricalEdgeSelectionSideNeighborAssumed => {
                "history.edge-selection-side-neighbor-assumed"
            }
            Self::HistoricalEdgeSelectionTwoClauseTailAssumed => {
                "history.edge-selection-two-clause-tail-assumed"
            }
            Self::HistoricalEdgeSelectionUpdatedEdgeAssumed => {
                "history.edge-selection-updated-edge-assumed"
            }
            Self::HistoricalEdgeSelectionFirstSidePairAssumed => {
                "history.edge-selection-first-side-pair-assumed"
            }
            Self::HistoricalEdgeSelectionTreatedPiecesAssumed => {
                "history.edge-selection-treated-pieces-assumed"
            }
            Self::HistoricalEdgeContinuityAssumedSharp => "history.edge-continuity-assumed-sharp",
            Self::HistoricalEdgeFaceMemberChangedFaceAssumed => {
                "history.edge-face-member-changed-face-assumed"
            }
            Self::HistoricalEdgeHistoryInferred => "history.edge-history-inferred",
            Self::DerivedBaseHistoryAssumed => "history.derived-base-history-assumed",
            Self::HistoricalEdgeRecipeHistoryInferred => "history.edge-recipe-history-inferred",
            Self::HistoricalBodyRecipeHistoryInferred => "history.body-recipe-history-inferred",
            Self::HistoricalFilletEdgeAmbiguous => "history.fillet-edge-ambiguous",
            Self::HistoricalFilletEdgeCovering => "history.fillet-edge-covering",
            Self::HistoricalFilletEdgeOverlapAssumed => "history.fillet-edge-overlap-assumed",
            Self::SketchRelationNativeRetained => "sketch.relation-native",
            Self::SketchEqualEllipsesNative => "sketch.equal-ellipses-native",
            Self::SketchDimensionNativeRetained => "sketch.dimension-native",
            Self::SketchPlacementUnprojected => "sketch.placement-unprojected",
            Self::SketchPointUnprojected => "sketch.point-unprojected",
            Self::SketchCurveUndecoded => "sketch.curve-undecoded",
            Self::SketchContainerUndecoded => "sketch.container-undecoded",
            Self::ConfigurationProjectionNative => "configuration.projection-native",
            Self::SketchOwnerConflict => "sketch.owner-conflict",
            Self::SketchRelationOwnerUnresolved => "sketch.relation-owner-unresolved",
            Self::SketchRelationFinalByteAssumed => "sketch.relation-final-byte-assumed",
            Self::SketchCurveUnprojected => "sketch.curve-unprojected",
            Self::SketchSurfaceUnprojected => "sketch.surface-unprojected",
            Self::SketchTextUnprojected => "sketch.text-unprojected",
            Self::SketchTextStyleUnprojected => "sketch.text-style-unprojected",
            Self::SketchRelationUnprojected => "sketch.relation-unprojected",
            Self::SketchPatternStateUnprojected => "sketch.pattern-state-unprojected",
            Self::SketchGeometryFlagUnprojected => "sketch.geometry-flag-unprojected",
            Self::SketchFixedLineUnprojected => "sketch.fixed-line-unprojected",
            Self::SketchFixedPointUnprojected => "sketch.fixed-point-unprojected",
            Self::SketchFixedLaneUnassigned => "sketch.fixed-lane-unassigned",
            Self::SketchProfileSearchCapped => "sketch.profile-search-capped",
            Self::SketchCurveUnprofiled => "sketch.curve-unprofiled",
            Self::SketchCurveUnprofiledSelected => "sketch.curve-unprofiled-selected",
            Self::SketchCurveRegionBoundary => "sketch.curve-region-boundary",
            Self::DimensionUnprojected => "dimension.unprojected",
            Self::FeatureSketchProfileFlagsAssumed => "feature.sketch-profile-flags-assumed",
            Self::FeatureUnevaluatedStateAssumed => "feature.unevaluated-state-assumed",
            Self::FeatureNoResultActiveAssumed => "feature.no-result-active-assumed",
            Self::FeatureStateByteAboveOne => "feature.state-byte-above-one",
            Self::FeatureHoleSuppressionConflict => "feature.hole-suppression-conflict",
            Self::FeatureHolePositionUnread => "feature.hole-position-unread",
            Self::FeatureThreadSuppressionConflict => "feature.thread-suppression-conflict",
            Self::FeatureThreadSuppressionUnbound => "feature.thread-suppression-unbound",
            Self::FeatureThreadFlagFormAssumed => "feature.thread-flag-form-assumed",
            Self::FeatureThreadFlagMarkedFormAssumed => "feature.thread-flag-marked-form-assumed",
            Self::FeatureExtrudeProfileGroupNative => "feature.extrude-profile-group-native",
            Self::FeatureExtrudeSketchTextSkipped => "feature.extrude-sketch-text-skipped",
            Self::FeatureExtrudeProfileGroupUnionAssumed => {
                "feature.extrude-profile-group-union-assumed"
            }
            Self::FeatureExtrudeProfileCapAssumed => "feature.extrude-profile-cap-assumed",
            Self::FeatureExtrudeProfileSketchAbsent => "feature.extrude-profile-sketch-absent",
            Self::FeatureExtrudeSurfaceProfileAssumed => "feature.extrude-surface-profile-assumed",
            Self::FeatureExtrudeSymmetricMeasureUnstated => {
                "feature.extrude-symmetric-measure-unstated"
            }
            Self::FeatureExtrudeAuxiliarySelectionNative => {
                "feature.extrude-auxiliary-selection-native"
            }
            Self::FeatureExtrudeFaceControlAssumed => "feature.extrude-face-control-assumed",
            Self::FeatureExtrudeTargetWordAssumed => "feature.extrude-target-word-assumed",
            Self::FeatureExtrudeFaceExtendAssumed => "feature.extrude-face-extend-assumed",
            Self::FeatureExtrudeTargetOptionAssumed => "feature.extrude-target-option-assumed",
            Self::FeatureExtrudeThroughAllControlsAssumed => {
                "feature.extrude-through-all-controls-assumed"
            }
            Self::FeatureExtrudeSideControlAssumed => "feature.extrude-side-control-assumed",
            Self::FeatureExtrudePrefixByteAssumed => "feature.extrude-prefix-byte-assumed",
            Self::FeatureExtrudeWallBlockFlagAssumed => "feature.extrude-wall-block-flag-assumed",
            Self::FeatureExtrudeShapeTargetOrdinalAssumed => {
                "feature.extrude-shape-target-ordinal-assumed"
            }
            Self::FeatureExtrudeOpaqueDistanceWordAssumed => {
                "feature.extrude-opaque-distance-word-assumed"
            }
            Self::FeatureExtrudeStartFaceAbsentAssumed => {
                "feature.extrude-start-face-absent-assumed"
            }
            Self::FeatureExtrudeStartPointAssumed => "feature.extrude-start-point-assumed",
            Self::FeatureExtrudeStartOffsetDirectionAssumed => {
                "feature.extrude-start-offset-direction-assumed"
            }
            Self::FeatureExtrudeDirectionByCapsAssumed => {
                "feature.extrude-direction-by-caps-assumed"
            }
            Self::FeatureExtrudeOpposedNormalAssumed => "feature.extrude-opposed-normal-assumed",
            Self::FeatureExtrudeTargetOffsetAssumed => "feature.extrude-target-offset-assumed",
            Self::FeatureExtrudeTargetDirectionAssumed => {
                "feature.extrude-target-direction-assumed"
            }
            Self::FeatureExtrudeSameSideShapeAssumed => "feature.extrude-same-side-shape-assumed",
            Self::FeatureExtrudeZeroSideTaperIgnored => "feature.extrude-zero-side-taper-ignored",
            Self::FeatureExtrudeToolTaperAssumed => "feature.extrude-tool-taper-assumed",
            Self::FeatureExtrudeProfileMemberAssumed => "feature.extrude-profile-member-assumed",
            Self::FeatureExtrudeProfileFaceOrderAssumed => {
                "feature.extrude-profile-face-order-assumed"
            }
            Self::FeatureExtrudeProfileFaceSearchCapped => {
                "feature.extrude-profile-face-search-capped"
            }
            Self::FeatureExtrudeProfileCapFacesInferred => {
                "feature.extrude-profile-cap-faces-inferred"
            }
            Self::FeatureExtrudeProfileFaceSideAssumed => {
                "feature.extrude-profile-face-side-assumed"
            }
            Self::FeatureExtrudeProfileDeletedFacesInferred => {
                "feature.extrude-profile-deleted-faces-inferred"
            }
            Self::FeatureExtrudeProfileFaceSetDisputed => {
                "feature.extrude-profile-face-set-disputed"
            }
            Self::FeatureExtrudeProfileFaceCurved => "feature.extrude-profile-face-curved",
            Self::FeatureProfileArrangementCapped => "feature.profile-arrangement-capped",
            Self::FeatureProfileJoinEnvelopeCapped => "feature.profile-join-envelope-capped",
            Self::FeatureProfileCrossingRunsCapped => "feature.profile-crossing-runs-capped",
            Self::FeatureProfileDensificationCapped => "feature.profile-densification-capped",
            Self::FeatureProfileCrossingLoopCapped => "feature.profile-crossing-loop-capped",
            Self::FeatureProfileArrangementRegionAssumed => {
                "feature.profile-arrangement-region-assumed"
            }
            Self::FeatureProfileAfterStateCapAssumed => "feature.profile-after-state-cap-assumed",
            Self::FeatureProfileCrossingLoopAssumed => "feature.profile-crossing-loop-assumed",
            Self::FeatureProfileLoopFlagsAssumed => "feature.profile-loop-flags-assumed",
            Self::FeatureProfileCoincidentDirectionAssumed => {
                "feature.profile-coincident-direction-assumed"
            }
            Self::FeatureProfileCoincidentBoundaryAssumed => {
                "feature.profile-coincident-boundary-assumed"
            }
            Self::FeatureProfileUnnamedSplitIgnored => "feature.profile-unnamed-split-ignored",
            Self::FeatureProfileCrossingRunsAssumed => "feature.profile-crossing-runs-assumed",
            Self::FeatureProfileArcBridgeAssumed => "feature.profile-arc-bridge-assumed",
            Self::FeatureProfilePartialEntryAssumed => "feature.profile-partial-entry-assumed",
            Self::FeatureProfileRegionIdentitiesStale => "feature.profile-region-identities-stale",
            Self::FeatureProfileRegionUnresolved => "feature.profile-region-unresolved",
            Self::FeatureProfileWholeSketchAssumed => "feature.profile-whole-sketch-assumed",
            Self::FeatureProfileMemberReferenceLost => "feature.profile-member-reference-lost",
            Self::FeatureProfileEntryKindAssumed => "feature.profile-entry-kind-assumed",
            Self::FeatureProfileTextGlyphsAssumed => "feature.profile-text-glyphs-assumed",
            Self::FeatureProfileTextGlyphsNative => "feature.profile-text-glyphs-native",
            Self::FeatureProfileCutRegionsAssumed => "feature.profile-cut-regions-assumed",
            Self::FeatureProfileIslandAbsenceAssumed => "feature.profile-island-absence-assumed",
            Self::FeatureProfilePiecePartitionAssumed => "feature.profile-piece-partition-assumed",
            Self::FeatureProfileLaterCurveBoundaryAssumed => {
                "feature.profile-later-curve-boundary-assumed"
            }
            Self::FeatureProfileRevolveAxisSideAssumed => {
                "feature.profile-revolve-axis-side-assumed"
            }
            Self::FeatureProfileCoincidentCirclePieceAssumed => {
                "feature.profile-coincident-circle-piece-assumed"
            }
            Self::FeatureProfilePolylineSideAssumed => "feature.profile-polyline-side-assumed",
            Self::FeatureProfileCapOutlineAssumed => "feature.profile-cap-outline-assumed",
            Self::FeatureProfileCapCarrierAssumed => "feature.profile-cap-carrier-assumed",
            Self::FeatureProfileCutFaceUnread => "feature.profile-cut-face-unread",
            Self::FeatureProfileShortestLoopAssumed => "feature.profile-shortest-loop-assumed",
            Self::FeatureProfileHalfLineSpanAssumed => "feature.profile-half-line-span-assumed",
            Self::FeatureProfileHoleBoundaryInferred => "feature.profile-hole-boundary-inferred",
            Self::FeatureProfileRegionHoleInferred => "feature.profile-region-hole-inferred",
            Self::FeatureProfileRegionDivisionAssumed => "feature.profile-region-division-assumed",
            Self::FeatureProfileRegionDivisionSkipped => "feature.profile-region-division-skipped",
            Self::FeatureProfileUntypedLocalIdAssumed => "feature.profile-untyped-local-id-assumed",
            Self::FeatureProfileTransitionRegionAssumed => {
                "feature.profile-transition-region-assumed"
            }
            Self::FeatureProfilePartsOutlineAssumed => "feature.profile-parts-outline-assumed",
            Self::FeatureProfileLengthenedLineAssumed => "feature.profile-lengthened-line-assumed",
            Self::FeatureProfileLineDirectionAssumed => "feature.profile-line-direction-assumed",
            Self::FeatureProfileChangedCurveAssumed => "feature.profile-changed-curve-assumed",
            Self::FeatureProfileBodyCircleRingsAssumed => {
                "feature.profile-body-circle-rings-assumed"
            }
            Self::FeatureSpatialProfileTransitionAssumed => {
                "feature.spatial-profile-transition-assumed"
            }
            Self::DeleteFaceFrameControlsAssumed => "feature.delete-face-frame-controls-assumed",
            Self::SurfaceDeleteFaceWidePrologueAssumed => {
                "feature.surface-delete-face-wide-prologue-assumed"
            }
            Self::FeatureSurfaceOffsetGroupOrdinalsAssumed => {
                "feature.surface-offset-group-ordinals-assumed"
            }
            Self::FeatureFormSourceUnavailable => "feature.form-source-unavailable",
            Self::FeatureFormDefinitionUnavailable => "feature.form-definition-unavailable",
            Self::FeatureFormMembershipUnresolved => "feature.form-membership-unresolved",
            Self::FeatureFormEmptyMembershipAssumed => "feature.form-empty-membership-assumed",
            Self::FeatureFormLegacySerializerMembershipAssumed => {
                "feature.form-legacy-serializer-membership-assumed"
            }
            Self::FeatureFormLegacySerializerOrderAssumed => {
                "feature.form-legacy-serializer-order-assumed"
            }
            Self::FeatureFormCageBindingAmbiguous => "feature.form-cage-binding-ambiguous",
            Self::FeatureFormBodyReferencesPartialAssumed => {
                "feature.form-body-references-partial-assumed"
            }
            Self::FeatureFormBodyRegistrationUnsupported => {
                "feature.form-body-registration-unsupported"
            }
            Self::FeatureFormReferenceTypeConflict => "feature.form-reference-type-conflict",
            Self::FeatureFormForeignReferenceUnresolved => {
                "feature.form-foreign-reference-unresolved"
            }
            Self::FeatureFormTrackingOwnerConflict => "feature.form-tracking-owner-conflict",
            Self::FeatureFormTrackingRunUnresolved => "feature.form-tracking-run-unresolved",
            Self::FeatureFormTrackingFixedSlotsAssumed => {
                "feature.form-tracking-fixed-slots-assumed"
            }
            Self::FeatureFormSerializerReferenceUnresolved => {
                "feature.form-serializer-reference-unresolved"
            }
            Self::FeatureFormMembershipConflict => "feature.form-membership-conflict",
            Self::FeatureScaleLayoutAssumed => "feature.scale-layout-assumed",
            Self::FeatureScaleMatrixWordAssumed => "feature.scale-matrix-word-assumed",
            Self::FeatureScaleUnlistedGroupsAssumed => "feature.scale-unlisted-groups-assumed",
            Self::FeatureWorkAxisInputRolesUnchecked => "feature.work-axis-input-roles-unchecked",
            Self::FeatureWorkAxisRuleUnassigned => "feature.work-axis-rule-unassigned",
            Self::FeatureWorkAxisNormalAtPointRolesAssumed => {
                "feature.work-axis-normal-at-point-roles-assumed"
            }
            Self::FeatureWorkAxisNonzeroParametersSolvedAssumed => {
                "feature.work-axis-nonzero-parameters-solved-assumed"
            }
            Self::FeatureWorkAxisPartialCarrierSolvedAssumed => {
                "feature.work-axis-partial-carrier-solved-assumed"
            }
            Self::FeatureWorkAxisTwoPointOperandsUnresolvedSolvedAssumed => {
                "feature.work-axis-two-point-operands-unresolved-solved-assumed"
            }
            Self::FeatureWorkAxisTwoPointConflictSolvedAssumed => {
                "feature.work-axis-two-point-conflict-solved-assumed"
            }
            Self::FeatureWorkAxisGeometryUnrepresentable => {
                "feature.work-axis-geometry-unrepresentable"
            }
            Self::FeatureWorkAxisBindingUnresolved => "feature.work-axis-binding-unresolved",
            Self::FeatureWorkAxisLeadingBlockLayoutAssumed => {
                "feature.work-axis-leading-block-layout-assumed"
            }
            Self::FeatureWorkAxisUnsupportedVersionLegacyLayoutAssumed => {
                "feature.work-axis-unsupported-version-legacy-layout-assumed"
            }
            Self::FeatureWorkAxisLegacyLayoutAssumed => "feature.work-axis-legacy-layout-assumed",
            Self::FeatureWorkAxisCandidatesUnresolved => "feature.work-axis-candidates-unresolved",
            Self::FeatureWorkAxisInputNull => "feature.work-axis-input-null",
            Self::FeatureWorkAxisPartialLineNative => "feature.work-axis-partial-line-native",
            Self::FeatureWorkAxisEndpointToleranceAssumed => {
                "feature.work-axis-endpoint-tolerance-assumed"
            }
            Self::FeatureReverseNormalBodyUnverified => "feature.reverse-normal-body-unverified",
            Self::FeatureExtrudeParticipantBodyUnverified => {
                "feature.extrude-participant-body-unverified"
            }
            Self::FeatureReverseNormalLinkUnplaced => "feature.reverse-normal-link-unplaced",
            Self::FeatureReverseNormalLinkShared => "feature.reverse-normal-link-shared",
            Self::FeatureCombineToolExternalFinalStateAssumed => {
                "feature.combine-tool-external-final-state-assumed"
            }
            Self::FeatureSilhouetteSplitPrefixUnparsed => {
                "feature.silhouette-split-prefix-unparsed"
            }
            Self::FeatureRibWallFinishNative => "feature.rib-wall-finish-native",
            Self::FeatureRibWallControlAssumed => "feature.rib-wall-control-assumed",
            Self::ReplaceFaceFrameAssumed => "feature.replace-face-frame-assumed",
            Self::ReplaceFaceIdentityAssumed => "feature.replace-face-identity-assumed",
            Self::ReplaceFaceFlaggedPrefixWordAssumed => {
                "feature.replace-face-flagged-prefix-word-assumed"
            }
            Self::SurfaceUntrimFrameAssumed => "feature.surface-untrim-frame-assumed",
            Self::SurfaceUntrimStoredLoopGroupsAssumed => {
                "feature.surface-untrim-stored-loop-groups-assumed"
            }
            Self::SurfaceUntrimExtensionUnresolved => "feature.surface-untrim-extension-unresolved",
            Self::SurfaceUntrimNegativeExtensionAssumed => {
                "feature.surface-untrim-negative-extension-assumed"
            }
            Self::SurfaceUntrimPaddingAssumed => "feature.surface-untrim-padding-assumed",
            Self::SurfaceUntrimTrailingIdentityAssumed => {
                "feature.surface-untrim-trailing-identity-assumed"
            }
            Self::UnstitchFrameAssumed => "feature.unstitch-frame-assumed",
            Self::UnstitchPrologueControlsAssumed => "feature.unstitch-prologue-controls-assumed",
            Self::FeatureCombineMiddleListOmittedAssumed => {
                "feature.combine-middle-list-omitted-assumed"
            }
            Self::FeatureCombineComponentDestinationAssumed => {
                "feature.combine-component-destination-assumed"
            }
            Self::FeatureCombineNamedTailPrologueAssumed => {
                "feature.combine-named-tail-prologue-assumed"
            }
            Self::FeatureCombineToolExternalBodyUnbound => {
                "feature.combine-tool-external-body-unbound"
            }
            Self::FeatureCombineToolEntityUnbound => "feature.combine-tool-entity-unbound",
            Self::FeatureCombinePrologueAssumed => "feature.combine-prologue-assumed",
            Self::FeatureCombineOperationEntriesAssumed => {
                "feature.combine-operation-entries-assumed"
            }
            Self::FeatureCombineKeptToolsJoinAssumed => "feature.combine-kept-tools-join-assumed",
            Self::FeatureCombineKeptToolsCutAssumed => "feature.combine-kept-tools-cut-assumed",
            Self::FeatureCombineOperandListRefused => "feature.combine-operand-list-refused",
            Self::FeatureCombineToolConsumptionAssumed => {
                "feature.combine-tool-consumption-assumed"
            }
            Self::FeatureSplitFaceGroupsUnresolved => "feature.split-face-groups-unresolved",
            Self::FeatureSplitFaceCarrierTypeAssumed => "feature.split-face-carrier-type-assumed",
            Self::FeatureDirectionFrameAssumed => "feature.direction-frame-assumed",
            Self::FeatureSplitFaceIndexedOperandAssumed => {
                "feature.split-face-indexed-operand-assumed"
            }
            Self::FeatureFixedFilletAssignmentNative => "feature.fixed-fillet-assignment-native",
            Self::FeatureFilletSetListNative => "feature.fillet-set-list-native",
            Self::FeatureExtrudeExtentNative => "feature.extrude-extent-native",
            Self::FeatureExtrudeTerminationMissing => "feature.extrude-termination-missing",
            Self::FeatureRevolveLayoutAssumed => "feature.revolve-layout-assumed",
            Self::FeatureRevolveFrameUnmatched => "feature.revolve-frame-unmatched",
            Self::FeatureMoveTransformAssumed => "feature.move-transform-assumed",
            Self::FeatureMoveTransformReferencesAssumed => {
                "feature.move-transform-references-assumed"
            }
            Self::FeatureMoveTransformIdentityAssumed => "feature.move-transform-identity-assumed",
            Self::PositionEnvelopeUnparsed => "feature.position-envelope-unparsed",
            Self::PositionFrameAssumed => "feature.position-frame-assumed",
            Self::FeatureAlignMotionAssumed => "feature.align-motion-assumed",
            Self::FeatureAlignIdentityAssumed => "feature.align-identity-assumed",
            Self::FeatureMoveTransformPrefixAssumed => "feature.move-transform-prefix-assumed",
            Self::FeatureMoveTransformModeAssumed => "feature.move-transform-mode-assumed",
            Self::FeatureMoveScopeReferencesAssumed => "feature.move-scope-references-assumed",
            Self::FeatureMoveFaceScopeReferencesAssumed => {
                "feature.move-face-scope-references-assumed"
            }
            Self::FeatureMoveFaceSelectionUnbound => "feature.move-face-selection-unbound",
            Self::FeatureMoveFaceTypeAssumed => "feature.move-face-type-assumed",
            Self::FeatureMoveFaceTypeConflict => "feature.move-face-type-conflict",
            Self::FeatureMoveFacePrologueAssumed => "feature.move-face-prologue-assumed",
            Self::FeatureMoveFaceMatrixAssumed => "feature.move-face-matrix-assumed",
            Self::FeatureModifyUnlistedGroupsAssumed => "feature.modify-unlisted-groups-assumed",
            Self::FeatureModifyTableAssumed => "feature.modify-table-assumed",
            Self::FeatureModifyStateAssumed => "feature.modify-state-assumed",
            Self::FeatureLoftSettingsAssumed => "feature.loft-settings-assumed",
            Self::FeatureLoftListsUnresolved => "feature.loft-lists-unresolved",
            Self::FeatureLoftRailRoleAssumed => "feature.loft-rail-role-assumed",
            Self::FeatureLoftMergeFlagAssumed => "feature.loft-merge-flag-assumed",
            Self::FeatureLoftEndConditionAssumed => "feature.loft-end-condition-assumed",
            Self::FeatureLoftSectionAmbiguous => "feature.loft-section-ambiguous",
            Self::FeatureLoftSectionUnresolved => "feature.loft-section-unresolved",
            Self::FeatureLoftPointUnresolved => "feature.loft-point-unresolved",
            Self::FeatureSplitBodyFaceToolGroupAssumed => {
                "feature.split-body-face-tool-group-assumed"
            }
            Self::FeatureSplitSketchNormalAssumed => "feature.split-sketch-normal-assumed",
            Self::FeatureSelectionSketchOrBodyAssumed => "feature.selection-sketch-or-body-assumed",
            Self::FeatureDerivedSourceAssumed => "feature.derived-source-assumed",
            Self::FeatureSplitToolFaceUnresolved => "feature.split-tool-face-unresolved",
            Self::FeatureSplitToolExtensionUnresolved => "feature.split-tool-extension-unresolved",
            Self::FeatureSurfaceExtendMethodUnresolved => {
                "feature.surface-extend-method-unresolved"
            }
            Self::FeatureSurfaceExtendDistanceNonpositive => {
                "feature.surface-extend-distance-nonpositive"
            }
            Self::FeatureSurfaceBoundaryFlagRecordAssumed => {
                "feature.surface-boundary-flag-record-assumed"
            }
            Self::FeaturePathPatternFeatureSeedAssumed => {
                "feature.path-pattern-feature-seed-assumed"
            }
            Self::FeaturePathPatternReorderedSettingsAssumed => {
                "feature.path-pattern-reordered-settings-assumed"
            }
            Self::FeaturePathPatternSettingsFrameAssumed => {
                "feature.path-pattern-settings-frame-assumed"
            }
            Self::FeaturePathPatternStartPlacementAssumed => {
                "feature.path-pattern-start-placement-assumed"
            }
            Self::SurfaceRuledHeaderAssumed => "feature.surface-ruled-header-assumed",
            Self::SurfaceRuledInputAssumed => "feature.surface-ruled-input-assumed",
            Self::ThickenFrameAssumed => "feature.thicken-frame-assumed",
            Self::ThickenThicknessUnresolved => "feature.thicken-thickness-unresolved",
            Self::FeatureShellThicknessUnresolved => "feature.shell-thickness-unresolved",
            Self::FeatureShellTableMembersAssumed => "feature.shell-table-members-assumed",
            Self::FeatureShellRemovedFacesAssumed => "feature.shell-removed-faces-assumed",
            Self::FeatureShellGroupRolesAssumed => "feature.shell-group-roles-assumed",
            Self::FeatureTrimMemberTypeAssumed => "feature.trim-member-type-assumed",
            Self::FeatureBoundaryFillToolsAssumed => "feature.boundary-fill-tools-assumed",
            Self::FeatureExtrudeTargetDisputed => "feature.extrude-target-disputed",
            Self::FeatureFaceOperandFallbackReplacedByRecipeEdge => {
                "feature.face-operand-fallback-replaced-by-recipe-edge"
            }
            Self::FeatureFaceOperandFallbackContradicted => {
                "feature.face-operand-fallback-contradicted"
            }
            Self::FeaturePatternInstanceSearchCapped => "feature.pattern-instance-search-capped",
            Self::BrepBlobUndecoded => "geometry.brep-blob-undecoded",
            Self::MeshContainerUnjoined => "mesh.container-unjoined",
            Self::MeshContainerUndecoded => "mesh.container-undecoded",
            Self::MeshContainerMissing => "mesh.container-missing",
            Self::MeshTextureUnresolved => "mesh.texture-unresolved",
            Self::MeshBodyUnjoined => "mesh.body-unjoined",
            Self::MeshRecordUnjoined => "mesh.record-unjoined",
            Self::MeshInlineFrameAssumed => "mesh.inline-frame-assumed",
            Self::MeshInlineCurrentAssumed => "mesh.inline-current-assumed",
            Self::MeshInlineUndecoded => "mesh.inline-undecoded",
            Self::MeshAttributeNotTransferred => "mesh.attribute-not-transferred",
            Self::MeshGuidBytesUninterpreted => "mesh.guid-bytes-uninterpreted",
            Self::MeshComponentFlagUninterpreted => "mesh.component-flag-uninterpreted",
            Self::MeshOperationRecordsNative => "mesh.operation-records-native",
            Self::MeshFaceGroupsAssumed => "mesh.face-groups-assumed",
            Self::MeshBodyWordsNative => "mesh.body-words-native",
            Self::MeshCollectionWordsNative => "mesh.collection-words-native",
            Self::MeshBodyBytesUninterpreted => "mesh.body-bytes-uninterpreted",
            Self::MeshWrapperBytesUninterpreted => "mesh.wrapper-bytes-uninterpreted",
            Self::MeshOwnerBytesUninterpreted => "mesh.owner-bytes-uninterpreted",
            Self::MeshScopePrefixUninterpreted => "mesh.scope-prefix-uninterpreted",
            Self::XrefLineageDisagrees => "xref.lineage-disagrees",
            Self::XrefPropertyUninterpreted => "xref.property-uninterpreted",
            Self::XrefIdentityBlank => "xref.identity-blank",
            Self::XrefArchiveIdentityDisagrees => "xref.archive-identity-disagrees",
            Self::XrefRedirectionFromLineage => "xref.redirection-from-lineage",
            Self::XrefLineageAmbiguous => "xref.lineage-ambiguous",

            Self::XrefPlacementLeadingNullDiscriminatorAssumed => {
                "xref.placement-leading-null-discriminator-assumed"
            }
            Self::XrefPlacementLeadingTargetDiffersAssumed => {
                "xref.placement-leading-target-differs-assumed"
            }
            Self::XrefPlacementOrdinalPrefixOneAssumed => {
                "xref.placement-ordinal-prefix-one-assumed"
            }
            Self::XrefPlacementUndecoded => "xref.placement-undecoded",
            Self::XrefPlacementPoseUnstated => "xref.placement-pose-unstated",
            Self::XrefPlacementIdentityAssumed => "xref.placement-identity-assumed",
            Self::XrefPlacementMetadataNative => "xref.placement-metadata-native",
            Self::XrefPlacementRoleUnbound => "xref.placement-role-unbound",
            Self::XrefPlacementCurrentPose => "xref.placement-current-pose",
            Self::XrefCurrentPoseNative => "xref.current-pose-native",
            Self::XrefCurrentPoseAmbiguous => "xref.current-pose-ambiguous",
            Self::LocalOccurrenceCurrentPose => "assembly.local-occurrence-current-pose",
            Self::LocalOccurrenceCurrentPoseNative => {
                "assembly.local-occurrence-current-pose-native"
            }
            Self::LocalOccurrenceCurrentPoseAmbiguous => {
                "assembly.local-occurrence-current-pose-ambiguous"
            }
            Self::LocalOccurrencePathPose => "assembly.local-occurrence-path-pose",
            Self::LocalOccurrencePathPoseUnresolved => {
                "assembly.local-occurrence-path-pose-unresolved"
            }
            Self::LocalOccurrencePathPoseDisagrees => {
                "assembly.local-occurrence-path-pose-disagrees"
            }
            Self::LocalOccurrencePathPoseSuperseded => {
                "assembly.local-occurrence-path-pose-superseded"
            }
            Self::LocalOccurrencePathChainUnresolved => {
                "assembly.local-occurrence-path-chain-unresolved"
            }
            Self::LocalOccurrencePathPoseInferred => "assembly.local-occurrence-path-pose-inferred",
            Self::LocalOccurrenceMarkedPreludeAssumed => {
                "assembly.local-occurrence-marked-prelude-assumed"
            }
            Self::LocalOccurrenceObjectPreludeAssumed => {
                "assembly.local-occurrence-object-prelude-assumed"
            }
            Self::LocalOccurrencePathlessPreludeAssumed => {
                "assembly.local-occurrence-pathless-prelude-assumed"
            }
            Self::LocalOccurrenceOrdinalPrefixOneAssumed => {
                "assembly.local-occurrence-ordinal-prefix-one-assumed"
            }
            Self::PlacementChildrenDiffer => "assembly.placement-children-differ",
            Self::InstanceReferenceShared => "assembly.instance-reference-shared",
            Self::XrefContainedPose => "xref.contained-pose",
            Self::XrefContainedPoseDisagrees => "xref.contained-pose-disagrees",
            Self::XrefContainedPoseNative => "xref.contained-pose-native",
            Self::XrefOwnedPose => "xref.owned-pose",
            Self::XrefOwnedPoseDisagrees => "xref.owned-pose-disagrees",
            Self::XrefOwnedPoseNative => "xref.owned-pose-native",
            Self::XrefPlacementMetadataMissing => "xref.placement-metadata-missing",
            Self::XrefPlacementSuperseded => "xref.placement-superseded",
            Self::XrefOwnerUnresolved => "xref.owner-unresolved",
            Self::JointPlacedOccurrenceUnsolved => "assembly.joint-placed-occurrence-unsolved",
            Self::MeshVertexPrecisionReduced => "mesh.vertex-precision-reduced",
            Self::BodylessDesignCarrier => "design.bodyless-carrier",
            Self::EmptyDesign => "design.empty",
            Self::DesignRecordsUntransferred => "design.records-untransferred",
            Self::MeshOnlyDesignUntransferred => "design.mesh-only-untransferred",
            Self::AssemblyComponentsExternal => "assembly.components-external",
            Self::DocumentTypeAssumed => "document.type-assumed",
            Self::NurbsSurfaceCarrier => "geometry.nurbs-surface-carrier",
            Self::SketchRegionBodyOmitted => "geometry.sketch-region-body-omitted",
            Self::NurbsCurveCarrier => "geometry.nurbs-curve-carrier",
            Self::SurfaceShapeNotDecoded => "geometry.surface-shape-not-decoded",
            Self::MeshSurfaceSentinel => "geometry.mesh-surface-sentinel",
            Self::ProceduralCurveUndecoded => "geometry.procedural-curve-undecoded",
            Self::ProceduralCurveApproximated => "geometry.procedural-curve-approximated",
            Self::VertexToleranceWidened => "geometry.vertex-tolerance-widened",
            Self::ProceduralSupportChartUnresolved => {
                "geometry.procedural-support-chart-unresolved"
            }
            Self::SpringSupportPcurveUnresolved => "geometry.spring-support-pcurve-unresolved",
            Self::LineEndpointOffCarrier => "geometry.line-endpoint-off-carrier",
            Self::PcurveUndecoded => "geometry.pcurve-undecoded",
            Self::BlendSupportPartial => "geometry.blend-support-partial",
            Self::HelixAxisAssumed => "geometry.helix-axis-assumed",
            Self::IntersectionWayAssumed => "geometry.intersection-way-assumed",
            Self::BodyMapSelectorsOrdinalAssumed => "geometry.body-map-selectors-ordinal-assumed",
            Self::BodyLinkLengthAssumed => "geometry.body-link-length-assumed",
            Self::PersistentSubentityTagUnreadable => {
                "geometry.persistent-subentity-tag-unreadable"
            }
            Self::BodyMembersUnreadable => "design.body-members-unreadable",
            Self::SolvedRecordUntyped => "geometry.solved-record-untyped",
            Self::MaterialNotTransferred => "material.not-transferred",
            Self::GeometryNotTransferred => "geometry.not-transferred",
            Self::TopologyNotTransferred => "topology.not-transferred",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
            Self::MissingGeometryStream => "container.missing-geometry-stream",
            Self::XrefCycle => "xref.cycle",
            Self::XrefMemberMissing => "xref.member-missing",
            Self::XrefMemberUndecoded => "xref.member-undecoded",
            Self::TsplineRecordUntyped => "tspline.record-untyped",
            Self::TsplineRadialMapUnresolved => "tspline.radial-map-unresolved",
            Self::TsplineSharpListAssumed => "tspline.sharp-list-assumed",
            Self::TsplineVertexWeightUntransferred => "tspline.vertex-weight-untransferred",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::WriterAppearancePropertiesOmitted => "writer.appearance-properties-omitted",
            Self::WriterProceduralReduced => "writer.procedural-reduced",
            Self::WriterEdgeCurvesFitted => "writer.edge-curves-fitted",
            Self::WriterPcurveOmitted => "writer.pcurve-omitted",
            Self::WriterSubdOmitted => "writer.subd-omitted",
            Self::WriterAssetOmitted => "writer.asset-omitted",
            Self::WriterParameterOmitted => "writer.parameter-omitted",
            Self::WriterParameterToleranceOmitted => "writer.parameter-tolerance-omitted",
            Self::WriterSketchContentOmitted => "writer.sketch-content-omitted",
            Self::WriterSketchSupportSubstituted => "writer.sketch-support-substituted",
            Self::WriterConfigurationOmitted => "writer.configuration-omitted",
            Self::WriterConfigurationReadBackUnread => "writer.configuration-read-back-unread",
            Self::WriterTessellationOmitted => "writer.tessellation-omitted",
            Self::WriterSourceAssociationOmitted => "writer.source-association-omitted",
            Self::WriterBodyOmitted => "writer.body-omitted",
            Self::WriterFaceOmitted => "writer.face-omitted",
            Self::WriterGeometryOmitted => "writer.geometry-omitted",
            Self::WriterEdgeRangeAssumed => "writer.edge-range-assumed",
            Self::WriterRollbackAssumed => "writer.rollback-assumed",
            Self::WriterBodyDisplayAssumed => "writer.body-display-assumed",
            Self::WriterAppearanceOmitted => "writer.appearance-omitted",
            Self::WriterIntegerAsReal => "writer.integer-as-real",
            Self::WriterDesignRecordOmitted => "writer.design-record-omitted",
            Self::WriterAppearanceGuidAllocated => "writer.appearance-guid-allocated",
            Self::KernelDialectUnverified => "source.kernel-dialect-unverified",
            Self::KernelCarrierUnparseable => "source.kernel-carrier-unparseable",
            Self::KernelRecordsUnread => "source.kernel-records-unread",
            Self::GeometrySharedPcurveUnitConflict => "geometry.shared-pcurve-unit-conflict",
            Self::DialectLayerCollision => "source.dialect-layer-collision",
            Self::TextHeaderNoncanonical => "brep.text-header-noncanonical",
            Self::KernelHeaderToleranceUnresolved => "brep.header-tolerance-unresolved",
            Self::KernelHeaderMetadataUnresolved => "brep.header-metadata-unresolved",
            Self::ManifestMetadataUnresolved => "source.manifest-metadata-unresolved",
            Self::ManifestAssetFolderInferred => "source.manifest-asset-folder-inferred",
            Self::ContainerDirectoryRecovered => "container.directory-recovered",
            Self::UnindexedRecordsRetained => "source.unindexed-records-retained",
            Self::DesignIntentUndecoded => "design.intent-undecoded",
            Self::DesignIntentUnreadable => "design.intent-unreadable",
            Self::BodyDisplayNameAmbiguous => "design.body-display-name-ambiguous",
            Self::BodyMapUnread => "design.body-map-unread",
            Self::BodyMapBlobUnmatched => "design.body-map-blob-unmatched",
            Self::BodySelectorAmbiguous => "geometry.body-selector-ambiguous",
            Self::BodyOwnersUnread => "design.body-owners-unread",
            Self::BodyPresentationUnread => "design.body-presentation-unread",
            Self::BodyVisibilityAmbiguous => "design.body-visibility-ambiguous",
            Self::BodyDisplayNameAssumed => "design.body-display-name-assumed",
            Self::BodyPresentationOwnerUnresolved => "design.body-presentation-owner-unresolved",
            Self::BodyPhysicalMaterialUnresolved => "design.body-physical-material-unresolved",
            Self::WorkPlaneDisplayNameAmbiguous => "work-plane.display-name-ambiguous",
            Self::WorkPlaneDisplayNameUndecoded => "work-plane.display-name-undecoded",
            Self::ScopeTableUnread => "design.scope-table-unread",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::FeatureBodyHistoryIncomplete
            | Self::FeatureBodyHistoryOwnerUnresolved
            | Self::FeatureBodyHistoryUnread => Severity::Warning,
            Self::CamToolNumberReferenceAssumed => Severity::Warning,
            Self::CamStructureAssumed => Severity::Warning,
            Self::CamSetupAssumed => Severity::Warning,
            Self::CamToolReferenceLastAssumed => Severity::Warning,
            Self::CamNativeOnly => Severity::Warning,
            Self::CamDocumentUnreadable => Severity::Warning,
            Self::CamSetupScopeUnresolved => Severity::Warning,
            Self::CamSetupUnreadable => Severity::Warning,
            Self::CamOperationUnreadable => Severity::Warning,
            Self::CamToolUnreadable => Severity::Warning,
            Self::CamSelectionUnresolved => Severity::Warning,
            Self::CamStockOffsetModeUnread => Severity::Warning,
            Self::CamRecordFormUnread => Severity::Warning,
            Self::CamParameterUnitUnread => Severity::Warning,
            Self::CamToolUnitAssumed => Severity::Warning,
            Self::CamToolUnitUnread => Severity::Warning,
            Self::CamParameterConflict => Severity::Warning,
            Self::SettingsUpAxisCopyAssumed => Severity::Warning,
            Self::SceneOverrideRefused
            | Self::SettingsUpAxisUnrecognized
            | Self::SettingsUpAxisRecordUnreadable
            | Self::SettingsLengthUnitUnread => Severity::Warning,
            Self::SceneVisibilityNative => Severity::Warning,
            Self::SettingsUpAxisRecordZeroAssumed => Severity::Warning,
            Self::BendStationaryRoleAssumed
            | Self::BendLineOwnerOrderAssumed
            | Self::ConvertFaceOrderAssumed
            | Self::ConvertRuleAssumed
            | Self::MeshInlineFrameAssumed
            | Self::MeshInlineCurrentAssumed
            | Self::FilletCachedParameterAssumed
            | Self::FilletParameterUnitAssumed
            | Self::FeatureCachedParameterAssumed
            | Self::FeatureParameterUnitAssumed
            | Self::EdgeCachedParameterAssumed
            | Self::EdgeParameterUnitAssumed
            | Self::EdgeStoredRadiusInsideAssumed
            | Self::EdgeSignedOffsetsAssumed
            | Self::EdgeTangentDatumAssumed
            | Self::DraftPartingControlsPartial
            | Self::DraftNeutralAnchorAssumed
            | Self::DraftSidesAssumed
            | Self::DraftEarlierControlAssumed
            | Self::ContourVectorOwnerDistanceRoleAssumed
            | Self::ContourOwnerVectorDirectionAssumed
            | Self::ContourSettingsRuleReferenceAssumed
            | Self::ContourRuleRadiusAssumed
            | Self::ContourMaterialScalarFactorAssumed
            | Self::ContourInlineThicknessAssumed
            | Self::ContourDistanceDatabaseUnitAssumed
            | Self::ContourCachedOwnerDistanceAssumed
            | Self::UnfoldAllBendsFlagAssumed
            | Self::UnfoldMaterialScalarFactorAssumed
            | Self::SheetMetalRuleValuesAssumed
            | Self::SheetMetalRuleReliefAssumed
            | Self::SheetMetalSettingsMaskOrderAssumed
            | Self::SheetMetalSettingsSlotRoleAssumed
            | Self::SheetMetalScopeScalarNotThickness
            | Self::HemEarlierFrameAssumed
            | Self::HemFormAssumed
            | Self::FeatureExtrudeTerminationChangedSupportAssumed
            | Self::FeatureExtrudeFaceRecipeEveryNameAssumed
            | Self::FeatureExtrudeFaceRecipeBoundFaceAssumed
            | Self::FeatureFaceRecipeOwnNameAssumed
            | Self::FeatureExtrudeTargetCandidateAssumed
            | Self::FeatureExtrudeLimitFaceUnresolved
            | Self::FeatureFaceRecipeDesignReferenceStaleAssumed
            | Self::FeatureOffsetFacesCandidatesAssumed
            | Self::FeatureSurfaceDeleteFaceFirstOperandAssumed
            | Self::FeatureSurfaceDeleteFaceUnconfirmed
            | Self::FeatureDeleteFaceKeptCandidateDropped
            | Self::FeatureDeleteFaceUnconfirmed
            | Self::FeatureDeleteFaceTransitionFacesAssumed
            | Self::FeatureDatumReferencedFaceAssumed
            | Self::FeatureDecalTargetAssumed
            | Self::FeatureDatumRecipeAssumed
            | Self::FeatureDatumElementUnresolved
            | Self::FeatureShellRemovedFaceUnresolved
            | Self::FeatureFaceRecipePriorFeatureAssumed
            | Self::FeatureFaceRecipeFeatureSideAssumed
            | Self::UnfoldSettingsRuleReferenceAssumed => Severity::Warning,
            Self::SettingsLengthUnitCustomAssumed => Severity::Warning,
            Self::SettingsLengthUnitRecordZeroAssumed => Severity::Warning,
            Self::SettingsLengthUnitPrefixAssumed => Severity::Warning,
            Self::SceneOverrideAmbiguous
            | Self::SceneOverrideUnbound
            | Self::SceneOverrideDocumentUnread => Severity::Info,
            Self::ScopeOutputOwnerMismatch | Self::ScopeSketchOwnerMismatch => Severity::Warning,
            Self::WriterAppearancePropertiesOmitted => Severity::Warning,
            Self::WriterProceduralReduced => Severity::Warning,
            Self::WriterEdgeCurvesFitted => Severity::Warning,
            Self::WriterPcurveOmitted => Severity::Info,
            Self::WriterSubdOmitted => Severity::Warning,
            Self::WriterAssetOmitted => Severity::Warning,
            Self::WriterParameterOmitted => Severity::Warning,
            Self::WriterParameterToleranceOmitted => Severity::Warning,
            Self::WriterSketchContentOmitted => Severity::Warning,
            Self::WriterSketchSupportSubstituted => Severity::Warning,
            Self::WriterConfigurationOmitted => Severity::Warning,
            Self::WriterConfigurationReadBackUnread => Severity::Warning,
            Self::WriterTessellationOmitted => Severity::Warning,
            Self::WriterSourceAssociationOmitted => Severity::Info,
            Self::WriterBodyOmitted => Severity::Error,
            Self::WriterFaceOmitted => Severity::Error,
            Self::TopologyFacesNotEmitted => Severity::Error,
            Self::WriterGeometryOmitted => Severity::Warning,
            Self::WriterEdgeRangeAssumed => Severity::Warning,
            Self::WriterRollbackAssumed => Severity::Warning,
            Self::WriterBodyDisplayAssumed => Severity::Warning,
            Self::WriterAppearanceOmitted => Severity::Warning,
            Self::WriterIntegerAsReal => Severity::Info,
            Self::WriterDesignRecordOmitted => Severity::Warning,
            Self::WriterAppearanceGuidAllocated => Severity::Warning,
            Self::ScopeOwnerUnresolved
            | Self::ScopeOwnerPositionAssumed
            | Self::ScopeOutputOwnerUnresolved
            | Self::OperationPoseApplied
            | Self::OperationPoseVersionAssumed
            | Self::OperationPoseFrameAssumed
            | Self::OperationPoseFlagsAssumed
            | Self::OperationPoseNative
            | Self::OperationPoseSuperseded
            | Self::BodylessDesignCarrier
            | Self::EmptyDesign
            | Self::XrefPlacementMetadataNative
            | Self::XrefPlacementCurrentPose
            | Self::XrefCurrentPoseNative
            | Self::ComponentBodyOwnerPlacementAgreed
            | Self::LocalOccurrenceCurrentPose
            | Self::LocalOccurrenceCurrentPoseNative
            | Self::XrefContainedPose
            | Self::XrefContainedPoseNative
            | Self::XrefOwnedPose
            | Self::XrefOwnedPoseNative
            | Self::AssemblyComponentsExternal
            | Self::NurbsSurfaceCarrier
            | Self::NurbsCurveCarrier
            | Self::MeshSurfaceSentinel
            | Self::MeshGuidBytesUninterpreted
            | Self::MeshBodyBytesUninterpreted
            | Self::MeshWrapperBytesUninterpreted
            | Self::MeshOwnerBytesUninterpreted
            | Self::MeshScopePrefixUninterpreted
            | Self::SketchRegionBodyOmitted
            | Self::SketchCurveRegionBoundary
            | Self::SketchCurveUnprofiledSelected
            | Self::ReferenceImageFlagAssumed
            | Self::FeaturePatternOptimizedComputeAssumed
            | Self::VertexToleranceWidened => Severity::Info,
            Self::HistoryBindingBudgetExceeded
            | Self::HistoryBindingWorkExceeded
            | Self::RecipeSideSearchBudgetExceeded
            | Self::FaceRecipeMatchWorkExceeded
            | Self::HistoryRecordFramingFailed
            | Self::MeshContainerUndecoded
            | Self::MeshInlineUndecoded
            | Self::MeshOnlyDesignUntransferred
            | Self::DesignRecordsUntransferred
            | Self::MissingGeometryStream
            | Self::XrefCycle
            | Self::XrefMemberMissing
            | Self::XrefMemberUndecoded
            | Self::DesignIntentUndecoded
            | Self::DesignIntentUnreadable => Severity::Error,
            Self::GeometryNotTransferred | Self::TopologyNotTransferred => Severity::Blocking,
            Self::OperationPoseDisagrees
            | Self::DimensionCompanionUntyped
            | Self::BodyReferenceTailUntyped
            | Self::WorkPlaneFrameUnbound
            | Self::WorkPlaneInferredAxisAssumed
            | Self::JointOriginInferredAxisAssumed
            | Self::WorkPlaneConstructionUnread
            | Self::WorkPlaneThreePointUnchecked
            | Self::WorkPlaneOffsetParentUnread
            | Self::WorkPlaneOffsetParentInferred
            | Self::WorkPlaneInputRolesUnchecked
            | Self::WorkPlaneEdgeListAssumed
            | Self::CylinderPlacementUnbound
            | Self::CylinderLocalFrameAssumed
            | Self::CylinderBodiesUnparsed
            | Self::SpherePrefixFramingAssumed
            | Self::SpherePlacementFlagsAssumed
            | Self::SphereLocalMatrixFramingAssumed
            | Self::SphereLocalFrameAssumed
            | Self::SpherePlacementFrameAssumed
            | Self::SphereDiameterOwnerAssumed
            | Self::SphereDiameterSourceAssumed
            | Self::TorusPlacementFrameAssumed
            | Self::TorusPlacementFlagsAssumed
            | Self::TorusLocalFrameAssumed
            | Self::TorusPositionAssumed
            | Self::PlacementConstructionUntyped
            | Self::ConstructionTrackingPathUntyped
            | Self::ConstructionClosingFlagAssumed
            | Self::SketchFixedPointAssumed
            | Self::SketchCurveTailConstructionAssumed
            | Self::SketchSplineLayoutAssumed
            | Self::SketchTypedReferenceCurveAssumed
            | Self::SketchFixedLineAssumed
            | Self::SketchFixedArcAssumed
            | Self::DimensionPairedFlagAssumed
            | Self::DimensionCompanionRelationAssumed
            | Self::DimensionFrameRelationAssumed
            | Self::SketchOriginAssumed
            | Self::SketchPlacementUnitAssumed
            | Self::SketchOffsetOneOperandAssumed
            | Self::ChamferEdgeRoleAssumed
            | Self::ChamferFixedFaceGroupAssumed
            | Self::ChamferReferenceFaceAssumed
            | Self::ChamferAngleReferenceAssumed
            | Self::ChamferTangentChainAssumed
            | Self::ChamferParameterValueAssumed
            | Self::ChamferParameterUnitAssumed
            | Self::CoilTargetMembersAssumed
            | Self::CoilShortControlsAssumed
            | Self::CoilSupportSelectionAssumed
            | Self::CoilInferredAxisAssumed
            | Self::CoilSupportRefusedAssumed
            | Self::ConfigurationMemberUnassigned
            | Self::ConfigurationRuleUnbound
            | Self::ConfigurationActiveRowUnbound
            | Self::ActComponentLinkUnresolved
            | Self::ComponentBodyOwnerUnresolved
            | Self::ComponentBodyOwnerRosterAssumed
            | Self::ComponentBodyOwnerFallback
            | Self::StoredFrameOccurrence
            | Self::LocalOccurrenceInstanceNameAssumed
            | Self::LocalOccurrenceCarrierAssumed
            | Self::LocalOccurrenceSourceFrameAssumed
            | Self::LocalOccurrenceOwnerUnbound
            | Self::LocalOccurrenceOwnerCycle
            | Self::LocalOccurrenceExpansionLimit
            | Self::FeatureOccurrencePathUnresolved
            | Self::LocalOccurrenceUnplaced
            | Self::SketchOwnerUnresolved
            | Self::SketchNameComposedFromFeatureOrdinal
            | Self::FeatureConstructionNameComposed
            | Self::SketchMembershipConflict
            | Self::SketchFolderClosingReference
            | Self::SketchFolderUnprojected
            | Self::SketchContainerHeaderUnrecognized
            | Self::SketchGeometryGroupMemberUnlisted
            | Self::SketchGeometryGroupMemberUnbacklinked
            | Self::ComponentInsertUnplaced
            | Self::ComponentInsertCurrentPoseAssumed
            | Self::ComponentInsertOrderUnknown
            | Self::ComponentInsertContainerAssumed
            | Self::ComponentInsertLegacyFrameAssumed
            | Self::SavedFreeEdgeBodyUnowned
            | Self::LocalOccurrenceSourceUnregistered
            | Self::RemovedOccurrenceSuppressed
            | Self::RemovedOccurrenceAssumed
            | Self::RemovedOccurrenceNative
            | Self::LocalOccurrenceEnvelopeNative
            | Self::OccurrenceVisibilityNative
            | Self::LocalComponentPathNative
            | Self::LocalOccurrenceEnvelopeSuperseded
            | Self::LocalOccurrenceTypeUnregistered
            | Self::RootInstanceDefinitionUnbound
            | Self::ComponentDefinitionRevised
            | Self::ComponentPropertiesUnread
            | Self::ComponentPropertyUnassigned
            | Self::ComponentPropertiesUnplaced
            | Self::ComponentNamingSpaceUnbound
            | Self::ComponentReferenceContextAssumed
            | Self::AssemblyAlignmentPartial
            | Self::AssemblyJointOriginEnvelopeMatrixDiscarded
            | Self::AssemblyJointOriginFramesDisagree
            | Self::AssemblyJointOriginIdentityMarkerDiscarded
            | Self::AssemblyLinkedMemberUnjoined
            | Self::AssemblyJointUnprojected
            | Self::AssemblyJointMotionUndecoded
            | Self::AssemblyJointAngularLimitsNative
            | Self::AssemblyJointLimitsUnread
            | Self::AssemblyJointLimitsAssumed
            | Self::AssemblyJointOffsetAssumed
            | Self::AssemblyJointDriveNative
            | Self::AssemblyJointMotionRecordAssumed
            | Self::AssemblyJointMotionRecordUnbound
            | Self::AssemblyJointRestUnprojected
            | Self::AssemblyDesignJointUnprojected
            | Self::AssemblyRigidGroupMajorityAssumed
            | Self::AssemblyRigidGroupMemberUnplaced
            | Self::AssemblyRigidJointAssumed
            | Self::AssemblyRigidGroupAssumed
            | Self::AssemblyJointOwnerUnread
            | Self::AssemblyRigidGroupComponentOmitted
            | Self::AssemblyRigidGroupOriginUnplaced
            | Self::AssemblyJointActivationAssumed
            | Self::AssemblyMotionLinkDirectionAssumed
            | Self::AssemblyJointStateNative
            | Self::AssemblyRigidGroupLightBulbAssumed
            | Self::AssemblyOccurrencePinNative
            | Self::AssemblyOccurrencePinStateAssumed
            | Self::OccurrenceVisibilityOrderAssumed
            | Self::AssemblyOccurrencePinFrameNative
            | Self::AssemblyJointSuppressionConflict
            | Self::AssemblyJointSuppressionAssumed
            | Self::AssemblyTailMarkerAssumed
            | Self::AssemblyNoResultPathsAssumed
            | Self::AssemblyJointMotionAssumedRigid
            | Self::AssemblyOperandPathPairsNative
            | Self::AssemblyOperandDescentUnresolved
            | Self::AssemblyJointSourceBindingAssumed
            | Self::AssemblyConnectorOperandsAssumed
            | Self::AssemblyGeometricLinearAssumed
            | Self::AssemblyGeometricAlignmentNative
            | Self::AssemblyGeometricAngleSenseAssumed
            | Self::AssemblyGeometricOperandPoseAssumed
            | Self::AssemblyMotionBindingAssumed
            | Self::AssemblyAdditionalOwnerMotionAssumed
            | Self::AssemblyTailSlotUnverified
            | Self::AssemblyScopeGrammarUnread
            | Self::AssemblyJointClaimedTwice
            | Self::AssemblyOperandNestedPathRetained
            | Self::AssemblyLocatorPrefixFrameAssumed
            | Self::AssemblyOperandPathWordAssumed
            | Self::AssemblyMemberJointPlacementBound
            | Self::AssemblyOperandDescentAmbiguous
            | Self::AssemblyRootPathIdentitiesNative
            | Self::DrawingDocumentOmitted
            | Self::DesignBodyBindingUnresolved
            | Self::BodyPresentationOwnerUnresolved
            | Self::BodyPhysicalMaterialUnresolved
            | Self::HistoryOnlyBodyOmitted
            | Self::ConsumedBodyEndAssumed
            | Self::FlaggedBaseFeatureBodySelected
            | Self::DecalPlacementLayoutAssumed
            | Self::DecalPlacementNormalAssumed
            | Self::DecalPlacementOrientationAssumed
            | Self::DecalImageUnresolved
            | Self::CanvasImageUnresolved
            | Self::MeshTextureUnresolved
            | Self::DecalDefinitionUnresolved
            | Self::EdgeReferenceLostUnrepaired
            | Self::FeatureEdgeGroupMembersLost
            | Self::FeatureHistoryBodyBounded
            | Self::FeatureHistoryBodyUndecoded
            | Self::FeatureOwnedBodyPairingAssumed
            | Self::FeatureMeshImportStateAssumed
            | Self::FeatureOutputBodyUnbound
            | Self::FeatureOutputStateChainUnbound
            | Self::FeatureDerivedInstanceComponentInsertAssumed
            | Self::FeatureComponentInsertMembershipAssumed
            | Self::FeatureComponentInsertAmbiguous
            | Self::FeatureComponentInsertFrameFormAssumed
            | Self::FeatureComponentInsertKeyAssumed
            | Self::FeatureDerivedInstanceSourcesUnresolved
            | Self::FeatureDerivedInstanceCarrierPlacementAssumed
            | Self::FeatureDerivedInstanceUnplacedSuppressed
            | Self::FeatureOccurrenceSuppressionAssumed
            | Self::FeatureDerivedInstanceScopePlacementAssumed
            | Self::FeatureDerivedInstanceContextTransformAssumed
            | Self::FeatureDerivedInstancePlacementUnrepresentable
            | Self::FeatureDerivedInstanceDefinitionUnresolved
            | Self::FeaturePasteSourcesUnresolved
            | Self::FeatureTimelineOwnerCompeting
            | Self::FeatureTimelineNullSlotAssumed
            | Self::FeatureTimelineOwnerUnpaired
            | Self::FeatureOrderUnread
            | Self::FeaturePatternFeatureSeedSubstituted
            | Self::FeatureMirrorPlaneWorkPlaneAssumed
            | Self::FeatureMirrorPlaneFrameAssumed
            | Self::FeatureMirrorOriginPlaneFrameAssumed
            | Self::FeatureMirrorWorkPlaneFrameAssumed
            | Self::FeatureMirrorPlaneStoredFrameAssumed
            | Self::FeatureMirrorPlaneResultAssumed
            | Self::FeatureMirrorPlaneUnresolved
            | Self::FeatureRevolveAxisStoredLineAssumed
            | Self::FeatureRevolvePlaneWorkPlaneAssumed
            | Self::FeatureRevolveAxisSenseAssumed
            | Self::FeatureRevolveAxisTransitionAssumed
            | Self::FeatureCircularPatternControlsAssumed
            | Self::FeaturePatternAxisComponentAssumed
            | Self::FeaturePatternPayloadSeedUnconfirmed
            | Self::FeatureRectangularPatternDistanceFormAssumed
            | Self::FeatureRectangularPatternDirectionTwoRecordAssumed
            | Self::FeatureCircularPatternAxisLinksNative
            | Self::FeatureRectangularPatternDirectionLinksNative
            | Self::FeatureRectangularPatternConstructionNative
            | Self::FeatureDesignOperandOmitted
            | Self::FeatureParameterValueUnbound
            | Self::FeatureDesignOperandNative
            | Self::FeatureSelectionReferenceLost
            | Self::FeatureDeriveSourceVersionAssumed
            | Self::FeatureBodyTailUnbound
            | Self::FeatureOperandSetIncomplete
            | Self::FeaturePickStateUnstored
            | Self::FeatureBodyTailSlotAssumed
            | Self::FeatureConsumedBodySlotAssumed
            | Self::FeatureWorkingBodySlotAssumed
            | Self::FeatureBodyDesignLinkAssumed
            | Self::FeatureNativeValueOmitted
            | Self::FeatureExtrudePrologueUnparsed
            | Self::FeatureExtrudeWallBlockUnparsed
            | Self::FeatureRectangularPatternDirectionRecordDisagrees
            | Self::FeatureSweepPathUnresolved
            | Self::FeatureSweepResultModeInferred
            | Self::FeatureSweepRailTurnAssumed
            | Self::FeaturePipePathParameterizationAssumed
            | Self::SurfacePatchInteriorConstraintAssumed
            | Self::SurfacePatchUnnamedGroupsAssumedInactive
            | Self::SurfacePatchUnorderedReferenceRunsAssumed
            | Self::FeatureBoxOffsetFrameAssumed
            | Self::FeatureBoxSupportFrameAssumed
            | Self::FeatureBoxSupportFlagsAssumed
            | Self::FeatureDefinitionIncomplete
            | Self::SheetThicknessUnruled
            | Self::SheetMetalRuleControlsNative
            | Self::BaseFlangeSideAssumed
            | Self::FeaturePointDirectionInputsUnrepresented
            | Self::HoleParametersIndependentAssumed
            | Self::HoleExtentLeadingWordAssumed
            | Self::HoleThroughAllBodyFaceAssumed
            | Self::HoleParticipantBodyUnverified
            | Self::HoleThroughAllAssumed
            | Self::HoleStartFaceAssumed
            | Self::HoleEdgeFractionAssumed
            | Self::HoleDirectionControlAssumed
            | Self::HoleTappedDiameterStored
            | Self::HoleThreadMinorDiameterAssumed
            | Self::HoleTaperTappedBoreCylindrical
            | Self::FeatureBaseFeatureNullFlagAssumed
            | Self::FeatureBaseFeatureSuffixRunOrderAssumed
            | Self::FeatureBaseFeatureStateBodyAssumed
            | Self::FeatureFilletPaddingAssumed
            | Self::FeatureFilletSetVersionAssumed
            | Self::FeatureFilletRunFlagUnread
            | Self::FeatureFilletFullRoundFieldsOpen
            | Self::FeatureFilletFullRoundGroupUnlistedAssumed
            | Self::FeatureFilletFullRoundCenterPointAssumed
            | Self::FeatureFilletMemberEdgeOrderAssumed
            | Self::FeatureFilletMidpointOrderAssumed
            | Self::FeatureFilletOffsetSideAssumed
            | Self::FeatureFilletSetFlagAssumed
            | Self::FeatureFilletSetInputUnresolved
            | Self::ThreadFullLengthAssumed
            | Self::ThreadEndAssumed
            | Self::ThreadModeledFlagAssumed
            | Self::ThreadModeledEntriesAbsent
            | Self::ThreadDetailNative
            | Self::ThreadFaceRadiusAboveMajorAssumed
            | Self::ThreadHoleNative
            | Self::ThreadConstructionUnresolved
            | Self::HoleStandardSizingAssumed
            | Self::FeatureScopeUnprojected
            | Self::EmbossControlsNative
            | Self::FeatureShellAuxiliaryReferencesNative
            | Self::EmbossPrefixUnparsed
            | Self::EmbossDepthSignAssumed
            | Self::EmbossScalarOwnerAssumed
            | Self::MeshSourceWholeBodyAssumed
            | Self::MeshCutSideAssumed
            | Self::MeshCombineVersionAssumed
            | Self::AlignOperandsUnresolved
            | Self::AlignEnvelopeUnparsed
            | Self::AlignConstructionUnparsed
            | Self::FeatureScopePayloadUninterpreted
            | Self::FeatureFilletSetConflict
            | Self::FeatureChamferSetConflict
            | Self::FeatureChamferSetLayoutAssumed
            | Self::FeatureChamferSetListUnread
            | Self::FeatureScopeEnvelopeSuperseded
            | Self::FeatureScopeEnvelopeUnparsed
            | Self::ParameterUnprojected
            | Self::ParameterOwnerUnparsed
            | Self::ParameterOwnerUnrecognized
            | Self::ParameterTrailerFlagUninterpreted
            | Self::ParameterHeaderFlagUninterpreted
            | Self::ParameterDrivenFlagAssumed
            | Self::ParameterRoleAssumed
            | Self::ParameterCompanionPayloadAssumed
            | Self::ParameterCompanionUnread
            | Self::DimensionFrameIntervalAssumed
            | Self::DimensionFrameUnread
            | Self::DimensionAngleSectorUnread
            | Self::DimensionAngleQuadrantAssumed
            | Self::FeatureEdgeOperandIntervalAssumed
            | Self::FeaturePositionOrderAssumed
            | Self::ParameterOwnerTrailerFlagUninterpreted
            | Self::ParameterOwnerUnstored
            | Self::ParameterUnitUntyped
            | Self::MaterialDistanceUnitUntyped
            | Self::MaterialTextureUnresolved
            | Self::MaterialTextureAmbiguous
            | Self::MaterialGuidAmbiguous
            | Self::MaterialTransparencyInvalid
            | Self::FaceAppearanceAmbiguous
            | Self::BodyOpacityNative
            | Self::BodyDisplayAssumed
            | Self::FaceAppearanceUnresolved
            | Self::FaceAppearanceUnread
            | Self::BodyAppearanceUnread
            | Self::BodyPresentationVersionAssumed
            | Self::BodyAppearanceOwnerAssumed
            | Self::SnapshotBodyMapOwnerAssumed
            | Self::BodyOverridePrecedenceAssumed
            | Self::OccurrenceAppearanceNative
            | Self::OccurrenceAppearanceAssumed
            | Self::ExtrudeScopeColorOmitted
            | Self::VisualTokenAssumed
            | Self::BodyOverrideSuperseded
            | Self::ParameterExpressionUnbound
            | Self::ParameterDependencyCycleBroken
            | Self::ParameterReferencedDesignUnscoped
            | Self::ParameterOwnerOutsideTimeline
            | Self::ParameterOwnerUnresolvedOmitted
            | Self::ParameterJointOriginOwnerAssumed
            | Self::ParameterNameBlank
            | Self::ConfigurationReferencedDesignUnscoped
            | Self::ConfigurationOverrideUnstated
            | Self::ConfigurationOverrideValueUnprojected
            | Self::ConfigurationScopeWithoutActiveRow
            | Self::ConfigurationPropertyUnprojected
            | Self::ConfigurationPartNumberNameAssumed
            | Self::HistoryRollbackUnread
            | Self::HistoryRollbackBoundUnread
            | Self::HistoryTimelineGroupUnread
            | Self::HistoryTimelineGroupNestingAssumed
            | Self::HistoryNewComponentUnread
            | Self::HistoryNewComponentStepFlagAssumed
            | Self::HistoryNewComponentFormAssumed
            | Self::HistoryExternalDeriveLayoutAssumed
            | Self::HistoryStateUnread
            | Self::HistoryStatesUnread
            | Self::HistoryStateBodyOmitted
            | Self::HistoryKernelWorkingBodyOmitted
            | Self::HistoryStateBodyConsumerUnresolved
            | Self::HistoricalFaceSlotIdentityAssumed
            | Self::HistoryStateTailAssumed
            | Self::HistoryHoleThreadStateAssumed
            | Self::HistoryStateOwnerAssumed
            | Self::HistoryStateBodyInherited
            | Self::HistoryStateMemberBodyInherited
            | Self::HistoryStateNameInherited
            | Self::HistoryStatePosesAssumed
            | Self::HistoryStateHeld
            | Self::HistoryStateInferred
            | Self::HistorySketchOwnerAssumed
            | Self::HistoryMemberComponentUnstated
            | Self::CoordinateSystemConstructionNative
            | Self::CoordinateSystemInputCountAssumed
            | Self::CoordinateSystemFrameUnresolved
            | Self::HistoricalFilletEdgeInferred
            | Self::HistoricalSweepWireReferenceAssumed
            | Self::HistoricalEdgeFirstNameAssumed
            | Self::HistoricalEdgeSelectionInferred
            | Self::HistoricalEdgeOneSideBaseAssumed
            | Self::HistoricalEdgeSelectionDeletedSetAssumed
            | Self::HistoricalEdgeSelectionLeftoverAssumed
            | Self::HistoricalEdgeSelectionSideNeighborAssumed
            | Self::HistoricalEdgeSelectionTwoClauseTailAssumed
            | Self::HistoricalEdgeSelectionUpdatedEdgeAssumed
            | Self::HistoricalEdgeSelectionFirstSidePairAssumed
            | Self::HistoricalEdgeSelectionTreatedPiecesAssumed
            | Self::HistoricalEdgeContinuityAssumedSharp
            | Self::HistoricalEdgeFaceMemberChangedFaceAssumed
            | Self::HistoricalEdgeHistoryInferred
            | Self::DerivedBaseHistoryAssumed
            | Self::HistoricalEdgeRecipeHistoryInferred
            | Self::HistoricalBodyRecipeHistoryInferred
            | Self::BodyRecipeSerializationFormAssumed
            | Self::HistoricalFilletEdgeAmbiguous
            | Self::HistoricalFilletEdgeOverlapAssumed
            | Self::HistoricalFilletEdgeCovering
            | Self::SketchRelationNativeRetained
            | Self::SketchEqualEllipsesNative
            | Self::SketchDimensionNativeRetained
            | Self::SketchPlacementUnprojected
            | Self::SketchPointUnprojected
            | Self::SketchCurveUndecoded
            | Self::SketchContainerUndecoded
            | Self::ConfigurationProjectionNative
            | Self::SketchOwnerConflict
            | Self::SketchRelationOwnerUnresolved
            | Self::SketchCurveUnprojected
            | Self::SketchSurfaceUnprojected
            | Self::SketchTextUnprojected
            | Self::SketchTextStyleUnprojected
            | Self::SketchRelationUnprojected
            | Self::SketchPatternStateUnprojected
            | Self::SketchGeometryFlagUnprojected
            | Self::SketchFixedLineUnprojected
            | Self::SketchFixedPointUnprojected
            | Self::SketchFixedLaneUnassigned
            | Self::SketchProfileSearchCapped
            | Self::SketchCurveUnprofiled
            | Self::DimensionUnprojected
            | Self::FeatureExtrudeProfileGroupNative
            | Self::FeatureExtrudeSketchTextSkipped
            | Self::FeatureExtrudeProfileGroupUnionAssumed
            | Self::FeatureExtrudeProfileCapAssumed
            | Self::FeatureExtrudeProfileSketchAbsent
            | Self::FeatureExtrudeSurfaceProfileAssumed
            | Self::FeatureExtrudeSymmetricMeasureUnstated
            | Self::FeatureExtrudeAuxiliarySelectionNative
            | Self::FeatureExtrudeFaceControlAssumed
            | Self::FeatureExtrudeTargetWordAssumed
            | Self::FeatureExtrudeFaceExtendAssumed
            | Self::FeatureExtrudeTargetOptionAssumed
            | Self::FeatureExtrudeThroughAllControlsAssumed
            | Self::FeatureExtrudeSideControlAssumed
            | Self::FeatureExtrudePrefixByteAssumed
            | Self::FeatureExtrudeWallBlockFlagAssumed
            | Self::FeatureExtrudeShapeTargetOrdinalAssumed
            | Self::FeatureExtrudeOpaqueDistanceWordAssumed
            | Self::FeatureExtrudeStartFaceAbsentAssumed
            | Self::FeatureExtrudeStartPointAssumed
            | Self::FeatureExtrudeStartOffsetDirectionAssumed
            | Self::FeatureExtrudeDirectionByCapsAssumed
            | Self::FeatureExtrudeOpposedNormalAssumed
            | Self::FeatureExtrudeTargetOffsetAssumed
            | Self::FeatureExtrudeTargetDirectionAssumed
            | Self::FeatureExtrudeSameSideShapeAssumed
            | Self::FeatureExtrudeZeroSideTaperIgnored
            | Self::FeatureExtrudeToolTaperAssumed
            | Self::FeatureExtrudeProfileMemberAssumed
            | Self::FeatureExtrudeProfileFaceOrderAssumed
            | Self::FeatureExtrudeProfileFaceSearchCapped
            | Self::FeatureExtrudeProfileCapFacesInferred
            | Self::FeatureExtrudeProfileFaceSideAssumed
            | Self::FeatureExtrudeProfileDeletedFacesInferred
            | Self::FeatureExtrudeProfileFaceSetDisputed
            | Self::FeatureExtrudeProfileFaceCurved
            | Self::FeatureSketchProfileFlagsAssumed
            | Self::FeatureUnevaluatedStateAssumed
            | Self::FeatureNoResultActiveAssumed
            | Self::FeatureStateByteAboveOne
            | Self::FeatureHoleSuppressionConflict
            | Self::FeatureHolePositionUnread
            | Self::FeatureThreadSuppressionConflict
            | Self::FeatureThreadSuppressionUnbound
            | Self::FeatureThreadFlagFormAssumed
            | Self::FeatureThreadFlagMarkedFormAssumed
            | Self::FeatureProfileArrangementCapped
            | Self::FeatureProfileJoinEnvelopeCapped
            | Self::FeatureProfileCrossingRunsCapped
            | Self::FeatureProfileDensificationCapped
            | Self::FeatureProfileCrossingLoopCapped
            | Self::FeatureProfileArrangementRegionAssumed
            | Self::FeatureProfileAfterStateCapAssumed
            | Self::FeatureProfileCrossingLoopAssumed
            | Self::FeatureProfileCoincidentDirectionAssumed
            | Self::FeatureProfileCoincidentBoundaryAssumed
            | Self::FeatureProfileUnnamedSplitIgnored
            | Self::FeatureProfileCrossingRunsAssumed
            | Self::FeatureProfilePartialEntryAssumed
            | Self::FeatureProfileArcBridgeAssumed
            | Self::FeatureProfileLoopFlagsAssumed
            | Self::FeatureProfileRegionIdentitiesStale
            | Self::FeatureProfileRegionUnresolved
            | Self::FeatureProfileWholeSketchAssumed
            | Self::FeatureProfileMemberReferenceLost
            | Self::FeatureProfileEntryKindAssumed
            | Self::FeatureProfileTextGlyphsAssumed
            | Self::FeatureProfileTextGlyphsNative
            | Self::FeatureProfileCutRegionsAssumed
            | Self::FeatureProfileIslandAbsenceAssumed
            | Self::FeatureProfilePiecePartitionAssumed
            | Self::FeatureProfileLaterCurveBoundaryAssumed
            | Self::FeatureProfileRevolveAxisSideAssumed
            | Self::FeatureProfileCoincidentCirclePieceAssumed
            | Self::FeatureProfilePolylineSideAssumed
            | Self::FeatureProfileCapOutlineAssumed
            | Self::FeatureProfileCapCarrierAssumed
            | Self::FeatureProfileCutFaceUnread
            | Self::FeatureProfileShortestLoopAssumed
            | Self::FeatureProfileHalfLineSpanAssumed
            | Self::FeatureProfileHoleBoundaryInferred
            | Self::FeatureProfileRegionHoleInferred
            | Self::FeatureProfileRegionDivisionAssumed
            | Self::FeatureProfileRegionDivisionSkipped
            | Self::FeatureProfileUntypedLocalIdAssumed
            | Self::FeatureProfileTransitionRegionAssumed
            | Self::FeatureProfilePartsOutlineAssumed
            | Self::FeatureProfileLengthenedLineAssumed
            | Self::FeatureProfileLineDirectionAssumed
            | Self::FeatureProfileChangedCurveAssumed
            | Self::FeatureProfileBodyCircleRingsAssumed
            | Self::FeatureSpatialProfileTransitionAssumed
            | Self::DeleteFaceFrameControlsAssumed
            | Self::SurfaceDeleteFaceWidePrologueAssumed
            | Self::FeatureSurfaceOffsetGroupOrdinalsAssumed
            | Self::FeatureFormSourceUnavailable
            | Self::FeatureFormDefinitionUnavailable
            | Self::FeatureFormMembershipUnresolved
            | Self::FeatureFormEmptyMembershipAssumed
            | Self::FeatureFormLegacySerializerMembershipAssumed
            | Self::FeatureFormLegacySerializerOrderAssumed
            | Self::FeatureFormCageBindingAmbiguous
            | Self::FeatureFormBodyReferencesPartialAssumed
            | Self::FeatureFormBodyRegistrationUnsupported
            | Self::FeatureFormReferenceTypeConflict
            | Self::FeatureFormForeignReferenceUnresolved
            | Self::FeatureFormTrackingOwnerConflict
            | Self::FeatureFormTrackingRunUnresolved
            | Self::FeatureFormTrackingFixedSlotsAssumed
            | Self::FeatureFormSerializerReferenceUnresolved
            | Self::FeatureFormMembershipConflict
            | Self::FeatureScaleLayoutAssumed
            | Self::FeatureScaleMatrixWordAssumed
            | Self::FeatureScaleUnlistedGroupsAssumed
            | Self::FeatureWorkAxisInputRolesUnchecked
            | Self::FeatureWorkAxisRuleUnassigned
            | Self::FeatureWorkAxisNormalAtPointRolesAssumed
            | Self::FeatureWorkAxisEndpointToleranceAssumed
            | Self::FeatureWorkAxisNonzeroParametersSolvedAssumed
            | Self::FeatureWorkAxisPartialCarrierSolvedAssumed
            | Self::FeatureWorkAxisTwoPointOperandsUnresolvedSolvedAssumed
            | Self::FeatureWorkAxisTwoPointConflictSolvedAssumed
            | Self::FeatureWorkAxisGeometryUnrepresentable
            | Self::FeatureWorkAxisBindingUnresolved
            | Self::FeatureWorkAxisLeadingBlockLayoutAssumed
            | Self::FeatureWorkAxisUnsupportedVersionLegacyLayoutAssumed
            | Self::FeatureWorkAxisLegacyLayoutAssumed
            | Self::FeatureWorkAxisCandidatesUnresolved
            | Self::FeatureWorkAxisInputNull
            | Self::FeatureWorkAxisPartialLineNative
            | Self::FeatureReverseNormalBodyUnverified
            | Self::FeatureExtrudeParticipantBodyUnverified
            | Self::FeatureReverseNormalLinkUnplaced
            | Self::FeatureReverseNormalLinkShared
            | Self::FeatureCombineToolExternalFinalStateAssumed
            | Self::FeatureSilhouetteSplitPrefixUnparsed
            | Self::FeatureRibWallFinishNative
            | Self::FeatureRibWallControlAssumed
            | Self::ReplaceFaceFrameAssumed
            | Self::ReplaceFaceIdentityAssumed
            | Self::ReplaceFaceFlaggedPrefixWordAssumed
            | Self::SurfaceUntrimFrameAssumed
            | Self::SurfaceUntrimStoredLoopGroupsAssumed
            | Self::SurfaceUntrimExtensionUnresolved
            | Self::SurfaceUntrimNegativeExtensionAssumed
            | Self::SurfaceUntrimPaddingAssumed
            | Self::SurfaceUntrimTrailingIdentityAssumed
            | Self::UnstitchFrameAssumed
            | Self::UnstitchPrologueControlsAssumed
            | Self::FeatureCombineMiddleListOmittedAssumed
            | Self::FeatureCombineComponentDestinationAssumed
            | Self::FeatureCombineNamedTailPrologueAssumed
            | Self::FeatureCombineToolExternalBodyUnbound
            | Self::FeatureCombineToolEntityUnbound
            | Self::FeatureCombinePrologueAssumed
            | Self::FeatureCombineOperationEntriesAssumed
            | Self::FeatureCombineKeptToolsJoinAssumed
            | Self::FeatureCombineKeptToolsCutAssumed
            | Self::FeatureCombineOperandListRefused
            | Self::FeatureCombineToolConsumptionAssumed
            | Self::FeatureSplitFaceGroupsUnresolved
            | Self::FeatureSplitFaceCarrierTypeAssumed
            | Self::FeatureDirectionFrameAssumed
            | Self::FeatureSplitFaceIndexedOperandAssumed
            | Self::FeatureFixedFilletAssignmentNative
            | Self::FeatureFilletSetListNative
            | Self::FeatureExtrudeExtentNative
            | Self::FeatureExtrudeTerminationMissing
            | Self::FeatureRevolveLayoutAssumed
            | Self::FeatureRevolveFrameUnmatched
            | Self::FeatureMoveTransformAssumed
            | Self::FeatureMoveTransformReferencesAssumed
            | Self::FeatureMoveScopeReferencesAssumed
            | Self::FeatureMoveFaceScopeReferencesAssumed
            | Self::FeatureMoveFaceSelectionUnbound
            | Self::FeatureMoveFaceTypeAssumed
            | Self::FeatureMoveFaceTypeConflict
            | Self::FeatureMoveFacePrologueAssumed
            | Self::FeatureMoveFaceMatrixAssumed
            | Self::FeatureMoveTransformModeAssumed
            | Self::FeatureMoveTransformPrefixAssumed
            | Self::FeatureMoveTransformIdentityAssumed
            | Self::PositionEnvelopeUnparsed
            | Self::PositionFrameAssumed
            | Self::FeatureAlignMotionAssumed
            | Self::FeatureAlignIdentityAssumed
            | Self::FeatureModifyUnlistedGroupsAssumed
            | Self::FeatureModifyTableAssumed
            | Self::FeatureModifyStateAssumed
            | Self::FeatureLoftSettingsAssumed
            | Self::FeatureLoftListsUnresolved
            | Self::FeatureLoftRailRoleAssumed
            | Self::FeatureLoftMergeFlagAssumed
            | Self::FeatureLoftEndConditionAssumed
            | Self::FeatureLoftSectionAmbiguous
            | Self::FeatureLoftSectionUnresolved
            | Self::FeatureLoftPointUnresolved
            | Self::FeatureSurfaceExtendMethodUnresolved
            | Self::FeatureSplitToolExtensionUnresolved
            | Self::FeatureSplitBodyFaceToolGroupAssumed
            | Self::FeatureSplitToolFaceUnresolved
            | Self::HoleTerminationUnresolved
            | Self::FeatureSplitSketchNormalAssumed
            | Self::FeatureSelectionSketchOrBodyAssumed
            | Self::FeatureDerivedSourceAssumed
            | Self::FeatureSurfaceExtendDistanceNonpositive
            | Self::FeatureSurfaceBoundaryFlagRecordAssumed
            | Self::FeaturePathPatternFeatureSeedAssumed
            | Self::FeaturePathPatternReorderedSettingsAssumed
            | Self::FeaturePathPatternSettingsFrameAssumed
            | Self::FeaturePathPatternStartPlacementAssumed
            | Self::SurfaceRuledHeaderAssumed
            | Self::SurfaceRuledInputAssumed
            | Self::ThickenThicknessUnresolved
            | Self::FeatureShellThicknessUnresolved
            | Self::ThickenFrameAssumed
            | Self::FeatureShellTableMembersAssumed
            | Self::FeatureShellRemovedFacesAssumed
            | Self::FeatureShellGroupRolesAssumed
            | Self::FeatureTrimMemberTypeAssumed
            | Self::FeatureBoundaryFillToolsAssumed
            | Self::FeatureFaceOperandFallbackReplacedByRecipeEdge
            | Self::FeatureFaceOperandFallbackContradicted
            | Self::FeatureExtrudeTargetDisputed
            | Self::FeaturePatternInstanceSearchCapped
            | Self::BrepBlobUndecoded
            | Self::MeshContainerUnjoined
            | Self::MeshContainerMissing
            | Self::MeshBodyUnjoined
            | Self::MeshRecordUnjoined
            | Self::MeshAttributeNotTransferred
            | Self::MeshComponentFlagUninterpreted
            | Self::MeshOperationRecordsNative
            | Self::MeshFaceGroupsAssumed
            | Self::MeshBodyWordsNative
            | Self::MeshCollectionWordsNative
            | Self::XrefLineageDisagrees
            | Self::XrefPropertyUninterpreted
            | Self::XrefIdentityBlank
            | Self::XrefRedirectionFromLineage
            | Self::XrefLineageAmbiguous
            | Self::XrefArchiveIdentityDisagrees
            | Self::XrefPlacementLeadingNullDiscriminatorAssumed
            | Self::XrefPlacementLeadingTargetDiffersAssumed
            | Self::XrefPlacementOrdinalPrefixOneAssumed
            | Self::XrefPlacementUndecoded
            | Self::XrefPlacementPoseUnstated
            | Self::XrefPlacementIdentityAssumed
            | Self::XrefPlacementRoleUnbound
            | Self::XrefCurrentPoseAmbiguous
            | Self::LocalOccurrenceCurrentPoseAmbiguous
            | Self::LocalOccurrencePathPose
            | Self::LocalOccurrencePathPoseUnresolved
            | Self::LocalOccurrencePathPoseDisagrees
            | Self::LocalOccurrencePathPoseSuperseded
            | Self::LocalOccurrencePathChainUnresolved
            | Self::LocalOccurrencePathPoseInferred
            | Self::LocalOccurrenceMarkedPreludeAssumed
            | Self::LocalOccurrenceObjectPreludeAssumed
            | Self::LocalOccurrencePathlessPreludeAssumed
            | Self::LocalOccurrenceOrdinalPrefixOneAssumed
            | Self::PlacementChildrenDiffer
            | Self::InstanceReferenceShared
            | Self::XrefContainedPoseDisagrees
            | Self::XrefOwnedPoseDisagrees
            | Self::XrefPlacementMetadataMissing
            | Self::DocumentTypeAssumed
            | Self::XrefPlacementSuperseded
            | Self::XrefOwnerUnresolved
            | Self::JointPlacedOccurrenceUnsolved
            | Self::MeshVertexPrecisionReduced
            | Self::SurfaceShapeNotDecoded
            | Self::ProceduralCurveUndecoded
            | Self::ProceduralCurveApproximated
            | Self::ProceduralSupportChartUnresolved
            | Self::LineEndpointOffCarrier
            | Self::SpringSupportPcurveUnresolved
            | Self::PcurveUndecoded
            | Self::BlendSupportPartial
            | Self::HelixAxisAssumed
            | Self::IntersectionWayAssumed
            | Self::BodyMapSelectorsOrdinalAssumed
            | Self::BodyLinkLengthAssumed
            | Self::PersistentSubentityTagUnreadable
            | Self::BodyMembersUnreadable
            | Self::SolvedRecordUntyped
            | Self::MaterialNotTransferred
            | Self::TsplineRecordUntyped
            | Self::TsplineRadialMapUnresolved
            | Self::TsplineSharpListAssumed
            | Self::TsplineVertexWeightUntransferred
            | Self::SourceDialectUnverified
            | Self::KernelDialectUnverified
            | Self::KernelCarrierUnparseable
            | Self::KernelRecordsUnread
            | Self::GeometrySharedPcurveUnitConflict
            | Self::DialectLayerCollision
            | Self::TextHeaderNoncanonical
            | Self::KernelHeaderToleranceUnresolved
            | Self::KernelHeaderMetadataUnresolved
            | Self::ManifestMetadataUnresolved
            | Self::ManifestAssetFolderInferred
            | Self::ContainerDirectoryRecovered
            | Self::UnindexedRecordsRetained
            | Self::BodyDisplayNameAmbiguous
            | Self::BodyMapUnread
            | Self::BodyMapBlobUnmatched
            | Self::BodySelectorAmbiguous
            | Self::BodyOwnersUnread
            | Self::BodyPresentationUnread
            | Self::BodyVisibilityAmbiguous
            | Self::BodyDisplayNameAssumed
            | Self::WorkPlaneDisplayNameAmbiguous
            | Self::WorkPlaneDisplayNameUndecoded
            | Self::ScopeTableUnread
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAmbiguous
            | Self::DesignSketchRelationSinglePoint
            | Self::DesignSketchRelationNative
            | Self::DesignScopeBodyUnspanned
            | Self::SketchSpatialConstructionAssumed
            | Self::SketchSpatialAxisAssumed
            | Self::DesignSketchEntityNative
            | Self::DesignSketchDerivationSourceNative
            | Self::DesignSketchDerivationSourceAssumed
            | Self::DesignSketchDerivationHistoryAssumed
            | Self::DesignSketchDerivationOperandAssumed
            | Self::DesignSketchDerivationComponentAssumed
            | Self::DesignSketchDerivationModeNative
            | Self::SketchDerivationUndecoded
            | Self::SketchDerivationConflict
            | Self::DesignSketchDimensionUnbound
            | Self::SketchRelationFinalByteAssumed
            | Self::TopologyFaceBoundaryUnstated => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::FeatureBodyHistoryIncomplete
            | Self::FeatureBodyHistoryOwnerUnresolved
            | Self::FeatureBodyHistoryUnread => LossTaxonomy::FeatureHistoryRetained,
            Self::CamToolNumberReferenceAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CamStructureAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CamSetupAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CamToolReferenceLastAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CamNativeOnly => LossTaxonomy::RecordNotTyped,
            Self::CamDocumentUnreadable => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamSetupScopeUnresolved => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamSetupUnreadable => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamOperationUnreadable => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamToolUnreadable => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamSelectionUnresolved => LossTaxonomy::SourceAssociationOmitted,
            Self::CamStockOffsetModeUnread => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamRecordFormUnread => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamParameterUnitUnread => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamToolUnitAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CamToolUnitUnread => LossTaxonomy::ObjectRecordsUntransferred,
            Self::CamParameterConflict => LossTaxonomy::DecodeDiagnostic,
            Self::SettingsUpAxisCopyAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::SceneOverrideRefused
            | Self::SettingsUpAxisUnrecognized
            | Self::SettingsUpAxisRecordUnreadable
            | Self::SettingsLengthUnitUnread => LossTaxonomy::RecordNotTyped,
            Self::OccurrenceVisibilityNative => LossTaxonomy::AttributesNotTransferred,
            Self::SceneVisibilityNative => LossTaxonomy::RecordNotTyped,
            Self::SettingsUpAxisRecordZeroAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::BendStationaryRoleAssumed
            | Self::BendLineOwnerOrderAssumed
            | Self::ConvertFaceOrderAssumed
            | Self::ConvertRuleAssumed
            | Self::MeshInlineFrameAssumed
            | Self::MeshInlineCurrentAssumed
            | Self::FilletCachedParameterAssumed
            | Self::FilletParameterUnitAssumed
            | Self::FeatureCachedParameterAssumed
            | Self::FeatureParameterUnitAssumed
            | Self::EdgeCachedParameterAssumed
            | Self::EdgeParameterUnitAssumed
            | Self::EdgeStoredRadiusInsideAssumed
            | Self::EdgeSignedOffsetsAssumed
            | Self::EdgeTangentDatumAssumed
            | Self::DraftPartingControlsPartial
            | Self::DraftNeutralAnchorAssumed
            | Self::DraftSidesAssumed
            | Self::DraftEarlierControlAssumed
            | Self::ContourVectorOwnerDistanceRoleAssumed
            | Self::ContourOwnerVectorDirectionAssumed
            | Self::ContourSettingsRuleReferenceAssumed
            | Self::ContourRuleRadiusAssumed
            | Self::ContourMaterialScalarFactorAssumed
            | Self::ContourInlineThicknessAssumed
            | Self::ContourDistanceDatabaseUnitAssumed
            | Self::ContourCachedOwnerDistanceAssumed
            | Self::UnfoldAllBendsFlagAssumed
            | Self::UnfoldMaterialScalarFactorAssumed
            | Self::SheetMetalRuleValuesAssumed
            | Self::SheetMetalRuleReliefAssumed
            | Self::SheetMetalSettingsMaskOrderAssumed
            | Self::SheetMetalSettingsSlotRoleAssumed
            | Self::SheetMetalScopeScalarNotThickness
            | Self::HemEarlierFrameAssumed
            | Self::HemFormAssumed
            | Self::UnfoldSettingsRuleReferenceAssumed => LossTaxonomy::FeatureHistoryRetained,
            Self::SettingsLengthUnitCustomAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::SettingsLengthUnitRecordZeroAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::SettingsLengthUnitPrefixAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::SceneOverrideAmbiguous | Self::SceneOverrideUnbound => {
                LossTaxonomy::FeatureHistoryRetained
            }
            Self::SceneOverrideDocumentUnread => LossTaxonomy::AssemblyComponentsExternal,
            Self::ScopeOutputOwnerMismatch
            | Self::ScopeOutputOwnerUnresolved
            | Self::ScopeSketchOwnerMismatch => LossTaxonomy::FeatureHistoryRetained,
            Self::WriterAppearancePropertiesOmitted => LossTaxonomy::AppearanceReduced,
            Self::WriterProceduralReduced => LossTaxonomy::ProceduralReduced,
            Self::WriterEdgeCurvesFitted => LossTaxonomy::GeometryNotTransferred,
            Self::WriterPcurveOmitted => LossTaxonomy::PcurveOmitted,
            Self::WriterSubdOmitted => LossTaxonomy::SubdOmitted,
            Self::WriterAssetOmitted => LossTaxonomy::AssetNotTransferred,
            Self::WriterParameterOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterParameterToleranceOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterSketchContentOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterSketchSupportSubstituted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterConfigurationOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterConfigurationReadBackUnread => LossTaxonomy::DecodeDiagnostic,
            Self::WriterTessellationOmitted => LossTaxonomy::TessellationOmitted,
            Self::WriterSourceAssociationOmitted => LossTaxonomy::SourceAssociationOmitted,
            Self::WriterBodyOmitted => LossTaxonomy::TopologyNotTransferred,
            Self::WriterFaceOmitted => LossTaxonomy::TopologyNotTransferred,
            Self::WriterGeometryOmitted => LossTaxonomy::GeometryNotTransferred,
            Self::WriterEdgeRangeAssumed => LossTaxonomy::TopologyGaugeSubstituted,
            Self::WriterRollbackAssumed => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterBodyDisplayAssumed => LossTaxonomy::AppearanceReduced,
            Self::WriterAppearanceOmitted => LossTaxonomy::MaterialNotTransferred,
            Self::WriterIntegerAsReal => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterDesignRecordOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterAppearanceGuidAllocated => LossTaxonomy::MetadataNotTransferred,
            Self::DimensionCompanionUntyped
            | Self::BodyReferenceTailUntyped
            | Self::PlacementConstructionUntyped
            | Self::ConstructionTrackingPathUntyped
            | Self::ParameterOwnerUnparsed
            | Self::HistoryRecordFramingFailed
            | Self::SolvedRecordUntyped
            | Self::KernelCarrierUnparseable
            | Self::TsplineRecordUntyped => LossTaxonomy::RecordNotTyped,
            Self::KernelRecordsUnread | Self::GeometrySharedPcurveUnitConflict => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::ScopeOwnerUnresolved
            | Self::ScopeOwnerPositionAssumed
            | Self::ConstructionClosingFlagAssumed
            | Self::SketchFixedPointAssumed
            | Self::SketchCurveTailConstructionAssumed
            | Self::SketchSplineLayoutAssumed
            | Self::SketchTypedReferenceCurveAssumed
            | Self::SketchFixedLineAssumed
            | Self::SketchFixedArcAssumed
            | Self::DimensionPairedFlagAssumed
            | Self::DimensionCompanionRelationAssumed
            | Self::DimensionFrameRelationAssumed
            | Self::SketchOriginAssumed
            | Self::SketchPlacementUnitAssumed
            | Self::SketchOffsetOneOperandAssumed
            | Self::ChamferEdgeRoleAssumed
            | Self::ChamferFixedFaceGroupAssumed
            | Self::ChamferReferenceFaceAssumed
            | Self::ChamferAngleReferenceAssumed
            | Self::ChamferTangentChainAssumed
            | Self::ChamferParameterValueAssumed
            | Self::ChamferParameterUnitAssumed
            | Self::CoilTargetMembersAssumed
            | Self::CoilShortControlsAssumed
            | Self::CoilSupportSelectionAssumed
            | Self::CoilInferredAxisAssumed
            | Self::CoilSupportRefusedAssumed
            | Self::OperationPoseApplied
            | Self::OperationPoseVersionAssumed
            | Self::OperationPoseFrameAssumed
            | Self::OperationPoseFlagsAssumed
            | Self::OperationPoseDisagrees
            | Self::OperationPoseNative
            | Self::OperationPoseSuperseded
            | Self::ConfigurationMemberUnassigned
            | Self::ConfigurationProjectionNative
            | Self::ConfigurationRuleUnbound
            | Self::ConfigurationActiveRowUnbound
            | Self::DrawingDocumentOmitted
            | Self::XrefPlacementMetadataNative
            | Self::XrefPlacementCurrentPose
            | Self::XrefCurrentPoseNative
            | Self::XrefCurrentPoseAmbiguous
            | Self::LocalOccurrenceCurrentPose
            | Self::LocalOccurrenceCurrentPoseNative
            | Self::LocalOccurrenceCurrentPoseAmbiguous
            | Self::LocalOccurrencePathPose
            | Self::LocalOccurrencePathPoseUnresolved
            | Self::LocalOccurrencePathPoseDisagrees
            | Self::LocalOccurrencePathPoseSuperseded
            | Self::LocalOccurrencePathChainUnresolved
            | Self::LocalOccurrencePathPoseInferred
            | Self::LocalOccurrenceMarkedPreludeAssumed
            | Self::LocalOccurrenceObjectPreludeAssumed
            | Self::LocalOccurrencePathlessPreludeAssumed
            | Self::LocalOccurrenceOrdinalPrefixOneAssumed
            | Self::PlacementChildrenDiffer
            | Self::InstanceReferenceShared
            | Self::XrefContainedPose
            | Self::XrefContainedPoseDisagrees
            | Self::XrefContainedPoseNative
            | Self::XrefOwnedPose
            | Self::XrefOwnedPoseDisagrees
            | Self::XrefOwnedPoseNative
            | Self::MeshGuidBytesUninterpreted
            | Self::MeshComponentFlagUninterpreted
            | Self::MeshOperationRecordsNative
            | Self::MeshFaceGroupsAssumed
            | Self::MeshBodyWordsNative
            | Self::MeshCollectionWordsNative
            | Self::MeshBodyBytesUninterpreted
            | Self::MeshWrapperBytesUninterpreted
            | Self::MeshOwnerBytesUninterpreted
            | Self::MeshScopePrefixUninterpreted
            | Self::XrefLineageDisagrees
            | Self::XrefPropertyUninterpreted
            | Self::XrefIdentityBlank
            | Self::SketchRelationFinalByteAssumed
            | Self::XrefArchiveIdentityDisagrees => LossTaxonomy::MetadataNotTransferred,
            Self::ActComponentLinkUnresolved
            | Self::AssemblyComponentsExternal
            | Self::XrefCycle
            | Self::XrefRedirectionFromLineage
            | Self::XrefLineageAmbiguous
            | Self::XrefMemberMissing
            | Self::XrefMemberUndecoded
            | Self::XrefPlacementLeadingNullDiscriminatorAssumed
            | Self::XrefPlacementLeadingTargetDiffersAssumed
            | Self::XrefPlacementOrdinalPrefixOneAssumed
            | Self::XrefPlacementUndecoded
            | Self::XrefPlacementPoseUnstated
            | Self::XrefPlacementIdentityAssumed
            | Self::XrefPlacementRoleUnbound
            | Self::XrefPlacementMetadataMissing
            | Self::XrefPlacementSuperseded
            | Self::JointPlacedOccurrenceUnsolved => LossTaxonomy::AssemblyComponentsExternal,
            Self::HistoryBindingBudgetExceeded
            | Self::HistoryBindingWorkExceeded
            | Self::RecipeSideSearchBudgetExceeded
            | Self::FaceRecipeMatchWorkExceeded
            | Self::FeatureExtrudeTerminationChangedSupportAssumed
            | Self::FeatureExtrudeFaceRecipeEveryNameAssumed
            | Self::FeatureExtrudeFaceRecipeBoundFaceAssumed
            | Self::FeatureFaceRecipeOwnNameAssumed
            | Self::FeatureExtrudeTargetCandidateAssumed
            | Self::FeatureExtrudeLimitFaceUnresolved
            | Self::FeatureFaceRecipeDesignReferenceStaleAssumed
            | Self::FeatureOffsetFacesCandidatesAssumed
            | Self::FeatureSurfaceDeleteFaceFirstOperandAssumed
            | Self::FeatureSurfaceDeleteFaceUnconfirmed
            | Self::FeatureDeleteFaceKeptCandidateDropped
            | Self::FeatureDeleteFaceUnconfirmed
            | Self::FeatureDeleteFaceTransitionFacesAssumed
            | Self::FeatureDatumReferencedFaceAssumed
            | Self::FeatureDecalTargetAssumed
            | Self::FeatureDatumRecipeAssumed
            | Self::FeatureDatumElementUnresolved
            | Self::FeatureShellRemovedFaceUnresolved
            | Self::FeatureFaceRecipePriorFeatureAssumed
            | Self::FeatureFaceRecipeFeatureSideAssumed
            | Self::FeatureHistoryBodyBounded
            | Self::FeatureHistoryBodyUndecoded
            | Self::FeatureOwnedBodyPairingAssumed
            | Self::FeatureMeshImportStateAssumed
            | Self::FeatureOutputBodyUnbound
            | Self::FeatureOutputStateChainUnbound
            | Self::FeatureDerivedInstanceComponentInsertAssumed
            | Self::FeatureComponentInsertMembershipAssumed
            | Self::FeatureComponentInsertAmbiguous
            | Self::FeatureComponentInsertFrameFormAssumed
            | Self::FeatureComponentInsertKeyAssumed
            | Self::FeatureDerivedInstanceSourcesUnresolved
            | Self::FeatureDerivedInstanceCarrierPlacementAssumed
            | Self::FeatureDerivedInstanceUnplacedSuppressed
            | Self::FeatureOccurrenceSuppressionAssumed
            | Self::FeatureDerivedInstanceScopePlacementAssumed
            | Self::FeatureDerivedInstanceContextTransformAssumed
            | Self::FeatureDerivedInstancePlacementUnrepresentable
            | Self::FeatureDerivedInstanceDefinitionUnresolved
            | Self::FeaturePasteSourcesUnresolved
            | Self::FeatureTimelineOwnerCompeting
            | Self::FeatureTimelineNullSlotAssumed
            | Self::FeatureTimelineOwnerUnpaired
            | Self::FeatureOrderUnread
            | Self::FeaturePatternFeatureSeedSubstituted
            | Self::FeatureMirrorPlaneWorkPlaneAssumed
            | Self::FeatureMirrorPlaneFrameAssumed
            | Self::FeatureMirrorOriginPlaneFrameAssumed
            | Self::FeatureMirrorWorkPlaneFrameAssumed
            | Self::FeatureMirrorPlaneStoredFrameAssumed
            | Self::FeatureMirrorPlaneResultAssumed
            | Self::FeatureMirrorPlaneUnresolved
            | Self::FeatureRevolveAxisStoredLineAssumed
            | Self::FeatureRevolvePlaneWorkPlaneAssumed
            | Self::FeatureRevolveAxisSenseAssumed
            | Self::FeatureRevolveAxisTransitionAssumed
            | Self::FeatureCircularPatternControlsAssumed
            | Self::FeaturePatternAxisComponentAssumed
            | Self::FeaturePatternPayloadSeedUnconfirmed
            | Self::FeatureRectangularPatternDistanceFormAssumed
            | Self::FeaturePatternOptimizedComputeAssumed
            | Self::FeatureRectangularPatternDirectionTwoRecordAssumed
            | Self::FeatureCircularPatternAxisLinksNative
            | Self::FeatureRectangularPatternDirectionLinksNative
            | Self::FeatureRectangularPatternConstructionNative
            | Self::FeatureDesignOperandOmitted
            | Self::FeatureParameterValueUnbound
            | Self::FeatureDesignOperandNative
            | Self::FeatureSelectionReferenceLost
            | Self::FeatureDeriveSourceVersionAssumed
            | Self::FeatureBodyTailUnbound
            | Self::FeatureOperandSetIncomplete
            | Self::FeaturePickStateUnstored
            | Self::FeatureBodyTailSlotAssumed
            | Self::FeatureConsumedBodySlotAssumed
            | Self::FeatureWorkingBodySlotAssumed
            | Self::FeatureBodyDesignLinkAssumed
            | Self::FeatureNativeValueOmitted
            | Self::FeatureExtrudePrologueUnparsed
            | Self::FeatureExtrudeWallBlockUnparsed
            | Self::FeatureRectangularPatternDirectionRecordDisagrees
            | Self::FeatureSweepPathUnresolved
            | Self::FeatureSweepResultModeInferred
            | Self::FeatureSweepRailTurnAssumed
            | Self::FeaturePipePathParameterizationAssumed
            | Self::SurfacePatchInteriorConstraintAssumed
            | Self::SurfacePatchUnnamedGroupsAssumedInactive
            | Self::SurfacePatchUnorderedReferenceRunsAssumed
            | Self::FeatureBoxOffsetFrameAssumed
            | Self::FeatureBoxSupportFrameAssumed
            | Self::FeatureBoxSupportFlagsAssumed
            | Self::FeatureDefinitionIncomplete
            | Self::SheetThicknessUnruled
            | Self::SheetMetalRuleControlsNative
            | Self::BaseFlangeSideAssumed
            | Self::WorkPlaneFrameUnbound
            | Self::WorkPlaneInferredAxisAssumed
            | Self::JointOriginInferredAxisAssumed
            | Self::WorkPlaneConstructionUnread
            | Self::WorkPlaneThreePointUnchecked
            | Self::WorkPlaneOffsetParentUnread
            | Self::WorkPlaneOffsetParentInferred
            | Self::WorkPlaneInputRolesUnchecked
            | Self::WorkPlaneEdgeListAssumed
            | Self::CylinderPlacementUnbound
            | Self::CylinderLocalFrameAssumed
            | Self::CylinderBodiesUnparsed
            | Self::SpherePrefixFramingAssumed
            | Self::SpherePlacementFlagsAssumed
            | Self::SphereLocalMatrixFramingAssumed
            | Self::SphereLocalFrameAssumed
            | Self::SpherePlacementFrameAssumed
            | Self::SphereDiameterOwnerAssumed
            | Self::SphereDiameterSourceAssumed
            | Self::TorusPlacementFrameAssumed
            | Self::TorusPlacementFlagsAssumed
            | Self::TorusLocalFrameAssumed
            | Self::TorusPositionAssumed
            | Self::FeaturePointDirectionInputsUnrepresented
            | Self::HoleParametersIndependentAssumed
            | Self::HoleExtentLeadingWordAssumed
            | Self::HoleThroughAllBodyFaceAssumed
            | Self::HoleParticipantBodyUnverified
            | Self::HoleThroughAllAssumed
            | Self::HoleStartFaceAssumed
            | Self::HoleEdgeFractionAssumed
            | Self::HoleDirectionControlAssumed
            | Self::HoleTappedDiameterStored
            | Self::HoleThreadMinorDiameterAssumed
            | Self::HoleTaperTappedBoreCylindrical
            | Self::FeatureBaseFeatureNullFlagAssumed
            | Self::FeatureBaseFeatureSuffixRunOrderAssumed
            | Self::FeatureBaseFeatureStateBodyAssumed
            | Self::FeatureFilletPaddingAssumed
            | Self::FeatureFilletSetVersionAssumed
            | Self::FeatureFilletRunFlagUnread
            | Self::FeatureFilletFullRoundFieldsOpen
            | Self::FeatureFilletFullRoundGroupUnlistedAssumed
            | Self::FeatureFilletFullRoundCenterPointAssumed
            | Self::FeatureFilletMemberEdgeOrderAssumed
            | Self::FeatureFilletMidpointOrderAssumed
            | Self::FeatureFilletOffsetSideAssumed
            | Self::FeatureFilletSetFlagAssumed
            | Self::FeatureFilletSetInputUnresolved
            | Self::ThreadFullLengthAssumed
            | Self::ThreadEndAssumed
            | Self::ThreadModeledFlagAssumed
            | Self::ThreadModeledEntriesAbsent
            | Self::ThreadDetailNative
            | Self::ThreadFaceRadiusAboveMajorAssumed
            | Self::ThreadHoleNative
            | Self::ThreadConstructionUnresolved
            | Self::HoleStandardSizingAssumed
            | Self::FeatureScopeUnprojected
            | Self::EmbossControlsNative
            | Self::FeatureShellAuxiliaryReferencesNative
            | Self::EmbossPrefixUnparsed
            | Self::EmbossDepthSignAssumed
            | Self::EmbossScalarOwnerAssumed
            | Self::MeshSourceWholeBodyAssumed
            | Self::MeshCutSideAssumed
            | Self::MeshCombineVersionAssumed
            | Self::AlignOperandsUnresolved
            | Self::AlignEnvelopeUnparsed
            | Self::AlignConstructionUnparsed
            | Self::FeatureScopePayloadUninterpreted
            | Self::FeatureFilletSetConflict
            | Self::FeatureChamferSetConflict
            | Self::FeatureChamferSetLayoutAssumed
            | Self::FeatureChamferSetListUnread
            | Self::FeatureScopeEnvelopeSuperseded
            | Self::FeatureScopeEnvelopeUnparsed
            | Self::ParameterUnprojected
            | Self::ParameterOwnerUnrecognized
            | Self::ParameterTrailerFlagUninterpreted
            | Self::ParameterHeaderFlagUninterpreted
            | Self::ParameterDrivenFlagAssumed
            | Self::ParameterRoleAssumed
            | Self::ParameterCompanionPayloadAssumed
            | Self::ParameterCompanionUnread
            | Self::DimensionFrameIntervalAssumed
            | Self::DimensionFrameUnread
            | Self::DimensionAngleSectorUnread
            | Self::DimensionAngleQuadrantAssumed
            | Self::FeatureEdgeOperandIntervalAssumed
            | Self::FeaturePositionOrderAssumed
            | Self::ParameterOwnerTrailerFlagUninterpreted
            | Self::ParameterOwnerUnstored
            | Self::ParameterUnitUntyped
            | Self::ParameterExpressionUnbound
            | Self::ParameterDependencyCycleBroken
            | Self::ParameterReferencedDesignUnscoped
            | Self::ParameterOwnerOutsideTimeline
            | Self::ParameterOwnerUnresolvedOmitted
            | Self::ParameterJointOriginOwnerAssumed
            | Self::ParameterNameBlank
            | Self::ConfigurationReferencedDesignUnscoped
            | Self::ConfigurationOverrideUnstated
            | Self::ConfigurationOverrideValueUnprojected
            | Self::ConfigurationScopeWithoutActiveRow
            | Self::ConfigurationPropertyUnprojected
            | Self::ConfigurationPartNumberNameAssumed
            | Self::HistoryRollbackUnread
            | Self::HistoryRollbackBoundUnread
            | Self::HistoryTimelineGroupUnread
            | Self::HistoryTimelineGroupNestingAssumed
            | Self::HistoryNewComponentUnread
            | Self::HistoryNewComponentStepFlagAssumed
            | Self::HistoryNewComponentFormAssumed
            | Self::HistoryExternalDeriveLayoutAssumed
            | Self::HistoryStateUnread
            | Self::HistoryStatesUnread
            | Self::HistoryStateBodyOmitted
            | Self::HistoryKernelWorkingBodyOmitted
            | Self::HistoryStateBodyConsumerUnresolved
            | Self::HistoricalFaceSlotIdentityAssumed
            | Self::HistoryStateTailAssumed
            | Self::HistoryHoleThreadStateAssumed
            | Self::HistoryStateOwnerAssumed
            | Self::HistoryStateBodyInherited
            | Self::HistoryStateMemberBodyInherited
            | Self::HistoryStateNameInherited
            | Self::HistoryStatePosesAssumed
            | Self::HistoryStateHeld
            | Self::HistoryStateInferred
            | Self::HistorySketchOwnerAssumed
            | Self::HistoryMemberComponentUnstated
            | Self::CoordinateSystemConstructionNative
            | Self::CoordinateSystemInputCountAssumed
            | Self::CoordinateSystemFrameUnresolved
            | Self::HistoricalFilletEdgeInferred
            | Self::HistoricalSweepWireReferenceAssumed
            | Self::HistoricalEdgeFirstNameAssumed
            | Self::HistoricalEdgeSelectionInferred
            | Self::HistoricalEdgeOneSideBaseAssumed
            | Self::HistoricalEdgeSelectionDeletedSetAssumed
            | Self::HistoricalEdgeSelectionLeftoverAssumed
            | Self::HistoricalEdgeSelectionSideNeighborAssumed
            | Self::HistoricalEdgeSelectionTwoClauseTailAssumed
            | Self::HistoricalEdgeSelectionUpdatedEdgeAssumed
            | Self::HistoricalEdgeSelectionFirstSidePairAssumed
            | Self::HistoricalEdgeSelectionTreatedPiecesAssumed
            | Self::HistoricalEdgeContinuityAssumedSharp
            | Self::HistoricalEdgeFaceMemberChangedFaceAssumed
            | Self::HistoricalEdgeHistoryInferred
            | Self::DerivedBaseHistoryAssumed
            | Self::HistoricalEdgeRecipeHistoryInferred
            | Self::HistoricalBodyRecipeHistoryInferred
            | Self::BodyRecipeSerializationFormAssumed
            | Self::HistoricalFilletEdgeAmbiguous
            | Self::HistoricalFilletEdgeOverlapAssumed
            | Self::HistoricalFilletEdgeCovering
            | Self::SketchRelationNativeRetained
            | Self::SketchEqualEllipsesNative
            | Self::SketchDimensionNativeRetained
            | Self::SketchPlacementUnprojected
            | Self::SketchPointUnprojected
            | Self::SketchCurveUnprojected
            | Self::SketchSurfaceUnprojected
            | Self::SketchTextUnprojected
            | Self::SketchTextStyleUnprojected
            | Self::SketchRelationUnprojected
            | Self::SketchPatternStateUnprojected
            | Self::SketchGeometryFlagUnprojected
            | Self::SketchFixedLineUnprojected
            | Self::SketchFixedPointUnprojected
            | Self::SketchFixedLaneUnassigned
            | Self::SketchProfileSearchCapped
            | Self::SketchCurveUnprofiled
            | Self::DimensionUnprojected
            | Self::FeatureExtrudeProfileGroupNative
            | Self::FeatureExtrudeSketchTextSkipped
            | Self::FeatureExtrudeProfileGroupUnionAssumed
            | Self::FeatureExtrudeProfileCapAssumed
            | Self::FeatureExtrudeProfileSketchAbsent
            | Self::FeatureExtrudeSurfaceProfileAssumed
            | Self::FeatureExtrudeSymmetricMeasureUnstated
            | Self::FeatureExtrudeAuxiliarySelectionNative
            | Self::FeatureExtrudeFaceControlAssumed
            | Self::FeatureExtrudeTargetWordAssumed
            | Self::FeatureExtrudeFaceExtendAssumed
            | Self::FeatureExtrudeTargetOptionAssumed
            | Self::FeatureExtrudeThroughAllControlsAssumed
            | Self::FeatureExtrudeSideControlAssumed
            | Self::FeatureExtrudePrefixByteAssumed
            | Self::FeatureExtrudeWallBlockFlagAssumed
            | Self::FeatureExtrudeShapeTargetOrdinalAssumed
            | Self::FeatureExtrudeOpaqueDistanceWordAssumed
            | Self::FeatureExtrudeStartFaceAbsentAssumed
            | Self::FeatureExtrudeStartPointAssumed
            | Self::FeatureExtrudeStartOffsetDirectionAssumed
            | Self::FeatureExtrudeDirectionByCapsAssumed
            | Self::FeatureExtrudeOpposedNormalAssumed
            | Self::FeatureExtrudeTargetOffsetAssumed
            | Self::FeatureExtrudeTargetDirectionAssumed
            | Self::FeatureExtrudeSameSideShapeAssumed
            | Self::FeatureExtrudeZeroSideTaperIgnored
            | Self::FeatureExtrudeToolTaperAssumed
            | Self::FeatureExtrudeProfileMemberAssumed
            | Self::FeatureExtrudeProfileFaceOrderAssumed
            | Self::FeatureExtrudeProfileFaceSearchCapped
            | Self::FeatureExtrudeProfileCapFacesInferred
            | Self::FeatureExtrudeProfileFaceSideAssumed
            | Self::FeatureExtrudeProfileDeletedFacesInferred
            | Self::FeatureExtrudeProfileFaceSetDisputed
            | Self::FeatureExtrudeProfileFaceCurved
            | Self::FeatureSketchProfileFlagsAssumed
            | Self::FeatureUnevaluatedStateAssumed
            | Self::FeatureNoResultActiveAssumed
            | Self::FeatureStateByteAboveOne
            | Self::FeatureHoleSuppressionConflict
            | Self::FeatureHolePositionUnread
            | Self::FeatureThreadSuppressionConflict
            | Self::FeatureThreadSuppressionUnbound
            | Self::FeatureThreadFlagFormAssumed
            | Self::FeatureThreadFlagMarkedFormAssumed
            | Self::FeatureProfileArrangementCapped
            | Self::FeatureProfileJoinEnvelopeCapped
            | Self::FeatureProfileCrossingRunsCapped
            | Self::FeatureProfileDensificationCapped
            | Self::FeatureProfileCrossingLoopCapped
            | Self::FeatureProfileArrangementRegionAssumed
            | Self::FeatureProfileAfterStateCapAssumed
            | Self::FeatureProfileCrossingLoopAssumed
            | Self::FeatureProfileCoincidentDirectionAssumed
            | Self::FeatureProfileCoincidentBoundaryAssumed
            | Self::FeatureProfileUnnamedSplitIgnored
            | Self::FeatureProfileCrossingRunsAssumed
            | Self::FeatureProfilePartialEntryAssumed
            | Self::FeatureProfileArcBridgeAssumed
            | Self::FeatureProfileLoopFlagsAssumed
            | Self::FeatureProfileRegionIdentitiesStale
            | Self::FeatureProfileRegionUnresolved
            | Self::FeatureProfileWholeSketchAssumed
            | Self::FeatureProfileMemberReferenceLost
            | Self::FeatureProfileEntryKindAssumed
            | Self::FeatureProfileTextGlyphsAssumed
            | Self::FeatureProfileTextGlyphsNative
            | Self::FeatureProfileCutRegionsAssumed
            | Self::FeatureProfileIslandAbsenceAssumed
            | Self::FeatureProfilePiecePartitionAssumed
            | Self::FeatureProfileLaterCurveBoundaryAssumed
            | Self::FeatureProfileRevolveAxisSideAssumed
            | Self::FeatureProfileCoincidentCirclePieceAssumed
            | Self::FeatureProfilePolylineSideAssumed
            | Self::FeatureProfileCapOutlineAssumed
            | Self::FeatureProfileCapCarrierAssumed
            | Self::FeatureProfileCutFaceUnread
            | Self::FeatureProfileShortestLoopAssumed
            | Self::FeatureProfileHalfLineSpanAssumed
            | Self::FeatureProfileHoleBoundaryInferred
            | Self::FeatureProfileRegionHoleInferred
            | Self::FeatureProfileRegionDivisionAssumed
            | Self::FeatureProfileRegionDivisionSkipped
            | Self::FeatureProfileUntypedLocalIdAssumed
            | Self::FeatureProfileTransitionRegionAssumed
            | Self::FeatureProfilePartsOutlineAssumed
            | Self::FeatureProfileLengthenedLineAssumed
            | Self::FeatureProfileLineDirectionAssumed
            | Self::FeatureProfileChangedCurveAssumed
            | Self::FeatureProfileBodyCircleRingsAssumed
            | Self::FeatureSpatialProfileTransitionAssumed
            | Self::DeleteFaceFrameControlsAssumed
            | Self::SurfaceDeleteFaceWidePrologueAssumed
            | Self::FeatureSurfaceOffsetGroupOrdinalsAssumed
            | Self::FeatureFormSourceUnavailable
            | Self::FeatureFormDefinitionUnavailable
            | Self::FeatureFormMembershipUnresolved
            | Self::FeatureFormEmptyMembershipAssumed
            | Self::FeatureFormLegacySerializerMembershipAssumed
            | Self::FeatureFormLegacySerializerOrderAssumed
            | Self::FeatureFormCageBindingAmbiguous
            | Self::FeatureFormBodyReferencesPartialAssumed
            | Self::FeatureFormBodyRegistrationUnsupported
            | Self::FeatureFormReferenceTypeConflict
            | Self::FeatureFormForeignReferenceUnresolved
            | Self::FeatureFormTrackingOwnerConflict
            | Self::FeatureFormTrackingRunUnresolved
            | Self::FeatureFormTrackingFixedSlotsAssumed
            | Self::FeatureFormSerializerReferenceUnresolved
            | Self::FeatureFormMembershipConflict
            | Self::FeatureScaleLayoutAssumed
            | Self::FeatureScaleMatrixWordAssumed
            | Self::FeatureScaleUnlistedGroupsAssumed
            | Self::FeatureWorkAxisInputRolesUnchecked
            | Self::FeatureWorkAxisRuleUnassigned
            | Self::FeatureWorkAxisNormalAtPointRolesAssumed
            | Self::FeatureWorkAxisEndpointToleranceAssumed
            | Self::FeatureWorkAxisNonzeroParametersSolvedAssumed
            | Self::FeatureWorkAxisPartialCarrierSolvedAssumed
            | Self::FeatureWorkAxisTwoPointOperandsUnresolvedSolvedAssumed
            | Self::FeatureWorkAxisTwoPointConflictSolvedAssumed
            | Self::FeatureWorkAxisGeometryUnrepresentable
            | Self::FeatureWorkAxisBindingUnresolved
            | Self::FeatureWorkAxisLeadingBlockLayoutAssumed
            | Self::FeatureWorkAxisUnsupportedVersionLegacyLayoutAssumed
            | Self::FeatureWorkAxisLegacyLayoutAssumed
            | Self::FeatureWorkAxisCandidatesUnresolved
            | Self::FeatureWorkAxisInputNull
            | Self::FeatureWorkAxisPartialLineNative
            | Self::FeatureReverseNormalBodyUnverified
            | Self::FeatureExtrudeParticipantBodyUnverified
            | Self::FeatureReverseNormalLinkUnplaced
            | Self::FeatureReverseNormalLinkShared
            | Self::FeatureCombineToolExternalFinalStateAssumed
            | Self::FeatureSilhouetteSplitPrefixUnparsed
            | Self::FeatureRibWallFinishNative
            | Self::FeatureRibWallControlAssumed
            | Self::ReplaceFaceFrameAssumed
            | Self::ReplaceFaceIdentityAssumed
            | Self::ReplaceFaceFlaggedPrefixWordAssumed
            | Self::SurfaceUntrimFrameAssumed
            | Self::SurfaceUntrimStoredLoopGroupsAssumed
            | Self::SurfaceUntrimExtensionUnresolved
            | Self::SurfaceUntrimNegativeExtensionAssumed
            | Self::SurfaceUntrimPaddingAssumed
            | Self::SurfaceUntrimTrailingIdentityAssumed
            | Self::UnstitchFrameAssumed
            | Self::UnstitchPrologueControlsAssumed
            | Self::FeatureCombineMiddleListOmittedAssumed
            | Self::FeatureCombineComponentDestinationAssumed
            | Self::FeatureCombineNamedTailPrologueAssumed
            | Self::FeatureCombineToolExternalBodyUnbound
            | Self::FeatureCombineToolEntityUnbound
            | Self::FeatureCombinePrologueAssumed
            | Self::FeatureCombineOperationEntriesAssumed
            | Self::FeatureCombineKeptToolsJoinAssumed
            | Self::FeatureCombineKeptToolsCutAssumed
            | Self::FeatureCombineOperandListRefused
            | Self::FeatureCombineToolConsumptionAssumed
            | Self::FeatureSplitFaceGroupsUnresolved
            | Self::FeatureSplitFaceCarrierTypeAssumed
            | Self::FeatureDirectionFrameAssumed
            | Self::FeatureSplitFaceIndexedOperandAssumed
            | Self::FeatureFixedFilletAssignmentNative
            | Self::FeatureFilletSetListNative
            | Self::FeatureExtrudeExtentNative
            | Self::FeatureExtrudeTerminationMissing
            | Self::FeatureRevolveLayoutAssumed
            | Self::FeatureRevolveFrameUnmatched
            | Self::FeatureMoveTransformAssumed
            | Self::FeatureMoveTransformReferencesAssumed
            | Self::FeatureMoveScopeReferencesAssumed
            | Self::FeatureMoveFaceScopeReferencesAssumed
            | Self::FeatureMoveFaceSelectionUnbound
            | Self::FeatureMoveFaceTypeAssumed
            | Self::FeatureMoveFaceTypeConflict
            | Self::FeatureMoveFacePrologueAssumed
            | Self::FeatureMoveFaceMatrixAssumed
            | Self::FeatureMoveTransformModeAssumed
            | Self::FeatureMoveTransformPrefixAssumed
            | Self::FeatureMoveTransformIdentityAssumed
            | Self::PositionEnvelopeUnparsed
            | Self::PositionFrameAssumed
            | Self::FeatureAlignMotionAssumed
            | Self::FeatureAlignIdentityAssumed
            | Self::FeatureModifyUnlistedGroupsAssumed
            | Self::FeatureModifyTableAssumed
            | Self::FeatureModifyStateAssumed
            | Self::FeatureLoftSettingsAssumed
            | Self::FeatureLoftListsUnresolved
            | Self::FeatureLoftRailRoleAssumed
            | Self::FeatureLoftMergeFlagAssumed
            | Self::FeatureLoftEndConditionAssumed
            | Self::FeatureLoftSectionAmbiguous
            | Self::FeatureLoftSectionUnresolved
            | Self::FeatureLoftPointUnresolved
            | Self::FeatureSurfaceExtendMethodUnresolved
            | Self::FeatureSplitToolExtensionUnresolved
            | Self::FeatureSplitBodyFaceToolGroupAssumed
            | Self::FeatureSplitToolFaceUnresolved
            | Self::HoleTerminationUnresolved
            | Self::FeatureSplitSketchNormalAssumed
            | Self::FeatureSelectionSketchOrBodyAssumed
            | Self::FeatureDerivedSourceAssumed
            | Self::FeatureSurfaceExtendDistanceNonpositive
            | Self::FeatureSurfaceBoundaryFlagRecordAssumed
            | Self::FeaturePathPatternFeatureSeedAssumed
            | Self::FeaturePathPatternReorderedSettingsAssumed
            | Self::FeaturePathPatternSettingsFrameAssumed
            | Self::FeaturePathPatternStartPlacementAssumed
            | Self::SurfaceRuledHeaderAssumed
            | Self::SurfaceRuledInputAssumed
            | Self::ThickenThicknessUnresolved
            | Self::FeatureShellThicknessUnresolved
            | Self::ThickenFrameAssumed
            | Self::FeatureShellTableMembersAssumed
            | Self::FeatureShellRemovedFacesAssumed
            | Self::FeatureShellGroupRolesAssumed
            | Self::FeatureTrimMemberTypeAssumed
            | Self::FeatureBoundaryFillToolsAssumed
            | Self::FeatureFaceOperandFallbackReplacedByRecipeEdge
            | Self::FeatureFaceOperandFallbackContradicted
            | Self::FeatureExtrudeTargetDisputed
            | Self::FeatureOccurrencePathUnresolved
            | Self::FeaturePatternInstanceSearchCapped
            | Self::AssemblyAlignmentPartial
            | Self::AssemblyJointOriginEnvelopeMatrixDiscarded
            | Self::AssemblyJointOriginFramesDisagree
            | Self::AssemblyJointOriginIdentityMarkerDiscarded
            | Self::AssemblyLinkedMemberUnjoined
            | Self::AssemblyJointUnprojected
            | Self::AssemblyJointMotionUndecoded
            | Self::AssemblyJointAngularLimitsNative
            | Self::AssemblyJointLimitsUnread
            | Self::AssemblyJointLimitsAssumed
            | Self::AssemblyJointOffsetAssumed
            | Self::AssemblyJointDriveNative
            | Self::AssemblyJointMotionRecordAssumed
            | Self::AssemblyJointMotionRecordUnbound
            | Self::AssemblyJointRestUnprojected
            | Self::AssemblyDesignJointUnprojected
            | Self::AssemblyRigidGroupMajorityAssumed
            | Self::AssemblyRigidGroupMemberUnplaced
            | Self::AssemblyRigidJointAssumed
            | Self::AssemblyRigidGroupAssumed
            | Self::AssemblyJointOwnerUnread
            | Self::AssemblyRigidGroupComponentOmitted
            | Self::AssemblyRigidGroupOriginUnplaced
            | Self::AssemblyJointActivationAssumed
            | Self::AssemblyMotionLinkDirectionAssumed
            | Self::AssemblyJointStateNative
            | Self::AssemblyRigidGroupLightBulbAssumed
            | Self::AssemblyOccurrencePinNative
            | Self::AssemblyOccurrencePinStateAssumed
            | Self::OccurrenceVisibilityOrderAssumed
            | Self::AssemblyOccurrencePinFrameNative
            | Self::AssemblyJointSuppressionConflict
            | Self::AssemblyJointSuppressionAssumed
            | Self::AssemblyTailMarkerAssumed
            | Self::AssemblyNoResultPathsAssumed
            | Self::AssemblyJointMotionAssumedRigid
            | Self::AssemblyOperandPathPairsNative
            | Self::AssemblyOperandDescentUnresolved
            | Self::AssemblyJointSourceBindingAssumed
            | Self::AssemblyConnectorOperandsAssumed
            | Self::AssemblyGeometricLinearAssumed
            | Self::AssemblyGeometricAlignmentNative
            | Self::AssemblyGeometricAngleSenseAssumed
            | Self::AssemblyGeometricOperandPoseAssumed
            | Self::AssemblyMotionBindingAssumed
            | Self::AssemblyAdditionalOwnerMotionAssumed
            | Self::AssemblyTailSlotUnverified
            | Self::AssemblyScopeGrammarUnread
            | Self::AssemblyJointClaimedTwice
            | Self::AssemblyOperandNestedPathRetained
            | Self::AssemblyLocatorPrefixFrameAssumed
            | Self::AssemblyOperandPathWordAssumed
            | Self::AssemblyOperandDescentAmbiguous
            | Self::AssemblyRootPathIdentitiesNative
            | Self::HistoryOnlyBodyOmitted
            | Self::ConsumedBodyEndAssumed => LossTaxonomy::FeatureHistoryRetained,
            Self::MaterialDistanceUnitUntyped
            | Self::MaterialTextureUnresolved
            | Self::MaterialTextureAmbiguous
            | Self::MaterialGuidAmbiguous
            | Self::MaterialTransparencyInvalid => LossTaxonomy::MaterialNotTransferred,
            Self::FaceAppearanceAmbiguous
            | Self::BodyOpacityNative
            | Self::BodyDisplayAssumed
            | Self::FaceAppearanceUnresolved
            | Self::FaceAppearanceUnread
            | Self::BodyAppearanceUnread
            | Self::BodyPresentationVersionAssumed
            | Self::BodyAppearanceOwnerAssumed
            | Self::SnapshotBodyMapOwnerAssumed
            | Self::BodyOverridePrecedenceAssumed
            | Self::OccurrenceAppearanceNative
            | Self::OccurrenceAppearanceAssumed
            | Self::ExtrudeScopeColorOmitted
            | Self::VisualTokenAssumed
            | Self::BodyOverrideSuperseded => LossTaxonomy::AppearanceReduced,
            Self::XrefOwnerUnresolved
            | Self::ComponentBodyOwnerUnresolved
            | Self::ComponentBodyOwnerRosterAssumed
            | Self::ComponentBodyOwnerFallback
            | Self::ComponentBodyOwnerPlacementAgreed
            | Self::StoredFrameOccurrence
            | Self::LocalOccurrenceOwnerUnbound
            | Self::LocalOccurrenceOwnerCycle
            | Self::LocalOccurrenceExpansionLimit
            | Self::LocalOccurrenceUnplaced
            | Self::ComponentInsertUnplaced
            | Self::ComponentInsertCurrentPoseAssumed
            | Self::ComponentInsertOrderUnknown
            | Self::ComponentInsertContainerAssumed
            | Self::ComponentInsertLegacyFrameAssumed
            | Self::SavedFreeEdgeBodyUnowned
            | Self::LocalOccurrenceSourceUnregistered
            | Self::RemovedOccurrenceSuppressed
            | Self::RemovedOccurrenceAssumed
            | Self::RemovedOccurrenceNative
            | Self::LocalOccurrenceCarrierAssumed
            | Self::LocalOccurrenceSourceFrameAssumed
            | Self::LocalOccurrenceTypeUnregistered
            | Self::LocalOccurrenceEnvelopeNative
            | Self::LocalComponentPathNative
            | Self::LocalOccurrenceEnvelopeSuperseded
            | Self::RootInstanceDefinitionUnbound
            | Self::ComponentDefinitionRevised
            | Self::ComponentPropertiesUnread
            | Self::ComponentPropertyUnassigned
            | Self::ComponentPropertiesUnplaced
            | Self::ComponentNamingSpaceUnbound
            | Self::ComponentReferenceContextAssumed
            | Self::AssemblyMemberJointPlacementBound => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
            Self::SketchOwnerUnresolved
            | Self::SketchMembershipConflict
            | Self::SketchFolderClosingReference
            | Self::SketchFolderUnprojected
            | Self::SketchContainerHeaderUnrecognized
            | Self::SketchContainerUndecoded
            | Self::SketchOwnerConflict
            | Self::SketchRelationOwnerUnresolved
            | Self::SketchGeometryGroupMemberUnlisted
            | Self::SketchGeometryGroupMemberUnbacklinked
            | Self::DesignBodyBindingUnresolved
            | Self::BodyPresentationOwnerUnresolved
            | Self::BodyPhysicalMaterialUnresolved
            | Self::PcurveUndecoded => LossTaxonomy::ReferenceGraphNotClosed,
            Self::SketchNameComposedFromFeatureOrdinal
            | Self::FeatureConstructionNameComposed
            | Self::LocalOccurrenceInstanceNameAssumed
            | Self::ReferenceImageFlagAssumed
            | Self::DecalPlacementLayoutAssumed
            | Self::DecalPlacementNormalAssumed
            | Self::DecalPlacementOrientationAssumed
            | Self::DecalImageUnresolved
            | Self::CanvasImageUnresolved
            | Self::MeshTextureUnresolved
            | Self::DecalDefinitionUnresolved
            | Self::EdgeReferenceLostUnrepaired
            | Self::FeatureEdgeGroupMembersLost
            | Self::MeshAttributeNotTransferred
            | Self::TsplineRadialMapUnresolved
            | Self::BodyDisplayNameAmbiguous
            | Self::BodyMapUnread
            | Self::BodyMapBlobUnmatched
            | Self::BodySelectorAmbiguous
            | Self::BodyOwnersUnread
            | Self::BodyPresentationUnread
            | Self::BodyVisibilityAmbiguous
            | Self::BodyDisplayNameAssumed
            | Self::WorkPlaneDisplayNameAmbiguous
            | Self::WorkPlaneDisplayNameUndecoded
            | Self::ScopeTableUnread => LossTaxonomy::AttributesNotTransferred,
            Self::BrepBlobUndecoded
            | Self::SurfaceShapeNotDecoded
            | Self::GeometryNotTransferred
            | Self::MeshOnlyDesignUntransferred
            | Self::DesignRecordsUntransferred
            | Self::TsplineVertexWeightUntransferred
            | Self::SketchCurveUndecoded => LossTaxonomy::GeometryNotTransferred,
            Self::MeshContainerUnjoined | Self::MeshContainerMissing | Self::MeshBodyUnjoined => {
                LossTaxonomy::AssetNotTransferred
            }
            Self::MeshRecordUnjoined => LossTaxonomy::RecordNotTyped,
            Self::MeshContainerUndecoded
            | Self::MeshInlineUndecoded
            | Self::DialectLayerCollision
            | Self::FlaggedBaseFeatureBodySelected
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAmbiguous
            | Self::DesignSketchRelationSinglePoint
            | Self::DesignSketchRelationNative
            | Self::DesignScopeBodyUnspanned
            | Self::SketchSpatialConstructionAssumed
            | Self::SketchSpatialAxisAssumed
            | Self::DesignSketchEntityNative
            | Self::DesignSketchDerivationSourceNative
            | Self::DesignSketchDerivationSourceAssumed
            | Self::DesignSketchDerivationHistoryAssumed
            | Self::DesignSketchDerivationOperandAssumed
            | Self::DesignSketchDerivationComponentAssumed
            | Self::DesignSketchDerivationModeNative
            | Self::SketchDerivationUndecoded
            | Self::SketchDerivationConflict
            | Self::DesignSketchDimensionUnbound
            | Self::DesignIntentUndecoded
            | Self::DesignIntentUnreadable => LossTaxonomy::DecodeDiagnostic,
            Self::MeshVertexPrecisionReduced => LossTaxonomy::MeshVertexPrecision,
            Self::BodylessDesignCarrier
            | Self::EmptyDesign
            | Self::NurbsSurfaceCarrier
            | Self::NurbsCurveCarrier
            | Self::MeshSurfaceSentinel => LossTaxonomy::CarrierSummary,
            Self::VertexToleranceWidened
            | Self::DocumentTypeAssumed
            | Self::HelixAxisAssumed
            | Self::IntersectionWayAssumed
            | Self::TsplineSharpListAssumed
            | Self::BodyMapSelectorsOrdinalAssumed
            | Self::BodyLinkLengthAssumed
            | Self::PersistentSubentityTagUnreadable
            | Self::BodyMembersUnreadable
            | Self::SketchRegionBodyOmitted
            | Self::SketchCurveRegionBoundary
            | Self::SketchCurveUnprofiledSelected => LossTaxonomy::DecodeDiagnostic,
            Self::ProceduralCurveUndecoded
            | Self::ProceduralCurveApproximated
            | Self::ProceduralSupportChartUnresolved
            | Self::LineEndpointOffCarrier
            | Self::SpringSupportPcurveUnresolved
            | Self::BlendSupportPartial => LossTaxonomy::ProceduralReduced,
            Self::MaterialNotTransferred => LossTaxonomy::MaterialNotTransferred,
            Self::TopologyNotTransferred => LossTaxonomy::TopologyNotTransferred,
            Self::TopologyFaceBoundaryUnstated | Self::TopologyFacesNotEmitted => {
                LossTaxonomy::TopologyNotTransferred
            }
            Self::MissingGeometryStream => LossTaxonomy::MissingGeometryStream,
            Self::SourceDialectUnverified | Self::KernelDialectUnverified => {
                LossTaxonomy::SourceDialectUnverified
            }
            Self::TextHeaderNoncanonical => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::KernelHeaderToleranceUnresolved => LossTaxonomy::GeometryNotTransferred,
            Self::KernelHeaderMetadataUnresolved => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::ManifestMetadataUnresolved => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::ManifestAssetFolderInferred => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::ContainerDirectoryRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::UnindexedRecordsRetained => LossTaxonomy::RecordNotTyped,
        }
    }

    /// The strict floor `f3d.md` §4 states: each code that records recovery
    /// from input that breaks the format, with the output kept, pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::SketchOwnerConflict
            | Self::BodyMapBlobUnmatched
            | Self::BodyMapUnread
            | Self::BodySelectorAmbiguous
            | Self::DesignIntentUnreadable
            | Self::ContainerDirectoryRecovered => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("f3d"),
            self.code(),
            self.shared_taxonomy(),
        )
        .with_strict_floor(self.strict_floor())
        .into()
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }

    /// Build a [`LossNote`] that counts and names `records`. `finding` is the
    /// sentence that follows the count.
    #[must_use]
    pub(crate) fn note_records(
        self,
        records: &named_records::NamedRecords,
        finding: &str,
    ) -> LossNote {
        self.note(format!("{} {finding} Records: {records}.", records.count()))
    }
}

#[cfg(test)]
mod tests {
    use super::F3dLossCode;
    use std::collections::BTreeSet;

    const FLOOR_CODES: [F3dLossCode; 6] = [
        F3dLossCode::BodyMapBlobUnmatched,
        F3dLossCode::BodyMapUnread,
        F3dLossCode::BodySelectorAmbiguous,
        F3dLossCode::SketchOwnerConflict,
        F3dLossCode::DesignIntentUnreadable,
        F3dLossCode::ContainerDirectoryRecovered,
    ];

    #[test]
    fn only_broken_input_recoveries_pin_a_floor() {
        let floored: BTreeSet<F3dLossCode> = F3dLossCode::ALL
            .iter()
            .copied()
            .filter(|code| code.kind().strict_floor().is_some())
            .collect();
        assert_eq!(floored, BTreeSet::from(FLOOR_CODES));
        for code in FLOOR_CODES {
            assert!(
                cadmpeg_ir::report::strictness::Strictness {
                    pinned: true,
                    ..Default::default()
                }
                .refuses(&code.note("synthetic recovery"), false),
                "{}",
                code.kind().local_code()
            );
        }
    }

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = F3dLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "cam.tool-number-reference-assumed",
                "cam.structure-assumed",
                "cam.setup-assumed",
                "cam.tool-reference-last-assumed",
                "cam.native-only",
                "cam.document-unreadable",
                "cam.setup-scope-unresolved",
                "cam.setup-unreadable",
                "cam.operation-unreadable",
                "cam.tool-unreadable",
                "cam.selection-unresolved",
                "cam.stock-offset-mode-unread",
                "cam.record-form-unread",
                "cam.parameter-unit-unread",
                "cam.tool-unit-assumed",
                "cam.tool-unit-unread",
                "cam.parameter-conflict",
                "scene.override-refused",
                "settings.up-axis-unrecognized",
                "settings.up-axis-copy-assumed",
                "settings.up-axis-record-unreadable",
                "settings.length-unit-unread",
                "scene.visibility-native",
                "settings.up-axis-record-zero-assumed",
                "feature.draft-parting-controls-partial",
                "feature.draft-neutral-anchor-assumed",
                "feature.draft-sides-assumed",
                "feature.draft-earlier-control-assumed",
                "feature.contour-vector-owner-distance-role-assumed",
                "feature.contour-owner-vector-direction-assumed",
                "feature.contour-settings-rule-reference-assumed",
                "feature.contour-rule-radius-assumed",
                "feature.contour-material-scalar-factor-assumed",
                "settings.length-unit-custom-assumed",
                "settings.length-unit-record-zero-assumed",
                "settings.length-unit-prefix-assumed",
                "feature.contour-inline-thickness-assumed",
                "feature.contour-distance-database-unit-assumed",
                "feature.contour-cached-owner-distance-assumed",
                "feature.unfold-all-bends-flag-assumed",
                "feature.fillet-cached-parameter-assumed",
                "feature.fillet-parameter-unit-assumed",
                "feature.cached-parameter-assumed",
                "feature.parameter-unit-assumed",
                "feature.edge-flange-cached-parameter-assumed",
                "feature.edge-flange-parameter-unit-assumed",
                "feature.edge-flange-stored-radius-inside-assumed",
                "feature.edge-flange-signed-offsets-assumed",
                "feature.edge-flange-tangent-datum-assumed",
                "feature.unfold-material-scalar-factor-assumed",
                "feature.unfold-settings-rule-reference-assumed",
                "feature.bend-stationary-role-assumed",
                "feature.bend-line-owner-order-assumed",
                "feature.convert-face-order-assumed",
                "feature.convert-rule-assumed",
                "scene.override-ambiguous",
                "scene.override-unbound",
                "scene.override-document-unread",
                "assembly.operation-table-pose",
                "assembly.operation-table-version-assumed",
                "assembly.operation-table-frame-assumed",
                "assembly.operation-table-flags-assumed",
                "scope.owner-unresolved",
                "scope.owner-position-assumed",
                "scope.output-owner-mismatch",
                "scope.output-owner-unresolved",
                "scope.sketch-owner-mismatch",
                "assembly.operation-table-pose-disagrees",
                "assembly.operation-table-pose-native",
                "assembly.operation-table-pose-superseded",
                "dimension.companion-untyped",
                "dimension.paired-flag-assumed",
                "dimension.companion-relation-assumed",
                "dimension.frame-relation-assumed",
                "body-reference.tail-untyped",
                "body-recipe.serialization-form-assumed",
                "placement.construction-untyped",
                "work-plane.frame-unbound",
                "work-plane.inferred-axis-assumed",
                "joint-origin.inferred-axis-assumed",
                "work-plane.construction-unread",
                "work-plane.three-point-unchecked",
                "work-plane.offset-parent-unread",
                "work-plane.offset-parent-inferred",
                "work-plane.input-roles-unchecked",
                "work-plane.edge-list-assumed",
                "feature.cylinder-placement-unbound",
                "feature.cylinder-local-frame-assumed",
                "feature.cylinder-bodies-unparsed",
                "feature.sphere-prefix-framing-assumed",
                "feature.sphere-placement-flags-assumed",
                "feature.sphere-local-matrix-framing-assumed",
                "feature.sphere-local-frame-assumed",
                "feature.sphere-placement-frame-assumed",
                "feature.sphere-diameter-owner-assumed",
                "feature.sphere-diameter-source-assumed",
                "feature.torus-placement-frame-assumed",
                "feature.torus-placement-flags-assumed",
                "feature.torus-local-frame-assumed",
                "feature.torus-position-assumed",
                "feature.tracking-path-untyped",
                "feature.construction-closing-flag-assumed",
                "sketch.fixed-point-assumed",
                "sketch.curve-tail-construction-assumed",
                "sketch.spline-layout-assumed",
                "sketch.typed-reference-curve-assumed",
                "sketch.fixed-line-assumed",
                "sketch.fixed-arc-assumed",
                "sketch.origin-assumed",
                "sketch.placement-unit-assumed",
                "sketch.offset-one-operand-assumed",
                "feature.chamfer-edge-role-assumed",
                "feature.chamfer-fixed-face-group-assumed",
                "feature.chamfer-reference-face-assumed",
                "feature.chamfer-angle-reference-assumed",
                "feature.chamfer-tangent-chain-assumed",
                "feature.chamfer-parameter-value-assumed",
                "feature.chamfer-parameter-unit-assumed",
                "feature.coil-target-members-assumed",
                "feature.coil-short-controls-assumed",
                "feature.coil-support-selection-assumed",
                "feature.coil-inferred-axis-assumed",
                "feature.coil-support-refused-assumed",
                "configuration.member-unassigned",
                "configuration.rule-unbound",
                "configuration.active-row-unbound",
                "assembly.act-component-link-unresolved",
                "assembly.local-occurrence-unplaced",
                "assembly.local-occurrence-owner-unbound",
                "assembly.component-body-owner-unresolved",
                "assembly.component-body-owner-roster-assumed",
                "assembly.component-body-owner-fallback",
                "assembly.component-body-owner-placement-agreed",
                "assembly.stored-frame-occurrence",
                "assembly.local-occurrence-instance-name-assumed",
                "assembly.local-occurrence-carrier-assumed",
                "assembly.local-occurrence-source-frame-assumed",
                "assembly.local-occurrence-owner-cycle",
                "assembly.local-occurrence-expansion-limit",
                "feature.occurrence-path-unresolved",
                "sketch.component-owner-unresolved",
                "sketch.name-composed-from-feature-ordinal",
                "feature.construction-name-composed",
                "sketch.membership-conflict",
                "sketch.folder-closing-reference",
                "sketch.folder-unprojected",
                "sketch.container-header-unrecognized",
                "sketch.geometry-group-member-unlisted",
                "sketch.geometry-group-member-unbacklinked",
                "assembly.component-insert-unplaced",
                "assembly.component-insert-current-pose-assumed",
                "assembly.component-insert-order-unknown",
                "assembly.component-insert-container-assumed",
                "assembly.legacy-insert-frame-assumed",
                "assembly.component-definition-revised",
                "assembly.component-properties-unread",
                "assembly.component-property-unassigned",
                "assembly.component-properties-unplaced",
                "assembly.component-naming-space-unbound",
                "assembly.component-reference-context-assumed",
                "assembly.root-instance-definition-unbound",
                "assembly.local-occurrence-envelope-superseded",
                "assembly.local-occurrence-envelope-native",
                "assembly.removed-occurrence-suppressed",
                "assembly.removed-occurrence-assumed",
                "assembly.removed-occurrence-native",
                "assembly.occurrence-visibility-native",
                "assembly.local-component-path-native",
                "assembly.local-occurrence-type-unregistered",
                "assembly.local-occurrence-source-unregistered",
                "assembly.saved-free-edge-body-unowned",
                "assembly.joint-unprojected",
                "assembly.linked-member-unjoined",
                "assembly.alignment-partial",
                "assembly.joint-origin-envelope-matrix-discarded",
                "assembly.joint-origin-frames-disagree",
                "assembly.joint-origin-identity-marker-discarded",
                "assembly.joint-motion-undecoded",
                "assembly.joint-rest-unprojected",
                "assembly.design-joint-unprojected",
                "assembly.joint-activation-assumed",
                "assembly.motion-link-direction-assumed",
                "assembly.rigid-group-majority-assumed",
                "assembly.rigid-group-member-unplaced",
                "assembly.rigid-joint-assumed",
                "assembly.rigid-group-assumed",
                "assembly.joint-owner-unread",
                "assembly.rigid-group-component-omitted",
                "assembly.rigid-group-origin-unplaced",
                "assembly.joint-state-native",
                "assembly.rigid-group-light-bulb-assumed",
                "assembly.occurrence-pin-native",
                "assembly.occurrence-pin-state-assumed",
                "assembly.occurrence-visibility-order-assumed",
                "assembly.occurrence-pin-frame-native",
                "assembly.joint-suppression-conflict",
                "assembly.joint-suppression-assumed",
                "assembly.tail-marker-assumed",
                "assembly.no-result-paths-assumed",
                "assembly.joint-motion-assumed-rigid",
                "assembly.joint-angular-limits-native",
                "assembly.joint-limits-unread",
                "assembly.joint-limits-assumed",
                "assembly.joint-offset-assumed",
                "assembly.joint-drive-native",
                "assembly.joint-motion-record-assumed",
                "assembly.joint-motion-record-unbound",
                "assembly.operand-path-pairs-native",
                "assembly.root-path-identities-native",
                "assembly.operand-descent-ambiguous",
                "assembly.operand-descent-unresolved",
                "assembly.member-joint-placement-bound",
                "assembly.joint-source-binding-assumed",
                "assembly.connector-operands-assumed",
                "assembly.motion-binding-assumed",
                "assembly.geometric-linear-assumed",
                "assembly.geometric-alignment-native",
                "assembly.geometric-angle-sense-assumed",
                "assembly.geometric-operand-pose-assumed",
                "assembly.additional-owner-motion-assumed",
                "assembly.tail-slot-unverified",
                "assembly.scope-grammar-unread",
                "assembly.joint-claimed-twice",
                "assembly.operand-nested-path-retained",
                "assembly.operand-path-word-assumed",
                "assembly.locator-prefix-frame-assumed",
                "drawing.document-omitted",
                "history.binding-budget-exceeded",
                "history.binding-work-exceeded",
                "feature.recipe-search-budget-exceeded",
                "feature.face-recipe-work-exceeded",
                "feature.face-recipe-prior-feature-assumed",
                "feature.face-recipe-design-reference-stale-assumed",
                "feature.offset-faces-candidates-assumed",
                "feature.surface-delete-face-first-operand-assumed",
                "feature.surface-delete-face-unconfirmed",
                "feature.delete-face-kept-candidate-dropped",
                "feature.delete-face-unconfirmed",
                "feature.delete-face-transition-faces-assumed",
                "feature.face-recipe-feature-side-assumed",
                "feature.extrude-termination-changed-support-assumed",
                "feature.extrude-face-recipe-every-name-assumed",
                "feature.extrude-face-recipe-bound-face-assumed",
                "feature.face-recipe-own-name-assumed",
                "feature.extrude-target-candidate-assumed",
                "feature.extrude-limit-face-unresolved",
                "feature.shell-removed-face-unresolved",
                "feature.datum-element-unresolved",
                "feature.datum-recipe-assumed",
                "feature.datum-referenced-face-assumed",
                "feature.decal-target-assumed",
                "history.record-framing-failed",
                "design.body-binding-unresolved",
                "design.history-only-body-omitted",
                "design.consumed-body-end-assumed",
                "design.flagged-base-feature-body-selected",
                "appearance.reference-image-flag-assumed",
                "appearance.decal-placement-layout-assumed",
                "appearance.decal-placement-normal-assumed",
                "appearance.decal-placement-orientation-assumed",
                "appearance.decal-image-unresolved",
                "appearance.canvas-image-unresolved",
                "appearance.decal-definition-unresolved",
                "appearance.body-opacity-native",
                "appearance.body-display-assumed",
                "appearance.body-override-precedence-assumed",
                "appearance.occurrence-appearance-native",
                "appearance.occurrence-appearance-assumed",
                "appearance.extrude-scope-color-omitted",
                "appearance.visual-token-assumed",
                "appearance.body-override-superseded",
                "feature.edge-reference-lost",
                "feature.edge-group-members-lost",
                "feature.definition-incomplete",
                "feature.thread-full-length-assumed",
                "feature.thread-end-assumed",
                "feature.thread-modeled-flag-assumed",
                "feature.thread-modeled-entries-absent",
                "feature.thread-detail-native",
                "feature.thread-face-radius-above-major-assumed",
                "feature.thread-hole-native",
                "feature.thread-construction-unresolved",
                "feature.history-body-bounded",
                "feature.history-body-undecoded",
                "feature.body-history-incomplete",
                "feature.body-history-owner-unresolved",
                "feature.body-history-unread",
                "feature.owned-body-pairing-assumed",
                "feature.mesh-import-state-assumed",
                "feature.derived-instance-component-insert-assumed",
                "feature.component-insert-membership-assumed",
                "feature.component-insert-ambiguous",
                "feature.component-insert-frame-form-assumed",
                "feature.component-insert-key-assumed",
                "feature.derived-instance-sources-unresolved",
                "feature.derived-instance-carrier-placement-assumed",
                "feature.derived-instance-unplaced-suppressed",
                "feature.occurrence-suppression-assumed",
                "feature.derived-instance-scope-placement-assumed",
                "feature.derived-instance-context-transform-assumed",
                "feature.derived-instance-placement-unrepresentable",
                "feature.derived-instance-definition-unresolved",
                "feature.paste-sources-unresolved",
                "feature.timeline-owner-competing",
                "feature.timeline-null-slot-assumed",
                "feature.timeline-owner-unpaired",
                "feature.order-unread",
                "feature.pattern-feature-seed-substituted",
                "feature.revolve-axis-stored-line-assumed",
                "feature.revolve-plane-work-plane-assumed",
                "feature.revolve-axis-sense-assumed",
                "feature.revolve-axis-transition-assumed",
                "feature.mirror-plane-work-plane-assumed",
                "feature.mirror-plane-frame-assumed",
                "feature.mirror-origin-plane-frame-assumed",
                "feature.mirror-work-plane-frame-assumed",
                "feature.mirror-plane-stored-frame-assumed",
                "feature.mirror-plane-result-assumed",
                "feature.mirror-plane-unresolved",
                "feature.circular-pattern-controls-assumed",
                "feature.pattern-axis-component-assumed",
                "feature.pattern-payload-seed-unconfirmed",
                "feature.rectangular-pattern-distance-form-assumed",
                "feature.pattern-optimized-compute-assumed",
                "feature.rectangular-pattern-direction-two-record-assumed",
                "feature.rectangular-pattern-direction-links-native",
                "feature.circular-pattern-axis-links-native",
                "feature.rectangular-pattern-construction-native",
                "feature.design-operand-omitted",
                "feature.parameter-value-unbound",
                "feature.design-operand-native",
                "feature.selection-reference-lost",
                "feature.derive-source-version-assumed",
                "feature.body-tail-unbound",
                "feature.operand-set-incomplete",
                "feature.pick-state-unstored",
                "feature.body-tail-slot-assumed",
                "feature.consumed-body-slot-assumed",
                "feature.working-body-slot-assumed",
                "feature.body-design-link-assumed",
                "feature.native-value-omitted",
                "feature.extrude-prologue-unparsed",
                "feature.extrude-wall-block-unparsed",
                "feature.rectangular-pattern-direction-record-disagrees",
                "feature.output-state-chain-unbound",
                "feature.output-body-unbound",
                "feature.sweep-path-unresolved",
                "feature.sweep-result-mode-inferred",
                "feature.sweep-rail-turn-assumed",
                "feature.pipe-path-parameterization-assumed",
                "feature.surface-patch-interior-constraint-assumed",
                "feature.surface-patch-unnamed-groups-assumed-inactive",
                "feature.surface-patch-unordered-reference-runs-assumed",
                "feature.box-offset-frame-assumed",
                "feature.box-support-frame-assumed",
                "feature.box-support-flags-assumed",
                "feature.sheet-thickness-unruled",
                "feature.sheet-metal-rule-controls-native",
                "feature.sheet-metal-rule-values-assumed",
                "feature.sheet-metal-rule-relief-assumed",
                "feature.sheet-metal-settings-mask-order-assumed",
                "feature.sheet-metal-settings-slot-role-assumed",
                "feature.sheet-metal-scope-scalar-not-thickness",
                "feature.hem-earlier-frame-assumed",
                "feature.hem-form-assumed",
                "feature.base-flange-side-assumed",
                "feature.scope-unprojected",
                "feature.point-direction-inputs-unrepresented",
                "feature.hole-parameters-independent-assumed",
                "feature.hole-extent-leading-word-assumed",
                "feature.hole-through-all-body-face-assumed",
                "feature.hole-participant-body-unverified",
                "feature.hole-through-all-assumed",
                "feature.hole-termination-unresolved",
                "feature.hole-start-face-assumed",
                "feature.hole-edge-fraction-assumed",
                "feature.hole-direction-control-assumed",
                "feature.hole-tapped-diameter-stored",
                "feature.hole-thread-minor-diameter-assumed",
                "feature.hole-taper-tapped-bore-cylindrical",
                "feature.base-feature-null-flag-assumed",
                "feature.base-feature-suffix-run-order-assumed",
                "feature.base-feature-state-body-assumed",
                "feature.fillet-padding-assumed",
                "feature.fillet-set-version-assumed",
                "feature.fillet-run-flag-unread",
                "feature.fillet-full-round-fields-open",
                "feature.fillet-full-round-group-unlisted-assumed",
                "feature.fillet-full-round-center-point-assumed",
                "feature.fillet-midpoint-order-assumed",
                "feature.fillet-offset-side-assumed",
                "feature.fillet-set-flag-assumed",
                "feature.fillet-member-edge-order-assumed",
                "feature.fillet-set-input-unresolved",
                "feature.hole-standard-sizing-assumed",
                "feature.align-operands-unresolved",
                "feature.align-envelope-unparsed",
                "feature.align-construction-unparsed",
                "feature.scope-payload-uninterpreted",
                "feature.fillet-set-conflict",
                "feature.chamfer-set-conflict",
                "feature.chamfer-set-layout-assumed",
                "feature.chamfer-set-list-unread",
                "feature.emboss-controls-native",
                "feature.shell-auxiliary-references-native",
                "feature.emboss-prefix-unparsed",
                "feature.emboss-depth-sign-assumed",
                "feature.emboss-scalar-owner-assumed",
                "feature.mesh-source-whole-body-assumed",
                "feature.mesh-cut-side-assumed",
                "feature.mesh-combine-version-assumed",
                "feature.scope-envelope-superseded",
                "feature.scope-envelope-unparsed",
                "parameter.unprojected",
                "parameter.trailer-flag-uninterpreted",
                "parameter.header-flag-uninterpreted",
                "parameter.driven-flag-assumed",
                "parameter.role-assumed",
                "parameter.companion-payload-assumed",
                "parameter.companion-unread",
                "dimension.frame-interval-assumed",
                "dimension.frame-unread",
                "dimension.angle-sector-unread",
                "dimension.angle-quadrant-assumed",
                "feature.edge-operand-interval-assumed",
                "feature.position-order-assumed",
                "parameter.owner-trailer-flag-uninterpreted",
                "parameter.owner-unstored",
                "parameter.owner-unrecognized",
                "parameter.owner-unparsed",
                "parameter.unit-untyped",
                "material.distance-unit-untyped",
                "material.texture-unresolved",
                "material.texture-ambiguous",
                "material.guid-ambiguous",
                "material.transparency-invalid",
                "material.face-appearance-ambiguous",
                "material.face-appearance-unresolved",
                "material.face-appearance-unread",
                "material.body-appearance-unread",
                "material.body-presentation-version-assumed",
                "material.body-appearance-owner-assumed",
                "material.snapshot-body-map-owner-assumed",
                "parameter.expression-unbound",
                "parameter.dependency-cycle-broken",
                "parameter.referenced-design-unscoped",
                "parameter.owner-outside-timeline",
                "design.sketch-locus-unplaced",
                "design.sketch-locus-ambiguous",
                "design.sketch-relation-single-point",
                "design.sketch-relation-native",
                "design.sketch-entity-native",
                "design.sketch-derivation-source-native",
                "design.sketch-derivation-source-assumed",
                "design.sketch-derivation-history-assumed",
                "design.sketch-derivation-operand-assumed",
                "design.sketch-derivation-component-assumed",
                "design.sketch-derivation-mode-native",
                "sketch.derivation-undecoded",
                "sketch.derivation-conflict",
                "sketch.spatial-construction-assumed",
                "sketch.spatial-axis-assumed",
                "design.scope-body-unspanned",
                "design.sketch-dimension-unbound",
                "parameter.owner-unresolved-omitted",
                "parameter.joint-origin-owner-assumed",
                "parameter.name-blank",
                "configuration.referenced-design-unscoped",
                "configuration.override-unstated",
                "configuration.override-value-unprojected",
                "configuration.scope-without-active-row",
                "configuration.property-unprojected",
                "configuration.part-number-name-assumed",
                "history.rollback-unread",
                "history.rollback-bound-unread",
                "history.timeline-group-unread",
                "history.timeline-group-nesting-assumed",
                "history.new-component-unread",
                "history.new-component-step-flag-assumed",
                "history.new-component-form-assumed",
                "history.external-derive-layout-assumed",
                "history.state-unread",
                "history.states-unread",
                "history.state-body-omitted",
                "history.kernel-working-body-omitted",
                "history.state-body-consumer-unresolved",
                "history.face-slot-identity-assumed",
                "history.state-tail-assumed",
                "history.hole-thread-state-assumed",
                "history.state-owner-assumed",
                "history.state-body-inherited",
                "history.state-member-body-inherited",
                "history.state-name-inherited",
                "history.state-poses-assumed",
                "history.state-held",
                "history.state-inferred",
                "history.sketch-owner-assumed",
                "history.member-component-unstated",
                "feature.coordinate-system-construction-native",
                "feature.coordinate-system-input-count-assumed",
                "feature.coordinate-system-frame-unresolved",
                "history.fillet-edge-inferred",
                "history.edge-selection-inferred",
                "history.sweep-wire-reference-assumed",
                "history.edge-first-name-assumed",
                "feature.edge-recipe-one-side-zero-based-assumed",
                "history.edge-selection-deleted-set-assumed",
                "history.edge-selection-leftover-assumed",
                "history.edge-selection-first-side-pair-assumed",
                "history.edge-selection-treated-pieces-assumed",
                "history.edge-selection-side-neighbor-assumed",
                "history.edge-selection-two-clause-tail-assumed",
                "history.edge-selection-updated-edge-assumed",
                "history.edge-continuity-assumed-sharp",
                "history.edge-face-member-changed-face-assumed",
                "history.edge-history-inferred",
                "history.derived-base-history-assumed",
                "history.edge-recipe-history-inferred",
                "history.body-recipe-history-inferred",
                "history.fillet-edge-ambiguous",
                "history.fillet-edge-covering",
                "history.fillet-edge-overlap-assumed",
                "sketch.relation-native",
                "sketch.equal-ellipses-native",
                "sketch.dimension-native",
                "sketch.placement-unprojected",
                "sketch.point-unprojected",
                "sketch.curve-undecoded",
                "sketch.container-undecoded",
                "configuration.projection-native",
                "sketch.owner-conflict",
                "sketch.relation-owner-unresolved",
                "sketch.relation-final-byte-assumed",
                "sketch.curve-unprojected",
                "sketch.surface-unprojected",
                "sketch.text-unprojected",
                "sketch.text-style-unprojected",
                "sketch.relation-unprojected",
                "sketch.pattern-state-unprojected",
                "sketch.geometry-flag-unprojected",
                "sketch.fixed-line-unprojected",
                "sketch.profile-search-capped",
                "sketch.fixed-point-unprojected",
                "sketch.fixed-lane-unassigned",
                "sketch.curve-unprofiled",
                "sketch.curve-unprofiled-selected",
                "sketch.curve-region-boundary",
                "dimension.unprojected",
                "feature.extrude-profile-group-native",
                "feature.extrude-sketch-text-skipped",
                "feature.extrude-profile-group-union-assumed",
                "feature.extrude-profile-cap-assumed",
                "feature.extrude-profile-sketch-absent",
                "feature.extrude-surface-profile-assumed",
                "feature.extrude-symmetric-measure-unstated",
                "feature.extrude-auxiliary-selection-native",
                "feature.extrude-face-control-assumed",
                "feature.extrude-target-word-assumed",
                "feature.extrude-face-extend-assumed",
                "feature.extrude-target-option-assumed",
                "feature.extrude-through-all-controls-assumed",
                "feature.extrude-side-control-assumed",
                "feature.extrude-prefix-byte-assumed",
                "feature.extrude-wall-block-flag-assumed",
                "feature.extrude-shape-target-ordinal-assumed",
                "feature.extrude-opaque-distance-word-assumed",
                "feature.extrude-start-face-absent-assumed",
                "feature.extrude-start-point-assumed",
                "feature.extrude-start-offset-direction-assumed",
                "feature.extrude-direction-by-caps-assumed",
                "feature.extrude-opposed-normal-assumed",
                "feature.extrude-target-offset-assumed",
                "feature.extrude-target-direction-assumed",
                "feature.extrude-same-side-shape-assumed",
                "feature.extrude-zero-side-taper-ignored",
                "feature.extrude-tool-taper-assumed",
                "feature.extrude-profile-member-assumed",
                "feature.extrude-profile-face-order-assumed",
                "feature.extrude-profile-face-search-capped",
                "feature.extrude-profile-cap-faces-inferred",
                "feature.extrude-profile-face-side-assumed",
                "feature.extrude-profile-deleted-faces-inferred",
                "feature.extrude-profile-face-set-disputed",
                "feature.extrude-profile-face-curved",
                "feature.sketch-profile-flags-assumed",
                "feature.unevaluated-state-assumed",
                "feature.no-result-active-assumed",
                "feature.state-byte-above-one",
                "feature.hole-suppression-conflict",
                "feature.hole-position-unread",
                "feature.thread-suppression-conflict",
                "feature.thread-suppression-unbound",
                "feature.thread-flag-form-assumed",
                "feature.thread-flag-marked-form-assumed",
                "feature.profile-arrangement-capped",
                "feature.profile-join-envelope-capped",
                "feature.profile-crossing-runs-capped",
                "feature.profile-densification-capped",
                "feature.profile-crossing-loop-capped",
                "feature.profile-arrangement-region-assumed",
                "feature.profile-after-state-cap-assumed",
                "feature.profile-crossing-loop-assumed",
                "feature.profile-coincident-direction-assumed",
                "feature.profile-coincident-boundary-assumed",
                "feature.profile-unnamed-split-ignored",
                "feature.profile-crossing-runs-assumed",
                "feature.profile-partial-entry-assumed",
                "feature.profile-arc-bridge-assumed",
                "feature.profile-loop-flags-assumed",
                "feature.profile-cut-regions-assumed",
                "feature.profile-region-identities-stale",
                "feature.profile-region-unresolved",
                "feature.profile-whole-sketch-assumed",
                "feature.profile-member-reference-lost",
                "feature.profile-entry-kind-assumed",
                "feature.profile-text-glyphs-assumed",
                "feature.profile-text-glyphs-native",
                "feature.profile-island-absence-assumed",
                "feature.profile-piece-partition-assumed",
                "feature.profile-later-curve-boundary-assumed",
                "feature.profile-revolve-axis-side-assumed",
                "feature.profile-coincident-circle-piece-assumed",
                "feature.profile-polyline-side-assumed",
                "feature.profile-cap-outline-assumed",
                "feature.profile-cap-carrier-assumed",
                "feature.profile-cut-face-unread",
                "feature.profile-shortest-loop-assumed",
                "feature.profile-half-line-span-assumed",
                "feature.profile-hole-boundary-inferred",
                "feature.profile-region-hole-inferred",
                "feature.profile-region-division-assumed",
                "feature.profile-region-division-skipped",
                "feature.profile-untyped-local-id-assumed",
                "feature.profile-transition-region-assumed",
                "feature.profile-parts-outline-assumed",
                "feature.profile-lengthened-line-assumed",
                "feature.profile-line-direction-assumed",
                "feature.profile-changed-curve-assumed",
                "feature.profile-body-circle-rings-assumed",
                "feature.spatial-profile-transition-assumed",
                "feature.delete-face-frame-controls-assumed",
                "feature.surface-delete-face-wide-prologue-assumed",
                "feature.surface-offset-group-ordinals-assumed",
                "feature.form-source-unavailable",
                "feature.form-definition-unavailable",
                "feature.form-membership-unresolved",
                "feature.form-empty-membership-assumed",
                "feature.form-legacy-serializer-membership-assumed",
                "feature.form-legacy-serializer-order-assumed",
                "feature.form-cage-binding-ambiguous",
                "feature.form-body-references-partial-assumed",
                "feature.form-body-registration-unsupported",
                "feature.form-reference-type-conflict",
                "feature.form-foreign-reference-unresolved",
                "feature.form-tracking-owner-conflict",
                "feature.form-tracking-run-unresolved",
                "feature.form-tracking-fixed-slots-assumed",
                "feature.form-serializer-reference-unresolved",
                "feature.form-membership-conflict",
                "feature.scale-layout-assumed",
                "feature.scale-matrix-word-assumed",
                "feature.scale-unlisted-groups-assumed",
                "feature.work-axis-input-roles-unchecked",
                "feature.work-axis-rule-unassigned",
                "feature.work-axis-normal-at-point-roles-assumed",
                "feature.work-axis-endpoint-tolerance-assumed",
                "feature.work-axis-nonzero-parameters-solved-assumed",
                "feature.work-axis-partial-carrier-solved-assumed",
                "feature.work-axis-two-point-operands-unresolved-solved-assumed",
                "feature.work-axis-two-point-conflict-solved-assumed",
                "feature.work-axis-geometry-unrepresentable",
                "feature.work-axis-binding-unresolved",
                "feature.work-axis-leading-block-layout-assumed",
                "feature.work-axis-unsupported-version-legacy-layout-assumed",
                "feature.work-axis-legacy-layout-assumed",
                "feature.work-axis-candidates-unresolved",
                "feature.work-axis-input-null",
                "feature.work-axis-partial-line-native",
                "feature.reverse-normal-body-unverified",
                "feature.extrude-participant-body-unverified",
                "feature.reverse-normal-link-unplaced",
                "feature.reverse-normal-link-shared",
                "feature.combine-tool-external-final-state-assumed",
                "feature.silhouette-split-prefix-unparsed",
                "feature.rib-wall-finish-native",
                "feature.rib-wall-control-assumed",
                "feature.replace-face-frame-assumed",
                "feature.replace-face-identity-assumed",
                "feature.replace-face-flagged-prefix-word-assumed",
                "feature.surface-untrim-frame-assumed",
                "feature.surface-untrim-stored-loop-groups-assumed",
                "feature.surface-untrim-extension-unresolved",
                "feature.surface-untrim-negative-extension-assumed",
                "feature.surface-untrim-padding-assumed",
                "feature.surface-untrim-trailing-identity-assumed",
                "feature.unstitch-frame-assumed",
                "feature.unstitch-prologue-controls-assumed",
                "feature.combine-middle-list-omitted-assumed",
                "feature.combine-component-destination-assumed",
                "feature.combine-named-tail-prologue-assumed",
                "feature.combine-tool-external-body-unbound",
                "feature.combine-tool-entity-unbound",
                "feature.combine-prologue-assumed",
                "feature.combine-operation-entries-assumed",
                "feature.combine-kept-tools-join-assumed",
                "feature.combine-kept-tools-cut-assumed",
                "feature.combine-operand-list-refused",
                "feature.combine-tool-consumption-assumed",
                "feature.split-face-groups-unresolved",
                "feature.split-face-carrier-type-assumed",
                "feature.direction-frame-assumed",
                "feature.split-face-indexed-operand-assumed",
                "feature.fixed-fillet-assignment-native",
                "feature.fillet-set-list-native",
                "feature.extrude-extent-native",
                "feature.extrude-termination-missing",
                "feature.revolve-layout-assumed",
                "feature.revolve-frame-unmatched",
                "feature.move-transform-assumed",
                "feature.move-transform-references-assumed",
                "feature.move-scope-references-assumed",
                "feature.move-face-scope-references-assumed",
                "feature.move-face-selection-unbound",
                "feature.move-face-type-assumed",
                "feature.move-face-type-conflict",
                "feature.move-face-prologue-assumed",
                "feature.move-face-matrix-assumed",
                "feature.move-transform-mode-assumed",
                "feature.move-transform-prefix-assumed",
                "feature.move-transform-identity-assumed",
                "feature.position-envelope-unparsed",
                "feature.position-frame-assumed",
                "feature.align-motion-assumed",
                "feature.align-identity-assumed",
                "feature.modify-unlisted-groups-assumed",
                "feature.modify-table-assumed",
                "feature.modify-state-assumed",
                "feature.loft-settings-assumed",
                "feature.loft-lists-unresolved",
                "feature.loft-rail-role-assumed",
                "feature.loft-merge-flag-assumed",
                "feature.loft-end-condition-assumed",
                "feature.loft-section-ambiguous",
                "feature.loft-section-unresolved",
                "feature.loft-point-unresolved",
                "feature.surface-extend-method-unresolved",
                "feature.split-tool-extension-unresolved",
                "feature.split-body-face-tool-group-assumed",
                "feature.split-tool-face-unresolved",
                "feature.split-sketch-normal-assumed",
                "feature.selection-sketch-or-body-assumed",
                "feature.derived-source-assumed",
                "feature.surface-extend-distance-nonpositive",
                "feature.surface-boundary-flag-record-assumed",
                "feature.path-pattern-feature-seed-assumed",
                "feature.path-pattern-reordered-settings-assumed",
                "feature.path-pattern-settings-frame-assumed",
                "feature.path-pattern-start-placement-assumed",
                "feature.surface-ruled-header-assumed",
                "feature.surface-ruled-input-assumed",
                "feature.thicken-frame-assumed",
                "feature.thicken-thickness-unresolved",
                "feature.shell-thickness-unresolved",
                "feature.shell-table-members-assumed",
                "feature.shell-removed-faces-assumed",
                "feature.shell-group-roles-assumed",
                "feature.trim-member-type-assumed",
                "feature.boundary-fill-tools-assumed",
                "feature.face-operand-fallback-contradicted",
                "feature.face-operand-fallback-replaced-by-recipe-edge",
                "feature.extrude-target-disputed",
                "feature.pattern-instance-search-capped",
                "geometry.brep-blob-undecoded",
                "mesh.container-unjoined",
                "mesh.container-undecoded",
                "mesh.container-missing",
                "mesh.texture-unresolved",
                "mesh.body-unjoined",
                "mesh.record-unjoined",
                "mesh.inline-frame-assumed",
                "mesh.inline-current-assumed",
                "mesh.inline-undecoded",
                "mesh.attribute-not-transferred",
                "mesh.guid-bytes-uninterpreted",
                "mesh.component-flag-uninterpreted",
                "mesh.operation-records-native",
                "mesh.face-groups-assumed",
                "mesh.body-words-native",
                "mesh.collection-words-native",
                "mesh.body-bytes-uninterpreted",
                "mesh.wrapper-bytes-uninterpreted",
                "mesh.owner-bytes-uninterpreted",
                "mesh.scope-prefix-uninterpreted",
                "xref.lineage-disagrees",
                "xref.identity-blank",
                "xref.property-uninterpreted",
                "xref.archive-identity-disagrees",
                "xref.redirection-from-lineage",
                "xref.lineage-ambiguous",
                "xref.placement-undecoded",
                "xref.placement-leading-null-discriminator-assumed",
                "xref.placement-leading-target-differs-assumed",
                "xref.placement-ordinal-prefix-one-assumed",
                "xref.placement-pose-unstated",
                "xref.placement-identity-assumed",
                "xref.placement-metadata-native",
                "xref.placement-role-unbound",
                "xref.placement-current-pose",
                "xref.current-pose-native",
                "xref.current-pose-ambiguous",
                "assembly.local-occurrence-current-pose",
                "assembly.local-occurrence-current-pose-native",
                "assembly.local-occurrence-current-pose-ambiguous",
                "assembly.local-occurrence-path-pose",
                "assembly.local-occurrence-path-pose-unresolved",
                "assembly.local-occurrence-path-pose-disagrees",
                "assembly.local-occurrence-path-pose-superseded",
                "assembly.local-occurrence-path-chain-unresolved",
                "assembly.local-occurrence-path-pose-inferred",
                "assembly.local-occurrence-marked-prelude-assumed",
                "assembly.local-occurrence-object-prelude-assumed",
                "assembly.local-occurrence-pathless-prelude-assumed",
                "assembly.local-occurrence-ordinal-prefix-one-assumed",
                "assembly.placement-children-differ",
                "assembly.instance-reference-shared",
                "xref.contained-pose",
                "xref.contained-pose-disagrees",
                "xref.contained-pose-native",
                "xref.owned-pose",
                "xref.owned-pose-disagrees",
                "xref.owned-pose-native",
                "xref.placement-metadata-missing",
                "xref.placement-superseded",
                "xref.owner-unresolved",
                "assembly.joint-placed-occurrence-unsolved",
                "mesh.vertex-precision-reduced",
                "design.bodyless-carrier",
                "design.empty",
                "design.records-untransferred",
                "design.mesh-only-untransferred",
                "assembly.components-external",
                "document.type-assumed",
                "geometry.nurbs-surface-carrier",
                "geometry.sketch-region-body-omitted",
                "geometry.nurbs-curve-carrier",
                "geometry.surface-shape-not-decoded",
                "geometry.mesh-surface-sentinel",
                "geometry.procedural-curve-undecoded",
                "geometry.procedural-curve-approximated",
                "geometry.vertex-tolerance-widened",
                "geometry.spring-support-pcurve-unresolved",
                "geometry.line-endpoint-off-carrier",
                "geometry.procedural-support-chart-unresolved",
                "geometry.pcurve-undecoded",
                "geometry.blend-support-partial",
                "geometry.helix-axis-assumed",
                "geometry.intersection-way-assumed",
                "geometry.body-map-selectors-ordinal-assumed",
                "geometry.body-link-length-assumed",
                "geometry.persistent-subentity-tag-unreadable",
                "design.body-members-unreadable",
                "geometry.solved-record-untyped",
                "material.not-transferred",
                "geometry.not-transferred",
                "topology.not-transferred",
                "topology.face-boundary-unstated",
                "topology.faces-not-emitted",
                "container.missing-geometry-stream",
                "xref.cycle",
                "xref.member-missing",
                "xref.member-undecoded",
                "tspline.record-untyped",
                "tspline.radial-map-unresolved",
                "tspline.sharp-list-assumed",
                "tspline.vertex-weight-untransferred",
                "source.dialect-unverified",
                "writer.appearance-properties-omitted",
                "writer.procedural-reduced",
                "writer.edge-curves-fitted",
                "writer.pcurve-omitted",
                "writer.subd-omitted",
                "writer.asset-omitted",
                "writer.parameter-omitted",
                "writer.parameter-tolerance-omitted",
                "writer.sketch-content-omitted",
                "writer.sketch-support-substituted",
                "writer.configuration-omitted",
                "writer.configuration-read-back-unread",
                "writer.tessellation-omitted",
                "writer.source-association-omitted",
                "writer.body-omitted",
                "writer.face-omitted",
                "writer.geometry-omitted",
                "writer.edge-range-assumed",
                "writer.rollback-assumed",
                "writer.body-display-assumed",
                "writer.appearance-omitted",
                "writer.appearance-guid-allocated",
                "source.kernel-dialect-unverified",
                "source.kernel-carrier-unparseable",
                "source.kernel-records-unread",
                "geometry.shared-pcurve-unit-conflict",
                "source.dialect-layer-collision",
                "brep.text-header-noncanonical",
                "brep.header-tolerance-unresolved",
                "brep.header-metadata-unresolved",
                "source.manifest-metadata-unresolved",
                "source.manifest-asset-folder-inferred",
                "container.directory-recovered",
                "source.unindexed-records-retained",
                "design.intent-undecoded",
                "design.intent-unreadable",
                "design.body-display-name-ambiguous",
                "design.body-map-unread",
                "design.body-map-blob-unmatched",
                "geometry.body-selector-ambiguous",
                "design.body-owners-unread",
                "design.body-presentation-unread",
                "design.body-visibility-ambiguous",
                "design.body-display-name-assumed",
                "design.body-presentation-owner-unresolved",
                "design.body-physical-material-unresolved",
                "work-plane.display-name-ambiguous",
                "work-plane.display-name-undecoded",
                "design.scope-table-unread",
                "writer.integer-as-real",
                "writer.design-record-omitted",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            F3dLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }
}
