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

use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

cadmpeg_ir::loss_codes! {
/// A stable, machine-readable identifier for one Fusion `.f3d` transfer loss.
///
/// Variants are grouped by the record family whose transfer degraded. The
/// string form (via [`F3dLossCode::code`]) is the stable contract.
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
    /// A counted display override candidate fails its local grammar.
    SceneOverrideRefused,
    /// Neither `AssetSettings` direction pair is a recognised up-axis form.
    SettingsUpAxisUnrecognized,
    /// A recognised direction pair supplies the axis when the pairs differ.
    SettingsUpAxisCopyAssumed,
    /// Record 0 is present in a design stream but closes no `AssetSettings`
    /// form and holds no agreeing stored pairs at the offsets of the 494-byte
    /// form, or holds another key; the document states no up axis.
    /// Where the type table registers another record as `AssetSettings`, that
    /// record is missing or unreadable and record 0 states no form.
    SettingsUpAxisRecordUnreadable,
    /// Saved scene visibility names retain their native display state.
    SceneVisibilityNative,
    /// The record that the type table registers as `AssetSettings` holds no
    /// readable direction pairs, and record 0 supplies the up axis.
    SettingsUpAxisRecordZeroAssumed,
    DraftPartingControlsPartial,
    DraftNeutralAnchorAssumed,
    ContourVectorOwnerDistanceRoleAssumed,
    ContourOwnerVectorDirectionAssumed,
    ContourSettingsRuleReferenceAssumed,
    ContourRuleRadiusAssumed,
    ContourMaterialScalarFactorAssumed,
    /// No `AssetSettings` record that the decoder reads names a unit system
    /// whose display length unit it reads, and the `Custom` system of the
    /// `UnitSystems` collection supplies it.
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
    UnfoldSelectionSlotsAssumed,
    EdgeCachedParameterAssumed,
    EdgeParameterUnitAssumed,
    EdgeStoredRadiusInsideAssumed,
    EdgeSignedOffsetsAssumed,
    /// Height datum 3 of an edge flange is read as the tangent of the bend.
    EdgeTangentDatumAssumed,
    UnfoldMaterialScalarFactorAssumed,
    UnfoldSettingsRuleReferenceAssumed,
    BendStationaryRoleAssumed,
    /// The angle of each line of a Bend is taken from the order of the reference table.
    BendLineOwnerOrderAssumed,
    /// The first face group of a conversion is read as the face that stays in
    /// place where the point pick does not select the same face.
    ConvertFaceOrderAssumed,
    /// The one rule that a conversion made is read as the rule of the one
    /// conversion of the design.
    ConvertRuleAssumed,
    /// A displayed path matches several neutral occurrences.
    SceneOverrideAmbiguous,
    /// A displayed path has no neutral occurrence.
    SceneOverrideUnbound,
    /// A displayed path continues inside an external document that the decode
    /// did not read.
    SceneOverrideDocumentUnread,
    /// A direct operation-table pose is applied uniformly to its definition.
    OperationPoseApplied,
    /// A version-four operation table is applied with its path-ordinal value read as leaving the pose unchanged.
    OperationPosePathOrdinalAssumed,
    /// A version-two or version-three operation table of an unsettled form is applied with the pose semantics of version one.
    OperationPoseVersionAssumed,
    /// The pose of a table of an unsettled form that names containing occurrences is read in the root component frame, and the stored placement does not confirm it.
    /// Also charged where the containing occurrence stands at a component-path record that no usable direct table of its own confirms.
    OperationPoseFrameAssumed,
    /// A scope namespace has no unique neutral product definition. The group of
    /// fallback-owned bodies that holds every output body of the scope is assumed
    /// to own its feature where the scope names a component without a definition.
    ScopeOwnerUnresolved,
    /// Scopes whose owner collection names no single component: their features
    /// take the last component stored before them, that of the scope that creates
    /// the body of their history, or the one that owns the bodies that they change.
    ScopeOwnerPositionAssumed,
    /// A history output body belongs to another product definition, and no record
    /// of the scope names it.
    ScopeOutputOwnerMismatch,
    /// Unadmitted or assumed output membership prevents a unique history product owner.
    ScopeOutputOwnerUnresolved,
    /// A bound sketch collection belongs to another product definition.
    ScopeSketchOwnerMismatch,
    /// Component-path constraints prevent a uniform operation-table pose.
    OperationPoseDisagrees,
    /// An operation table has no unique admitted neutral placement.
    OperationPoseNative,
    /// The path of an operation table omits outer containing occurrences of
    /// its target, and no table states the present containing chain. The pose
    /// is assumed to be older than the present container and stays native.
    OperationPoseSuperseded,
    /// Payload-bearing Design dimension companions have no typed locus frame.
    DimensionCompanionUntyped,
    /// A typed-reference dimension frame stores paired flag byte `1`, and its
    /// dimension is read as with flag byte `0`.
    DimensionPairedFlagAssumed,
    /// A typed-reference dimension frame states a relation other than the
    /// kept relation of its parameter, and the companion relation is kept.
    DimensionCompanionRelationAssumed,
    /// A typed-reference dimension frame states one relation of a parameter
    /// that has a repeated relation of equal measures, and the relation of
    /// the frame is stated.
    DimensionFrameRelationAssumed,
    /// A whole-body reference tail has no admitted standard reference-run frame.
    BodyReferenceTailUntyped,
    BodyRecipeSerializationFormAssumed,
    /// A placement construction has no unambiguous registered member layout.
    PlacementConstructionUntyped,
    /// A work plane has no unique checked solved placement.
    WorkPlaneFrameUnbound,
    /// A work plane takes its stored matrix despite nonzero inferred-axis bytes.
    WorkPlaneInferredAxisAssumed,
    /// A work plane states no relation for its construction.
    WorkPlaneConstructionUnread,
    /// A work plane withholds the three-point construction of its placement
    /// because no checked resolution of its three vertices or no solved frame
    /// of its placement holds it.
    WorkPlaneThreePointUnchecked,
    /// An offset work plane states its offset but not the plane it offsets.
    WorkPlaneOffsetParentUnread,
    /// An offset plane's parent is derived with the solved plane's orientation.
    WorkPlaneOffsetParentInferred,
    /// A work plane states the roles of its inputs from its placement rule
    /// without resolving the inputs.
    WorkPlaneInputRolesUnchecked,
    /// A cylinder primitive has no unique checked solved placement.
    CylinderPlacementUnbound,
    CylinderLocalFrameAssumed,
    /// A CylinderPrimitive scope whose runs of created, consumed, and target
    /// bodies do not read.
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

    /// A construction tracking path has no matching indexed type registration.
    ConstructionTrackingPathUntyped,
    ConstructionClosingFlagAssumed,
    /// Sketch points with the record form and flags of a fixed point that
    /// project to a planar sketch entity are read as fixed points.
    SketchFixedPointAssumed,
    /// Sketch curves with construction value `2`, or whose base members do not
    /// have the layout of their base-type version, are read as profile geometry.
    SketchCurveTailConstructionAssumed,
    /// Planar sketch lines that store a unit auxiliary normal and `1` in the
    /// third pad byte after two point references, and that project to a
    /// planar sketch entity, are read as fixed lines.
    SketchFixedLineAssumed,
    /// Circular sketch curves that store the fixed byte `1` and that project
    /// to a planar sketch entity are read as fixed curves.
    SketchFixedArcAssumed,
    /// Planar sketches with a scope placement frame whose translation is
    /// neither the foot of the design origin nor a `WorkPlane` origin with the
    /// same normal start their coordinates at the stored translation.
    SketchOriginAssumed,
    /// A `Linear Dimension*` annotation frame that stores one curve operand
    /// and no null locus is read as the single-source offset form.
    SketchOffsetOneOperandAssumed,
    /// A Chamfer's non-face group is read as its edge group despite its role.
    ChamferEdgeRoleAssumed,
    /// A fixed Chamfer scalar is applied to the face-role groups beside the
    /// scope's one edge-role group (DR-891).
    ChamferFixedFaceGroupAssumed,
    ChamferReferenceFaceAssumed,
    ChamferAngleReferenceAssumed,
    ChamferTangentChainAssumed,
    ChamferParameterValueAssumed,
    ChamferParameterUnitAssumed,
    /// A Coil's Boolean target group whose member count is not one is read as one body selection.
    CoilTargetMembersAssumed,
    CoilShortControlsAssumed,
    CoilSupportSelectionAssumed,
    /// A Coil lies in a support frame whose inferred-axis bytes are nonzero.
    CoilInferredAxisAssumed,
    /// Design configuration JSON members have no assigned neutral semantics.
    ConfigurationMemberUnassigned,
    /// Design configuration rules have no unambiguous activation target.
    ConfigurationRuleUnbound,
    /// Design configuration root records name no active row of a unique table document.
    ConfigurationActiveRowUnbound,
    /// ACT component links have no resolved neutral product role.
    ActComponentLinkUnresolved,
    /// Local component occurrences whose container or definition the source does not settle.
    LocalOccurrenceUnplaced,
    /// A local occurrence owner joins no unique component definition.
    LocalOccurrenceOwnerUnbound,
    /// A solved body has no unique explicit component owner.
    ComponentBodyOwnerUnresolved,
    /// A Body container names an owner record that a roster joins to a component
    /// definition; the bodies take that component definition.
    ComponentBodyOwnerRosterAssumed,
    /// A body without explicit membership uses entity-cluster component ownership.
    ComponentBodyOwnerFallback,
    /// A body without explicit membership has several candidate component
    /// owners that all place it at the same world pose; the owner stays
    /// unproven and the body takes that pose.
    ComponentBodyOwnerPlacementAgreed,
    /// A body-owning definition with no placed occurrence is placed once below
    /// the document root at its stored body frames.
    StoredFrameOccurrence,
    /// A local occurrence takes the instance name of its carrier frame
    /// as its occurrence name; the role of that name is assumed.
    LocalOccurrenceInstanceNameAssumed,
    /// The component owner graph contains a cycle.
    LocalOccurrenceOwnerCycle,
    /// Repeated local instance trees exceed the decode limits.
    LocalOccurrenceExpansionLimit,
    /// A component feature, or a `Combine` tool of another component than its
    /// target, names no unique expanded occurrence.
    FeatureOccurrencePathUnresolved,
    /// A sketch collection owner does not bind one component definition.
    SketchOwnerUnresolved,
    /// Sketches take the Feature label composed from the scope kind spelling
    /// and feature ordinal instead of a stored name.
    SketchNameComposedFromFeatureOrdinal,
    /// A construction Feature or an assembly item takes a composed name
    /// instead of a stored name.
    FeatureConstructionNameComposed,
    SketchMembershipConflict,
    SketchFolderClosingReference,
    SketchFolderUnprojected,
    /// A sketch container's entity header has no recognised form; its visibility and name stay unread.
    SketchContainerHeaderUnrecognized,
    /// Sketch geometry backlinks name a sketch geometry group whose member run omits the record.
    SketchGeometryGroupMemberUnlisted,
    SketchGeometryGroupMemberUnbacklinked,
    /// Unresolved `Component Insert` occurrences whose placement has no finite millimetre transform.
    ComponentInsertUnplaced,
    /// Unresolved `Component Insert` occurrences dropped because no authored timeline order tells
    /// top-level inserts from internal operands.
    ComponentInsertOrderUnknown,
    ComponentInsertContainerAssumed,
    ComponentInsertLegacyFrameAssumed,
    /// Component definitions stored as revised records that each bind a context
    /// UUID; the earliest record defines the component.
    ComponentDefinitionRevised,
    /// Component definition records that do not have the specified form up to the
    /// end of their property groups.
    ComponentPropertiesUnread,
    /// Stored component properties of a named property set, or of a name other
    /// than the built-in ones.
    ComponentPropertyUnassigned,
    /// Stored part numbers or descriptions of components that no product
    /// definition states.
    ComponentPropertiesUnplaced,
    /// Registered component entities with no context-UUID binding in this
    /// document; their naming spaces are dropped, and the root definition is
    /// assumed to stand for the one bound component of a stream whose root
    /// instance names no other component.
    ComponentNamingSpaceUnbound,
    ComponentReferenceContextAssumed,
    /// An empty-path root frame has no decoded component-definition reference.
    RootInstanceDefinitionUnbound,
    /// Alternate occurrence frames without a unique primary-indexed selection.
    LocalOccurrenceEnvelopeSuperseded,
    /// A registered unnamed local occurrence has an unresolved envelope.
    LocalOccurrenceEnvelopeNative,
    /// A hidden path retains carriers without neutral occurrence bindings.
    OccurrenceVisibilityNative,
    /// A component-path record with only local elements matches no admitted
    /// local path form.
    LocalComponentPathNative,
    /// A leading-flag occurrence frame whose record the occurrence-placement
    /// type row does not register.
    LocalOccurrenceTypeUnregistered,
    /// An attributed occurrence whose source reference names no record of the occurrence source
    /// type in its Design segment; the occurrence projects from its frame.
    LocalOccurrenceSourceUnregistered,
    /// Saved free-edge bodies without a product-definition owner.
    SavedFreeEdgeBodyUnowned,
    /// Design assembly joint scopes whose operands, frames, limits, or alignment values do not
    /// project.
    AssemblyJointUnprojected,
    /// A linked member has no unique decoded source insertion and occurrence.
    AssemblyLinkedMemberUnjoined,
    /// Partial assembly alignments with unresolved motion binding or operand paths.
    AssemblyAlignmentPartial,
    /// An `Assemble` copy differs from the solved `JointOrigin` carrier matrix.
    AssemblyJointOriginEnvelopeMatrixDiscarded,
    /// A `JointOrigin` keeps another frame, or none, although its placement
    /// carrier stores the identity marker.
    AssemblyJointOriginIdentityMarkerDiscarded,
    /// Design assembly joints projected as fixed, because their joint record's
    /// motion is not decoded, or joints with a native motion, because their
    /// freedom codes do not map to a joint kind.
    AssemblyJointMotionUndecoded,
    /// Projected Design assembly joints whose stored rest is malformed, or
    /// enabled in a decode below the design depth. The neutral joint carries
    /// no rest; the native record retains the valid rest or the malformed-rest
    /// mark.
    AssemblyJointRestUnprojected,
    /// Fusion joint features whose design record keeps `Unresolved`: their
    /// joint record does not restate as a v11 joint or rigid group.
    AssemblyDesignJointUnprojected,
    /// Projected Design assembly joints assumed active because no suppression
    /// byte of their motion record was read.
    AssemblyJointActivationAssumed,
    /// Motion links whose joints are assumed to move in the positive sense of
    /// their own motions, or in opposite senses where the link is reversed.
    AssemblyMotionLinkDirectionAssumed,
    /// Rigid-group members whose stored pose disagrees with the frame that the
    /// other members share, placed in the shared frame.
    AssemblyRigidGroupMajorityAssumed,
    /// Rigid-group members whose pose cannot be computed, because their owners
    /// hold each other or a pose is not finite or has no inverse: the group
    /// does not place them.
    AssemblyRigidGroupMemberUnplaced,
    /// An `As-built` scope of two members stated as a rigid joint, whose joint
    /// record has version 3.
    AssemblyRigidJointAssumed,
    /// An `As-built` scope stated as a rigid group, whose joint record holds no
    /// kind code of a rigid group.
    AssemblyRigidGroupAssumed,
    /// Joint and rigid-group scopes whose owner collection names no single
    /// component: their features leave the component out.
    AssemblyJointOwnerUnread,
    /// Rigid groups whose component has no path to each member: the member
    /// paths start at the scope's definition and the component is left out.
    AssemblyRigidGroupComponentOmitted,
    /// Rigid groups that connect the origin of a component whose occurrence is
    /// open: several place it and no single one of them holds other members, or
    /// none places it.
    AssemblyRigidGroupOriginUnplaced,
    /// Projected Design assembly joints whose motion record stores a
    /// suppression, a lock, or a light bulb that is off, which the assembly
    /// joint does not state.
    AssemblyJointStateNative,
    /// Rigid groups whose motion record stores the light-bulb byte `0`, read as
    /// the light bulb of the group by the rule of a joint.
    AssemblyRigidGroupLightBulbAssumed,
    /// Occurrences without a stated grounding, because their document has a
    /// pin feature whose occurrence stays native, or a pin on an occurrence
    /// inside a linked design, whose grounding does not include the pin.
    AssemblyOccurrencePinNative,
    /// A pin feature without a read state, assumed to be in force.
    AssemblyOccurrencePinStateAssumed,
    /// A nested occurrence that a pin holds against the whole design and that
    /// is not grounded to its parent. The grounding states no frame.
    AssemblyOccurrencePinFrameNative,
    /// A joint feature that its configuration states as active and whose motion
    /// record suppresses the joint. The feature keeps the configured state.
    AssemblyJointSuppressionConflict,
    /// A joint read as suppressed from tail state bytes that its scope version
    /// is not known to store, by the rule of the other feature item tails.
    AssemblyJointSuppressionAssumed,
    /// A version-5 joint scope that stores 0 in place of the marker 1 before
    /// its no-result and rolled-back flags; the flags are read at their places.
    AssemblyTailMarkerAssumed,
    /// A version-5 joint scope with the no-result flag and no suppression, or a
    /// version-3 one of a fixed span with a set no-result or rolled-back flag,
    /// keeps its occurrence paths as the operands of its connectors.
    AssemblyNoResultPathsAssumed,
    /// Design joints stated rigid where the motion record of their scope is
    /// unread: two motion records bind the scope, or the scope binds none
    /// where a record of freedom entries binds no joint record of its
    /// stream.
    AssemblyJointMotionAssumedRigid,
    /// Rotation limits retained natively because the freedom entry and the
    /// joint record store different maxima, or because they are the limits of
    /// a ball joint.
    AssemblyJointAngularLimitsNative,
    /// Joint features with a freedom whose lane in the joint record is absent
    /// or holds a refused flag or value. The feature states no range for that
    /// freedom.
    AssemblyJointLimitsUnread,
    /// Joint features whose motion record stores another maximum of a rotation
    /// than the joint record. The feature states the range of the joint record.
    AssemblyJointLimitsAssumed,
    /// Joint offsets stated for aligned frames, where neither the scope nor the
    /// placed frames state the sense.
    AssemblyJointOffsetAssumed,
    /// Joint features with a freedom that is driven to a stored value. The
    /// value is a native option and the expression stays in the native record.
    AssemblyJointDriveNative,
    /// Joint motion records whose members do not follow the member grammar.
    /// Their freedom entries are found by their bytes.
    AssemblyJointMotionRecordAssumed,
    /// Joint motion records without a joint among their parents whose base level
    /// names no joint that is read, or one for which they store different
    /// freedoms or states. Also joint motion records that store a limit, a
    /// freedom value or a state for a joint of another document. The freedoms
    /// and the state of these records are not read.
    AssemblyJointMotionRecordUnbound,
    /// Projected Design assembly joints whose operand paths carry occurrence
    /// identity pairs of unknown effect on the joint, retained natively.
    AssemblyOperandPathPairsNative,
    /// Root operand identity GUIDs retained natively without a neutral interpretation.
    AssemblyRootPathIdentitiesNative,
    /// A projected joint operand descent selects multiple merged child occurrences.
    AssemblyOperandDescentAmbiguous,
    /// A complete joint occurrence path has no unique merged insertion instance.
    AssemblyOperandDescentUnresolved,
    /// A joint of an archive member names an operand of the member's root
    /// through one placement, so the other placements of the member do not
    /// state it.
    AssemblyMemberJointPlacementBound,
    AssemblyJointSourceBindingAssumed,
    AssemblyConnectorOperandsAssumed,
    AssemblyMotionBindingAssumed,
    AssemblyGeometricLinearAssumed,
    /// Projected GeometricRelationship joint whose normal alignment sense stays
    /// unset because the flip word's Aligned vs Opposed sense is unsettled.
    AssemblyGeometricAlignmentNative,
    AssemblyAdditionalOwnerMotionAssumed,
    /// A registered `Assemble` scope with a reference in its tail slot that the
    /// version-three grammar does not read; the decoder keeps the scope
    /// without the reference.
    AssemblyTailSlotUnverified,
    /// A version-3 `Assemble` scope that is read with the fixed layout of its
    /// span or class pair, without its facing, joint reference and tail flags.
    AssemblyScopeGrammarUnread,
    /// A joint operand path continues inside an unmerged inserted document; the
    /// remaining keys stay a nested occurrence path.
    AssemblyOperandNestedPathRetained,
    /// A projected joint reads an occurrence path with a nonzero identity-pair
    /// word as though the word were zero.
    AssemblyOperandPathWordAssumed,
    /// A version-four wide locator takes its matrix as the operand frame and
    /// assumes that its unread prefix leaves that frame unchanged.
    AssemblyLocatorPrefixFrameAssumed,
    /// An F3Z drawing root was omitted while its derived 3D model transferred.
    DrawingDocumentOmitted,
    /// ASM history estimated retained size exceeded the session's remaining retained-byte allowance.
    HistoryBindingBudgetExceeded,
    /// ASM history topology binding exceeded its local work cap.
    HistoryBindingWorkExceeded,
    /// A Design recipe side-sequence search exceeded its local work cap.
    RecipeSideSearchBudgetExceeded,
    FaceRecipeMatchWorkExceeded,
    /// A complete Extrude profile boundary uses references to one earlier feature.
    FeatureFaceRecipePriorFeatureAssumed,
    FeatureFaceRecipeDesignReferenceStaleAssumed,
    /// An `OffsetFaces` member selects the changed faces of its simple recipe,
    /// where no single one of them carries every name of the recipe.
    FeatureOffsetFacesCandidatesAssumed,
    /// A `SurfaceDeleteFace` member selects the face that the first prefix
    /// operand of its recipe names, because no complete boundary binds.
    FeatureSurfaceDeleteFaceFirstOperandAssumed,
    /// No complete transition interval shows that a `SurfaceDeleteFace`
    /// deletes the faces that its member selects.
    FeatureSurfaceDeleteFaceUnconfirmed,
    /// A `DeleteFace` member selects the candidate faces that the operation
    /// deletes, and drops the candidates that it keeps.
    FeatureDeleteFaceKeptCandidateDropped,
    /// No complete transition interval shows that a `DeleteFace` deletes the
    /// faces that its member selects.
    FeatureDeleteFaceUnconfirmed,
    /// The members of a `DeleteFace` group that have no face from their recipes
    /// select the remaining deleted faces, because the operation deletes as
    /// many faces as the group has members.
    FeatureDeleteFaceTransitionFacesAssumed,
    /// A complete Extrude profile boundary binds untagged prefix operands to the faces of the feature they name.
    FeatureFaceRecipeFeatureSideAssumed,
    /// An Extrude termination selects the sole changed predecessor of its first reference.
    FeatureExtrudeTerminationChangedSupportAssumed,
    /// An Extrude start or termination face recipe binds several faces, and
    /// the one face whose operands carry every persistent name is selected.
    FeatureExtrudeFaceRecipeEveryNameAssumed,
    /// An Extrude start or termination face recipe binds the complete boundary
    /// of one face and names another face as its own, and the bound face is
    /// selected.
    FeatureExtrudeFaceRecipeBoundFaceAssumed,
    /// A face recipe binds no complete boundary, or that of a face that its
    /// names or its operation contradict, and the face that carries the
    /// persistent names of its first prefix operand is selected.
    FeatureFaceRecipeOwnNameAssumed,
    /// The recipe of an Extrude termination names several faces equally, and the
    /// target is the face of the candidate rules.
    FeatureExtrudeTargetCandidateAssumed,
    /// An Extrude start or termination pick names no unique face of its input state.
    FeatureExtrudeLimitFaceUnresolved,
    /// A Shell removed-face pick names no unique face of its input state.
    FeatureShellRemovedFaceUnresolved,
    /// A datum element input names no unique entity of its entering state.
    FeatureDatumElementUnresolved,
    /// A datum reference selects the sole entity of its decoded topology recipe, or
    /// the vertices of one of several body histories that agree with the datum.
    FeatureDatumRecipeAssumed,
    /// A simple datum face recipe selects its sole referenced candidate.
    FeatureDatumReferencedFaceAssumed,
    /// An ASM history span stays opaque because record framing failed.
    HistoryRecordFramingFailed,
    /// Design body-map pairs do not resolve to a body in the named BREP blob.
    DesignBodyBindingUnresolved,
    /// Design body-map pairs name a body outside the current model.
    HistoryOnlyBodyOmitted,
    /// A history-only body that every read consumed-body run omits is assumed
    /// to end at the item that names it.
    ConsumedBodyEndAssumed,
    /// Snapshot body maps select the model bodies of a Design stream whose
    /// modern body maps are all empty beside a flagged `Base Feature` frame.
    FlaggedBaseFeatureBodySelected,
    ReferenceImageFlagAssumed,
    /// A Decal placement record has another layout, or another type version, than the
    /// one that the specification states.
    DecalPlacementLayoutAssumed,
    /// A Decal placement record stores a normal outside the direction of `U x V` and its opposite.
    DecalPlacementNormalAssumed,
    /// A Decal placement is read with the stored normal as the outward face normal of the image frame, or with a set flag byte after `V` as a reversed image axis.
    DecalPlacementOrientationAssumed,
    DecalImageUnresolved,
    DecalDefinitionUnresolved,
    /// Translucent bodies without a display colour keep their opacity natively.
    BodyOpacityNative,
    /// Body display members of a record version without a settled meaning, or the opacity of painted faces or transparent colours, are assumed.
    BodyDisplayAssumed,
    /// A body-override appearance replaced a different appearance that the body's material assignment names; the override is assumed to take precedence.
    BodyOverridePrecedenceAssumed,
    /// Appearances set on components or occurrences without a neutral binding.
    OccurrenceAppearanceNative,
    /// Occurrence appearances reach body instances under an assumed reading.
    OccurrenceAppearanceAssumed,
    /// The property block of an Extrude scope holds a display colour that the output does not state.
    ExtrudeScopeColorOmitted,
    /// A visual token or preset that several decoded appearances have selects one of them by its letter case, or because all of them show the same.
    VisualTokenAssumed,
    /// A later body-override appearance naming a different appearance than the body's first override is not bound; the first override is assumed to bind.
    BodyOverrideSuperseded,
    /// Source parametric edge references marked lost have no independent proof.
    EdgeReferenceLostUnrepaired,
    /// An edge-treatment group whose every member is a lost edge reference
    /// selects no edge.
    FeatureEdgeGroupMembersLost,
    /// Feature scopes have no complete neutral feature definition.
    FeatureDefinitionIncomplete,
    /// The first construction-marker byte of a word-prefixed compact Thread or
    /// an external extended compact Thread is read as the full-length flag.
    ThreadFullLengthAssumed,
    /// The second construction-marker byte of a Thread without the extended
    /// prefix is read as the end of the face that its length starts from.
    ThreadEndAssumed,
    /// A Thread scope without the extended prefix stores modeled flag `0`, which is read as a cosmetic thread.
    ThreadModeledFlagAssumed,
    /// An extended Thread prefix stores no face entries for a thread whose
    /// modeled flag is `1`; the thread is read as modeled.
    ThreadModeledEntriesAbsent,
    /// A Thread scope does not state its side or its hand; the missing value stays unread.
    ThreadDetailNative,
    /// The stored radius of the face an external Thread names exceeds half its
    /// major diameter; it is read as the radius before the operation resizes the
    /// face to the major diameter.
    ThreadFaceRadiusAboveMajorAssumed,
    /// A Hole-owned Thread retains its specification in native records.
    ThreadHoleNative,
    /// A Thread scope has no admitted construction and stays an unresolved
    /// Thread; the note names the refused stage.
    ThreadConstructionUnresolved,
    FeatureHistoryBodyBounded,
    FeatureHistoryBodyUndecoded,
    /// Later body changes retain a native operation after the linked feature history.
    FeatureBodyHistoryIncomplete,
    FeatureBodyHistoryOwnerUnresolved,
    /// No single decoded history holds a body, so changes after its last feature are not checked.
    FeatureBodyHistoryUnread,
    FeatureOwnedBodyPairingAssumed,
    /// A mesh import states the current mesh of a body although a scope with no
    /// settled effect names its geometry state.
    FeatureMeshImportStateAssumed,
    FeatureDerivedInstanceComponentInsertAssumed,
    FeatureComponentInsertMembershipAssumed,
    /// A Component Insert frame outside the generation map read as one frame
    /// of the map: a listed plain frame as the frame with the same prologue,
    /// or a typed frame with the marked head or the identity placement as the
    /// typed frame.
    FeatureComponentInsertFrameFormAssumed,
    FeatureDerivedInstanceSourcesUnresolved,
    FeatureDerivedInstanceCarrierPlacementAssumed,
    FeatureDerivedInstanceUnplacedSuppressed,
    FeatureDerivedInstanceScopePlacementAssumed,
    FeatureDerivedInstanceContextTransformAssumed,
    FeatureDerivedInstancePlacementUnrepresentable,
    FeatureDerivedInstanceDefinitionUnresolved,
    /// A paste keeps its bodies; its source pairs or a source node do not resolve.
    FeaturePasteSourcesUnresolved,
    /// Several timeline objects name one owned scope; the lowest readable record owns it.
    FeatureTimelineOwnerCompeting,
    FeatureTimelineNullSlotAssumed,
    /// A timeline owner has no same-index paired header; its copy form stays unread.
    FeatureTimelineOwnerUnpaired,
    /// A compact feature seed uses its group selection after scope resolution fails.
    FeaturePatternFeatureSeedSubstituted,
    /// A Revolve plane target is read from the `WorkPlane` scope at the record after its selection identity.
    FeatureRevolvePlaneWorkPlaneAssumed,
    /// The profile of a partial Revolve shows no side of the axis, so the
    /// direction of the axis is assumed.
    FeatureRevolveAxisSenseAssumed,
    FeatureMirrorPlaneWorkPlaneAssumed,
    /// A Mirror's origin plane, not found as an origin of the Mirror's own component,
    /// is read in the frame of that component, because the plane group gives no
    /// placement of the component that holds it.
    FeatureMirrorOriginPlaneFrameAssumed,
    /// The plane group of a Mirror names the component that holds its `WorkPlane`
    /// and gives no readable placement of it, so the plane is read in the frame of
    /// the Mirror's own component.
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
    /// A rectangular-pattern payload's seed kind or body references disagree
    /// with its seed group, whose seeds are kept.
    FeaturePatternPayloadSeedUnconfirmed,
    /// The distances of a rectangular pattern without a readable distribution
    /// block or generated instances are read as spacings.
    FeatureRectangularPatternDistanceFormAssumed,
    /// A rectangular pattern of features with the Optimized Compute option is
    /// read as the Adjust method.
    FeaturePatternOptimizedComputeAssumed,
    /// The only direction record of a rectangular pattern is read as the record
    /// of direction two, although no pattern payload assigns it.
    FeatureRectangularPatternDirectionTwoRecordAssumed,
    /// The auxiliary selection links of a 215- or 216-byte direction remain native.
    FeatureRectangularPatternDirectionLinksNative,
    /// Auxiliary circular-pattern axis links remain native.
    FeatureCircularPatternAxisLinksNative,
    /// A malformed rectangular-pattern construction remains native.
    FeatureRectangularPatternConstructionNative,
    /// An operand of a body, pattern or datum operation cannot be stated in the
    /// design layer.
    FeatureDesignOperandOmitted,
    /// An operation of the design layer states an operand in the terms of the
    /// source alone.
    FeatureDesignOperandNative,
    /// The reference table names a version of the source document of a derive,
    /// and no stored field ties the stored results to this version.
    FeatureDeriveSourceVersionAssumed,
    /// A Pattern or Remove Body selection whose group members are whole-body
    /// reference tails names body browser nodes that bind no body, so those
    /// picks stay native.
    FeatureBodyTailUnbound,
    /// A pick resolves to entities of a state that the document does not
    /// store at the anchor of its selection, so the pick keeps its native
    /// reference and states no resolved entity.
    FeaturePickStateUnstored,
    /// A body browser node of a whole-body reference tail is assumed to name
    /// the one body that the transition into the state of its creating scope
    /// inserts.
    FeatureBodyTailSlotAssumed,
    /// Slots of an operand that the input state omits are assumed to belong to
    /// a consumed body that it omits too, and the pick leaves them out.
    FeatureConsumedBodySlotAssumed,
    /// A stored Design identity selects a body in the input states when the
    /// historical slot is unavailable or its face clauses name another body.
    FeatureBodyDesignLinkAssumed,
    /// A native operation value cannot be stated in the design layer.
    FeatureNativeValueOmitted,
    /// The Extrude prologue fails admission of its controls or extent.
    FeatureExtrudePrologueUnparsed,
    /// The thin-wall block behind the opaque distance word of an Extrude does
    /// not read.
    FeatureExtrudeWallBlockUnparsed,
    /// A single linear rectangular-pattern direction record disagrees with
    /// the generated-instance run; the run direction is kept.
    FeatureRectangularPatternDirectionRecordDisagrees,
    /// A feature scope has no complete unique ASM output transition interval.
    FeatureOutputStateChainUnbound,
    /// An affected body slot has no unique active body in the selected BREP.
    FeatureOutputBodyUnbound,
    FeatureSweepResultModeInferred,
    /// The section of a Sweep with a guide rail is assumed to keep the stated
    /// orientation, without a turn toward the rail.
    FeatureSweepRailTurnAssumed,
    FeaturePipePathParameterizationAssumed,
    SurfacePatchInteriorConstraintAssumed,
    SurfacePatchUnnamedGroupsAssumedInactive,
    SurfacePatchUnorderedReferenceRunsAssumed,
    FeatureBoxOffsetFrameAssumed,
    FeatureBoxSupportFrameAssumed,
    FeatureBoxSupportFlagsAssumed,
    /// Sheet-metal base flanges projected with their stored thickness copy because
    /// no resolved rule states a thickness that gives a finite length.
    SheetThicknessUnruled,
    SheetMetalRuleControlsNative,
    /// The bend radius and K factor of a version-0 sheet-metal rule, or the thickness of a rule of a version above 1, are read from the version-1 places.
    SheetMetalRuleValuesAssumed,
    /// The gap of an inline rule tail, the bend-relief shape, the two-bend relief placement and shape, and the three-bend relief radius of a sheet-metal rule are read from assumed places.
    SheetMetalRuleReliefAssumed,
    /// A version-3 sheet-metal settings record closes only with its mask before its optional references.
    SheetMetalSettingsMaskOrderAssumed,
    /// The optional slots, their record types and the mask of a sheet-metal settings record do not agree with the known slot roles.
    SheetMetalSettingsSlotRoleAssumed,
    /// The scalar of a flange or hem scope differs from the thickness of its sheet-metal rule.
    SheetMetalScopeScalarNotThickness,
    /// The operation frame of a Hem that is no version-7 record, or that does not close in the grammar of its version, is read in the layout of an `EdgeFlange`.
    HemEarlierFrameAssumed,
    /// The form word of a Hem is 0, or names no form of its parameters in an assumed frame, and the form is taken from its parameters and bends.
    HemFormAssumed,
    /// Base flanges with a read operation frame and no admitted side bytes project the Forward material side.
    BaseFlangeSideAssumed,
    /// Decoded feature scopes have no neutral construction-history feature.
    FeatureScopeUnprojected,
    FeaturePointDirectionInputsUnrepresented,
    HoleParametersIndependentAssumed,
    HoleExtentLeadingWordAssumed,
    /// A Through All Hole whose face operand after its role-0x5 body has the
    /// faces of its role-0x4 body as candidates is read with that operand as
    /// no extent face.
    HoleThroughAllBodyFaceAssumed,
    /// A participant body of a Hole is read as a whole body, and the type table
    /// registers no record for it.
    HoleParticipantBodyUnverified,
    /// A Hole with extent control 1 and a saved depth is read as Through All
    /// although its face operands are not only start faces.
    HoleThroughAllAssumed,
    /// The extent controls and the parameters of a Hole do not establish how
    /// the hole ends.
    HoleTerminationUnresolved,
    /// A Hole whose face selection has no resolved historical face is read
    /// as starting on the one plane face of its input state that holds its
    /// positions and faces against its drilling direction.
    HoleStartFaceAssumed,
    /// The place of a hole on an edge is read as a fraction of the length of
    /// the edge, from the end of the edge where the hole lies there.
    HoleEdgeFractionAssumed,
    /// A tapped Hole without a thread minor diameter keeps its stored diameter.
    HoleTappedDiameterStored,
    /// A Hole with an absent stored diameter uses its Thread minor diameter as the bore.
    HoleThreadMinorDiameterAssumed,
    /// A taper-tapped Hole keeps a cylindrical bore of its stored diameter instead of the tapered bore of its thread size.
    HoleTaperTappedBoreCylindrical,
    /// A Base Feature whose marked null reference stores flag `1` reads its result runs as the ordinary result set.
    FeatureBaseFeatureNullFlagAssumed,
    /// A Base Feature suffix result-body frame with more than one body reads its body, repeated, and result entries as three consecutive runs.
    FeatureBaseFeatureSuffixRunOrderAssumed,
    /// Body entity suffixes of a Base Feature that no body-map pair names take the other bodies that the state after it adds, where there are as many.
    FeatureBaseFeatureStateBodyAssumed,
    /// The third byte of a compact Fillet flag run, or the padding of a current Fillet flag run or set frame, is nonzero and is read as padding.
    FeatureFilletPaddingAssumed,
    /// The flag of a current Fillet flag run is zero. Its meaning is open.
    FeatureFilletRunFlagUnread,
    /// Stored variable Fillet midpoint pairs are read in increasing edge position.
    FeatureFilletMidpointOrderAssumed,
    /// The support face of each offset of a two-offset Fillet set without a reversal byte is read under an assumption.
    FeatureFilletOffsetSideAssumed,
    /// The curvature-continuity flag of a two-offset Fillet set does not state its section.
    FeatureFilletSetFlagAssumed,
    /// Equal-radius blend edges fill unresolved members in stable-slot order;
    /// the endpoint clauses of the member recipes allow several orders.
    FeatureFilletMemberEdgeOrderAssumed,
    /// A Fillet set uses an inferred input assignment or retains an unresolved input.
    FeatureFilletSetInputUnresolved,
    HoleStandardSizingAssumed,
    /// Align operand roles and motion have no neutral binding.
    AlignOperandsUnresolved,
    /// Align has no admitted specialized prefix.
    AlignEnvelopeUnparsed,
    /// The referenced Align constructor has no admitted layout.
    AlignConstructionUnparsed,
    /// A decoded native feature envelope has no interpreted specialized payload.
    FeatureScopePayloadUninterpreted,
    /// A Fillet set names other parameters than the order of the owners gives its edge group.
    FeatureFilletSetConflict,
    /// A Chamfer set list pairs groups and specifications against owner order.
    FeatureChamferSetConflict,
    /// A Chamfer set list is read with an assumption on its layout: class versions that select no known layout that fits it, or another assumed part of DR-460 or DR-1125.
    FeatureChamferSetLayoutAssumed,
    /// Emboss controls, native pairs, and selected contours have no neutral mapping.
    EmbossControlsNative,
    FeatureShellAuxiliaryReferencesNative,
    /// An Emboss prefix matches no admitted native construction form.
    EmbossPrefixUnparsed,
    EmbossDepthSignAssumed,
    EmbossScalarOwnerAssumed,
    /// A source member of a mesh operation reads as its whole mesh body.
    MeshSourceWholeBodyAssumed,
    /// The kept side of a mesh trim follows the normal of a cutting plane that
    /// is no work plane.
    MeshCutSideAssumed,
    /// The operation and the kept tools of a version-1 mesh combine read as
    /// those of version 2.
    MeshCombineVersionAssumed,
    /// A duplicate scope envelope that differs from the kept envelope in
    /// payload or history state was superseded by the primary-indexed
    /// envelope, or by the later envelope when the two differ only in their
    /// tail flags.
    FeatureScopeEnvelopeSuperseded,
    /// Decoded Design parameters have no neutral parameter.
    ParameterUnprojected,
    /// Decoded parameters set an uninterpreted flag in the expression trailer.
    ParameterTrailerFlagUninterpreted,
    /// Decoded parameters set the uninterpreted header flag at offset 21.
    ParameterHeaderFlagUninterpreted,
    /// Decoded parameters set the flag byte of a nine-byte or ten-byte
    /// expression trailer that the decoder reads as the driven flag.
    ParameterDrivenFlagAssumed,
    /// The payload of a parameter companion holds a parameter with the null
    /// owner in the wide form, or a Position scope without ordered references.
    ParameterCompanionPayloadAssumed,
    /// Annotated dimension frames after a parameter, or before a parameter
    /// owner without a scope, lie across a Position scope without ordered
    /// references from that record.
    DimensionFrameIntervalAssumed,
    /// Edge operands of terminal group members have a Position scope without
    /// ordered references between their records.
    FeatureEdgeOperandIntervalAssumed,
    /// Position scopes without ordered references take no place in the order of
    /// a stream without a timeline.
    FeaturePositionOrderAssumed,
    /// Decoded parameter owners store a set final flag byte in the compact trailer.
    ParameterOwnerTrailerFlagUninterpreted,
    /// Decoded compact null-owner parameters have no owner binding.
    ParameterOwnerUnstored,
    /// Design parameter owner bindings have no recognized feature scope.
    ParameterOwnerUnrecognized,
    /// Design parameters retain owner frames that match no admitted grammar.
    ParameterOwnerUnparsed,
    /// Design parameters retain unit tokens without a settled quantity kind.
    ParameterUnitUntyped,
    /// Material Distance properties retain unit tags without a length conversion.
    MaterialDistanceUnitUntyped,
    /// The entries of a face material GUID differ, or none is known to belong to the body of the face.
    FaceAppearanceAmbiguous,
    /// Face assignments select no single decoded appearance or face.
    FaceAppearanceUnresolved,
    /// Faces have an appearance entry that is not read.
    FaceAppearanceUnread,
    /// Bodies do not state an appearance whose visual token their records store.
    BodyAppearanceUnread,
    /// Body-presentation records of a type version without a settled meaning are read as the others.
    BodyPresentationVersionAssumed,
    /// Bodies take their appearance from the record of another body that names them.
    BodyAppearanceOwnerAssumed,
    /// Parameter expression symbols name same-stream parameters without an edge.
    ParameterExpressionUnbound,
    /// The design omits parameters of a document without a design scope of its own.
    ParameterReferencedDesignUnscoped,
    /// The design omits model parameters whose owner feature has no timeline item.
    ParameterOwnerOutsideTimeline,
    /// Sketch relations on an end of a closed or unbounded curve, the center
    /// of a curve that has none, or a point whose minted id another entity
    /// holds: they state the curve.
    DesignSketchLocusUnplaced,
    /// Points of sketch curves where two or more point entities lie that the
    /// source names alike: no point entity holds the role there, and a
    /// relation on the point names a point minted there.
    DesignSketchLocusAmbiguous,
    /// Sketch relations that name one point entity for both operands of a
    /// coincidence: the point states the coincidence, and the design holds
    /// no relation record for it.
    DesignSketchRelationSinglePoint,
    /// Sketch relations with no typed relation of their operands and value:
    /// they state their native kind.
    DesignSketchRelationNative,
    /// Sketch entities with no planar curve state their native kind.
    DesignSketchEntityNative,
    /// Derived sketch entities whose source is the native selection record
    /// that follows their derivation record.
    DesignSketchDerivationSourceNative,
    /// A sketch derivation whose selection record does not name one model
    /// entity states the entity that projects to its solved results.
    DesignSketchDerivationSourceAssumed,
    /// Derived sketch entities whose source is the match of a recipe in a
    /// history that the selection record does not settle.
    DesignSketchDerivationHistoryAssumed,
    /// Derived sketch entities whose derivation kind has no typed mode.
    DesignSketchDerivationModeNative,
    /// Sketch derivation records that do not decode, or whose results name
    /// no decoded sketch record: their results stay free entities.
    SketchDerivationUndecoded,
    /// Spatial sketch curves and surfaces without a decoded construction flag
    /// are read as non-construction geometry.
    SketchSpatialConstructionAssumed,
    /// Body ownership outside a sketch group scope stays in the model.
    DesignScopeBodyUnspanned,
    /// Sketch dimensions that bind no design parameter of their scope state
    /// the stored value of their parameter record, or no value.
    DesignSketchDimensionUnbound,
    /// The design omits model parameters whose owner is unresolved.
    ParameterOwnerUnresolvedOmitted,
    /// Model parameters of a joint origin with no timeline position are assumed to
    /// be parameters of the one joint whose decoded operands name the joint
    /// origin.
    ParameterJointOriginOwnerAssumed,
    /// The design omits parameters with a blank name.
    ParameterNameBlank,
    /// Configuration rows of a document without a design scope of its own; the design states none of them.
    ConfigurationReferencedDesignUnscoped,
    /// Configuration cells that set a parameter or feature the design does not state.
    ConfigurationOverrideUnstated,
    /// Configuration parameter cells whose cached value the design does not state.
    ConfigurationOverrideValueUnprojected,
    /// Configuration rows of a scope whose active row does not resolve; the design states none of them.
    ConfigurationScopeWithoutActiveRow,
    /// Configuration properties the design does not state.
    ConfigurationPropertyUnprojected,
    /// Configuration rows with an empty part-number cell, whose part number is read as the row name.
    ConfigurationPartNumberNameAssumed,
    /// The rollback marker of a timeline is not read, or a built item follows a rolled-back item; the marker is stated at its most likely position.
    HistoryRollbackUnread,
    /// An unread timeline item precedes the first rolled-back item; the rollback marker can stand before it.
    HistoryRollbackBoundUnread,
    /// A timeline group record does not match the group grammar, or its members form no folder of their timeline; its items stand in no folder.
    HistoryTimelineGroupUnread,
    /// A timeline group that no timeline item names is stated as a folder nested in the folder of the group that contains its members.
    HistoryTimelineGroupNestingAssumed,
    /// The resource budget refuses the rows or the references of a new-component group; the group and its creation step are not read.
    HistoryNewComponentUnread,
    /// A new-component creation step stores or omits the scope-member byte where the type table does not state that form, or sets a byte that is read as its no-result or rolled-back flag; the occurrence its carrier reference names is the component's occurrence.
    HistoryNewComponentStepFlagAssumed,
    /// A new-component group stores rows, or a reference of the group or its creation step stores an inline type GUID; their layout and meaning are assumed.
    HistoryNewComponentFormAssumed,
    /// The stored state after a timeline item has no evaluation.
    HistoryStateUnread,
    /// The stored states after the items of a timeline have no evaluations.
    HistoryStatesUnread,
    /// The evaluations of a timeline's states omit a body of the history
    /// head that the current geometry omits and that no timeline item
    /// consumes.
    HistoryStateBodyOmitted,
    /// A body of a history head with a null body key is read as a working
    /// body of the modeling kernel, which is no body of the design; the
    /// evaluations of the timeline's states leave it out.
    HistoryKernelWorkingBodyOmitted,
    /// The evaluations of a timeline's states keep a body that consuming
    /// scopes select, because no timeline item is known to own these scopes.
    HistoryStateBodyConsumerUnresolved,
    /// A historical face slot of an extent or start pick is read as the
    /// unique model face with that slot in the bound BREP source.
    HistoricalFaceSlotIdentityAssumed,
    /// A history stores states after the state of its last timeline item;
    /// the current state holds their change.
    HistoryStateTailAssumed,
    /// An evaluation gives a body the owner of the current bodies of its
    /// history, which the file does not state for it.
    HistoryStateOwnerAssumed,
    /// The evaluations of a timeline's states hold a current body that lies
    /// in no model blob with a history as the current geometry does.
    HistoryStateBodyInherited,
    /// The evaluations of the root timeline's states of a `.f3z` archive hold
    /// a current body of another member as the current geometry does.
    HistoryStateMemberBodyInherited,
    /// An evaluation keeps the current state's name of an entity whose
    /// record it changes.
    HistoryStateNameInherited,
    /// An evaluation before an unread timeline item that moves, creates, or
    /// re-owns occurrences takes the current poses and occurrence membership.
    HistoryStatePosesAssumed,
    /// The state after a timeline item that creates, moves, or re-owns
    /// occurrences and stores no history state is taken to be the state of
    /// each history at the item, which no assembly item changes.
    HistoryStateHeld,
    /// The state after a timeline item is taken from the chain of the
    /// history that the walk places it in, which its scope tail does not
    /// state, or holds a body of a history before the first item of that
    /// history, which no timeline item is known to make. Where the nearest
    /// earlier item is unread, that item can make the body, and
    /// [`Self::HistoryStateUnread`] names the history for the earlier states.
    HistoryStateInferred,
    /// A sketch whose owner no timeline item lists takes the first place of
    /// the history order because the scope tail stores no state of a listed
    /// item that places it.
    HistorySketchOwnerAssumed,
    /// An archive member's feature does not name the component that owns it, because the member's scope does not span the owner's definition.
    HistoryMemberComponentUnstated,
    /// A coordinate frame retains its source construction references and expressions.
    CoordinateSystemConstructionNative,
    /// A `CoordinateSystem` carrier with three or four inputs, read by the
    /// layout of the forms with one and two inputs.
    CoordinateSystemInputCountAssumed,
    /// A coordinate-system scope has an unresolved solved frame.
    CoordinateSystemFrameUnresolved,
    /// A `Fillet` edge is inferred from blend geometry; no two supports share it.
    HistoricalFilletEdgeInferred,
    /// An edge-treatment edge is read from the faces its recipe names alone.
    HistoricalEdgeSelectionInferred,
    /// A sweep path uses the unique wire edge named by its persistent references.
    HistoricalSweepWireReferenceAssumed,
    /// The recipe of a Loft or Sweep edge names several edges and proves none
    /// of them, or only a negative Design reference marks the edge.
    HistoricalEdgeFirstNameAssumed,
    /// The edge that the two values of a one-side edge recipe select as
    /// zero-based prefix-reference ordinals does not match the face fan that
    /// its clause stores.
    HistoricalEdgeOneSideBaseAssumed,
    /// A two-face treatment group takes the edges its transition deletes; the
    /// treated set is assumed to equal the deleted set.
    HistoricalEdgeSelectionDeletedSetAssumed,
    /// A treatment group takes the transition edges that the other groups of
    /// its scope do not take.
    HistoricalEdgeSelectionLeftoverAssumed,
    /// A treatment group whose members' first sides name three faces takes
    /// the one distinct assignment of edges that two of each member's faces
    /// share.
    HistoricalEdgeSelectionFirstSidePairAssumed,
    HistoricalEdgeSelectionSideNeighborAssumed,
    /// The two-clause tail of a `SurfaceExtend` recipe selects an edge that the
    /// standard rules do not select, in the entering state or in one of the
    /// terminal states.
    HistoricalEdgeSelectionTwoClauseTailAssumed,
    /// An `EdgeFlange` member whose recipe names select no edge takes the one
    /// boundary edge that the flange updates.
    HistoricalEdgeSelectionUpdatedEdgeAssumed,
    /// A Chamfer face member keeps a loop edge of its face whose continuity
    /// with the adjacent face is undetermined, with the assumption that the
    /// edge is sharp.
    HistoricalEdgeContinuityAssumedSharp,
    /// An edge-treatment face member whose first recipe reference names
    /// several preceding faces selects the loop edges of the one named face
    /// that the transition changes.
    HistoricalEdgeFaceMemberChangedFaceAssumed,
    /// A fillet with no bound history takes the one history, among several
    /// that hold its state pair, in which every edge group resolves.
    HistoricalEdgeHistoryInferred,
    /// A derived base scope takes a history among several that neither its
    /// persistent identities select nor the body map names for all its saved
    /// result bodies, or a sole history where the body map names another blob.
    DerivedBaseHistoryAssumed,
    /// A scope takes the unique history whose blob agrees with its edge recipe faces.
    HistoricalEdgeRecipeHistoryInferred,
    /// A body-recipe operand takes an assumed history: the unique one whose BREP
    /// holds every candidate face of the operand, where several histories hold
    /// its state pair; or that of the operands with the same recipe, where no
    /// one history has the state pair of the scope and the operand. A `Combine`
    /// tool is assumed to be a body of the history of its target, where the
    /// component of one of the two is unknown.
    HistoricalBodyRecipeHistoryInferred,
    /// A `Fillet` edge is the best-ranked deleted one of several geometric candidates.
    HistoricalFilletEdgeAmbiguous,
    /// A `Fillet` edge is the one of several shared support edges along the
    /// blend axis whose span covers the blend's axial extent.
    HistoricalFilletEdgeCovering,
    /// One shared edge intersects the blend extent without covering it.
    HistoricalFilletEdgeOverlapAssumed,
    /// Sketch relations retain native operands; no unique neutral relation.
    SketchRelationNativeRetained,
    /// An equal relation on elliptical entities has no neutral form: a sketch
    /// relation keeps it as native operands, and a dimension locus group that
    /// takes the relation of its loci withholds it.
    SketchEqualEllipsesNative,
    /// Sketch dimensions retain native operands; no unique neutral dimension.
    SketchDimensionNativeRetained,
    /// Decoded Sketch placements have no neutral sketch.
    SketchPlacementUnprojected,
    /// Decoded sketch points have no neutral sketch entity.
    SketchPointUnprojected,
    /// One indexed sketch curve retains an unread geometry member.
    SketchCurveUndecoded,
    /// One sketch container has an unread visibility member.
    SketchContainerUndecoded,
    /// Configuration projection failed while its documents remain native.
    ConfigurationProjectionNative,
    /// Multiple sketches claim one geometry record.
    SketchOwnerConflict,
    /// One sketch relation has an unresolved owning Design entity.
    SketchRelationOwnerUnresolved,
    /// Sketch relations store `1` in their final byte; their members, mask
    /// and return order are read as for `0`.
    SketchRelationFinalByteAssumed,
    /// Decoded sketch curves have no neutral sketch entity.
    SketchCurveUnprojected,
    /// Decoded sketch surfaces have no neutral spatial sketch entity.
    SketchSurfaceUnprojected,
    /// Decoded sketch text records have no neutral sketch entity.
    SketchTextUnprojected,
    /// Sketch text retains style or orientation state absent from neutral text.
    SketchTextStyleUnprojected,
    /// Decoded sketch relations have no neutral constraint.
    SketchRelationUnprojected,
    /// Sketch patterns retain unrepresented symmetry, suppression or flag state.
    SketchPatternStateUnprojected,
    /// Sketch Geometry members set the byte-34 flag, which has no neutral sketch field.
    SketchGeometryFlagUnprojected,
    /// Sketch curves store the fixed byte but are neither circular curves nor
    /// lines that store a unit auxiliary normal, or project to no planar
    /// sketch entity, so the reader emits no Fixed relation for them.
    SketchFixedLineUnprojected,
    /// A spatial sketch's closed-profile search stopped at a local cap.
    SketchProfileSearchCapped,
    /// Sketch points with the record form and flags of a fixed point project
    /// to no planar sketch entity, so the reader emits no Fixed relation for
    /// them.
    SketchFixedPointUnprojected,
    /// Sketch points set flag lane 3 and clear lane 5 without the form of a
    /// fixed point, so the reader emits no Fixed relation for them.
    SketchFixedLaneUnassigned,
    /// Non-construction sketch curves form no closed profile loop.
    SketchCurveUnprofiled,
    /// A sketch curve outside every closed profile loop bounds a region an Extrude selects.
    SketchCurveUnprofiledSelected,
    /// A sketch curve outside whole-entity loops bounds a closed planar region.
    SketchCurveRegionBoundary,
    /// Design dimension parameters have no parameter-backed sketch constraint.
    DimensionUnprojected,
    /// Multiple Sketch-profile operands retain an unresolved group composition.
    FeatureExtrudeProfileGroupNative,
    /// An extrude selects only sketch text and its cut was not projected.
    FeatureExtrudeSketchTextSkipped,
    /// Multiple same-sketch region operands are composed as the union of their regions.
    FeatureExtrudeProfileGroupUnionAssumed,
    /// An Extrude profile names a Sketch entity that the Design stream does not register.
    FeatureExtrudeProfileSketchAbsent,
    FeatureExtrudeSurfaceProfileAssumed,
    /// A symmetric Extrude lacks both a native measurement word and a stored-state cap-plane proof.
    FeatureExtrudeSymmetricMeasureUnstated,
    FeatureExtrudeAuxiliarySelectionNative,
    FeatureExtrudeFaceControlAssumed,
    /// The place that an unsettled target word selects is assumed (DR-329).
    FeatureExtrudeTargetWordAssumed,
    FeatureExtrudeTargetOptionAssumed,
    /// The through-all control reading assumes independent side taper laws (DR-1197).
    FeatureExtrudeThroughAllControlsAssumed,
    /// A control field of a side whose value the specification does not settle is
    /// assumed to keep the extent (DR-4208, DR-4683).
    FeatureExtrudeSideControlAssumed,
    /// The prefix byte `1` before the operation of an Extrude is assumed to
    /// keep the fields behind it (DR-4586).
    FeatureExtrudePrefixByteAssumed,
    /// Bytes that spell a shape target and a through-all side are read as the
    /// through-all side (DR-4208A).
    FeatureExtrudeShapeTargetOrdinalAssumed,
    FeatureExtrudeOpaqueDistanceWordAssumed,
    FeatureExtrudeStartFaceAbsentAssumed,
    /// An Extrude states the offset of a start face that is not a plane across
    /// the travel as a distance along the travel, or the offset of a start plane
    /// that is not known to be parallel to the profile plane along the normal of
    /// the plane, or states no travel direction for the offset of a start face, or
    /// starts at a face that does not have the frame of its profile sketch.
    FeatureExtrudeStartOffsetDirectionAssumed,
    /// An Extrude whose stored profile normal is opposite to its Sketch runs to
    /// the side of its stored caps, against its signed distance (DR-4697).
    FeatureExtrudeDirectionByCapsAssumed,
    /// An Extrude whose stored profile normal is opposite to its Sketch is read
    /// along the Sketch: its caps decide no side, or the Sketch is not known to
    /// belong to its component (DR-4697).
    FeatureExtrudeOpposedNormalAssumed,
    /// An Extrude of a spatial Sketch is assumed to start at the plane of its
    /// curves, which is not the Sketch plane (DR-4750).
    FeatureExtrudeSpatialProfileStartAssumed,
    /// An Extrude reads the offset of a target plane that is not known to face along
    /// the profile normal along the normal of the plane, or states the offset of a
    /// target face where the direction that its sign is relative to is open.
    FeatureExtrudeTargetOffsetAssumed,
    /// The places of the start and the targets of an Extrude do not settle its direction (DR-461).
    FeatureExtrudeTargetDirectionAssumed,
    /// The taper and the wall of each side of an Extrude whose two targets lie on
    /// one side of its start run to the target of that side (DR-4564).
    FeatureExtrudeSameSideShapeAssumed,
    FeatureExtrudeZeroSideTaperIgnored,
    /// The taper of an Intersect, of a Cut with a wall thickness, or of a Cut
    /// whose profile is not known to have no hole, is read as the taper of an
    /// Extrude that adds material.
    FeatureExtrudeToolTaperAssumed,
    /// An Extrude face profile's inferred face set lists unresolved members in face-slot order.
    FeatureExtrudeProfileFaceOrderAssumed,
    /// An Extrude face profile's end-cap search stopped at a local cap.
    FeatureExtrudeProfileFaceSearchCapped,
    /// An Extrude face profile takes the preceding faces that its transition's end caps cover.
    FeatureExtrudeProfileCapFacesInferred,
    /// An Extrude face profile takes, of faces that lie at one place, the one
    /// whose outward normal is the profile normal, in a form that leaves the
    /// side open.
    FeatureExtrudeProfileFaceSideAssumed,
    /// An Extrude face profile takes the faces that its transition deletes on the plane of its resolved faces.
    FeatureExtrudeProfileDeletedFacesInferred,
    /// An Extrude face profile stays native because its end caps or deleted faces contradict a face set.
    FeatureExtrudeProfileFaceSetDisputed,
    /// An Extrude face profile stays native because the face its selection names is on a curved carrier.
    FeatureExtrudeProfileFaceCurved,
    FeatureSketchProfileFlagsAssumed,
    /// A scope tail sets the third state byte; the scope is read as an active feature with no evaluated result.
    FeatureUnevaluatedStateAssumed,
    /// A scope tail before the timeline marker stores the no-result flag and no suppression state byte; the scope is read as an active feature with no current result.
    FeatureNoResultActiveAssumed,
    /// A scope tail stores a state byte above `1`; the byte is read as set.
    FeatureStateByteAboveOne,
    /// A reciprocal Hole stores conflicting suppression flags. Read it as suppressed.
    FeatureHoleSuppressionConflict,
    /// A Hole-owned Thread stores a suppression state that differs from the Thread flag of the Hole's reciprocal tail. Read the Thread by its own state.
    FeatureThreadSuppressionConflict,
    /// A reciprocal Hole stores a Thread suppression flag for a record that has no decoded Thread scope.
    FeatureThreadSuppressionUnbound,
    /// A Thread companion tail stores `01 00 00` and no marked reciprocal Hole tail corroborates the marked form. Read the first form.
    FeatureThreadFlagFormAssumed,
    /// A Thread companion tail stores `01 00 00` and the marked reciprocal Hole tails that name the Thread store Thread flag `0`. Read the marked form of an active Thread.
    FeatureThreadFlagMarkedFormAssumed,
    /// Extrude profile selections skipped the sketch arrangement search at a local cap.
    FeatureProfileArrangementCapped,
    FeatureProfileJoinEnvelopeCapped,
    FeatureProfileCrossingRunsCapped,
    /// Extrude profile selections skipped a certified profile test at a local cap.
    FeatureProfileDensificationCapped,
    /// Extrude profile selections skipped a self-crossing loop split at a local cap.
    FeatureProfileCrossingLoopCapped,
    /// Extrude profile selections took bounded faces of the curve arrangement as the region.
    FeatureProfileArrangementRegionAssumed,
    /// Extrude profile selections took the region set whose boundary equals an after-state cap.
    FeatureProfileAfterStateCapAssumed,
    /// Extrude profile selections split a self-crossing loop by curve-use counts alone.
    FeatureProfileCrossingLoopAssumed,
    FeatureProfileCoincidentDirectionAssumed,
    FeatureProfileCoincidentBoundaryAssumed,
    FeatureProfileUnnamedSplitIgnored,
    FeatureProfileCrossingRunsAssumed,
    FeatureProfilePartialEntryAssumed,
    FeatureProfileArcBridgeAssumed,
    /// Extrude profile selections matched a counted member to an edge of
    /// coincident curves by the direction of the curve it names.
    /// Extrude profile selections joined stored loops to faces through the assumed reading of their first entry operand.
    FeatureProfileLoopFlagsAssumed,
    /// Extrude profile selections took regions from the faces a cut changed, at one point per region.
    FeatureProfileCutRegionsAssumed,
    /// A stored transition certifies regions with stale curve identities.
    FeatureProfileRegionIdentitiesStale,
    /// A profile stays a native pick: its selection within a Sketch resolves to
    /// no region of the Sketch curves, or the members of its profile group
    /// outside a Sketch give no profile. The message names the reason.
    FeatureProfileRegionUnresolved,
    /// A profile is read as the whole Sketch, because no region is read from
    /// its stored selection.
    FeatureProfileWholeSketchAssumed,
    /// The status record of a typed profile member lists a
    /// `PROFILE_REFERENCE_LOST` record. The member contributes a region only
    /// when its complete group resolves.
    FeatureProfileMemberReferenceLost,
    /// A typed profile selection stores curve entries of kind `0`, or the region
    /// selection of a sketch-profile operand stores members of kind `0`. They
    /// are read as entries or members of kind `2`.
    FeatureProfileEntryKindAssumed,
    /// Extrude profile picks that exceed the carried regions of their Sketch
    /// name its text on the reading that each pick is one glyph.
    FeatureProfileTextGlyphsAssumed,
    /// Extrude profile picks that exceed the carried regions of their Sketch
    /// lie in its text, and the profile names none of their glyphs.
    FeatureProfileTextGlyphsNative,
    /// Extrude profile selections assumed that a curve outside the
    /// arrangement makes no island in a selected face.
    FeatureProfileIslandAbsenceAssumed,
    /// Extrude profile selections read counted member pieces over the
    /// partition by the curves of each member list.
    FeatureProfilePiecePartitionAssumed,
    /// Profile selections use a face bounded by every named curve and later curves.
    FeatureProfileLaterCurveBoundaryAssumed,
    /// A Revolve profile took the one of several equal candidate faces that
    /// lies on one side of the Revolve axis.
    FeatureProfileRevolveAxisSideAssumed,
    /// Extrude profile selections read a piece of a circle with a coincident
    /// twin over a partition with an assumed node at angle pi.
    FeatureProfileCoincidentCirclePieceAssumed,
    /// Extrude profile selections took the polyline side of a projected point
    /// within the tolerance of a NURBS tube of a face boundary.
    FeatureProfilePolylineSideAssumed,
    /// Extrude profile selections compared part of a cap outline by samples alone.
    FeatureProfileCapOutlineAssumed,
    /// Extrude profile selections read a cap edge carrier from its samples alone.
    FeatureProfileCapCarrierAssumed,
    /// Extrude profile selections take the loop with the fewest curves for a
    /// picked curve that several profile loops use.
    FeatureProfileShortestLoopAssumed,
    /// Extrude profile selections assume that a supported hole boundary of an inserted region
    /// identifies the selected profile.
    FeatureProfileHoleBoundaryInferred,
    /// Extrude profile selections assume that an inserted region's holes belong to the selected
    /// profile.
    FeatureProfileRegionHoleInferred,
    /// Extrude profile selections assume that a whole-loop region, whose
    /// stored rings do not state its loops with their pieces, also covers the
    /// sketch loops inside it that its hole list does not name.
    FeatureProfileRegionDivisionAssumed,
    /// Extrude profile selections took the regions that a stored transition
    /// shows, where the stored rings contradict none and do not all close, or
    /// where the reading of the stored rings reached a work cap.
    FeatureProfileTransitionRegionAssumed,
    /// Extrude profile selections took the stored outline of picked parts whose
    /// own stored rings do not all close.
    FeatureProfilePartsOutlineAssumed,
    /// Extrude profile selections took stored rings of which a line has further
    /// pieces past a corner of its ring.
    FeatureProfileLengthenedLineAssumed,
    /// Extrude profile selections took stored rings that close against the
    /// traversal flags of some of their lines.
    FeatureProfileLineDirectionAssumed,
    /// Extrude profile selections assume the smallest concentric sketch-circle ring set that
    /// covers a cap bounded by a preceding body cylinder.
    FeatureProfileBodyCircleRingsAssumed,
    /// An Extrude states the stored profile of a spatial Sketch that its
    /// transition does not certify.
    FeatureSpatialProfileTransitionAssumed,
    DeleteFaceFrameControlsAssumed,
    SurfaceDeleteFaceWidePrologueAssumed,
    /// Offset Surface support groups with different ordinals are read as one
    /// support-face selection.
    FeatureSurfaceOffsetGroupOrdinalsAssumed,
    FeatureFormSourceUnavailable,
    FeatureFormDefinitionUnavailable,
    FeatureFormMembershipUnresolved,
    /// A Form scope that no Form body record names and whose tracking
    /// selections declare zero members is read as owning no cage.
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
    /// A legacy Scale form is selected by the frame length of its English
    /// spelling; its payload length matches no form.
    FeatureScaleFrameLengthFormAssumed,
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
    /// Null work-axis input references state no construction input.
    FeatureWorkAxisInputNull,
    /// A work axis whose stored line was read only in part states no line.
    FeatureWorkAxisPartialLineNative,
    /// Reverse Normal body-group members lack the whole-body record type, or
    /// the group gives no member and the scope references give the bodies.
    FeatureReverseNormalBodyUnverified,
    /// Through-all Cut participant group members lack a type-table
    /// registration and are read as whole bodies.
    FeatureExtrudeParticipantBodyUnverified,
    /// A linked Reverse Normal scope takes no timeline position: no timeline
    /// item carries its link GUID.
    FeatureReverseNormalLinkUnplaced,
    /// A linked Reverse Normal scope takes no timeline position: several
    /// timeline items carry its link GUID.
    FeatureReverseNormalLinkShared,
    /// A Combine tool in an inserted design is read as that design's final
    /// body in the frame of the inserting occurrence.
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
    /// The design does not state the body of another design that a tool of a
    /// Combine names: the cross-document tool selectors name no distinct
    /// bodies of occurrences of archive members, or no design scope of a
    /// member holds the body.
    FeatureCombineToolExternalBodyUnbound,
    /// A Combine frame that matches the fixed fields of the operand-list
    /// prologue, and whose lists do not complete that prologue, is read in the
    /// standard prologue.
    FeatureCombinePrologueAssumed,
    /// An operand-list Combine prologue stores an operation-entry form other
    /// than one entry or a null-first two-entry pair; its tool list is read
    /// after the last stored entry.
    FeatureCombineOperationEntriesAssumed,
    FeatureCombineKeptToolsJoinAssumed,
    FeatureCombineKeptToolsCutAssumed,
    /// A Combine whose lists name its operands, whose other fields contradict
    /// the operand-list prologue or cannot be checked, and which no prologue
    /// reads stays native.
    FeatureCombineOperandListRefused,
    /// A Combine with a companion `RemoveBody` scope reads every tool as
    /// removed, though the companion body selections do not name exactly the
    /// tools that its consumed-body list omits.
    FeatureCombineToolConsumptionAssumed,
    FeatureSplitFaceGroupsUnresolved,
    FeatureSplitFaceCarrierTypeAssumed,
    /// The frame of a solved direction is not proven for its feature, or its
    /// locators are not read.
    FeatureDirectionFrameAssumed,
    FeatureSplitFaceIndexedOperandAssumed,
    /// Fixed Fillet scalar lanes have no complete group assignment.
    FeatureFixedFilletAssignmentNative,
    #[doc = "A Fillet selection has no decoded radius law or dimension."]
    #[doc = "Fillet source references do not establish complete dimensional bindings."]
    #[doc = "A structurally identified full-round Fillet has an unresolved center."]
    /// A parameter-owned Fillet scope's set list is not an admitted form; its operand groups have no radius assignment.
    FeatureFilletSetListNative,
    /// Extrude scope retains an unassigned extent payload.
    FeatureExtrudeExtentNative,
    /// An Extrude face extent has fewer termination groups than its side count.
    FeatureExtrudeTerminationMissing,
    /// A `Revolve` scope uses documented fields with an assumed frame length or reference order.
    FeatureRevolveLayoutAssumed,
    /// A Revolve scope frame matches no admitted Revolve form; its
    /// construction stays undecoded.
    FeatureRevolveFrameUnmatched,
    /// A marked `Move`, `Align`, or `Modify` transform record breaks a type, frame-length, or form-word rule of the rigid-transform record or has another readable frame, or a `MoveFace` transform record breaks a frame-length or form-word rule.
    FeatureMoveTransformAssumed,
    /// A form-2 rigid-transform record stores four references whose effect on its stored motion is unresolved.
    FeatureMoveTransformReferencesAssumed,
    FeatureMoveScopeReferencesAssumed,
    FeatureMoveFaceScopeReferencesAssumed,
    /// The transitions of a `MoveFace` feature select no face of its marked group.
    FeatureMoveFaceSelectionUnbound,
    FeatureMoveFaceTypeAssumed,
    FeatureMoveFaceTypeConflict,
    FeatureMoveFacePrologueAssumed,
    FeatureMoveFaceMatrixAssumed,
    FeatureMoveTransformModeAssumed,
    FeatureMoveTransformPrefixAssumed,
    FeatureMoveTransformIdentityAssumed,
    PositionEnvelopeUnparsed,
    /// A captured Position is read with an assumption on its frame: a version-4 or version-5 layout, a set flag byte, a joint list, a short suffix, or a fixed row place.
    PositionFrameAssumed,
    FeatureAlignMotionAssumed,
    FeatureAlignIdentityAssumed,
    /// A projected `Modify` assumes that its unlisted body groups select the bodies of its listed groups.
    FeatureModifyUnlistedGroupsAssumed,
    /// A projected `Modify` stores a reference table outside the body-group run of its family.
    FeatureModifyTableAssumed,
    /// A projected `Modify` commits a current history state.
    FeatureModifyStateAssumed,
    /// A three-flag `Loft` scope stores flag bytes whose Loft settings are unresolved.
    FeatureLoftSettingsAssumed,
    /// A `Loft` scope body has no unique reading of its section and rail lists, and the scope stays native.
    FeatureLoftListsUnresolved,
    /// A `Loft` projects the one role-`0x7` group of its rail list as a rail.
    FeatureLoftRailRoleAssumed,
    /// The merge flag of a four-flag `Loft` scope is read at the place that scope type version 9 gives it, in another version.
    FeatureLoftMergeFlagAssumed,
    /// The end conditions of a `Loft` scope are read at the place that scope type version 9 gives them, in another version.
    FeatureLoftEndConditionAssumed,
    /// A `Loft` section stays native because its selection is ambiguous across multiple loops or branches in its input state.
    FeatureLoftSectionAmbiguous,
    /// A `Loft` section stays native because its operand does not resolve in its input state, or because the document does not store that state.
    FeatureLoftSectionUnresolved,
    /// A `Loft` terminal point section stays native or has no resolved position in its input state.
    FeatureLoftPointUnresolved,
    /// A `SurfaceExtend` scope projects with an unresolved extension method.
    FeatureSurfaceExtendMethodUnresolved,
    FeatureSplitToolExtensionUnresolved,
    FeatureSplitBodyFaceToolGroupAssumed,
    /// A Split tool stays native when its face or WorkPlane selection is unresolved.
    FeatureSplitToolFaceUnresolved,
    /// The Sketch curves of a Split Body tool, or the spatial Sketch curves of a Split Face tool, cut along the Sketch normal.
    FeatureSplitSketchNormalAssumed,
    /// The one number of a selection names a design object and an edge or a face of the input state and is read as the design object.
    FeatureSelectionSketchOrBodyAssumed,
    /// A `SurfaceExtend` scope stores a nonpositive extension distance and stays native.
    FeatureSurfaceExtendDistanceNonpositive,
    FeatureSurfaceBoundaryFlagRecordAssumed,
    FeaturePathPatternFeatureSeedAssumed,
    FeaturePathPatternReorderedSettingsAssumed,
    /// The lists or the owner references of a path-pattern settings record do
    /// not agree with the place at which its controls are read.
    FeaturePathPatternSettingsFrameAssumed,
    /// The first placement distance of a path pattern with a start point is
    /// read as the step between its instances in a form that is open.
    FeaturePathPatternStartPlacementAssumed,
    /// A `SurfaceRuled` scope stores another property-block presence byte than
    /// `1`, and its controls are read where they fit.
    SurfaceRuledHeaderAssumed,
    /// The selection inputs of a `SurfaceRuled` scope do not repeat the first
    /// ruled edge, or hold an input that is read as adding nothing, or a
    /// boundary group is no edge group and is read as one.
    SurfaceRuledInputAssumed,
    ThickenFrameAssumed,
    ThickenThicknessUnresolved,
    /// A `Shell` reference table stores references outside its walls, its body and removed-face groups, and their members.
    FeatureShellTableMembersAssumed,
    FeatureShellRemovedFacesAssumed,
    FeatureShellGroupRolesAssumed,
    /// `SurfaceTrim` group members without a decoded operand record project by group role.
    FeatureTrimMemberTypeAssumed,
    /// The groups of a `BoundaryFill` scope that no read operand list names project as its tools,
    /// or the two lists of the removal form name records that the fill does not state.
    FeatureBoundaryFillToolsAssumed,
    /// An Extrude bounded-face operand drops fallback faces that one recipe operand contradicts.
    FeatureFaceOperandFallbackContradicted,
    FeatureFaceOperandFallbackReplacedByRecipeEdge,
    /// An Extrude to-face termination keeps its native group: its recipe face and
    /// the derived preceding-face set disagree and no stored cap decides, or the
    /// plane of its derived face is parallel to the travel.
    FeatureExtrudeTargetDisputed,
    /// A rectangular-pattern instance search stopped at a local cap.
    FeaturePatternInstanceSearchCapped,
    /// Design-referenced BREP blobs could not be decoded.
    BrepBlobUndecoded,
    /// A mesh geometry container decoded without a complete Design body join.
    MeshContainerUnjoined,
    /// A mesh geometry container was not decoded.
    MeshContainerUndecoded,
    /// A Design mesh body names a container that did not uniquely join.
    MeshContainerMissing,
    /// A mesh names a texture file for which the archive has no single readable image.
    MeshTextureUnresolved,
    /// A mesh body or collection of the current model does not join its records.
    MeshBodyUnjoined,
    /// A mesh Design record that the current mesh bodies do not use.
    MeshRecordUnjoined,
    /// The vertices of a mesh stored in a Design stream read in the design
    /// frame.
    MeshInlineFrameAssumed,
    /// A mesh stored in a Design stream stated as a mesh of the current model.
    MeshInlineCurrentAssumed,
    /// The meshes stored in the Design streams could not be decoded.
    MeshInlineUndecoded,
    /// Mesh attribute channels have no settled stored-element layout.
    MeshAttributeNotTransferred,
    MeshGuidBytesUninterpreted,
    /// A packed-direction split component flag has no settled meaning; its
    /// payload is read with the `{T: 3}` layout.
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
    /// A reference resolved to its archive member by lineage and version
    /// URNs because the document has no redirection table.
    XrefRedirectionFromLineage,
    /// More than one archive member states the lineage and version URNs of a
    /// reference, so the reference keeps its target path.
    XrefLineageAmbiguous,

    /// A typed occurrence placement failed its frame grammar.
    XrefPlacementUndecoded,
    XrefPlacementLeadingNullDiscriminatorAssumed,
    XrefPlacementLeadingTargetDiffersAssumed,
    /// A compact legacy placement with the ordinal prefix `1` is read like one with `0`.
    XrefPlacementOrdinalPrefixOneAssumed,
    /// A compact legacy carrier states only the insertion frame, and an instance keeps it as its pose.
    XrefPlacementPoseUnstated,
    /// An external reference has no admitted occurrence placement.
    XrefOccurrenceUnplaced,
    /// An external reference keeps the identity fallback without placement proof.
    XrefPlacementIdentityAssumed,
    /// Legacy placement identities remain in their complete native frames.
    XrefPlacementMetadataNative,
    /// A legacy placement role has no containing reference-table entry.
    XrefPlacementRoleUnbound,
    /// Root external occurrences take their component-path carrier pose; the
    /// placement matrix stays native.
    XrefPlacementCurrentPose,
    /// An owned external occurrence keeps its placement matrix; its
    /// component-path carrier pose stays native.
    XrefCurrentPoseNative,
    /// Two or more component-path carriers name one placement; its placement
    /// matrix stays in place.
    XrefCurrentPoseAmbiguous,
    /// Local occurrences at the document root take their component-path
    /// carrier pose; the carrier's stored placement stays native.
    LocalOccurrenceCurrentPose,
    /// Owned local occurrences keep their stored placement; their
    /// component-path carrier pose stays native.
    LocalOccurrenceCurrentPoseNative,
    /// Two or more component-path carriers name one local occurrence; its
    /// stored placement stays in place.
    LocalOccurrenceCurrentPoseAmbiguous,
    /// Nested local occurrences take the world pose of their component-path
    /// carrier; the stored local placement is replaced.
    LocalOccurrencePathPose,
    /// Component-path carriers that name no unique expanded local occurrence
    /// are not applied.
    LocalOccurrencePathPoseUnresolved,
    /// Two component-path carriers give one local occurrence different
    /// poses; the stored placement stays in place.
    LocalOccurrencePathPoseDisagrees,
    /// Component-path carriers store an occurrence chain that the component
    /// structure does not contain. The poses are older than the present
    /// container and stay native; the message says where that age is assumed.
    LocalOccurrencePathPoseSuperseded,
    /// Component-path carriers close with references or occurrence numbers that
    /// give no chain of local occurrences to their target. Their elements
    /// select the occurrence, and the chain is assumed not to be superseded.
    LocalOccurrencePathChainUnresolved,
    /// Component-path carriers that each name several expanded local
    /// occurrences take the one assignment to distinct occurrences under which
    /// every definition-local pose agrees. The assignment is an inference;
    /// the bytes do not store it.
    LocalOccurrencePathPoseInferred,
    /// An object-prelude carrier with a source marker takes its placement from
    /// its closing matrix without a component-path proof; the reference frame
    /// of that matrix is assumed.
    LocalOccurrenceMarkedPreludeAssumed,
    /// An object-prelude carrier without a source marker takes its placement
    /// from its closing matrix in a Design stream whose component-path
    /// carriers all name an expanded occurrence and none names this carrier;
    /// the reference frame of that matrix is assumed.
    LocalOccurrenceObjectPreludeAssumed,
    /// An object-prelude carrier without a source marker takes its placement
    /// from its closing matrix in a Design stream that stores no
    /// component-path record; the matrix is assumed to be the current local
    /// placement.
    LocalOccurrencePathlessPreludeAssumed,
    /// An object-prelude carrier with the one-byte ordinal prefix value `1`
    /// is placed by the rules of the zero prefix; the meaning of that value
    /// is assumed.
    LocalOccurrenceOrdinalPrefixOneAssumed,
    /// A nested occurrence that only some placements of its definition hold
    /// is owned by the definition, so every placement shows it.
    PlacementChildrenDiffer,
    /// A reference that named one placed instance of a nested occurrence,
    /// whose definition is placed more than once, names the occurrence.
    InstanceReferenceShared,
    /// External occurrence instances take the pose their contained
    /// occurrences' component-path carriers store; the placement matrix stays
    /// native.
    XrefContainedPose,
    /// The contained occurrences' component-path carriers of an instance give
    /// different poses; it keeps its placement.
    XrefContainedPoseDisagrees,
    /// Contained-occurrence component-path carriers name no merged instance
    /// with their owner chain.
    XrefContainedPoseNative,
    /// External occurrence instances below local owners take the pose their own
    /// component-path carriers store; the placement matrix stays native.
    XrefOwnedPose,
    /// An instance's own component-path carriers give different poses; it keeps
    /// its placement.
    XrefOwnedPoseDisagrees,
    /// Own component-path carriers that place no instance stay native.
    XrefOwnedPoseNative,
    /// A Design stream has no type and record index for placement admission.
    XrefPlacementMetadataMissing,
    /// Structured placement records were superseded by scope-bound carriers.
    XrefPlacementSuperseded,
    /// An external occurrence owner has no unique local component instance.
    XrefOwnerUnresolved,
    /// Inserted-design occurrences that store the identity and are placed by
    /// their joints; the joint-solved pose is not computed.
    JointPlacedOccurrenceUnsolved,
    /// Mesh body geometry stores vertex coordinates at f32 precision.
    MeshVertexPrecisionReduced,
    /// A bodyless design's sketches or reference images are its complete carrier.
    BodylessDesignCarrier,
    /// The design selects no body and declares no body, sketch entity,
    /// reference image, or Design record.
    EmptyDesign,
    /// A design stores Design records and no geometry carrier transferred.
    DesignRecordsUntransferred,
    /// A part design stores mesh geometry containers and no BREP entry, and no mesh body transferred.
    MeshOnlyDesignUntransferred,
    /// An assembly document's geometry lives in external references.
    AssemblyComponentsExternal,
    /// Spline surface records were decoded into NURBS carriers from cache.
    NurbsSurfaceCarrier,
    /// Sketch-region body records of a keyless BREP blob are not model bodies.
    SketchRegionBodyOmitted,
    /// Procedural curve records were decoded into NURBS carriers from cache.
    NurbsCurveCarrier,
    /// Faces rest on spline or procedural surfaces whose shape was not decoded.
    SurfaceShapeNotDecoded,
    /// Faces use zero-payload `mesh_surface` sentinels; exact surfaces are absent.
    MeshSurfaceSentinel,
    /// Edges reference a procedural 3D curve with no decodable B-spline cache.
    ProceduralCurveUndecoded,
    /// Cacheless procedural 3D `intcurve` edges recovered by fitting an
    /// approximate cubic B-spline curve to surface intersection samples.
    ProceduralCurveApproximated,
    /// Vertex tolerance is widened to cover the ends of its edges' curves:
    /// exact cache endpoints on read, the vertices of a ranged open edge on write.
    VertexToleranceWidened,
    /// A cache-first spring support pcurve has no admitted endpoint relation.
    SpringSupportPcurveUnresolved,
    LineEndpointOffCarrier,
    /// A native support pcurve has no surface in its construction chart.
    ProceduralSupportChartUnresolved,
    /// Coedges carry a UV pcurve reference with no decodable 2D carrier.
    PcurveUndecoded,
    /// Rolling-ball blend definitions resolved only one of two native supports.
    BlendSupportPartial,
    /// A helix curve record stores the zero vector as its axis; the axis is
    /// stated as the unit normal of the radial plane.
    HelixAxisAssumed,
    /// A Design body map names a body twice when its selectors are read as
    /// ASM body keys; its selectors are read as zero-based body ordinals.
    BodyMapSelectorsOrdinalAssumed,
    /// A body group states a length other than the length of its Design id;
    /// it is read as a link to that Design entity.
    BodyLinkLengthAssumed,
    /// Solved-record application or refinement records were not transferred.
    SolvedRecordUntyped,
    /// Materials and appearances were not transferred.
    MaterialNotTransferred,
    /// ASM BREP geometry was not transferred from the container.
    GeometryNotTransferred,
    /// B-rep topology graph was not built from the container.
    TopologyNotTransferred,
    /// A face states no loop on a plane, cylinder, or cone; the face is
    /// stated partial.
    TopologyFaceBoundaryUnstated,
    /// Faces state no surface record. They are not in the document.
    TopologyFacesNotEmitted,
    /// No ASM BREP stream was found or selected as the document geometry stream.
    MissingGeometryStream,
    /// An `XREF` path cycles through a member already on the resolution stack.
    XrefCycle,
    /// An `XREF` member is not present in the archive.
    XrefMemberMissing,
    /// An `XREF` member that the archive scan cannot read and cannot give up
    /// as an archive entry.
    XrefMemberUndecoded,
    /// T-spline records were retained without typed semantics.
    TsplineRecordUntyped,
    /// Radial symmetry pairs have no unambiguous neutral topology correspondence.
    TsplineRadialMapUnresolved,
    /// Edges of `100edges` in a cage whose end conditions are not `SUBD_CREASES` are read as creases, or vertices of `100verts` in such a cage or with fewer than two crease edges are read as corners.
    TsplineSharpListAssumed,
    /// Control vertices of a T-spline cage have a rational weight, which the neutral cage does not state.
    TsplineVertexWeightUntransferred,
    /// The document was read with a grammar its own declarations do not select.
    SourceDialectUnverified,
    /// Export omits records named by the counted loss message.
    WriterAppearancePropertiesOmitted,
    /// A procedural carrier with no native encoding was written as its solved geometry.
    WriterProceduralReduced,
    /// A pcurve with no native encoding was omitted; the target recomputes it.
    WriterPcurveOmitted,
    /// A subdivision surface was not written.
    WriterSubdOmitted,
    /// A document asset was not written.
    WriterAssetOmitted,
    /// A parameter was not written.
    WriterParameterOmitted,
    /// A parameter's tolerance was not written.
    WriterParameterToleranceOmitted,
    /// A sketch entity or constraint was not written.
    WriterSketchContentOmitted,
    /// A sketch was written on a plane that stands for its source support.
    WriterSketchSupportSubstituted,
    /// A configuration was not written.
    WriterConfigurationOmitted,
    /// Configuration verification stopped before it could compare the written archive.
    WriterConfigurationReadBackUnread,
    /// A tessellation was not written.
    WriterTessellationOmitted,
    /// A carrier's source-object association was not written.
    WriterSourceAssociationOmitted,
    /// A body was not written, with the topology and geometry only it uses.
    WriterBodyOmitted,
    /// A face on a carrier F3D has no form for was not written; its body was
    /// written open, without it.
    WriterFaceOmitted,
    /// Geometry was not written as the source states it.
    WriterGeometryOmitted,
    /// An open edge whose source states no range was written over one of two
    /// arcs of its curve that join its vertices.
    WriterEdgeRangeAssumed,
    /// A timeline whose rollback the document does not state was written
    /// built through its end, with the current geometry as the state after
    /// its last feature.
    WriterRollbackAssumed,
    /// A visibility edit wrote the display flag of a body-presentation record
    /// whose type version has no settled display members.
    WriterBodyDisplayAssumed,
    /// An appearance was not written.
    WriterAppearanceOmitted,
    /// An appearance's Protein asset was written under a GUID the writer
    /// allocated, in place of a missing or shared source GUID.
    WriterAppearanceGuidAllocated,
    /// An embedded kernel carrier was read with an unverified ACIS grammar.
    KernelDialectUnverified,
    /// An embedded kernel carrier could not be framed for dialect inspection.
    KernelCarrierUnparseable,
    /// Two F3Z member layers resolved to the same core dialect identity.
    DialectLayerCollision,
    /// A framed text B-rep carries malformed header metadata or tolerances.
    TextHeaderNoncanonical,
    /// An optional kernel tolerance cannot enter the canonical document units.
    KernelHeaderToleranceUnresolved,
    /// An independently framed binary kernel product string is unreadable.
    KernelHeaderMetadataUnresolved,
    /// A bounded descriptive manifest payload is unreadable.
    ManifestMetadataUnresolved,
    /// A listed asset base resolves to its plain and its `[Active]` archive
    /// folder; the folder that holds `Manifest.dat` is the asset folder.
    ManifestAssetFolderInferred,
    /// The ZIP central directory did not read, and the members come from
    /// their local headers.
    ContainerDirectoryRecovered,
    /// A Design `BulkStream` stores a record run after its last indexed
    /// record; the run is not decoded and its bytes are retained natively.
    UnindexedRecordsRetained,
    /// Design-intent decoding met a form it has no reading for; its sketches,
    /// features and history were dropped.
    DesignIntentUndecoded,
    /// Design-intent decoding met records that break the Design grammar; its
    /// sketches, features and history were dropped.
    DesignIntentUnreadable,
    /// A body presentation display name matches multiple body bindings or conflicts on one body.
    BodyDisplayNameAmbiguous,
    /// A body takes its display name from a body-presentation record whose material members are not read, or whose scene node neither its position nor a browser node joins to the body.
    BodyDisplayNameAssumed,
    /// A body presentation owner's material envelope does not resolve to one model body.
    BodyPresentationOwnerUnresolved,
    /// A body names a physical material that no Protein library of the document states, or several state.
    BodyPhysicalMaterialUnresolved,
    /// Constructed planes assign conflicting display names to one `WorkPlane` scope.
    WorkPlaneDisplayNameAmbiguous,
    /// Constructed plane display names could not be decoded.
    WorkPlaneDisplayNameUndecoded,
    /// An integer parameter was written as a Fusion user parameter, which
    /// holds a real.
    WriterIntegerAsReal,
    /// A design scope, container, or value of the written timeline was not
    /// written.
    WriterDesignRecordOmitted,
}
}

impl F3dLossCode {
    /// The stable string identifier. This is the gating contract.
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
            Self::SceneOverrideRefused => "scene.override-refused",
            Self::SettingsUpAxisCopyAssumed => "settings.up-axis-copy-assumed",
            Self::SettingsUpAxisUnrecognized => "settings.up-axis-unrecognized",
            Self::SettingsUpAxisRecordUnreadable => "settings.up-axis-record-unreadable",
            Self::SceneVisibilityNative => "scene.visibility-native",
            Self::SettingsUpAxisRecordZeroAssumed => "settings.up-axis-record-zero-assumed",
            Self::DraftPartingControlsPartial => "feature.draft-parting-controls-partial",
            Self::DraftNeutralAnchorAssumed => "feature.draft-neutral-anchor-assumed",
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
            Self::UnfoldSelectionSlotsAssumed => "feature.unfold-selection-slots-assumed",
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
            Self::OperationPosePathOrdinalAssumed => {
                "assembly.operation-table-path-ordinal-assumed"
            }
            Self::OperationPoseVersionAssumed => "assembly.operation-table-version-assumed",
            Self::OperationPoseFrameAssumed => "assembly.operation-table-frame-assumed",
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
            Self::WorkPlaneConstructionUnread => "work-plane.construction-unread",
            Self::WorkPlaneThreePointUnchecked => "work-plane.three-point-unchecked",
            Self::WorkPlaneOffsetParentUnread => "work-plane.offset-parent-unread",
            Self::WorkPlaneOffsetParentInferred => "work-plane.offset-parent-inferred",
            Self::WorkPlaneInputRolesUnchecked => "work-plane.input-roles-unchecked",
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
            Self::SketchFixedLineAssumed => "sketch.fixed-line-assumed",
            Self::SketchFixedArcAssumed => "sketch.fixed-arc-assumed",
            Self::SketchOriginAssumed => "sketch.origin-assumed",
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
            Self::AssemblyMotionBindingAssumed => "assembly.motion-binding-assumed",
            Self::AssemblyAdditionalOwnerMotionAssumed => {
                "assembly.additional-owner-motion-assumed"
            }
            Self::AssemblyTailSlotUnverified => "assembly.tail-slot-unverified",
            Self::AssemblyScopeGrammarUnread => "assembly.scope-grammar-unread",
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
            Self::FeatureComponentInsertFrameFormAssumed => {
                "feature.component-insert-frame-form-assumed"
            }
            Self::FeatureDerivedInstanceSourcesUnresolved => {
                "feature.derived-instance-sources-unresolved"
            }
            Self::FeatureDerivedInstanceCarrierPlacementAssumed => {
                "feature.derived-instance-carrier-placement-assumed"
            }
            Self::FeatureDerivedInstanceUnplacedSuppressed => {
                "feature.derived-instance-unplaced-suppressed"
            }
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
            Self::FeaturePatternFeatureSeedSubstituted => {
                "feature.pattern-feature-seed-substituted"
            }
            Self::FeatureMirrorPlaneWorkPlaneAssumed => "feature.mirror-plane-work-plane-assumed",
            Self::FeatureMirrorOriginPlaneFrameAssumed => {
                "feature.mirror-origin-plane-frame-assumed"
            }
            Self::FeatureMirrorWorkPlaneFrameAssumed => "feature.mirror-work-plane-frame-assumed",
            Self::FeatureMirrorPlaneStoredFrameAssumed => {
                "feature.mirror-plane-stored-frame-assumed"
            }
            Self::FeatureMirrorPlaneResultAssumed => "feature.mirror-plane-result-assumed",
            Self::FeatureMirrorPlaneUnresolved => "feature.mirror-plane-unresolved",
            Self::FeatureRevolvePlaneWorkPlaneAssumed => "feature.revolve-plane-work-plane-assumed",
            Self::FeatureRevolveAxisSenseAssumed => "feature.revolve-axis-sense-assumed",
            Self::FeatureCircularPatternControlsAssumed => {
                "feature.circular-pattern-controls-assumed"
            }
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
            Self::FeatureDesignOperandNative => "feature.design-operand-native",
            Self::FeatureDeriveSourceVersionAssumed => "feature.derive-source-version-assumed",
            Self::FeatureBodyTailUnbound => "feature.body-tail-unbound",
            Self::FeaturePickStateUnstored => "feature.pick-state-unstored",
            Self::FeatureBodyTailSlotAssumed => "feature.body-tail-slot-assumed",
            Self::FeatureConsumedBodySlotAssumed => "feature.consumed-body-slot-assumed",
            Self::FeatureBodyDesignLinkAssumed => "feature.body-design-link-assumed",
            Self::FeatureNativeValueOmitted => "feature.native-value-omitted",
            Self::FeatureExtrudePrologueUnparsed => "feature.extrude-prologue-unparsed",
            Self::FeatureExtrudeWallBlockUnparsed => "feature.extrude-wall-block-unparsed",
            Self::FeatureRectangularPatternDirectionRecordDisagrees => {
                "feature.rectangular-pattern-direction-record-disagrees"
            }
            Self::FeatureOutputStateChainUnbound => "feature.output-state-chain-unbound",
            Self::FeatureOutputBodyUnbound => "feature.output-body-unbound",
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
            Self::FeatureScopeEnvelopeSuperseded => "feature.scope-envelope-superseded",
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
            Self::HoleThreadMinorDiameterAssumed => "feature.hole-thread-minor-diameter-assumed",
            Self::HoleTappedDiameterStored => "feature.hole-tapped-diameter-stored",
            Self::HoleTaperTappedBoreCylindrical => "feature.hole-taper-tapped-bore-cylindrical",
            Self::FeatureBaseFeatureNullFlagAssumed => "feature.base-feature-null-flag-assumed",
            Self::FeatureBaseFeatureSuffixRunOrderAssumed => {
                "feature.base-feature-suffix-run-order-assumed"
            }
            Self::FeatureBaseFeatureStateBodyAssumed => "feature.base-feature-state-body-assumed",
            Self::FeatureFilletPaddingAssumed => "feature.fillet-padding-assumed",
            Self::FeatureFilletRunFlagUnread => "feature.fillet-run-flag-unread",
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
            Self::ParameterCompanionPayloadAssumed => "parameter.companion-payload-assumed",
            Self::DimensionFrameIntervalAssumed => "dimension.frame-interval-assumed",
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
            Self::FaceAppearanceAmbiguous => "material.face-appearance-ambiguous",
            Self::FaceAppearanceUnresolved => "material.face-appearance-unresolved",
            Self::FaceAppearanceUnread => "material.face-appearance-unread",
            Self::BodyAppearanceUnread => "material.body-appearance-unread",
            Self::BodyPresentationVersionAssumed => "material.body-presentation-version-assumed",
            Self::BodyAppearanceOwnerAssumed => "material.body-appearance-owner-assumed",
            Self::ParameterExpressionUnbound => "parameter.expression-unbound",
            Self::ParameterReferencedDesignUnscoped => "parameter.referenced-design-unscoped",
            Self::ParameterOwnerOutsideTimeline => "parameter.owner-outside-timeline",
            Self::DesignSketchLocusUnplaced => "design.sketch-locus-unplaced",
            Self::DesignSketchLocusAmbiguous => "design.sketch-locus-ambiguous",
            Self::DesignSketchRelationSinglePoint => "design.sketch-relation-single-point",
            Self::DesignSketchRelationNative => "design.sketch-relation-native",
            Self::SketchSpatialConstructionAssumed => "sketch.spatial-construction-assumed",
            Self::DesignSketchEntityNative => "design.sketch-entity-native",
            Self::DesignSketchDerivationSourceNative => "design.sketch-derivation-source-native",
            Self::DesignSketchDerivationSourceAssumed => "design.sketch-derivation-source-assumed",
            Self::DesignSketchDerivationHistoryAssumed => {
                "design.sketch-derivation-history-assumed"
            }
            Self::DesignSketchDerivationModeNative => "design.sketch-derivation-mode-native",
            Self::SketchDerivationUndecoded => "sketch.derivation-undecoded",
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
            Self::HistoryStateUnread => "history.state-unread",
            Self::HistoryStatesUnread => "history.states-unread",
            Self::HistoryStateBodyOmitted => "history.state-body-omitted",
            Self::HistoryKernelWorkingBodyOmitted => "history.kernel-working-body-omitted",
            Self::HistoryStateBodyConsumerUnresolved => "history.state-body-consumer-unresolved",
            Self::HistoricalFaceSlotIdentityAssumed => "history.face-slot-identity-assumed",
            Self::HistoryStateTailAssumed => "history.state-tail-assumed",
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
            Self::FeatureThreadSuppressionConflict => "feature.thread-suppression-conflict",
            Self::FeatureThreadSuppressionUnbound => "feature.thread-suppression-unbound",
            Self::FeatureThreadFlagFormAssumed => "feature.thread-flag-form-assumed",
            Self::FeatureThreadFlagMarkedFormAssumed => "feature.thread-flag-marked-form-assumed",
            Self::FeatureExtrudeProfileGroupNative => "feature.extrude-profile-group-native",
            Self::FeatureExtrudeSketchTextSkipped => "feature.extrude-sketch-text-skipped",
            Self::FeatureExtrudeProfileGroupUnionAssumed => {
                "feature.extrude-profile-group-union-assumed"
            }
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
            Self::FeatureExtrudeTargetOptionAssumed => "feature.extrude-target-option-assumed",
            Self::FeatureExtrudeThroughAllControlsAssumed => {
                "feature.extrude-through-all-controls-assumed"
            }
            Self::FeatureExtrudeSideControlAssumed => "feature.extrude-side-control-assumed",
            Self::FeatureExtrudePrefixByteAssumed => "feature.extrude-prefix-byte-assumed",
            Self::FeatureExtrudeShapeTargetOrdinalAssumed => {
                "feature.extrude-shape-target-ordinal-assumed"
            }
            Self::FeatureExtrudeOpaqueDistanceWordAssumed => {
                "feature.extrude-opaque-distance-word-assumed"
            }
            Self::FeatureExtrudeStartFaceAbsentAssumed => {
                "feature.extrude-start-face-absent-assumed"
            }
            Self::FeatureExtrudeStartOffsetDirectionAssumed => {
                "feature.extrude-start-offset-direction-assumed"
            }
            Self::FeatureExtrudeDirectionByCapsAssumed => {
                "feature.extrude-direction-by-caps-assumed"
            }
            Self::FeatureExtrudeOpposedNormalAssumed => "feature.extrude-opposed-normal-assumed",
            Self::FeatureExtrudeSpatialProfileStartAssumed => {
                "feature.extrude-spatial-profile-start-assumed"
            }
            Self::FeatureExtrudeTargetOffsetAssumed => "feature.extrude-target-offset-assumed",
            Self::FeatureExtrudeTargetDirectionAssumed => {
                "feature.extrude-target-direction-assumed"
            }
            Self::FeatureExtrudeSameSideShapeAssumed => "feature.extrude-same-side-shape-assumed",
            Self::FeatureExtrudeZeroSideTaperIgnored => "feature.extrude-zero-side-taper-ignored",
            Self::FeatureExtrudeToolTaperAssumed => "feature.extrude-tool-taper-assumed",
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
            Self::FeatureProfileShortestLoopAssumed => "feature.profile-shortest-loop-assumed",
            Self::FeatureProfileHoleBoundaryInferred => "feature.profile-hole-boundary-inferred",
            Self::FeatureProfileRegionHoleInferred => "feature.profile-region-hole-inferred",
            Self::FeatureProfileRegionDivisionAssumed => "feature.profile-region-division-assumed",
            Self::FeatureProfileTransitionRegionAssumed => {
                "feature.profile-transition-region-assumed"
            }
            Self::FeatureProfilePartsOutlineAssumed => "feature.profile-parts-outline-assumed",
            Self::FeatureProfileLengthenedLineAssumed => "feature.profile-lengthened-line-assumed",
            Self::FeatureProfileLineDirectionAssumed => "feature.profile-line-direction-assumed",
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
            Self::FeatureScaleFrameLengthFormAssumed => "feature.scale-frame-length-form-assumed",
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
            Self::XrefOccurrenceUnplaced => "xref.occurrence-unplaced",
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
            Self::BodyMapSelectorsOrdinalAssumed => "geometry.body-map-selectors-ordinal-assumed",
            Self::BodyLinkLengthAssumed => "geometry.body-link-length-assumed",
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
            Self::BodyDisplayNameAssumed => "design.body-display-name-assumed",
            Self::BodyPresentationOwnerUnresolved => "design.body-presentation-owner-unresolved",
            Self::BodyPhysicalMaterialUnresolved => "design.body-physical-material-unresolved",
            Self::WorkPlaneDisplayNameAmbiguous => "work-plane.display-name-ambiguous",
            Self::WorkPlaneDisplayNameUndecoded => "work-plane.display-name-undecoded",
        }
    }

    /// The severity of this loss.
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
            Self::SettingsUpAxisCopyAssumed => Severity::Warning,
            Self::SceneOverrideRefused
            | Self::SettingsUpAxisUnrecognized
            | Self::SettingsUpAxisRecordUnreadable => Severity::Warning,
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
            | Self::UnfoldSelectionSlotsAssumed
            | Self::EdgeCachedParameterAssumed
            | Self::EdgeParameterUnitAssumed
            | Self::EdgeStoredRadiusInsideAssumed
            | Self::EdgeSignedOffsetsAssumed
            | Self::EdgeTangentDatumAssumed
            | Self::DraftPartingControlsPartial
            | Self::DraftNeutralAnchorAssumed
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
            | Self::OperationPosePathOrdinalAssumed
            | Self::OperationPoseVersionAssumed
            | Self::OperationPoseFrameAssumed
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
            | Self::WorkPlaneConstructionUnread
            | Self::WorkPlaneThreePointUnchecked
            | Self::WorkPlaneOffsetParentUnread
            | Self::WorkPlaneOffsetParentInferred
            | Self::WorkPlaneInputRolesUnchecked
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
            | Self::SketchFixedLineAssumed
            | Self::SketchFixedArcAssumed
            | Self::DimensionPairedFlagAssumed
            | Self::DimensionCompanionRelationAssumed
            | Self::DimensionFrameRelationAssumed
            | Self::SketchOriginAssumed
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
            | Self::ConfigurationMemberUnassigned
            | Self::ConfigurationRuleUnbound
            | Self::ConfigurationActiveRowUnbound
            | Self::ActComponentLinkUnresolved
            | Self::ComponentBodyOwnerUnresolved
            | Self::ComponentBodyOwnerRosterAssumed
            | Self::ComponentBodyOwnerFallback
            | Self::StoredFrameOccurrence
            | Self::LocalOccurrenceInstanceNameAssumed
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
            | Self::ComponentInsertOrderUnknown
            | Self::ComponentInsertContainerAssumed
            | Self::ComponentInsertLegacyFrameAssumed
            | Self::SavedFreeEdgeBodyUnowned
            | Self::LocalOccurrenceSourceUnregistered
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
            | Self::AssemblyMotionBindingAssumed
            | Self::AssemblyAdditionalOwnerMotionAssumed
            | Self::AssemblyTailSlotUnverified
            | Self::AssemblyScopeGrammarUnread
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
            | Self::FeatureComponentInsertFrameFormAssumed
            | Self::FeatureDerivedInstanceSourcesUnresolved
            | Self::FeatureDerivedInstanceCarrierPlacementAssumed
            | Self::FeatureDerivedInstanceUnplacedSuppressed
            | Self::FeatureDerivedInstanceScopePlacementAssumed
            | Self::FeatureDerivedInstanceContextTransformAssumed
            | Self::FeatureDerivedInstancePlacementUnrepresentable
            | Self::FeatureDerivedInstanceDefinitionUnresolved
            | Self::FeaturePasteSourcesUnresolved
            | Self::FeatureTimelineOwnerCompeting
            | Self::FeatureTimelineNullSlotAssumed
            | Self::FeatureTimelineOwnerUnpaired
            | Self::FeaturePatternFeatureSeedSubstituted
            | Self::FeatureMirrorPlaneWorkPlaneAssumed
            | Self::FeatureMirrorOriginPlaneFrameAssumed
            | Self::FeatureMirrorWorkPlaneFrameAssumed
            | Self::FeatureMirrorPlaneStoredFrameAssumed
            | Self::FeatureMirrorPlaneResultAssumed
            | Self::FeatureMirrorPlaneUnresolved
            | Self::FeatureRevolvePlaneWorkPlaneAssumed
            | Self::FeatureRevolveAxisSenseAssumed
            | Self::FeatureCircularPatternControlsAssumed
            | Self::FeaturePatternPayloadSeedUnconfirmed
            | Self::FeatureRectangularPatternDistanceFormAssumed
            | Self::FeatureRectangularPatternDirectionTwoRecordAssumed
            | Self::FeatureCircularPatternAxisLinksNative
            | Self::FeatureRectangularPatternDirectionLinksNative
            | Self::FeatureRectangularPatternConstructionNative
            | Self::FeatureDesignOperandOmitted
            | Self::FeatureDesignOperandNative
            | Self::FeatureDeriveSourceVersionAssumed
            | Self::FeatureBodyTailUnbound
            | Self::FeaturePickStateUnstored
            | Self::FeatureBodyTailSlotAssumed
            | Self::FeatureConsumedBodySlotAssumed
            | Self::FeatureBodyDesignLinkAssumed
            | Self::FeatureNativeValueOmitted
            | Self::FeatureExtrudePrologueUnparsed
            | Self::FeatureExtrudeWallBlockUnparsed
            | Self::FeatureRectangularPatternDirectionRecordDisagrees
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
            | Self::HoleTappedDiameterStored
            | Self::HoleThreadMinorDiameterAssumed
            | Self::HoleTaperTappedBoreCylindrical
            | Self::FeatureBaseFeatureNullFlagAssumed
            | Self::FeatureBaseFeatureSuffixRunOrderAssumed
            | Self::FeatureBaseFeatureStateBodyAssumed
            | Self::FeatureFilletPaddingAssumed
            | Self::FeatureFilletRunFlagUnread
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
            | Self::FeatureScopeEnvelopeSuperseded
            | Self::ParameterUnprojected
            | Self::ParameterOwnerUnparsed
            | Self::ParameterOwnerUnrecognized
            | Self::ParameterTrailerFlagUninterpreted
            | Self::ParameterHeaderFlagUninterpreted
            | Self::ParameterDrivenFlagAssumed
            | Self::ParameterCompanionPayloadAssumed
            | Self::DimensionFrameIntervalAssumed
            | Self::FeatureEdgeOperandIntervalAssumed
            | Self::FeaturePositionOrderAssumed
            | Self::ParameterOwnerTrailerFlagUninterpreted
            | Self::ParameterOwnerUnstored
            | Self::ParameterUnitUntyped
            | Self::MaterialDistanceUnitUntyped
            | Self::FaceAppearanceAmbiguous
            | Self::BodyOpacityNative
            | Self::BodyDisplayAssumed
            | Self::FaceAppearanceUnresolved
            | Self::FaceAppearanceUnread
            | Self::BodyAppearanceUnread
            | Self::BodyPresentationVersionAssumed
            | Self::BodyAppearanceOwnerAssumed
            | Self::BodyOverridePrecedenceAssumed
            | Self::OccurrenceAppearanceNative
            | Self::OccurrenceAppearanceAssumed
            | Self::ExtrudeScopeColorOmitted
            | Self::VisualTokenAssumed
            | Self::BodyOverrideSuperseded
            | Self::ParameterExpressionUnbound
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
            | Self::HistoryStateUnread
            | Self::HistoryStatesUnread
            | Self::HistoryStateBodyOmitted
            | Self::HistoryKernelWorkingBodyOmitted
            | Self::HistoryStateBodyConsumerUnresolved
            | Self::HistoricalFaceSlotIdentityAssumed
            | Self::HistoryStateTailAssumed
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
            | Self::FeatureExtrudeProfileSketchAbsent
            | Self::FeatureExtrudeSurfaceProfileAssumed
            | Self::FeatureExtrudeSymmetricMeasureUnstated
            | Self::FeatureExtrudeAuxiliarySelectionNative
            | Self::FeatureExtrudeFaceControlAssumed
            | Self::FeatureExtrudeTargetWordAssumed
            | Self::FeatureExtrudeTargetOptionAssumed
            | Self::FeatureExtrudeThroughAllControlsAssumed
            | Self::FeatureExtrudeSideControlAssumed
            | Self::FeatureExtrudePrefixByteAssumed
            | Self::FeatureExtrudeShapeTargetOrdinalAssumed
            | Self::FeatureExtrudeOpaqueDistanceWordAssumed
            | Self::FeatureExtrudeStartFaceAbsentAssumed
            | Self::FeatureExtrudeStartOffsetDirectionAssumed
            | Self::FeatureExtrudeDirectionByCapsAssumed
            | Self::FeatureExtrudeOpposedNormalAssumed
            | Self::FeatureExtrudeSpatialProfileStartAssumed
            | Self::FeatureExtrudeTargetOffsetAssumed
            | Self::FeatureExtrudeTargetDirectionAssumed
            | Self::FeatureExtrudeSameSideShapeAssumed
            | Self::FeatureExtrudeZeroSideTaperIgnored
            | Self::FeatureExtrudeToolTaperAssumed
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
            | Self::FeatureProfileShortestLoopAssumed
            | Self::FeatureProfileHoleBoundaryInferred
            | Self::FeatureProfileRegionHoleInferred
            | Self::FeatureProfileRegionDivisionAssumed
            | Self::FeatureProfileTransitionRegionAssumed
            | Self::FeatureProfilePartsOutlineAssumed
            | Self::FeatureProfileLengthenedLineAssumed
            | Self::FeatureProfileLineDirectionAssumed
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
            | Self::FeatureScaleFrameLengthFormAssumed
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
            | Self::FeatureSurfaceExtendDistanceNonpositive
            | Self::FeatureSurfaceBoundaryFlagRecordAssumed
            | Self::FeaturePathPatternFeatureSeedAssumed
            | Self::FeaturePathPatternReorderedSettingsAssumed
            | Self::FeaturePathPatternSettingsFrameAssumed
            | Self::FeaturePathPatternStartPlacementAssumed
            | Self::SurfaceRuledHeaderAssumed
            | Self::SurfaceRuledInputAssumed
            | Self::ThickenThicknessUnresolved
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
            | Self::XrefOccurrenceUnplaced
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
            | Self::BodyMapSelectorsOrdinalAssumed
            | Self::BodyLinkLengthAssumed
            | Self::SolvedRecordUntyped
            | Self::MaterialNotTransferred
            | Self::TsplineRecordUntyped
            | Self::TsplineRadialMapUnresolved
            | Self::TsplineSharpListAssumed
            | Self::TsplineVertexWeightUntransferred
            | Self::SourceDialectUnverified
            | Self::KernelDialectUnverified
            | Self::KernelCarrierUnparseable
            | Self::DialectLayerCollision
            | Self::TextHeaderNoncanonical
            | Self::KernelHeaderToleranceUnresolved
            | Self::KernelHeaderMetadataUnresolved
            | Self::ManifestMetadataUnresolved
            | Self::ManifestAssetFolderInferred
            | Self::ContainerDirectoryRecovered
            | Self::UnindexedRecordsRetained
            | Self::BodyDisplayNameAmbiguous
            | Self::BodyDisplayNameAssumed
            | Self::WorkPlaneDisplayNameAmbiguous
            | Self::WorkPlaneDisplayNameUndecoded
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAmbiguous
            | Self::DesignSketchRelationSinglePoint
            | Self::DesignSketchRelationNative
            | Self::DesignScopeBodyUnspanned
            | Self::SketchSpatialConstructionAssumed
            | Self::DesignSketchEntityNative
            | Self::DesignSketchDerivationSourceNative
            | Self::DesignSketchDerivationSourceAssumed
            | Self::DesignSketchDerivationHistoryAssumed
            | Self::DesignSketchDerivationModeNative
            | Self::SketchDerivationUndecoded
            | Self::DesignSketchDimensionUnbound
            | Self::SketchRelationFinalByteAssumed
            | Self::TopologyFaceBoundaryUnstated => Severity::Warning,
        }
    }

    /// The shared cross-codec category this loss reports under.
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
            Self::SettingsUpAxisCopyAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::SceneOverrideRefused
            | Self::SettingsUpAxisUnrecognized
            | Self::SettingsUpAxisRecordUnreadable => LossTaxonomy::RecordNotTyped,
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
            | Self::UnfoldSelectionSlotsAssumed
            | Self::EdgeCachedParameterAssumed
            | Self::EdgeParameterUnitAssumed
            | Self::EdgeStoredRadiusInsideAssumed
            | Self::EdgeSignedOffsetsAssumed
            | Self::EdgeTangentDatumAssumed
            | Self::DraftPartingControlsPartial
            | Self::DraftNeutralAnchorAssumed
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
            Self::ScopeOwnerUnresolved
            | Self::ScopeOwnerPositionAssumed
            | Self::ConstructionClosingFlagAssumed
            | Self::SketchFixedPointAssumed
            | Self::SketchCurveTailConstructionAssumed
            | Self::SketchFixedLineAssumed
            | Self::SketchFixedArcAssumed
            | Self::DimensionPairedFlagAssumed
            | Self::DimensionCompanionRelationAssumed
            | Self::DimensionFrameRelationAssumed
            | Self::SketchOriginAssumed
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
            | Self::OperationPoseApplied
            | Self::OperationPosePathOrdinalAssumed
            | Self::OperationPoseVersionAssumed
            | Self::OperationPoseFrameAssumed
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
            | Self::XrefOccurrenceUnplaced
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
            | Self::FeatureComponentInsertFrameFormAssumed
            | Self::FeatureDerivedInstanceSourcesUnresolved
            | Self::FeatureDerivedInstanceCarrierPlacementAssumed
            | Self::FeatureDerivedInstanceUnplacedSuppressed
            | Self::FeatureDerivedInstanceScopePlacementAssumed
            | Self::FeatureDerivedInstanceContextTransformAssumed
            | Self::FeatureDerivedInstancePlacementUnrepresentable
            | Self::FeatureDerivedInstanceDefinitionUnresolved
            | Self::FeaturePasteSourcesUnresolved
            | Self::FeatureTimelineOwnerCompeting
            | Self::FeatureTimelineNullSlotAssumed
            | Self::FeatureTimelineOwnerUnpaired
            | Self::FeaturePatternFeatureSeedSubstituted
            | Self::FeatureMirrorPlaneWorkPlaneAssumed
            | Self::FeatureMirrorOriginPlaneFrameAssumed
            | Self::FeatureMirrorWorkPlaneFrameAssumed
            | Self::FeatureMirrorPlaneStoredFrameAssumed
            | Self::FeatureMirrorPlaneResultAssumed
            | Self::FeatureMirrorPlaneUnresolved
            | Self::FeatureRevolvePlaneWorkPlaneAssumed
            | Self::FeatureRevolveAxisSenseAssumed
            | Self::FeatureCircularPatternControlsAssumed
            | Self::FeaturePatternPayloadSeedUnconfirmed
            | Self::FeatureRectangularPatternDistanceFormAssumed
            | Self::FeaturePatternOptimizedComputeAssumed
            | Self::FeatureRectangularPatternDirectionTwoRecordAssumed
            | Self::FeatureCircularPatternAxisLinksNative
            | Self::FeatureRectangularPatternDirectionLinksNative
            | Self::FeatureRectangularPatternConstructionNative
            | Self::FeatureDesignOperandOmitted
            | Self::FeatureDesignOperandNative
            | Self::FeatureDeriveSourceVersionAssumed
            | Self::FeatureBodyTailUnbound
            | Self::FeaturePickStateUnstored
            | Self::FeatureBodyTailSlotAssumed
            | Self::FeatureConsumedBodySlotAssumed
            | Self::FeatureBodyDesignLinkAssumed
            | Self::FeatureNativeValueOmitted
            | Self::FeatureExtrudePrologueUnparsed
            | Self::FeatureExtrudeWallBlockUnparsed
            | Self::FeatureRectangularPatternDirectionRecordDisagrees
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
            | Self::WorkPlaneConstructionUnread
            | Self::WorkPlaneThreePointUnchecked
            | Self::WorkPlaneOffsetParentUnread
            | Self::WorkPlaneOffsetParentInferred
            | Self::WorkPlaneInputRolesUnchecked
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
            | Self::HoleTappedDiameterStored
            | Self::HoleThreadMinorDiameterAssumed
            | Self::HoleTaperTappedBoreCylindrical
            | Self::FeatureBaseFeatureNullFlagAssumed
            | Self::FeatureBaseFeatureSuffixRunOrderAssumed
            | Self::FeatureBaseFeatureStateBodyAssumed
            | Self::FeatureFilletPaddingAssumed
            | Self::FeatureFilletRunFlagUnread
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
            | Self::FeatureScopeEnvelopeSuperseded
            | Self::ParameterUnprojected
            | Self::ParameterOwnerUnrecognized
            | Self::ParameterTrailerFlagUninterpreted
            | Self::ParameterHeaderFlagUninterpreted
            | Self::ParameterDrivenFlagAssumed
            | Self::ParameterCompanionPayloadAssumed
            | Self::DimensionFrameIntervalAssumed
            | Self::FeatureEdgeOperandIntervalAssumed
            | Self::FeaturePositionOrderAssumed
            | Self::ParameterOwnerTrailerFlagUninterpreted
            | Self::ParameterOwnerUnstored
            | Self::ParameterUnitUntyped
            | Self::ParameterExpressionUnbound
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
            | Self::HistoryStateUnread
            | Self::HistoryStatesUnread
            | Self::HistoryStateBodyOmitted
            | Self::HistoryKernelWorkingBodyOmitted
            | Self::HistoryStateBodyConsumerUnresolved
            | Self::HistoricalFaceSlotIdentityAssumed
            | Self::HistoryStateTailAssumed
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
            | Self::FeatureExtrudeProfileSketchAbsent
            | Self::FeatureExtrudeSurfaceProfileAssumed
            | Self::FeatureExtrudeSymmetricMeasureUnstated
            | Self::FeatureExtrudeAuxiliarySelectionNative
            | Self::FeatureExtrudeFaceControlAssumed
            | Self::FeatureExtrudeTargetWordAssumed
            | Self::FeatureExtrudeTargetOptionAssumed
            | Self::FeatureExtrudeThroughAllControlsAssumed
            | Self::FeatureExtrudeSideControlAssumed
            | Self::FeatureExtrudePrefixByteAssumed
            | Self::FeatureExtrudeShapeTargetOrdinalAssumed
            | Self::FeatureExtrudeOpaqueDistanceWordAssumed
            | Self::FeatureExtrudeStartFaceAbsentAssumed
            | Self::FeatureExtrudeStartOffsetDirectionAssumed
            | Self::FeatureExtrudeDirectionByCapsAssumed
            | Self::FeatureExtrudeOpposedNormalAssumed
            | Self::FeatureExtrudeSpatialProfileStartAssumed
            | Self::FeatureExtrudeTargetOffsetAssumed
            | Self::FeatureExtrudeTargetDirectionAssumed
            | Self::FeatureExtrudeSameSideShapeAssumed
            | Self::FeatureExtrudeZeroSideTaperIgnored
            | Self::FeatureExtrudeToolTaperAssumed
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
            | Self::FeatureProfileShortestLoopAssumed
            | Self::FeatureProfileHoleBoundaryInferred
            | Self::FeatureProfileRegionHoleInferred
            | Self::FeatureProfileRegionDivisionAssumed
            | Self::FeatureProfileTransitionRegionAssumed
            | Self::FeatureProfilePartsOutlineAssumed
            | Self::FeatureProfileLengthenedLineAssumed
            | Self::FeatureProfileLineDirectionAssumed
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
            | Self::FeatureScaleFrameLengthFormAssumed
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
            | Self::FeatureSurfaceExtendDistanceNonpositive
            | Self::FeatureSurfaceBoundaryFlagRecordAssumed
            | Self::FeaturePathPatternFeatureSeedAssumed
            | Self::FeaturePathPatternReorderedSettingsAssumed
            | Self::FeaturePathPatternSettingsFrameAssumed
            | Self::FeaturePathPatternStartPlacementAssumed
            | Self::SurfaceRuledHeaderAssumed
            | Self::SurfaceRuledInputAssumed
            | Self::ThickenThicknessUnresolved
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
            | Self::AssemblyMotionBindingAssumed
            | Self::AssemblyAdditionalOwnerMotionAssumed
            | Self::AssemblyTailSlotUnverified
            | Self::AssemblyScopeGrammarUnread
            | Self::AssemblyOperandNestedPathRetained
            | Self::AssemblyLocatorPrefixFrameAssumed
            | Self::AssemblyOperandPathWordAssumed
            | Self::AssemblyOperandDescentAmbiguous
            | Self::AssemblyRootPathIdentitiesNative
            | Self::HistoryOnlyBodyOmitted
            | Self::ConsumedBodyEndAssumed => LossTaxonomy::FeatureHistoryRetained,
            Self::MaterialDistanceUnitUntyped => LossTaxonomy::MaterialNotTransferred,
            Self::FaceAppearanceAmbiguous
            | Self::BodyOpacityNative
            | Self::BodyDisplayAssumed
            | Self::FaceAppearanceUnresolved
            | Self::FaceAppearanceUnread
            | Self::BodyAppearanceUnread
            | Self::BodyPresentationVersionAssumed
            | Self::BodyAppearanceOwnerAssumed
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
            | Self::ComponentInsertOrderUnknown
            | Self::ComponentInsertContainerAssumed
            | Self::ComponentInsertLegacyFrameAssumed
            | Self::SavedFreeEdgeBodyUnowned
            | Self::LocalOccurrenceSourceUnregistered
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
            | Self::MeshTextureUnresolved
            | Self::DecalDefinitionUnresolved
            | Self::EdgeReferenceLostUnrepaired
            | Self::FeatureEdgeGroupMembersLost
            | Self::MeshAttributeNotTransferred
            | Self::TsplineRadialMapUnresolved
            | Self::BodyDisplayNameAmbiguous
            | Self::BodyDisplayNameAssumed
            | Self::WorkPlaneDisplayNameAmbiguous
            | Self::WorkPlaneDisplayNameUndecoded => LossTaxonomy::AttributesNotTransferred,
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
            | Self::DesignSketchEntityNative
            | Self::DesignSketchDerivationSourceNative
            | Self::DesignSketchDerivationSourceAssumed
            | Self::DesignSketchDerivationHistoryAssumed
            | Self::DesignSketchDerivationModeNative
            | Self::SketchDerivationUndecoded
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
            | Self::HelixAxisAssumed
            | Self::TsplineSharpListAssumed
            | Self::BodyMapSelectorsOrdinalAssumed
            | Self::BodyLinkLengthAssumed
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
            | Self::DesignIntentUnreadable
            | Self::ContainerDirectoryRecovered => Some(Severity::Warning),
            _ => None,
        }
    }

    /// Namespaced [`LossKind`] for this local code.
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

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `f3d/<local>`. Severity comes from the local
    /// code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::F3dLossCode;
    use std::collections::BTreeSet;

    /// The codes that record recovery from input that breaks the format,
    /// with the output kept: sketch geometry whose stored owner joins
    /// disagree, Design records that break the Design grammar, and a ZIP
    /// whose central directory does not read.
    const FLOOR_CODES: [F3dLossCode; 3] = [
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

    /// Value-level golden: the stable string form of every code, pinned.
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
                "scene.override-refused",
                "settings.up-axis-unrecognized",
                "settings.up-axis-copy-assumed",
                "settings.up-axis-record-unreadable",
                "scene.visibility-native",
                "settings.up-axis-record-zero-assumed",
                "feature.draft-parting-controls-partial",
                "feature.draft-neutral-anchor-assumed",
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
                "feature.unfold-selection-slots-assumed",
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
                "assembly.operation-table-path-ordinal-assumed",
                "assembly.operation-table-version-assumed",
                "assembly.operation-table-frame-assumed",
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
                "work-plane.construction-unread",
                "work-plane.three-point-unchecked",
                "work-plane.offset-parent-unread",
                "work-plane.offset-parent-inferred",
                "work-plane.input-roles-unchecked",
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
                "sketch.fixed-line-assumed",
                "sketch.fixed-arc-assumed",
                "sketch.origin-assumed",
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
                "assembly.occurrence-visibility-native",
                "assembly.local-component-path-native",
                "assembly.local-occurrence-type-unregistered",
                "assembly.local-occurrence-source-unregistered",
                "assembly.saved-free-edge-body-unowned",
                "assembly.joint-unprojected",
                "assembly.linked-member-unjoined",
                "assembly.alignment-partial",
                "assembly.joint-origin-envelope-matrix-discarded",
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
                "assembly.additional-owner-motion-assumed",
                "assembly.tail-slot-unverified",
                "assembly.scope-grammar-unread",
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
                "feature.component-insert-frame-form-assumed",
                "feature.derived-instance-sources-unresolved",
                "feature.derived-instance-carrier-placement-assumed",
                "feature.derived-instance-unplaced-suppressed",
                "feature.derived-instance-scope-placement-assumed",
                "feature.derived-instance-context-transform-assumed",
                "feature.derived-instance-placement-unrepresentable",
                "feature.derived-instance-definition-unresolved",
                "feature.paste-sources-unresolved",
                "feature.timeline-owner-competing",
                "feature.timeline-null-slot-assumed",
                "feature.timeline-owner-unpaired",
                "feature.pattern-feature-seed-substituted",
                "feature.revolve-plane-work-plane-assumed",
                "feature.revolve-axis-sense-assumed",
                "feature.mirror-plane-work-plane-assumed",
                "feature.mirror-origin-plane-frame-assumed",
                "feature.mirror-work-plane-frame-assumed",
                "feature.mirror-plane-stored-frame-assumed",
                "feature.mirror-plane-result-assumed",
                "feature.mirror-plane-unresolved",
                "feature.circular-pattern-controls-assumed",
                "feature.pattern-payload-seed-unconfirmed",
                "feature.rectangular-pattern-distance-form-assumed",
                "feature.pattern-optimized-compute-assumed",
                "feature.rectangular-pattern-direction-two-record-assumed",
                "feature.rectangular-pattern-direction-links-native",
                "feature.circular-pattern-axis-links-native",
                "feature.rectangular-pattern-construction-native",
                "feature.design-operand-omitted",
                "feature.design-operand-native",
                "feature.derive-source-version-assumed",
                "feature.body-tail-unbound",
                "feature.pick-state-unstored",
                "feature.body-tail-slot-assumed",
                "feature.consumed-body-slot-assumed",
                "feature.body-design-link-assumed",
                "feature.native-value-omitted",
                "feature.extrude-prologue-unparsed",
                "feature.extrude-wall-block-unparsed",
                "feature.rectangular-pattern-direction-record-disagrees",
                "feature.output-state-chain-unbound",
                "feature.output-body-unbound",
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
                "feature.hole-tapped-diameter-stored",
                "feature.hole-thread-minor-diameter-assumed",
                "feature.hole-taper-tapped-bore-cylindrical",
                "feature.base-feature-null-flag-assumed",
                "feature.base-feature-suffix-run-order-assumed",
                "feature.base-feature-state-body-assumed",
                "feature.fillet-padding-assumed",
                "feature.fillet-run-flag-unread",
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
                "feature.emboss-controls-native",
                "feature.shell-auxiliary-references-native",
                "feature.emboss-prefix-unparsed",
                "feature.emboss-depth-sign-assumed",
                "feature.emboss-scalar-owner-assumed",
                "feature.mesh-source-whole-body-assumed",
                "feature.mesh-cut-side-assumed",
                "feature.mesh-combine-version-assumed",
                "feature.scope-envelope-superseded",
                "parameter.unprojected",
                "parameter.trailer-flag-uninterpreted",
                "parameter.header-flag-uninterpreted",
                "parameter.driven-flag-assumed",
                "parameter.companion-payload-assumed",
                "dimension.frame-interval-assumed",
                "feature.edge-operand-interval-assumed",
                "feature.position-order-assumed",
                "parameter.owner-trailer-flag-uninterpreted",
                "parameter.owner-unstored",
                "parameter.owner-unrecognized",
                "parameter.owner-unparsed",
                "parameter.unit-untyped",
                "material.distance-unit-untyped",
                "material.face-appearance-ambiguous",
                "material.face-appearance-unresolved",
                "material.face-appearance-unread",
                "material.body-appearance-unread",
                "material.body-presentation-version-assumed",
                "material.body-appearance-owner-assumed",
                "parameter.expression-unbound",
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
                "design.sketch-derivation-mode-native",
                "sketch.derivation-undecoded",
                "sketch.spatial-construction-assumed",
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
                "history.state-unread",
                "history.states-unread",
                "history.state-body-omitted",
                "history.kernel-working-body-omitted",
                "history.state-body-consumer-unresolved",
                "history.face-slot-identity-assumed",
                "history.state-tail-assumed",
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
                "feature.extrude-profile-sketch-absent",
                "feature.extrude-surface-profile-assumed",
                "feature.extrude-symmetric-measure-unstated",
                "feature.extrude-auxiliary-selection-native",
                "feature.extrude-face-control-assumed",
                "feature.extrude-target-word-assumed",
                "feature.extrude-target-option-assumed",
                "feature.extrude-through-all-controls-assumed",
                "feature.extrude-side-control-assumed",
                "feature.extrude-prefix-byte-assumed",
                "feature.extrude-shape-target-ordinal-assumed",
                "feature.extrude-opaque-distance-word-assumed",
                "feature.extrude-start-face-absent-assumed",
                "feature.extrude-start-offset-direction-assumed",
                "feature.extrude-direction-by-caps-assumed",
                "feature.extrude-opposed-normal-assumed",
                "feature.extrude-spatial-profile-start-assumed",
                "feature.extrude-target-offset-assumed",
                "feature.extrude-target-direction-assumed",
                "feature.extrude-same-side-shape-assumed",
                "feature.extrude-zero-side-taper-ignored",
                "feature.extrude-tool-taper-assumed",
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
                "feature.profile-shortest-loop-assumed",
                "feature.profile-hole-boundary-inferred",
                "feature.profile-region-hole-inferred",
                "feature.profile-region-division-assumed",
                "feature.profile-transition-region-assumed",
                "feature.profile-parts-outline-assumed",
                "feature.profile-lengthened-line-assumed",
                "feature.profile-line-direction-assumed",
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
                "feature.scale-frame-length-form-assumed",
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
                "xref.occurrence-unplaced",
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
                "geometry.body-map-selectors-ordinal-assumed",
                "geometry.body-link-length-assumed",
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
                "design.body-display-name-assumed",
                "design.body-presentation-owner-unresolved",
                "design.body-physical-material-unresolved",
                "work-plane.display-name-ambiguous",
                "work-plane.display-name-undecoded",
                "writer.integer-as-real",
                "writer.design-record-omitted",
            ]
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            F3dLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    #[test]
    fn feature_side_profile_assumption_is_a_warning() {
        let note = F3dLossCode::FeatureFaceRecipeFeatureSideAssumed.note("profile boundary");
        assert_eq!(note.severity, cadmpeg_ir::report::Severity::Warning);
    }

    #[test]
    fn prior_feature_profile_assumption_is_a_warning() {
        let note = F3dLossCode::FeatureFaceRecipePriorFeatureAssumed.note("profile boundary");
        assert_eq!(note.severity, cadmpeg_ir::report::Severity::Warning);
    }

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in F3dLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert!(note.provenance.is_none());
        }
    }
}
