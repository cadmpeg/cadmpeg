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
use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

cadmpeg_ir::loss_codes! {
/// A stable, machine-readable identifier for one `.sldprt` transfer loss.
///
/// Variants are grouped by the record family whose transfer degraded. The
/// string form (via [`SldprtLossCode::code`]) is the stable contract.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SldprtLossCode {
    /// Part root scalar prefix has no supported class-specific reading.
    MetadataPartRootUnsupported,
    /// A CAM member holds records outside the readers that carry them.
    CamMemberUnsupported,
    /// A member declares a class more than once, so its declaration
    /// selects one record of it.
    CamClassAnchorAssumed,
    /// A stock length exceeds the model range.
    CamStockValueUnsupported,
    /// A declared setup's workpiece-offset record is absent or unreadable.
    CamStockRecordUnread,
    /// Setup frame references and evaluated placement are unread.
    CamSetupFrameNative,
    /// Post data has no NC program to carry it, and its selector words are
    /// unread.
    CamPostNative,
    /// Toolpath classes have unread record counts and extents.
    CamToolpathsNative,
    /// Operation classes have unread order and tool references.
    CamOperationsNative,
    /// Tool classes have unread membership, numbers, and cutter class.
    CamToolsNative,
    /// Crib identity has no typed tool-library record.
    CamCribNative,
    /// The side-face offset order uses the axis-pair reading.
    CamStockSideOrderAssumed,
    /// Machine selection uses the first machine declaration or configuration label.
    CamMachineSelectionAssumed,
    /// Configuration-manager class has no proven scalar roles or serializer.
    MetadataConfigurationManagerOpaque,
    /// Default-property carrier stores its properties in a form the decoder
    /// does not read.
    MetadataDefaultCarrierUnsupported,
    /// Default properties have multiple physical namespace owners.
    MetadataDefaultOwnerAmbiguous,
    /// Saved alias or value identifiers are not unique.
    MetadataDefaultAliasAmbiguous,
    /// Saved property has no represented usable scalar value.
    MetadataDefaultValueUnsupported,
    /// Saved configuration mass properties cannot be compared to active geometry.
    MetadataMassPropertiesNotCompared,
    /// Configuration-property namespace has multiple physical owners.
    MetadataConfigurationPropertyOwnerAmbiguous,
    /// Configuration-property carrier stores its properties in a form the
    /// decoder does not read.
    MetadataConfigurationPropertyCarrierUnsupported,
    /// A configuration-property name states several identifiers or an
    /// identifier that several records have.
    MetadataConfigurationPropertyAliasAmbiguous,
    /// Configuration-property record has no supported literal scalar fact.
    MetadataConfigurationPropertyValueUnsupported,

    /// Active configuration identity does not resolve to exactly one record.
    ConfigActiveIdentityUnresolved,
    /// Active configuration does not resolve to the active geometry partition.
    ConfigActivePartitionMismatch,
    /// The active partition is not chosen: a section the choice needs was
    /// given up.
    ConfigActivePartitionUnread,
    /// Configuration state inferred from geometry without a native definition.
    ConfigInferredWithoutNative,
    /// Configuration-scoped feature-input lane has unresolved configuration id.
    ConfigLaneIdentityUnresolved,
    /// Configuration records share non-unique geometry partition identities.
    ConfigAmbiguousPartition,
    /// Configuration records have empty, duplicate, or colliding names/ordinals.
    ConfigAmbiguousNaming,
    /// Configuration record references missing or repeated bodies.
    ConfigIncoherentBodyRefs,
    /// The configuration pass reached its work cap; later configurations
    /// keep empty projected states.
    ConfigProjectionWorkCapped,
    /// A configuration's stored state has no design evaluation.
    ConfigStateUnstated,
    /// A configuration that is not active has no stored partition.
    ConfigStateNotStored,
    /// The appearances or tessellations on the records of a state that is not
    /// current are not stated.
    ConfigStatePresentationUnstated,
    /// The imported-feature body streams of a configuration that is not
    /// active are not taken into its state.
    ConfigStateImportedBodiesNotTransferred,
    /// Parameter lacks an evaluated scalar or a regenerable finite value.
    ParameterUnevaluated,
    /// Parameter records have empty, duplicate, or colliding names/ordinals.
    ParameterAmbiguousIdentity,
    /// Semantic dimension record is unbound or retains a native subtype.
    PmiDimensionUnbound,
    /// A `PMISemanticDataDB` section reached its parse work cap; later
    /// candidate maps were not read.
    PmiSemanticParseCapped,
    /// SWIFT annotation class has no format-neutral PMI representation.
    PmiSwiftAnnotationUnsupported,
    /// A SWIFT feature walk met a feature only past its depth or work bound;
    /// the targets or nominal values it feeds stay unresolved.
    PmiSwiftFeatureWalkCapped,
    /// A SWIFT diameter has an omitted nominal and no resolved implicit value.
    PmiSwiftImplicitNominalUnresolved,
    /// A SWIFT geometric tolerance has no magnitude of at least 0.
    PmiSwiftToleranceMagnitudeUnread,
    /// A SWIFT geometric tolerance names a datum that does not transfer.
    PmiSwiftDatumSystemUnresolved,
    /// A SWIFT dimension stores a lower deviation above its upper deviation; the two are exchanged.
    PmiSwiftReversedDeviationsAssumed,
    /// A SWIFT position retains a source `ShapeAspect` when its target is unresolved.
    PmiSwiftPositionTargetUnresolved,
    /// Counted spherical-diameter text selects a second sphere by equal radius.
    PmiSwiftSphericalDiameterTargetCountTextEqualRadiusAssumed,
    /// A counted spherical-diameter display has no unique resolved sphere target set.
    PmiSwiftSphericalDiameterTargetUnresolved,
    /// A SWIFT geometric-tolerance display has no established semantic annotation.
    PmiSwiftPresentationUnresolved,
    /// Internal flatness rows use an inferred characteristic convention.
    PmiSwiftInternalFlatnessSymbolAssumed,
    /// A SWIFT presentation archive declares displays that its framing discards.
    PmiSwiftPresentationUnframed,
    /// A SWIFT display selects faces through a one- or two-string in-place document.
    PmiSwiftFaceDocumentLayoutAssumed,
    /// A SWIFT display selects faces through an in-place document whose tail length the file's `swVersion` does not establish.
    PmiSwiftFaceDocumentTailAssumed,
    /// Feature history record has duplicate identity or unresolved references.
    HistoryIncompleteReferences,
    /// Construction order uses Keywords where resolved objects are absent.
    HistoryConstructionOrderAssumed,
    /// One `KeyWords` `id` names history elements of different tags; each element is identified by its tag and `id`.
    HistorySourceIdTagScoped,
    /// The stored marks do not fix the rollback position of the feature tree.
    HistoryRollbackUnread,
    /// A configuration stores states between features that its states
    /// between features do not state.
    HistoryStatesUnread,
    /// The class map of a configuration gives no `moPMarkRecord_c` index that
    /// the class token whose records name the most main-line marks confirms.
    HistoryRollbackMarkClassInferred,
    /// A Keywords root holds an `Application` element, which the native history
    /// keeps and no neutral record holds.
    HistoryApplicationNotTransferred,
    /// An `Application` element nests deeper than the levels the native history
    /// keeps, so the elements below them are not kept.
    HistoryApplicationNestingCut,
    /// A Keywords text holds comments, processing instructions, text with
    /// edge whitespace or namespace prefixes, which the native history does
    /// not keep.
    HistoryXmlNormalised,
    /// A member holds the feature history that an earlier cadmpeg release
    /// wrote into the part, which is not read.
    HistorySummaryIgnored,
    /// A sketch line, circle, or arc handle keeps its marker role because no
    /// geometry was admitted for it, although a curve record stands at its
    /// slot. A handle whose slot holds no curve record states no curve and is a
    /// helper instead.
    SketchHandleUnresolved,
    /// A sketch has no decoded placement frame.
    SketchPlacementUnread,
    /// A sketch line handle keeps its marker role because its two read
    /// endpoints coincide.
    SketchLineDegenerate,
    /// A sketch line keeps the line its marker reading gives although its
    /// `sgSketch` curve record states an arc or another form that gives no
    /// entity.
    SketchArcRecordConflict,
    /// A sketch marker that the marker layouts skip and only its `sgSketch`
    /// record admits gives no entity, because that record gives none in the
    /// sketch.
    SketchMarkerRecordUnread,
    /// A profile-stream sketch that no feature binds repeats the profile
    /// loops of the marker sketch that a sketch feature binds.
    SketchSecondReading,
    /// The marker sketch of a sketch feature stays unbound beside the
    /// profile-stream sketch bound to the feature.
    SketchMarkerReadingUnbound,
    /// The marker sketch of a sketch feature stays unbound beside the
    /// profile-stream sketch bound to the feature and is not read, because
    /// one of its entities has no planar geometry.
    SketchMarkerReadingDropped,
    /// A sketch text the archive walk read is in no sketch the decoder
    /// keeps.
    SketchTextDropped,
    /// A relation point marker whose record form reads a coordinate pair
    /// that holds a nonzero subnormal value gives no relation point.
    SketchPointCoordinatesSubnormal,
    /// A relation point marker gives no relation point where the decode
    /// does not settle its place: no unique fitted marker transform and no
    /// sketch frame place it; or, for a marker that only a list-read record
    /// reaches, the fitted transform and the frame place it more than the
    /// linear resolution apart and a curve end or centre of the sketch or a
    /// vertex or circular-edge centre of the solid marks both places or
    /// neither, or the sketch its feature binds is read from another
    /// feature-input lane.
    SketchRelationPointPlaceUnsettled,
    /// A profile sketch lies on a plane the decoder assumes (open item
    /// DI-73): the plane that the preceding object's or the lane's plane
    /// reference names where neither its own object nor the plane object that
    /// its `sgSketch` plane pointer names gives one, the Top plane its
    /// feature-input reference names, the only frame of its legacy
    /// configuration lane, or the Front lane fallback frame (SF-01).
    SketchPlaneBindingAssumed,
    /// A sketch that reuses another sketch's contours through a contour
    /// chooser the decoder does not read takes every contour of that sketch.
    SketchReuseContoursAssumed,
    /// A geometry-locus curve uses assumed zero-based sketch point-record indices.
    SketchPointRecordIndexBasisAssumed,
    /// A sketch handle takes the arc of its `sgSketch` curve record although
    /// the arc, placed in the sketch, ends off its endpoint point records.
    SketchArcRecordOffChord,
    /// A compact sketch profile failed neutral profile admission.
    SketchProfileRejected,
    /// A closed compact line profile whose stored coordinates cross is kept as
    /// the record states it, in a sketch the document keeps (DI-112).
    SketchProfileCrossingKept,
    /// Sketch geometry uses the feature interval across a picture object (EV-165).
    SketchBitmapOwnershipAssumed,
    /// A curve record of curve type `2` states a spline that gives no
    /// sketch curve: its layout, knots, control points or weights do not
    /// read as a NURBS curve, or the curve does not match its fit and
    /// endpoint point records.
    SketchSplineRecordUnread,
    /// A spline record of curve type `1` states its fit-point list as a class
    /// reference that the lane's class map does not resolve: the decoder reads
    /// the list as a spline list, which the reference does not confirm. The
    /// note names the lane and the record offset.
    SketchSplineListClassAssumed,
    /// A curve record of an `sgSketch` object that no sketch marker stands on
    /// and that writes no object and is no helper gives no sketch curve: its
    /// selector has bit 0 set (open item EV-27), its form does not read, or a
    /// point record it indexes gives no point of the sketch.
    SketchCurveRecordUnread,
    /// A sketch that an extrude or a revolve picks holds no entity: no curve
    /// record of the sketch object gives a curve or a point of the sketch, so
    /// the curves the pick takes are unread. The note names the sketch and the
    /// picking feature.
    SketchRecordsUnread,
    /// A curve record of a sketch's profile heads a word that no reader reads
    /// (`18 00`, `19 00` or `1b 00`): no curve list holds the record, so it is
    /// no helper either, and the curve it states joins no sketch curve (open
    /// item EV-16). The note names the lane, the words and the record offsets.
    SketchRecordHeadUnread,
    /// Native sketch relation has no projected neutral constraint.
    SketchRelationUnprojected,
    /// Native sketch relation is claimed by multiple neutral objects.
    SketchRelationMultiplyProjected,
    /// A sketch dimension of a compound-file lane that no relation-class
    /// declaration claims has an unknown relation class and forms no
    /// relation instance (open item EV-05).
    SketchDimensionClassUnknown,
    /// A sketch dimension of a compound-file lane whose relation-class token
    /// gives it the family and the two sketch points of a kept relation
    /// forms no second relation instance (open item EV-05).
    SketchDimensionRepeated,
    /// Feature retains its native kind without a complete neutral operation.
    FeatureNativeKindRetained,
    /// Split operands after the surface-reference prefix remain native.
    FeatureSplitOperandsUnread,
    /// Split prefix is read as a counted surface-reference list.
    FeatureSplitSurfacePrefixAssumed,
    /// Configuration lanes read different Split prefixes; the fields they disagree on are dropped.
    FeatureSplitSurfacePrefixConflict,
    FeatureImportedHeadLayoutAssumed,
    FeatureImportedTailUnread,
    FeatureImportedOptionsUnread,
    /// A reference surface whose type token is not the imported-surface token is read as an
    /// imported surface.
    FeatureImportedSurfaceAssumed,
    /// A mirrored part's source part, configuration, mirror plane and placement are unread.
    FeatureMirroredPartLinkUnread,
    /// A saved body's source part, configuration and placement are unread.
    FeatureSavedBodyLinkUnread,
    /// An inserted part's source part, configuration and placement are unread.
    FeatureInsertedPartLinkUnread,
    /// Imported base-body readings disagree between lanes or histories, or the feature already holds a value.
    FeatureImportedHeadLaneDisagreement,
    /// The attribute feature has no complete design operation.
    FeatureAttributeNativeRetained,
    /// The sketch-picture feature has no complete design operation.
    FeatureSketchPictureNativeRetained,
    /// The annotations feature has no complete design operation.
    FeatureAnnotationsNativeRetained,
    /// The weldment feature has no complete design operation.
    FeatureWeldmentNativeRetained,
    /// The coincident feature has no complete design operation.
    FeatureCoincidentNativeRetained,
    /// The imported-surface feature has no complete design operation.
    FeatureImportedSurfaceNativeRetained,
    FeatureWrapScalarRetained,
    FeatureWrapInputsUnread,
    /// Net blend references and controls retain their native roles.
    FeatureNetBlendInputsUnresolved,
    /// A classless native feature has no resolved tree role.
    FeatureClasslessRoleUnresolved,
    FeatureSceneRoleAssumed,
    SplitBodyOperandsUnread,
    SplitBodyHeadUnread,
    SplitBodyHeadInferred,
    SplitBodyDocumentsInferred,
    /// A source property is kept over a different decoded split-body value.
    SplitBodySourceValueKept,
    /// Thin revolve dimensions use the wall-length reading; wall controls remain native.
    FeatureThinRevolveRetained,
    /// The length that a thin extrusion gives for the corners of its wall is a native option.
    FeatureThinCornerRadiusRetained,
    /// Native feature-input operation object does not bind uniquely to a feature.
    FeatureInputObjectUnbound,
    /// A solid-body transmit remains in its native feature-input or stock-body section.
    FeatureInputSolidBodyRetained,
    /// A support-face sheet transmit whose faces lie on no plane of a sketch of
    /// the part remains in its native feature-input section (open item DI-129).
    FeatureInputSupportFaceRetained,
    /// The archive walk of a feature-input lane stopped before the stream's
    /// end, so the lane scalars keep no archive parameter class.
    FeatureInputArchiveWalkStopped,
    /// The class-index scan of a configuration's object stream did not reach
    /// the map count its `ResolvedFeatures` stream states, so the archive walk
    /// of the lane did not run.
    FeatureInputClassMapUnreconciled,
    /// A configuration's `ResolvedFeatures` stream does not state the map
    /// count at which its `Config-N` stream ends, and no count it opens at
    /// is confirmed: the stream does not open as a compound-file stream, the
    /// class-index scan of `Config-N` gives no end count, no class tag of the
    /// stream pins a count (the class map reaches the probe counter, the
    /// probe walk stops before such a tag, the tag gives more than 64
    /// candidate counts, no candidate's walk reads past it, two candidates'
    /// walks read equally far, or the resource limits of the candidate walks
    /// refuse them), or the walk from the count stops where the count is not
    /// confirmed. The lane keeps no archive walk.
    FeatureInputMapCountUnstated,
    /// The file states no `swVersion` that selects the object layouts of a
    /// configuration's `ResolvedFeatures` stream, so the archive walk of the
    /// lane does not run.
    FeatureInputArchiveVersionUnstated,
    FeatureBoundingBoxBodyListNative,
    /// A detail cabinet's tail holds a count of display identifiers and two
    /// reals of unread meaning (EV-105).
    FeatureDetailCabinetTailUnresolved,
    /// A scale tail states a body list the interval reader leaves unread.
    FeatureScaleBodiesUnread,
    /// The interval reader reads a scale body list from references that repeat
    /// one class-tag pair.
    FeatureScaleBodiesAssumed,
    /// Multiple walked scale objects carry the same name.
    FeatureScaleNameDuplicate,
    /// The interval reader identifies a class tag as `moScale_c` from the
    /// uniform factor window of its interval, because no source names the
    /// class of that tag.
    FeatureScaleTagAssumed,
    /// A scale interval holds more than one accepted tail, so the interval
    /// states no factors; the stream end states them where the object is the
    /// last declared class and the last named object of its stream.
    FeatureScaleIntervalAmbiguous,
    /// A `Config-N` section of a lane that names `moScale_c` does not read as
    /// a class map and a name stream, so the scale tails it holds stay unread.
    FeatureScaleConfigUnread,
    FeatureArchiveLayoutAssumed,
    /// A fillet or chamfer states edge picks that do not name the sketch
    /// entities generating their faces: a pick that keeps its native
    /// component path, a side face with no unique sketch generator, or a face
    /// whose class has no established role.
    FeatureBlendEdgeGeneratorUnstated,
    /// A surface class cell is assigned by elimination after inline identity joins.
    FeatureSurfaceClassCellAssumed,
    /// Sweep path geometry keeps its native reference after an unreadable record.
    FeatureSweepPathRetained,
    /// A sweep path comes from the one wire-contact body in the sweep object
    /// whose reference, child and complete source record follow it, where the
    /// object stores no class name for that contact.
    FeatureSweepPathContactAssumed,
    /// Sweep controls remain in the native feature record.
    FeatureSweepOptionsRetained,
    /// Unframed spatial sweep path lines with an identifier trailer use their
    /// primary-point roster.
    FeatureSweepPathRosterAssumed,
    /// A sweep path component source follows a u32 header word.
    FeatureSweepPathHeaderAssumed,
    /// Selected path curves form one chain or one cycle whose stored
    /// directions are not already one open chain, or the path is one full circle.
    FeatureSweepPathOrientationAssumed,
    /// A sweep path in a spatial sketch reads the endpoint indices of a curve
    /// record of a curve list as point-record positions, the basis that the
    /// curve lists of a planar sketch establish. No stored result tests that
    /// basis in a spatial sketch (open item EV-27).
    FeatureSweepPathPointBasisAssumed,
    /// A generated solid sweep uses the Merge reading of its Boolean operation.
    FeatureSweepMergeAssumed,
    /// A sweep cross-section comes from the source ID of a section component
    /// source record whose reference word at source +24 holds a feature
    /// identifier, not zero and not `ff ff ff ff` (open item DI-127).
    FeatureSweepSectionSourceAssumed,
    /// A sweep object declares a `moGeneralCurveRef_w` whose child prefix reads
    /// as a component profile and stores a section candidate that states no
    /// class at another offset: the cross-section comes from the declared
    /// reference, and no stored record states which of the two is the section.
    FeatureSweepSectionDeclarationPreferred,
    /// An addressed Draft takes its operand roles from the wrapper order
    /// alone.
    FeatureDraftAddressedRolesAssumed,
    /// A loft keeps sections unread: the loft record has no object identifier,
    /// its section records are unreadable or its configurations disagree on
    /// them, or a section names no unique preceding sketch of the design.
    FeatureLoftSectionsUnresolved,
    /// A loft with three or more sections takes their stored order as the
    /// section order.
    FeatureLoftSectionOrderAssumed,
    /// A sweep or loft names a sketch through a component source record at
    /// child prefix +41, a loft reads a section tail or a guide tail of eight
    /// zero bytes or the component-reference tail, or a sweep reads its section,
    /// or a loft a section or a guide, through the header-word source placement
    /// at prefix +85. No stored surface confirms these forms.
    FeatureComponentSourceFormAssumed,
    /// A chamfer of two distances whose dimension names give no order takes
    /// their record order as the first and the second distance.
    FeatureChamferDistanceOrderAssumed,
    /// A chamfer of several edges states the reference face of one edge, and
    /// the other edges take theirs on the same side of the face they share;
    /// or the reference face rests on the flag byte of the edge alone.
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
    /// A chamfer's surface-identity tail holds the identity reps and edge references that its two
    /// counts list, so the decoder reads the tail in place of the chamfer's edge lead.
    FeatureChamferSurfaceIdentityAssumed,
    /// A loft keeps no guide curves: the loft record has no object identifier,
    /// its section or guide-curve records are unreadable, or its
    /// configurations disagree on them.
    FeatureLoftGuidesUnresolved,
    /// A loft guide names a sketch through a component-profile source record.
    FeatureLoftGuideProfileAssumed,
    /// Extrusion keeps the travel its solid shows against the reversal its
    /// record states, by its flag or by the travel its depth dimension stores.
    FeatureExtrudeReversalContradicted,
    /// Extrusion travels against its profile normal on the reversal flag its
    /// record states alone: no solid that the decoder tests holds or contradicts that
    /// travel.
    FeatureExtrudeReversalAssumed,
    /// An `moICE_c` extrusion that writes form code `11` in every lane and
    /// states its Boolean operation by no type token or trailer is read as a
    /// cut.
    FeatureExtrudeCutAssumed,
    /// An offset reference plane keeps the side its `D1` sign gives: `D1` is a
    /// magnitude, and neither a stored frame of the object nor the point and
    /// normal of its plane-data object states the side.
    FeatureOffsetPlaneSideAssumed,
    /// A reference plane's plane-data object, written as a class token, reads
    /// as a 121-byte matrix frame and as a 97-byte fixed frame with different
    /// axes; the plane takes the matrix frame.
    FeaturePlaneDataMatrixFormAssumed,
    /// An offset reference plane stores a frame, or a point and normal, that
    /// is not the plane the decoder places from its source plane and `D1`.
    FeatureOffsetPlaneFrameConflict,
    /// An offset reference plane takes its distance from the `D1` display: the
    /// decoder reads no value of its `D1` parameter object that the display
    /// shows.
    FeatureOffsetPlaneDistanceDisplayed,
    /// A revolution keeps a stored axis that lies outside the plane the
    /// decoder binds its profile sketch to (DI-85).
    FeatureRevolveAxisOffProfilePlane,
    /// A revolution reads its axis from the tail of an `moLineRef_w` record
    /// whose words before the scalar record are not read, or keeps no axis
    /// from such records (DI-86).
    FeatureRevolveAxisRecordPrefixUnread,
    /// Native edge selection has a refused terminal feature owner.
    FeatureEdgeTerminalUnresolved,
    /// A compact body-path boundary has competing local-ID and tagged-entry spellings.
    FeatureBodyPathAmbiguous,
    /// Face or procedural construction references an untyped support surface.
    GeometryFaceSupportSurfaceUntyped,
    /// The faces on a spindle torus do not select one sheet, so the surface
    /// carries no sheet selection.
    SurfaceTorusSheetUnresolved,
    /// The boundary of the faces on a spindle torus lies outside its tolerance
    /// of both sheets; the nearer sheet is assumed.
    SurfaceTorusSheetAssumed,
    /// A rolling-ball blend face has no solved cache; it keeps its construction.
    GeometryBlendCacheUnsolved,
    /// Edge references an untyped support curve carried opaque.
    GeometryEdgeSupportCurveUntyped,
    /// A bounded wrapper states a parameter outside the domain of its closed intersection chart; the chart parameter repeats with the domain period.
    GeometryChartSeamCrossingAssumed,
    /// Tolerant edge has no curve because its fin geometry is not read.
    GeometryTolerantEdgeCurveUnread,
    /// Referenced POINT records have conflicting complete frames.
    GeometryPointRecordAmbiguous,
    /// Compact curve records of one attribute disagree on orientation, so an
    /// edge on that curve has no range.
    GeometryCurveMarkerConflict,
    /// A derived pcurve parameter has multiple geometric candidates.
    GeometryPcurveAmbiguous,
    /// A NURBS surface solver exhausted its local work cap; the derived pcurve is skipped.
    GeometrySurfaceSolverWorkCapped,
    /// A spline carrier's pole and weight lanes do not pair.
    GeometrySplineLanesUnpaired,
    /// A framed Parasolid node family that holds model content and has no
    /// neutral transfer: part structure (BC-09), a procedural carrier
    /// (GC-52), or a helix form (GC-53).
    GeometryFamilyNotTransferred,
    /// A carrier record states values that construct no neutral carrier, or
    /// no emitted face, edge, or construction references it (GC-54).
    GeometryCarrierNotTransferred,
    /// A carrier transfers under an assumption about an undocumented value.
    GeometryCarrierAssumed,
    /// A surface curve has no serialized parameter-space carrier.
    GeometryPcurveNotTransferred,
    /// A bounded geometry completion phase stopped at its work limit.
    GeometryCompletionBudgetExhausted,
    /// The Parasolid schema declares a base whose field lists are unestablished.
    KernelSchemaBaseUnestablished,
    /// Edges whose trim limits miss their vertices take the range the vertices give on their curve.
    TopologyEdgeIntervalReanchored,
    /// Edges on an intersection chart keep trim limits at the chart points closest to vertices that lie off the chart.
    TopologyEdgeIntervalOffChart,
    /// Edges whose trim limits bind to no range keep their curve without one.
    TopologyEdgeIntervalDropped,
    /// A neutral carrier uses an approximate intersection or fitted cache
    /// coarser than the linear resolution (`sldprt.md` §7).
    GeometryCarrierApproximated,
    /// An intersection curve names a terminator record that its stream does
    /// not hold; the chart endpoint stands for the exact end.
    GeometryIntersectionTerminatorAbsent,
    /// A Parasolid attribute row or field does not resolve.
    MetadataAttributeUnresolved,
    /// A source attribute leaves out the control characters that its text holds.
    HeaderControlsOmitted,
    /// Current face records carry conflicting or incoherent color bindings.
    AppearanceFaceColorUnresolved,
    /// Appearance assignments have no unambiguous `DisplayLists` target.
    AppearanceAssignmentUnresolved,
    /// Native appearance ownership, state, or precedence has no unique scope.
    NativeAppearanceScopeUnresolved,
    /// A face-scope appearance states its colour on the one face its identity
    /// object names, and that face stores no colour to confirm the join.
    AppearanceFaceTargetAssumed,
    /// `DisplayLists` tessellation does not resolve to its B-rep face owner: no
    /// support carries every table position alone, and neither the stored face
    /// key nor the bounded-face relation selects one face among the supports
    /// that do (open item AL-12).
    TessellationFaceOwnershipUnresolved,
    /// Surface-owner assignment ran out of its local work cap.
    TessellationOwnerWorkCapped,
    /// Display-face tables carry conflicting reused class tags, so the
    /// persistent join is withheld.
    TessellationReusedTagAmbiguous,
    /// `DisplayLists` meshes transferred without B-rep geometry ownership.
    TessellationDisplayWithoutGeometry,
    /// No body record links up with the faces; a body hierarchy was derived.
    TopologyBodyHierarchyDerived,
    /// A face keeps the loops before a loop that is missing, names no face, or
    /// another face owns.
    TopologyLoopChainCut,
    /// Current typed ownership nodes are absent from the decoded topology.
    TopologyOwnershipWithheld,
    /// A body stream holds FACE records, and no face of it is emitted.
    TopologyFacesNotEmitted,
    /// Invalid FACE sense uses the forward reading.
    TopologyFaceSenseInvalid,
    /// The region has both proven and unresolved shell roles.
    TopologyShellRoleUnstated,
    /// A shell edge has fewer or more than two coedge uses.
    TopologyShellEdgeUnpaired,
    /// Referenced FIN records have conflicting complete frames.
    TopologyFinRecordAmbiguous,
    /// A canonical edge whose FIN record is an unwalked boundary dummy lacks
    /// reciprocal partner corroboration of both ring-order endpoints, or a
    /// mutual twin FIN contradicts the ring-order endpoint.
    TopologyFinPartnerUnresolved,
    /// A loop whose FIN backward links close the ring holds a FIN forward
    /// link that names no reciprocal same-loop backward link. The ring
    /// follows the backward links, and the presence of a forward link on
    /// every FIN alone makes the loop forward linked.
    TopologyFinLinkUnpairedAssumed,
    /// Referenced LOOP records have conflicting complete frames.
    TopologyLoopRecordAmbiguous,
    /// Referenced VERTEX records lack a complete owner-verified frame or IR-supported tolerance.
    TopologyVertexRecordUnresolved,
    /// Topology, wire, or coedge-local material has no neutral transfer.
    TopologyNotTransferred,
    /// FIN pcurves whose support surface does not evaluate at the pcurve ends attach by the FIN reference alone.
    TopologyFinPcurveIncidenceAssumed,
    /// A NURBS edge's vertex range is off its bound surface; no pcurve is derived.
    TopologyPcurveCarrierOffSurface,
    /// Parasolid B-rep geometry was not transferred (no resolved stream).
    GeometryParasolidNotTransferred,
    /// Mesh bodies whose facet geometry remains unresolved.
    GeometryMeshBodyNotTransferred,
    /// Imported-feature body streams of the active configuration that do not
    /// decode or that the decode does not take.
    GeometryImportedBodiesNotTransferred,
    /// A body's stored `res_linear` states no linear precision
    /// (`parasolid.md` §4).
    BodyResolutionInvalid,
    /// A body whose BODY node does not read states no `res_linear`, and the
    /// part tolerance does not count it (`parasolid.md` §4).
    BodyResolutionUnread,
    /// B-rep topology graph was not built for this file.
    TopologyGraphNotTransferred,
    /// Materials, tessellation, and metadata were not transferred.
    MaterialMetadataNotTransferred,
    /// No Parasolid partition/deltas stream was located in the container.
    ContainerNoParasolidStream,
    /// The legacy Parasolid zlib probe stopped at its work limit in a section.
    ContainerParasolidProbeCapped,
    /// The compound document admits a noncanonical CFB encoding that every
    /// stream it names is read past.
    ContainerNoncanonical,
    /// The u32 count before the implode member of a configuration body
    /// stream differs from the length the member explodes to (spec §1).
    ContainerBodyCountMismatch,
    /// Preserved source image required for a byte-exact write was unavailable.
    SourcePreservedImageUnavailable,
    /// The source dialect identity is not verified.
    ///
    /// Charged when the primary-layer [`crate::dialect`] match is
    /// `Admission::Residual` (no usable declared identity); when a row
    /// selected from `_MO_VERSION_<n>` storage names is retained while a
    /// given-up section can hold a different `swVersion` declaration; and once
    /// for each storage-name version that disagrees with another storage name
    /// or with `swVersion`. A residual `unknown` row is the absence of a
    /// declared identity, so the pair (`sldprt:unknown`, `Admitted`) is
    /// unreachable.
    SourceDialectUnverified,
    /// An embedded Parasolid schema has no declared grammar and was recovered as residual.
    KernelDialectUnverified,
    /// An embedded Parasolid stream declares a direct schema without
    /// established field lists, and its nodes frame with an assumed list set.
    KernelSchemaFieldsAssumed,
    /// Two embedded kernel carriers resolved to one dialect-layer identity.
    DialectLayerCollision,
    /// The selected write target differs from the same-format source dialect.
    /// Export omits records named by the counted loss message.
    WriterShellWireTopologyOmitted,
    /// Export omits records named by the counted loss message.
    WriterCoedgePcurveUsesOmitted,
    /// Export omits records named by the counted loss message.
    WriterSphereSeamCurvesOmitted,
    /// Export omits records named by the counted loss message.
    WriterAppearanceBindingsOmitted,
    /// Export omits records named by the counted loss message.
    WriterAttributesOmitted,
    /// Export omits records named by the counted loss message.
    WriterUnboundAppearancesOmitted,
    /// Export writes no `SWObjects` material for the appearances or bodies
    /// named by the counted loss message.
    WriterMaterialsOmitted,
    /// Export omits records named by the counted loss message.
    WriterTessellationMetadataOmitted,
    /// A PMI mesh is not written.
    WriterPmiMeshOmitted,
    /// Semantic regeneration omits native cache or directory-padding bytes.
    WriterNativeEnvelopeAuxiliaryOmitted,
    /// Export writes the unit code in a generated `Units` member that no
    /// `SolidWorks` file is known to hold.
    WriterUnitsMemberGenerated,
    /// Export writes as zero bytes the native skeleton's byte runs whose fields `sldprt.md`
    /// does not lay out.
    WriterNativeSkeletonUnlaidRuns,
    /// Export writes a generated part without the native skeleton.
    WriterNativeSkeletonOmitted,
    /// Export leaves out the named native streams of the generated part.
    WriterNativeStreamsOmitted,
    /// Export writes a native extrusion with no face references and a zero bounding box.
    WriterNativeBodyIdentityOmitted,
    /// Export generates partitions with no producer or persistent-id
    /// attribute, so feature outputs and face and body names are not written.
    WriterProducerAttributesOmitted,
    /// Export writes the named native sketches of one circle about the origin with a
    /// coincidence of the circle's centre and the origin point that the document does not state.
    WriterNativeSketchOriginRelationAdded,
    /// Export writes the named configurations with a name or partition index it assigned.
    WriterConfigurationIdentityAssigned,
    /// Export omits the named bodies.
    WriterBodiesOmitted,
    /// Export omits the named faces, whose surface has no record.
    WriterFacesOmitted,
    /// Export writes the named edges without their curve, which has no record.
    WriterEdgeCurvesOmitted,
    /// Export writes the named faces without their name.
    WriterFaceNamesOmitted,
    /// Export writes the named bodies without their name.
    WriterBodyNamesOmitted,
    /// Export writes the named appearances with their name and base colour only.
    WriterAppearanceFieldsOmitted,
    /// Export omits the named subdivision surfaces.
    WriterSubdOmitted,
    /// Export writes the named configuration active, where the document states none or several.
    WriterActiveConfigurationAssumed,
    /// Export writes no history record for the named design records.
    WriterFeaturesOmitted,
    /// Export does not write the named records of the design.
    WriterDesignRecordsOmitted,
    /// Export writes the sketches without the named constraints.
    WriterSketchConstraintsOmitted,
    /// Export bounds the named edges by their vertices, without their range.
    WriterEdgeRangesOmitted,
    /// Export omits the named PMI annotations.
    WriterPmiOmitted,
    /// Export writes the named approximation caches as exact carriers, without
    /// the fit tolerance they state.
    WriterCacheTolerancesOmitted,
    /// Export writes the named faces with a loop whose coedges do not meet end
    /// to end, which the ring order cannot state.
    WriterFaceLoopsUnchained,
    /// Export writes the named features without a construction field their
    /// SLDPRT record has no field for.
    WriterFeatureFieldsOmitted,
    /// Export writes the named Keywords records with U+FFFD in place of each
    /// character XML 1.0 does not allow.
    WriterKeywordsCharactersReplaced,
    /// Export writes the text items and dimension values of the named
    /// Keywords records without their edge whitespace, and leaves out text
    /// items that hold only whitespace, which the reader does not keep.
    WriterKeywordsTextTrimmed,
    /// Export writes the named Keywords features under the `Feature` tag, or
    /// leaves out the named Keywords elements with their subtrees, because XML
    /// cannot hold the tag or the reader reads it as another record.
    WriterHistoryNameNotWritten,
    /// A regenerated Keywords text cannot be built or is refused by the
    /// reader, so the source member, or the retained source blocks of the
    /// member, are written in its place, or no member is written.
    WriterHistoryRegenerationRefused,
    /// An edit cleared a decoded extrusion reversal, and the writer cleared
    /// the flag in a lane outside the active configuration.
    WriterExtrudeReversalConfigurationCleared,
    /// A source record states a property whose key holds no non-whitespace
    /// character, so the property cannot be keyed and is not transferred.
    SourcePropertyKeyBlank,
    /// An assembly document carries no readable component tree, so no
    /// occurrence, placement, or component reference is transferred.
    AssemblyStructureNotTransferred,
    /// Assembly mate records are not transferred; a stopped mate list
    /// transfers its leading records.
    AssemblyMatesNotTransferred,
    /// A fact of a mate list is not read: a record, its class, a field, a
    /// value or the occurrence of a component name.
    AssemblyMateUnread,
    /// The dimension flip of a distance or angle mate is read on an assumed
    /// meaning of its word.
    AssemblyMateFlipAssumed,
    /// A joint picks a face by the surface string its mate stores, and no face
    /// of a decoded body is resolved.
    AssemblyJointFacesUnresolved,
    /// A joint feature of a mate has a connector that picks no resolved
    /// entity of an occurrence: its mate object is not walked, its component
    /// does not resolve, or its entity kind is not read.
    AssemblyMateConnectorUnresolved,
    /// A joint feature of a mate applies an assumed reading of its mate: the
    /// roles of a width mate's entities, or the symmetry plane of a
    /// symmetric mate.
    AssemblyMateReadingAssumed,
    /// A joint feature of a limit mate states no bounds: the record fields
    /// that hold the bounds are not read.
    AssemblyMateLimitsUnread,
    /// A joint feature of a mate states no value for a stored mate value
    /// that is not read: a gear ratio, or the sense of alignment word `0`
    /// between two planes or two axes.
    AssemblyMateValueUnread,
    /// Assembly occurrences reference component documents that the decoder
    /// does not open.
    AssemblyComponentsExternal,
    /// Virtual components stored inside the assembly document whose bodies are
    /// not transferred: the document is absent, its section gives no decoded
    /// body, or its section shares a name with another.
    AssemblyVirtualComponentsNotTransferred,
    /// A component instance has no valid identity, placement, or component
    /// model; the instance is omitted.
    AssemblyPlacementUnresolved,
    /// Assembly configurations other than the active one are not transferred.
    AssemblyConfigurationsNotTransferred,
    /// The display data does not give each placement that the assembly solves
    /// inside a flexible occurrence.
    AssemblyFlexiblePlacementsNotTransferred,
    /// Component documents embedded in the assembly document are not decoded.
    AssemblyEmbeddedDocumentsNotTransferred,
    /// A component mirror feature is stated without its operands.
    AssemblyMirrorNotTyped,
    /// A linked assembly keeps its document identity only in native records.
    AssemblyDocumentLinkNative,
    /// A linked assembly's document identity is not read.
    AssemblyDocumentLinkUnread,
    /// Design features whose operation the decoder typed in its own records
    /// state their family without operands.
    DesignFeatureUnresolved,
    /// A native operation value cannot be stated in the design layer.
    DesignNativeValueOmitted,
    /// The flat-pattern fixed face is not resolved.
    DesignFlatPatternFixedUnread,
    /// The allowance form or its parameter is unresolved.
    DesignSheetAllowanceUnread,
    /// Template body selection, bend side, relief and remaining settings are unread.
    DesignSheetTemplateFieldsUnread,
    /// A sheet-metal base flange stays native.
    DesignSheetWallUnread,
    /// A sheet-metal base flange is typed from its side word alone: its first
    /// tail flag word is unread (EV-23).
    DesignSheetWallFirstFlagUnread,
    /// A sheet-metal edge flange stays native.
    DesignSheetFlangeUnread,
    /// A neutral flange retains unread relief settings in its native record.
    DesignSheetFlangeReliefUnread,
    /// A sheet-metal template states both `Thickness` and `Dicke`; the
    /// decoder binds `Thickness` and leaves `Dicke` unbound.
    DesignSheetThicknessNameConflict,
    /// A Convert to Sheet Metal stays native, or holds operands the decoder
    /// does not read.
    DesignSheetConvertUnread,
    /// A sheet-metal feature states its source kind, as no stored file settles its operands.
    DesignSheetKindNative,
    /// A break corner retains native operands because its corners, size or shape are unproven.
    DesignSheetBreakCornerUnproven,
    /// A display folder spans the folded and flat histories.
    DesignFlatPatternFolderSplit,
    /// User datums state neither what they follow nor their geometry: the
    /// decoder reads neither from their records.
    DesignDatumUnresolved,
    /// A feature folder holds no timeline member, or its members do not
    /// remain in one run in regeneration order. CADIR states a folder over a
    /// run of members only (open item DI-134).
    DesignFolderDropped,
    /// A stored producer falls outside the shared CADIR timeline position.
    DesignStateNameNative,
    /// Parameters whose literal and value are their dimension's displayed
    /// number, which Keywords rounds to the display precision.
    DesignParameterDisplayRounded,
    /// Parameters whose dimension text is a bare number and that hold no
    /// value: no record types the dimension or binds it to a stored value,
    /// or the part's length unit is not read.
    DesignParameterValueUnread,
    /// Model parameters whose owner is a feature-tree node outside the
    /// timeline (the annotations node, a detail folder), which no design
    /// feature restates, state no design parameter. The record's own fields
    /// state no parameter and carry no note (open item DI-133).
    DesignParameterOwnerOutsideTimeline,
    /// Configurations of a part whose active configuration does not resolve
    /// to one of them state no design configuration: a scope with
    /// configurations names its active one.
    DesignConfigurationActiveUnread,
    /// Bodies that the geometry of a part whose feature tree holds no
    /// feature holds outside the active configuration's bodies are unproduced
    /// bodies of its scope: a scope with no root container has no position
    /// for the stored state of a configuration that is not active.
    DesignConfigurationStateUnplaced,
    /// A body outside the current state has no resolved configuration
    /// evaluation and is retained as an unproduced scope body.
    DesignConfigurationBodyUnplaced,
    /// The suppression of a feature in a configuration is not read: the
    /// configuration has no lane, the lane holds no feature object of the
    /// feature, the object's block holds an input written in place whose
    /// flag the archive walk does not read, or the flag is other than
    /// `0` or `1` (DI-110). The feature keeps the base
    /// suppression there: the active configuration's lane flag, else the
    /// feature tree's (spec §5.11).
    DesignConfigurationSuppressionUnread,
    /// A feature that the feature tree states suppressed has the flag `0` in a
    /// configuration's lane. The feature keeps the feature tree's suppression.
    DesignSuppressionLaneDisagreement,
    /// Features whose definition or sketch is not stated as the lane of a
    /// configuration states it. A part
    /// whose only lane is of such a configuration states its definitions.
    DesignConfigurationDefinitionUnstated,
    /// A body's last modifying feature (`LAST_BODY_MODIFYING_FEATURE_ID`),
    /// which no name of the body's faces states, is not stated: CADIR types
    /// no last modifying feature of a body (open item DI-135).
    DesignBodyModifierUnstated,
    /// A configuration parameter sample lacks a stated expression or identity.
    DesignConfigurationParameterUnread,
    /// Features under a feature-tree node outside the timeline (the
    /// annotations node, a lights folder) state no design feature.
    DesignFeatureOutsideTimeline,
    /// Reference-dimension parameters of the model that no sketch dimension
    /// of the design binds state no design parameter: a `Driven` parameter
    /// is bound by its dimension (§5.12).
    DesignParameterReferenceUnbound,
    /// Parameters whose text is one reference to a parameter whose kind
    /// differs or is not read, and whose unit-blind tree does not type or is
    /// not confirmed by the document's values, hold the text and state no
    /// dependency on the parameter it names.
    DesignParameterReferenceAsText,
    /// Extrudes whose blind depth is bound to their record's only dimension,
    /// whose name is neither `Depth` nor `D1`.
    DesignExtrudeDepthAssumed,
    /// Extrudes whose Boolean operation is the subtraction that form code 1
    /// or 5 of their `moICE_c` object states on most objects; objects that
    /// add material can also store those codes.
    DesignExtrudeOperationAssumed,
    /// Thin cuts that subtract by their class, where their object writes no
    /// operation or that of a join.
    DesignThinCutOperationAssumed,
    /// Extrudes that start on their profile plane where no start object of
    /// their feature-input object has its written form.
    DesignExtrudeStartAssumed,
    /// Dimensions whose kind is the parameter class a compound-file lane's
    /// own declarations alone give their scalar's class token, which assumes
    /// the token is the lane's own.
    DesignParameterClassAssumed,
    /// Length and angle dimensions whose value is the real of the scalar
    /// under their name that shows their display, where no record states a
    /// parameter class of that scalar that the decoder reads and that real
    /// shows the display in more than one class reading.
    DesignParameterClassUnread,
    /// Declaration-order hop classes contradict the face-list join.
    DesignHopClassJoinContradicted,
    /// Dimensions whose scalars' parameter classes the decoder's class
    /// sources name differently, and whose length the equation manager's
    /// stored value gives where their display shows it.
    DesignParameterClassesDisagree,
    /// Equation-manager lines that the decoder does not read into the
    /// expression of the parameter they assign.
    DesignEquationUnread,
    /// Parameters whose equation-manager line is stated as `SolidWorks`
    /// source text.
    DesignEquationSource,
    /// Sketch curves stated construction because their curve record has
    /// state `0`, read as a curve outside the profile.
    DesignSketchConstructionAssumed,
    /// Typed extrudes whose `Sketch` pick's closed regions differ from the
    /// profile loops read from the stored records.
    DesignExtrudeProfileDiffers,
    /// Extrude draft angles whose taper sense is not established.
    DesignExtrudeDraftSenseUnread,
    /// Extrude face offsets whose sense is not established (open item DI-130).
    DesignExtrudeOffsetSenseUnread,
    /// Features whose object names their bodies and stores feature-local body
    /// identifiers or body paths beside them, read as naming the same bodies.
    DesignBodySelectionAssumed,
    /// Holes whose object names the bodies that they cut and stores further
    /// feature-local body identifiers after them. The identifiers stay native
    /// text: what they name beside those bodies is unread.
    DesignHoleBodyIdentifiersNative,
    /// Sweeps whose section is taken to follow the path without a twist, as no
    /// field that states the law is known.
    DesignSweepLawAssumed,
    /// Holes whose scope names its bodies by identifiers alone, read as chains
    /// from the last feature that changed a body back to the one that made it.
    DesignHoleBodyChainAssumed,
    /// Body deletions without a compact mode field that are taken to delete
    /// their selected bodies, as no other field states whether they keep them.
    DesignBodyRetentionAssumed,
    /// Extrudes of two directions whose second direction is blind and has no
    /// dimension, read as ending on the start plane.
    DesignExtrudeSecondDepthAssumed,
    /// Extrudes whose depth dimension stores a first-direction travel that
    /// states the side opposite to their reversal flag.
    DesignExtrudeReversalTravelDiffers,
    /// An extrusion names a direction and the profile normal does not give the
    /// side: it is read along the vector of the reference, or against it
    /// where its reversal word is `1`.
    DesignExtrudeDirectionSideAssumed,
    /// Extrudes along a named direction that start at a plane whose offset is
    /// stored along the profile normal: it is stated as the offset along the
    /// direction.
    DesignExtrudeStartOffsetNormal,
    /// Extrude end limits that no end condition, depth or compact end spec
    /// states.
    DesignExtrudeTerminationUnread,
    /// Operands that a feature's record states and the operation leaves
    /// unstated.
    DesignOperandUnread,
    /// Pattern operand without a neutral interpretation.
    DesignPatternSeedsUnread,
    /// Pattern operand without a neutral interpretation.
    DesignPatternAxisUnread,
    /// Pattern operand without a neutral interpretation.
    DesignPatternCountUnread,
    /// Pattern operand without a neutral interpretation.
    DesignPatternAngleUnread,
    /// Pattern operand without a neutral interpretation.
    DesignPatternSpacingNative,

    /// An extrusion has no resolved profile sketch or region selection.
    DesignExtrudeProfileUnresolved,
    /// Operands that a feature picks by a native name alone.
    DesignOperandNative,
    /// Operands of another document of the assembly, whose geometry the part backs up with the
    /// reference.
    DesignInContextCopyUnread,
    /// Dimensions of a `Config-N` stream whose sketch follows from the order of the object numbers.
    DesignParameterOwnerAssumed,
    /// References to another document that read the configuration name of their chain as the
    /// configuration of the assembly.
    DesignInContextConfigurationAssumed,
    /// A body split is taken to keep every piece.
    DesignSplitPiecesAssumed,
    /// A fillet that names no `D1` among its dimensions states its radius in
    /// its one dimension that is not the conic ratio.
    DesignFilletRadiusFromRemaining,
    /// Hole starts that no stored result confirms as the start face: the datum
    /// plane that the placement sketch names, and a face reference of that
    /// sketch that the decoder cannot measure against the placement. A face
    /// that the decoder measures against the placement, and the face that the
    /// single surface selection of the sketch names, state no loss
    /// (`sldprt.md` §2).
    DesignHoleStartAssumed,
    /// A hole start that a stored face list names on more than one face. Of
    /// the faces that carry the list the face of least identity supplies the
    /// start: the faces of the input state the current body still holds on the
    /// placement sketch's plane, or else the faces of one body of the current
    /// geometry that no feature after the hole made.
    DesignHoleStartLeastFace,
    /// A hole start whose list the input state names on no face of the
    /// placement sketch's plane. The faces of one body of the current geometry
    /// that carry the list on that plane supply the start, and no feature
    /// after the hole made one of them.
    DesignHoleStartCurrentFace,
    /// A hole start whose stored face list one face of the current body holds
    /// on the placement sketch's plane, read from the hole's input state: that
    /// face supplies the start. The input state can carry the list on more
    /// than one face, and the current body can keep one of them.
    DesignHoleStartStateFace,
    /// A hole start read from the plane of the placement sketch, which states
    /// no surface selection and no walked face: the one face of the stored body
    /// that lies on that plane supplies the start.
    DesignHoleStartPlaneFace,
    /// A hole start read from the points of a 3D position sketch, which states
    /// no placement plane: the one planar face of the stored body that holds
    /// every point of that sketch supplies the start.
    DesignHoleStartPointFace,
    /// Hole positions at which the stored solid shows no face of the hole.
    /// Where the faces of the hole pass through each point that no curve of
    /// the position sketch uses, and through no other point, those points are
    /// the positions. Otherwise every point of the sketch stays a position.
    DesignHolePositionsWitnessed,
    /// Holes whose position sketch holds a point record of selector 0 and
    /// point type 0 that the design leaves out, read as no position of the
    /// hole.
    DesignHolePointTypeAssumed,
    /// Pattern seeds named by the copy identities of their faces. The roster
    /// can lack seeds and can name features that are not seeds.
    DesignPatternSeedsFromCopies,
    /// Pattern seeds named by the hops that the copy faces wrap, where a copy
    /// face names a producer that no single earlier history record carries:
    /// the roster omits that entry.
    DesignPatternSeedsPartlyNamed,
    /// Pattern seeds named by the producers that the copy faces wrap. A copy
    /// face can name a feature that is not a seed: the copy faces of a seed
    /// that is itself a pattern or a mirror also wrap the hops of the features
    /// that the seed's copies repeat.
    DesignPatternSeedsFromCopyFaces,
    /// Circular patterns whose stored copies contradict the axis that their
    /// objects state: the axis keeps its reference and no value.
    DesignPatternAxisContradicted,
    /// Circular patterns whose stored copies contradict the axis that their
    /// objects state and place a parallel axis: the axis runs through the
    /// centre about which the copies stand.
    DesignPatternAxisFromCopies,
    /// Planar surfaces whose interval stores no edge selection: their two
    /// defining component paths supply the boundary, which no stored result
    /// tests.
    DesignPlanarBoundaryDefiningPaths,
    /// Surface extensions whose method rests on whether they make faces of
    /// their own.
    DesignExtensionMethodAssumed,
    /// Scales whose center word the decoder reads as the centroid or the
    /// model origin. Both readings are assumed.
    DesignScaleCenterAssumed,
    /// Typed extrudes whose sketch holds no profile curve, so their `Sketch`
    /// pick takes no region.
    DesignExtrudeSketchEmpty,
    /// Typed extrudes whose `Sketch` pick's closed regions the decoder did
    /// not compare with the stored profile loops.
    DesignExtrudeProfileUnchecked,
    /// Sketch circles built from a dimension record that the design leaves
    /// out or states construction. A circle that exactly one stored circle or
    /// arc of its sketch states, which every relation naming the circle names
    /// instead, charges nothing (open item DI-83).
    DesignSketchDimensionCircle,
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
    /// Sketch records that state a helper (a text record, a point record
    /// whose selector has bit 0 set, a line, arc or circle record of selector
    /// 1, 5, 8 or 13, a point record of type 2, 6, 8 or 19, or a point record
    /// of selector 0 and point type 0), and the points the decoder derived on
    /// such records, that the design leaves out with the value they state.
    /// Such a record leaves where no profile loop uses it, no feature or name
    /// names it, and every relation that names it has no value and names only
    /// records that leave. A point record whose place a curve that stays
    /// states as its start, end or center is no such loss, and neither is one
    /// whose place a point entity of the sketch states: that curve or that
    /// point states the place. Nor is a point the decoder built on such a
    /// record, which the source states no record of. A point of type 6 or 8
    /// stays where an operation that keeps the type picks its whole sketch,
    /// and a helper curve where a rib, a sweep, a sheet metal flange or an
    /// operation with a thin-wall or sheet result does.
    DesignSketchHelperLeftOut,
    /// A helper point record that stays a point of its sketch, which holds no
    /// separate sketch point for such a record: a relation with a value or
    /// another part of the design names it, a relation without a value names
    /// it together with an entity that stays, or a feature that picks its
    /// sketch as a whole keeps its point type.
    DesignSketchHelperPointStated,
    /// A helper curve that stays a curve of its sketch, which holds no
    /// separate curve for such a record: a relation names it, or a feature
    /// that takes open curves picks its sketch as a whole.
    DesignSketchHelperCurveStated,
    /// A line that the decoder builds for a relation leaves the design for a
    /// line record of the sketch that runs between the same points, and the
    /// relations that name the built line name the line record.
    DesignSketchBuiltLineFolded,
    /// Sketch relations with no typed relation of their operands and value:
    /// the design states their native form, which keeps the type code or the
    /// dimension class, the flag, each operand's class tag, slot and record,
    /// and the stored value, and loses the typed relation. Open item EV-256
    /// states what settles the type table, and open item EV-258 what makes an
    /// operand resolve to no entity of its sketch.
    DesignSketchRelationNative,
    /// Sketch entities with no planar curve, stated by their native kind
    /// with no solved curve.
    DesignSketchEntityNative,
    /// A block instance has no complete sketch entity projection.
    DesignSketchBlockInstanceNative,
    /// Sketch texts drop the glyph outlines they store; a writer
    /// regenerates them from the font.
    DesignSketchTextOutlineDropped,
    /// Sketch texts state no layout and no anchor: they run along a path
    /// whose curve the decoder does not resolve, or their position does not
    /// project.
    DesignSketchTextUnplaced,
    /// Sketch texts store a position off the sketch plane: their anchor is
    /// its first two coordinates.
    DesignSketchTextOffPlane,
    /// Sketch texts state no font or no cap height: their character format
    /// is the document's, one written earlier, or a point size.
    DesignSketchTextStyleUnread,
    /// Sketch dimensions that bind no parameter of the design: they state
    /// the value their parameter record stores, or no value.
    DesignSketchDimensionUnbound,
    /// Typed revolves whose axis picks the line of their profile sketch that
    /// lies on the stored axis; the decoder does not read which entity the
    /// record's axis reference names.
    DesignRevolveAxisLineInferred,
    /// Typed revolves whose axis picks the line of their profile sketch that
    /// lies on the stored axis, where the line that the axis reference names
    /// by its position among the sketch's line records does not lie on it.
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
    /// Typed revolves whose `Sketch` pick's closed regions differ from the
    /// profile loops read from the stored records.
    DesignRevolveProfileDiffers,
    /// Typed revolves whose `Sketch` pick's closed regions the decoder did
    /// not compare with the stored profile loops.
    DesignRevolveProfileUnchecked,
    /// Revolves whose solid depends on the turn sense, a partial turn on one
    /// side or a two-sided turn, whose decoded axis turns about the axis
    /// direction their record stores, reversed where their record's reverse
    /// byte is `1`.
    DesignRevolveSenseAssumed,
    /// Revolves with a second angle and no end condition that are taken to turn both ways.
    DesignRevolveSecondAngleAssumed,
    /// Typed reference planes whose frame comes from their mid-plane
    /// constraint: their origin and x axis are a frame the decoder
    /// constructs on the plane.
    DesignDatumPlaneAxisConstructed,
    /// Typed reference planes with an angular `D1` whose x axis is the
    /// u-axis of their angular frame; offset planes on them can store
    /// another u-axis for it (open item DI-82).
    DesignDatumPlaneAxisAngled,
    /// Offset reference planes whose support is the face that their object
    /// names, where the solid holds no face of that list to confirm it.
    DesignDatumSupportAssumed,
    /// Fillet or chamfer edges selected by generated identity that carry no
    /// source curve or midpoint geometry.
    DesignBlendEdgeGeometryUnavailable,
}
}

impl SldprtLossCode {
    /// The stable string identifier. This is the gating contract.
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
            Self::SketchCurveRecordUnread => "sketch.curve-record-unread",
            Self::SketchRecordsUnread => "sketch.records-unread",
            Self::SketchRecordHeadUnread => "sketch.record-head-unread",
            Self::SketchHandleUnresolved => "sketch.handle-unresolved",
            Self::SketchPlacementUnread => "sketch.placement-unread",
            Self::SketchLineDegenerate => "sketch.line-degenerate",
            Self::SketchArcRecordConflict => "sketch.arc-record-conflict",
            Self::SketchMarkerRecordUnread => "sketch.marker-record-unread",
            Self::SketchSecondReading => "sketch.second-reading",
            Self::SketchMarkerReadingUnbound => "sketch.marker-reading-unbound",
            Self::SketchMarkerReadingDropped => "sketch.marker-reading-dropped",
            Self::SketchTextDropped => "sketch.text-dropped",
            Self::SketchPointCoordinatesSubnormal => "sketch.point-coordinates-subnormal",
            Self::SketchRelationPointPlaceUnsettled => "sketch.relation-point-place-unsettled",
            Self::SketchPlaneBindingAssumed => "sketch.plane-binding-assumed",
            Self::SketchReuseContoursAssumed => "sketch.reuse-contours-assumed",
            Self::SketchPointRecordIndexBasisAssumed => "sketch.point-record-index-basis-assumed",
            Self::SketchArcRecordOffChord => "sketch.arc-record-off-chord",
            Self::SketchRelationUnprojected => "sketch.relation-unprojected",
            Self::SketchRelationMultiplyProjected => "sketch.relation-multiply-projected",
            Self::SketchDimensionClassUnknown => "sketch.dimension-class-unknown",
            Self::SketchDimensionRepeated => "sketch.dimension-repeated",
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
            Self::FeatureArchiveLayoutAssumed => "feature.archive-layout-assumed",
            Self::FeatureScaleBodiesUnread => "feature.scale-bodies-unread",
            Self::FeatureScaleBodiesAssumed => "feature.scale-bodies-assumed",
            Self::FeatureScaleNameDuplicate => "feature.scale-name-duplicate",
            Self::FeatureScaleTagAssumed => "feature.scale-tag-assumed",
            Self::FeatureScaleIntervalAmbiguous => "feature.scale-interval-ambiguous",
            Self::FeatureScaleConfigUnread => "feature.scale-config-unread",
            Self::FeatureDetailCabinetTailUnresolved => "feature.detail-cabinet-tail-unresolved",
            Self::FeatureInputArchiveWalkStopped => "feature.input-archive-walk-stopped",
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
            Self::FeaturePlaneDataMatrixFormAssumed => "feature.plane-data-matrix-form-assumed",
            Self::FeatureOffsetPlaneFrameConflict => "feature.offset-plane-frame-conflict",
            Self::FeatureOffsetPlaneDistanceDisplayed => "feature.offset-plane-distance-displayed",
            Self::FeatureRevolveAxisOffProfilePlane => "feature.revolve-axis-off-profile-plane",
            Self::FeatureRevolveAxisRecordPrefixUnread => {
                "feature.revolve-axis-record-prefix-unread"
            }
            Self::FeatureEdgeTerminalUnresolved => "feature.edge-terminal-unresolved",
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
            Self::BodyResolutionInvalid => "body.resolution-invalid",
            Self::BodyResolutionUnread => "body.resolution-unread",
            Self::TopologyGraphNotTransferred => "topology.graph-not-transferred",
            Self::MaterialMetadataNotTransferred => "material.metadata-not-transferred",
            Self::ContainerNoParasolidStream => "container.no-parasolid-stream",
            Self::ContainerParasolidProbeCapped => "container.parasolid-probe-capped",
            Self::ContainerNoncanonical => "container.noncanonical",
            Self::ContainerBodyCountMismatch => "container.body-count-mismatch",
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
            Self::MetadataPartRootUnsupported => "metadata.part-root-unsupported",
            Self::MetadataConfigurationManagerOpaque => "metadata.configuration-manager-opaque",
            Self::MetadataDefaultCarrierUnsupported => "metadata.default-carrier-unsupported",
            Self::MetadataDefaultOwnerAmbiguous => "metadata.default-owner-ambiguous",
            Self::MetadataDefaultAliasAmbiguous => "metadata.default-alias-ambiguous",
            Self::MetadataDefaultValueUnsupported => "metadata.default-value-unsupported",
            Self::MetadataMassPropertiesNotCompared => "metadata.mass-properties-not-compared",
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
            Self::AssemblyConfigurationsNotTransferred => "assembly.configurations-not-transferred",
            Self::AssemblyFlexiblePlacementsNotTransferred => {
                "assembly.flexible-placements-not-transferred"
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
            Self::DesignSheetFlangeUnread => "design.sheet-flange-unread",
            Self::DesignSheetFlangeReliefUnread => "design.sheet-flange-relief-unread",
            Self::DesignSheetThicknessNameConflict => "design.sheet-thickness-name-conflict",
            Self::DesignSheetConvertUnread => "design.sheet-convert-unread",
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
            Self::DesignHoleBodyIdentifiersNative => "design.hole-body-identifiers-native",
            Self::DesignSweepLawAssumed => "design.sweep-law-assumed",
            Self::DesignHoleBodyChainAssumed => "design.hole-body-chain-assumed",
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

            Self::DesignExtrudeProfileUnresolved => "design.extrude-profile-unresolved",
            Self::DesignOperandNative => "design.operand-native",
            Self::DesignInContextCopyUnread => "design.in-context-copy-unread",
            Self::DesignParameterOwnerAssumed => "design.parameter-owner-assumed",
            Self::DesignInContextConfigurationAssumed => "design.in-context-configuration-assumed",
            Self::DesignSplitPiecesAssumed => "design.split-pieces-assumed",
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
            Self::DesignExtensionMethodAssumed => "design.extension-method-assumed",
            Self::DesignScaleCenterAssumed => "design.scale-center-assumed",
            Self::DesignExtrudeSketchEmpty => "design.extrude-sketch-empty",
            Self::DesignExtrudeProfileUnchecked => "design.extrude-profile-unchecked",
            Self::DesignRevolveAxisLineInferred => "design.revolve-axis-line-inferred",
            Self::DesignRevolveAxisLineIndexDisagrees => "design.revolve-axis-line-index-disagrees",
            Self::DesignRevolveAxisDerived => "design.revolve-axis-derived",
            Self::DesignRevolveAxisFirstLineAssumed => "design.revolve-axis-first-line-assumed",
            Self::DesignRevolveProfileDiffers => "design.revolve-profile-differs",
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
        }
    }

    /// The severity of this loss.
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
            Self::WriterEdgeCurvesOmitted => Severity::Warning,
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
            | Self::GeometryImportedBodiesNotTransferred => Severity::Error,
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
            | Self::SketchArcRecordConflict
            | Self::SketchMarkerRecordUnread
            | Self::SketchMarkerReadingUnbound
            | Self::SketchMarkerReadingDropped
            | Self::SketchTextDropped
            | Self::SketchPointCoordinatesSubnormal
            | Self::SketchRelationPointPlaceUnsettled
            | Self::SketchArcRecordOffChord
            | Self::SketchPlaneBindingAssumed
            | Self::SketchReuseContoursAssumed
            | Self::SketchPointRecordIndexBasisAssumed
            | Self::SketchProfileRejected
            | Self::SketchProfileCrossingKept
            | Self::SketchBitmapOwnershipAssumed
            | Self::SketchSplineRecordUnread
            | Self::SketchSplineListClassAssumed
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
            | Self::FeatureArchiveLayoutAssumed
            | Self::FeatureScaleBodiesUnread
            | Self::FeatureScaleBodiesAssumed
            | Self::FeatureScaleNameDuplicate
            | Self::FeatureScaleTagAssumed
            | Self::FeatureScaleIntervalAmbiguous
            | Self::FeatureScaleConfigUnread
            | Self::FeatureDetailCabinetTailUnresolved
            | Self::FeatureInputArchiveWalkStopped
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
            | Self::FeaturePlaneDataMatrixFormAssumed
            | Self::FeatureOffsetPlaneFrameConflict
            | Self::FeatureOffsetPlaneDistanceDisplayed
            | Self::FeatureRevolveAxisOffProfilePlane
            | Self::FeatureRevolveAxisRecordPrefixUnread
            | Self::FeatureEdgeTerminalUnresolved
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
            | Self::ContainerParasolidProbeCapped
            | Self::SourceDialectUnverified
            | Self::KernelDialectUnverified
            | Self::KernelSchemaFieldsAssumed
            | Self::DialectLayerCollision
            | Self::SourcePropertyKeyBlank
            | Self::MetadataPartRootUnsupported
            | Self::MetadataConfigurationManagerOpaque
            | Self::MetadataDefaultCarrierUnsupported
            | Self::MetadataDefaultOwnerAmbiguous
            | Self::MetadataDefaultAliasAmbiguous
            | Self::MetadataConfigurationPropertyOwnerAmbiguous
            | Self::MetadataConfigurationPropertyCarrierUnsupported
            | Self::MetadataConfigurationPropertyAliasAmbiguous
            | Self::MetadataConfigurationPropertyValueUnsupported
            | Self::MetadataDefaultValueUnsupported => Severity::Warning,
            Self::MetadataMassPropertiesNotCompared => Severity::Warning,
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
            | Self::DesignHoleBodyIdentifiersNative
            | Self::DesignSweepLawAssumed
            | Self::DesignHoleBodyChainAssumed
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
            | Self::DesignExtrudeProfileUnresolved
            | Self::DesignOperandNative
            | Self::DesignInContextCopyUnread
            | Self::DesignParameterOwnerAssumed
            | Self::DesignInContextConfigurationAssumed
            | Self::DesignSplitPiecesAssumed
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
            | Self::DesignExtensionMethodAssumed
            | Self::DesignScaleCenterAssumed
            | Self::DesignFeatureUnresolved
            | Self::DesignNativeValueOmitted
            | Self::DesignDatumUnresolved
            | Self::DesignExtrudeSketchEmpty
            | Self::DesignSketchDimensionCircle
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAmbiguous
            | Self::DesignSketchRelationSinglePoint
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
            | Self::DesignRevolveSenseAssumed
            | Self::DesignRevolveSecondAngleAssumed
            | Self::DesignDatumPlaneAxisConstructed
            | Self::DesignDatumPlaneAxisAngled
            | Self::DesignDatumSupportAssumed
            | Self::DesignBlendEdgeGeometryUnavailable
            | Self::AssemblyFlexiblePlacementsNotTransferred => Severity::Warning,
            Self::AssemblyStructureNotTransferred => Severity::Blocking,
            Self::AssemblyPlacementUnresolved => Severity::Error,
            Self::AssemblyComponentsExternal
            | Self::AssemblyConfigurationsNotTransferred
            | Self::AssemblyDocumentLinkNative
            | Self::DesignFlatPatternFolderSplit
            | Self::DesignFlatPatternFixedUnread
            | Self::DesignSheetTemplateFieldsUnread
            | Self::DesignSheetAllowanceUnread
            | Self::DesignSheetWallUnread
            | Self::DesignSheetWallFirstFlagUnread
            | Self::DesignSheetFlangeUnread
            | Self::DesignSheetFlangeReliefUnread
            | Self::DesignSheetThicknessNameConflict
            | Self::DesignSheetConvertUnread
            | Self::DesignSheetKindNative
            | Self::DesignSheetBreakCornerUnproven
            | Self::SketchSecondReading
            | Self::SketchDimensionRepeated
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
            Self::WriterEdgeCurvesOmitted => LossTaxonomy::GeometryNotTransferred,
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
            | Self::MetadataPartRootUnsupported
            | Self::MetadataConfigurationManagerOpaque
            | Self::MetadataDefaultCarrierUnsupported
            | Self::MetadataDefaultOwnerAmbiguous
            | Self::MetadataDefaultAliasAmbiguous
            | Self::MetadataConfigurationPropertyOwnerAmbiguous
            | Self::MetadataConfigurationPropertyCarrierUnsupported
            | Self::MetadataConfigurationPropertyAliasAmbiguous
            | Self::MetadataConfigurationPropertyValueUnsupported
            | Self::MetadataDefaultValueUnsupported => LossTaxonomy::AttributesNotTransferred,
            Self::MetadataMassPropertiesNotCompared => LossTaxonomy::AttributesNotTransferred,
            Self::AssemblyComponentsExternal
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
            | Self::AssemblyConfigurationsNotTransferred
            | Self::AssemblyFlexiblePlacementsNotTransferred => {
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
            | Self::DesignSheetFlangeUnread
            | Self::DesignSheetFlangeReliefUnread
            | Self::DesignSheetThicknessNameConflict
            | Self::DesignSheetConvertUnread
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
            | Self::DesignHoleBodyIdentifiersNative
            | Self::DesignSweepLawAssumed
            | Self::DesignHoleBodyChainAssumed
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
            | Self::DesignExtrudeProfileUnresolved
            | Self::DesignOperandNative
            | Self::DesignInContextCopyUnread
            | Self::DesignParameterOwnerAssumed
            | Self::DesignInContextConfigurationAssumed
            | Self::DesignSplitPiecesAssumed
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
            | Self::DesignExtensionMethodAssumed
            | Self::DesignScaleCenterAssumed
            | Self::DesignExtrudeSketchEmpty
            | Self::DesignExtrudeProfileUnchecked
            | Self::DesignSketchDimensionCircle
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAmbiguous
            | Self::DesignSketchRelationSinglePoint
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
            | Self::GeometryParasolidNotTransferred
            | Self::GeometryMeshBodyNotTransferred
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
            | Self::HistoryRollbackMarkClassInferred => LossTaxonomy::DecodeDiagnostic,
            Self::HistoryApplicationNotTransferred
            | Self::HistoryApplicationNestingCut
            | Self::HistoryXmlNormalised
            | Self::HistorySummaryIgnored => LossTaxonomy::MetadataNotTransferred,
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
            | Self::SketchArcRecordConflict
            | Self::SketchMarkerRecordUnread
            | Self::SketchSecondReading
            | Self::SketchMarkerReadingUnbound
            | Self::SketchMarkerReadingDropped
            | Self::SketchTextDropped
            | Self::SketchPointCoordinatesSubnormal
            | Self::SketchRelationPointPlaceUnsettled
            | Self::SketchArcRecordOffChord
            | Self::SketchPlaneBindingAssumed
            | Self::SketchReuseContoursAssumed
            | Self::SketchPointRecordIndexBasisAssumed
            | Self::SketchProfileRejected
            | Self::SketchProfileCrossingKept
            | Self::SketchBitmapOwnershipAssumed
            | Self::SketchSplineRecordUnread
            | Self::SketchSplineListClassAssumed
            | Self::SketchCurveRecordUnread
            | Self::SketchRecordsUnread
            | Self::SketchRecordHeadUnread
            | Self::SketchRelationUnprojected
            | Self::SketchDimensionClassUnknown
            | Self::SketchDimensionRepeated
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
            | Self::FeatureArchiveLayoutAssumed
            | Self::FeatureScaleBodiesUnread
            | Self::FeatureScaleBodiesAssumed
            | Self::FeatureScaleNameDuplicate
            | Self::FeatureScaleTagAssumed
            | Self::FeatureScaleIntervalAmbiguous
            | Self::FeatureScaleConfigUnread
            | Self::FeatureDetailCabinetTailUnresolved
            | Self::FeatureInputArchiveWalkStopped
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
            | Self::FeaturePlaneDataMatrixFormAssumed
            | Self::FeatureOffsetPlaneFrameConflict
            | Self::FeatureOffsetPlaneDistanceDisplayed
            | Self::FeatureRevolveAxisOffProfilePlane
            | Self::FeatureRevolveAxisRecordPrefixUnread
            | Self::FeatureEdgeTerminalUnresolved
            | Self::FeatureBodyPathAmbiguous => LossTaxonomy::FeatureHistoryRetained,
        }
    }

    /// Namespaced [`LossKind`] for this local code, classified by taxonomy.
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

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `sldprt/<local>`. Severity comes from the local
    /// code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

/// Instances an aggregated loss note names before it only counts the rest.
pub(crate) const NAMED_INSTANCES_PER_NOTE: usize = 8;

/// A count of affected instances that keeps the first
/// [`NAMED_INSTANCES_PER_NOTE`] names for one aggregated loss note.
#[derive(Debug, Default, Clone)]
pub(crate) struct NamedCount {
    count: usize,
    named: Vec<String>,
}

impl NamedCount {
    pub(crate) fn push(&mut self, name: &str) {
        self.count += 1;
        if self.named.len() < NAMED_INSTANCES_PER_NOTE {
            self.named.push(name.to_owned());
        }
    }

    pub(crate) fn append(&mut self, other: &mut Self) {
        self.count += other.count;
        let room = NAMED_INSTANCES_PER_NOTE - self.named.len().min(NAMED_INSTANCES_PER_NOTE);
        self.named.extend(other.named.drain(..).take(room));
        other.count = 0;
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.count == 0
    }
}

impl std::fmt::Display for NamedCount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.named.join(", "))?;
        if self.count > self.named.len() {
            f.write_str(", ...")?;
        }
        Ok(())
    }
}

/// One refused spline lane, named by the record that stated it.
///
/// `record` names the instance: the attribute id, coedge id, edge id or face
/// attribute of the record whose lanes do not pair, followed by the pairing's
/// own refusal. The B-rep model carries the absence of one carrier, so the
/// refusal is a loss and the decode continues.
pub(crate) fn spline_lane_refusal(record: impl std::fmt::Display) -> LossNote {
    let message = format!(
        "{record}; the carrier is not emitted and the entities that reference it fall back \
     to an untyped support."
    );
    SldprtLossCode::GeometrySplineLanesUnpaired.note(message)
}

/// Number of names that one loss message lists before it counts the rest.
const NAMED_PER_NOTE: usize = 8;

/// The first [`NAMED_PER_NOTE`] of `names`, then the count of the rest.
pub(crate) fn named<S: AsRef<str>>(names: &[S]) -> String {
    let mut text = names
        .iter()
        .take(NAMED_PER_NOTE)
        .map(|name| format!("`{}`", name.as_ref()))
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > NAMED_PER_NOTE {
        text = format!("{text}, and {} more", names.len() - NAMED_PER_NOTE);
    }
    text
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::report::loss::LossTaxonomy;
    use cadmpeg_ir::report::Severity;

    use crate::test_support::ir::strict_options;

    use super::SldprtLossCode;

    #[test]
    fn named_count_names_the_first_instances_and_counts_the_rest() {
        let mut first = super::NamedCount::default();
        for index in 0..super::NAMED_INSTANCES_PER_NOTE - 1 {
            first.push(&format!("a{index}"));
        }
        let mut second = super::NamedCount::default();
        second.push("b0");
        second.push("b1");
        first.append(&mut second);
        assert_eq!(first.count(), super::NAMED_INSTANCES_PER_NOTE + 1);
        assert!(second.is_empty());
        assert_eq!(first.to_string(), "a0, a1, a2, a3, a4, a5, a6, b0, ...");
    }

    #[test]
    fn spline_lane_loss_names_the_record() {
        let note = super::spline_lane_refusal("carrier attribute 9");
        assert_eq!(
            note.message,
            "carrier attribute 9; the carrier is not emitted and the entities that reference it fall back to an untyped support."
        );
    }

    /// Value-level golden: the stable string form of every code, pinned.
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
                "metadata.mass-properties-not-compared",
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
                "sketch.arc-record-conflict",
                "sketch.marker-record-unread",
                "sketch.second-reading",
                "sketch.marker-reading-unbound",
                "sketch.marker-reading-dropped",
                "sketch.text-dropped",
                "sketch.point-coordinates-subnormal",
                "sketch.relation-point-place-unsettled",
                "sketch.plane-binding-assumed",
                "sketch.reuse-contours-assumed",
                "sketch.point-record-index-basis-assumed",
                "sketch.arc-record-off-chord",
                "sketch.profile-rejected",
                "sketch.profile-crossing-kept",
                "sketch.bitmap-ownership-assumed",
                "sketch.spline-record-unread",
                "sketch.spline-list-class-assumed",
                "sketch.curve-record-unread",
                "sketch.records-unread",
                "sketch.record-head-unread",
                "sketch.relation-unprojected",
                "sketch.relation-multiply-projected",
                "sketch.dimension-class-unknown",
                "sketch.dimension-repeated",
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
                "feature.input-class-map-unreconciled",
                "feature.input-map-count-unstated",
                "feature.input-archive-version-unstated",
                "feature.bounding-box-body-list-native",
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
                "feature.plane-data-matrix-form-assumed",
                "feature.offset-plane-frame-conflict",
                "feature.offset-plane-distance-displayed",
                "feature.revolve-axis-off-profile-plane",
                "feature.revolve-axis-record-prefix-unread",
                "feature.edge-terminal-unresolved",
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
                "body.resolution-invalid",
                "body.resolution-unread",
                "topology.graph-not-transferred",
                "material.metadata-not-transferred",
                "container.no-parasolid-stream",
                "container.parasolid-probe-capped",
                "container.noncanonical",
                "container.body-count-mismatch",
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
                "assembly.configurations-not-transferred",
                "assembly.flexible-placements-not-transferred",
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
                "design.sheet-flange-unread",
                "design.sheet-flange-relief-unread",
                "design.sheet-thickness-name-conflict",
                "design.sheet-convert-unread",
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
                "design.hole-body-identifiers-native",
                "design.sweep-law-assumed",
                "design.hole-body-chain-assumed",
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
                "design.extrude-profile-unresolved",
                "design.operand-native",
                "design.in-context-copy-unread",
                "design.parameter-owner-assumed",
                "design.in-context-configuration-assumed",
                "design.split-pieces-assumed",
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
                "design.extension-method-assumed",
                "design.scale-center-assumed",
                "design.extrude-sketch-empty",
                "design.extrude-profile-unchecked",
                "design.sketch-dimension-circle",
                "design.sketch-locus-unplaced",
                "design.sketch-locus-ambiguous",
                "design.sketch-relation-single-point",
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
                "design.revolve-profile-unchecked",
                "design.revolve-sense-assumed",
                "design.revolve-second-angle-assumed",
                "design.datum-plane-axis-constructed",
                "design.datum-plane-axis-angled",
                "design.datum-support-assumed",
                "design.blend-edge-geometry-unavailable",
            ]
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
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

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in SldprtLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert!(note.provenance.is_none());
        }
    }

    #[test]
    fn implicit_swift_nominal_is_a_tolerable_decode_diagnostic() {
        let note = SldprtLossCode::PmiSwiftImplicitNominalUnresolved.note("unresolved");
        assert_eq!(note.severity, Severity::Warning);
        assert_eq!(note.code.taxonomy(), LossTaxonomy::DecodeDiagnostic);
        assert!(!strict_options().strictness.refuses(&note, false));
    }

    #[test]
    fn unresolved_position_target_is_a_tolerable_decode_diagnostic() {
        let note = SldprtLossCode::PmiSwiftPositionTargetUnresolved.note("unresolved");
        assert_eq!(note.severity, Severity::Warning);
        assert_eq!(note.code.taxonomy(), LossTaxonomy::DecodeDiagnostic);
        assert!(!strict_options().strictness.refuses(&note, false));
    }

    #[test]
    fn ambiguous_pcurve_is_a_tolerable_pcurve_omission() {
        let note = SldprtLossCode::GeometryPcurveAmbiguous.note("ambiguous");
        assert_eq!(note.code.namespace(), "sldprt");
        assert_eq!(note.code.local_code(), "geometry.pcurve-ambiguous");
        assert_eq!(note.code.taxonomy(), LossTaxonomy::PcurveOmitted);
        assert!(!strict_options().strictness.refuses(&note, false));
    }
}
