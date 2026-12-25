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
/// A stable, machine-readable identifier for one Inventor transfer loss.
///
/// Variants are grouped by the record family whose transfer degraded. The
/// string form (via [`InventorLossCode::code`]) is the stable contract.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum InventorLossCode {
    /// The active kernel carrier was not transferred into neutral geometry.
    GeometryKernelCarrierNotTransferred,
    /// Faces use procedural surfaces without a decoded carrier.
    GeometryProceduralSurfaceNotTransferred,
    /// Surface constructions are not typed; their solved caches are read.
    GeometryProceduralSurfaceUntyped,
    /// Blend constructions are read without their native fields.
    GeometryProceduralSurfaceFieldsUnprojected,
    /// Only one of the two supports of a rolling-ball blend resolves.
    GeometryBlendSupportPartial,
    /// Edges rest on procedural curve records without a decoded carrier.
    GeometryProceduralCurveUndecoded,
    /// Edges carry a curve fitted to the intersection of their surfaces.
    GeometryProceduralCurveApproximated,
    /// Coedges name pcurve records with no decodable 2D carrier.
    GeometryPcurveUndecoded,
    /// Tolerant-coedge use curves have decreasing carrier endpoints.
    GeometryUseCurveIntervalInvalid,
    /// The faces on a spindle torus do not select one sheet, so the surface
    /// carries no sheet selection.
    SurfaceTorusSheetUnresolved,
    /// The boundary of the faces on a spindle torus lies outside its tolerance
    /// of both sheets; the nearer sheet is assumed.
    SurfaceTorusSheetAssumed,
    /// A helix curve record stores the zero vector as its axis; the axis is
    /// stated as the unit normal of the radial plane.
    GeometryHelixAxisAssumed,
    /// A tolerant coedge of save format 213 or 215 keeps its parameter interval; its
    /// extension fields are not read because the layout of that save format is
    /// unsettled (KE-07).
    GeometryTolerantCoedgeExtensionUnsettled,
    /// A tolerant coedge keeps its parameter interval; its extension fields
    /// are not read because its save format states no settled layout or the
    /// stored fields do not match the stated layout.
    GeometryTolerantCoedgeExtensionTailUnread,
    /// A face states no loop on a plane, cylinder, or cone; the face is
    /// stated partial.
    TopologyFaceBoundaryUnstated,
    /// Faces state no surface record. They are not in the document.
    TopologyFacesNotEmitted,
    /// A stored body states that it is not part of the part's final solid,
    /// and the neutral geometry holds it as a body of the model.
    TopologyBodyOutsideFinalSolid,
    /// Structurally paired `RSe` segments have no record semantics.
    RseSegmentPairUntyped,
    /// Metadata auxiliary payloads retain unresolved item semantics.
    RseAuxiliarySectionUntyped,
    /// Typed feature records could not be parsed exactly.
    FeatureRecordMalformed,
    /// A feature's output bodies or result-topology members are not stated.
    /// A current body whose only ASM body key equals the bound history
    /// state's `result_key` is stated. A current body whose only ASM body
    /// key equals the part's one part-solid key is stated when the feature
    /// records no `result_key`.
    FeatureOutputNotStated,
    /// A non-part document has design records without a design projection.
    DesignRecordsNotStated,
    /// A decoded operation has operands outside the v11 operation contract.
    FeatureDesignOperationNative,
    /// A sketch relation retains operands whose v11 relation is unresolved.
    SketchDesignConstraintNative,
    /// An optional feature label is empty and has no neutral display name.
    FeatureLabelUnusable,
    /// Sketch curves carry entity flags whose construction meaning is
    /// unresolved.
    SketchConstructionUnresolved,
    /// A construction line stores a carrier that its endpoints do not lie on;
    /// the line stays native.
    SketchConstructionCarrierConflict,
    /// A line stores two endpoints at one position; the line stays native.
    SketchDegenerateLineNative,
    /// Distinct line endpoints are read as one position under an assumption of rounding.
    SketchLineEndpointsRoundingAssumed,
    /// A state-2 sketch point whose operands are not two projected lines, or
    /// one projected line and one projected circle, that the stored point lies on.
    SketchPairedAssociationUnprojected,
    /// A projection link names a curve whose source edge does not resolve;
    /// the curve projects as free geometry.
    SketchProjectionSourceUnresolved,
    /// A sketch entity retains unresolved curve construction operands.
    SketchCurveNative,
    /// A listed sketch member has unresolved record and curve semantics.
    SketchMemberNative,
    /// A sketch text member record stores no curve; it stays native.
    SketchTextMemberNative,
    /// A sketch box frame or box group record stores no curve; it stays native.
    SketchBoxMemberNative,
    /// A sketch member group stores no curve; it stays native.
    SketchGroupMemberNative,
    /// A sketch box member record names entities that do not fill the roles
    /// that its layout assigns; the record stays native.
    SketchBoxRoleMismatch,
    /// A planar curve member has no resolved curve rule; it stays native.
    SketchMemberCurveNative,
    /// A planar curve member retains unequal weight and pole lane counts.
    SketchMemberCurveWeightsNative,
    /// A polygon control relation names two different vertex references; the
    /// repeated-vertex reading does not apply and both references stay native.
    SketchPolygonControlVerticesDiffer,
    /// A circle parameter record binds a parameter to a circle with an unresolved role.
    SketchCircleParameterNative,
    /// A remaining spline-point relation whose operands resolve and whose
    /// point does not lie on the polynomial curve. The locus and the curve
    /// parameter stay unresolved.
    SketchSplinePointNative,
    /// A spline entity retains its source curve pending exact operands.
    SketchSplineCurveNative,
    /// An ellipse retains its directed trim operands natively.
    SketchEllipseCurveNative,
    /// A midpoint relation retains unresolved curve locus semantics.
    SketchMidpointCurveNative,
    /// A sketch relation transfers as a native relation with its operands;
    /// its constraint maps stay native, their locus semantics outside the
    /// solved solver hints unresolved.
    SketchConstraintMapNative,
    /// A dimension relation transfers as a native relation with its operands
    /// and no parameter binding; the parameter record stays native with its
    /// own loss.
    SketchDimensionParameterNative,
    /// A spatial sketch member record has a kind that is not read, did not
    /// parse exactly, resolves to no transferable curve, or carries a role
    /// whose point position disagrees with its curve; it stays native.
    SketchSpatialMemberNative,
    /// A spatial sketch relation resolved to no transferred operand, or its
    /// stored geometry disagrees with the transferred curves; it stays native.
    SketchSpatialConstraintNative,
    /// A spatial sketch point-on-curve relation names a spline curve the
    /// reader does not evaluate, and the point agrees with neither stored end
    /// pole; it stays native (DE-06).
    SketchSpatialConstraintCurveUnevaluated,
    /// Profile-body records do not decode, so the profiles that select them
    /// stay native.
    FeatureProfileBodyUndecoded,
    /// A feature label name stores unpaired UTF-16 surrogates, which the
    /// neutral name replaces.
    FeatureLabelNameReplaced,
    /// Typed feature records have an operation graph that is not closed.
    /// A Tagging record that is the next feature after the segment's single
    /// derived stored-body feature, whose only collection member is that
    /// feature's slot-1 result wrapper, and whose history step is
    /// `no-part-solid-touched`, is omitted from this count.
    FeatureOperationGraphOpen,
    /// An edge treatment retains an unresolved empty edge-item index list.
    FeatureEdgeSelectionEmptyItemsNative,
    /// An edge treatment retains an unresolved input-edge selection.
    FeatureEdgeSelectionNative,
    /// A fillet omits an edge set whose items all store empty index-reference lists.
    FeatureFilletEmptyEdgeSetsOmitted,
    /// A fillet omits edge items with empty index-reference lists beside listed items of an edge set.
    FeatureFilletEmptyEdgeItemsOmitted,
    /// An edge treatment selects a named edge that the body before the feature holds in several pieces.
    FeatureEdgeInputStatePieces,
    /// An edge-treatment input edge has several matched owners of identical geometry.
    FeatureEdgeOwnerIdenticalGeometry,
    /// An input edge witness samples the fitted spline approximation of a procedural carrier.
    FeatureEdgeSampleFitted,
    /// An input edge join reads a matching attribute whose qualifier is not zero.
    FeatureEdgeMatchQualifierAssumed,
    /// A generated edge name rests on a sweep tail outside the verified form.
    FeatureEdgeSweepTailAssumed,
    /// A Move Face feature retains a face operand that does not join exactly one stored face revision.
    FeatureMoveFaceSelectionNative,
    /// A Thread face stores a cone axis ratio that is not a finite number.
    FeatureFaceJoinThreadRatioNonfinite,
    /// A Thread face differs from the exact surface form within a tolerance.
    FeatureFaceJoinThreadToleranceAssumed,
    /// A selected face rests on the assumption that its matched revision is the input face.
    FeatureFaceJoinInputRevisionAssumed,
    /// A selected face rests on a matching attribute that repeats on its owner.
    FeatureFaceJoinRepeatedAttribute,
    /// A selected face has a generated-name family that shares no feature with its selector.
    FeatureFaceJoinUnsharedFamily,
    /// A selected face has several matched owners of identical surface geometry.
    FeatureFaceJoinIdenticalOwners,
    /// A selected face join reads a matching attribute whose qualifier is not one.
    FeatureFaceMatchQualifierAssumed,
    /// A face operand joins through a selector whose stored state is 2.
    FeatureFaceJoinStateAssumed,
    /// Extrusion construction operands remain native.
    FeatureExtrusionOperandsNative,
    /// An extrusion keeps its boundary-patch profile selection when a selected ring does not join a projected curve.
    FeatureExtrusionProfileNative,
    /// Sheet-metal Cut uses the extrusion operand interpretation.
    FeatureSheetMetalCutLayoutAssumed,
    /// A local bend relief form is read as the document style form.
    FeatureSheetMetalReliefStyleAssumed,
    /// The attachment width operand names the seam gap; the relief record gives the width.
    FeatureSheetMetalReliefWidthAssumed,
    /// Sheet-metal Cut controls remain in native records.
    FeatureSheetMetalCutControlsNative,
    /// A through-all surface extrusion reads its neutral extent as bounded by the selected solid body.
    FeatureSurfaceExtrusionSolidBoundAssumed,
    /// A parametric surface or a face item terminates an extrusion without a resolved body-face identity. A form-25 plane is the stated extent (DE-12).
    FeatureExtrusionTargetFaceNative,
    /// The start-plane Boolean of a length-from-a-start-plane extent has no established construction meaning.
    FeatureExtrusionStartControlUnread,
    /// An extrusion to a plane keeps the stored reverse direction because the plane lies on no resolved side of the profile plane.
    FeatureExtrusionPlaneSideAssumed,
    /// Rectangular patterns retain construction operands outside the fixed-spacing feature form.
    FeatureRectangularPatternOperandsNative,
    /// A rectangular pattern with the Adjust or Optimized option is read as translated copies of its seeds.
    FeatureRectangularPatternComputationAssumed,
    /// Circular patterns retain construction operands outside the fixed-angle feature form.
    FeatureCircularPatternOperandsNative,
    /// Unqualified tail words are read as redundant instance counts.
    FeatureCircularPatternCountCopyAssumed,
    /// A circular pattern states that its angle is the step between its instances.
    FeatureCircularPatternAngleStepAssumed,
    /// The mode enumeration of a circular pattern has no construction meaning.
    FeatureCircularPatternModeUnread,
    /// Circular patterns leave out copies that the record counts as places along the ring.
    FeatureCircularPatternOmissionsAssumed,
    /// A direction of a rectangular pattern stores the distance from its first instance to its last; the instances are assumed to split that distance evenly (DE-50).
    FeatureRectangularPatternWholeLengthAssumed,
    /// Thread annotations retain class, handedness, termination, and unresolved sizing operands natively.
    FeatureThreadDefinitionPartial,
    /// A tapped hole's thread note transfers its standard, designation, and class, but a
    /// minor-diameter or pitch reading that fails its check remains native.
    FeatureHoleThreadPartial,
    /// A thread-definition record's payload does not consume exactly under the stated
    /// grammar; the record stays native.
    FeatureThreadDefinitionLayoutNative,
    /// Thicken selections, construction controls, or thickness side remain native.
    FeatureThickenOperandsNative,
    /// Thicken retains a construction form with unresolved operands.
    FeatureThickenConstructionNative,
    FeatureThickenControlsNative,
    FeatureThickenAutomaticBlendingNative,
    FeatureThickenSurfaceOutputNative,
    /// A typed Stitch Surface keeps its Boolean controls as source properties
    /// and assumes the tolerance role of its slot-4 parameter.
    FeatureStitchControlsNative,
    /// A Boundary Patch with a boundary other than a sketch profile stays native.
    FeatureBoundaryPatchOperandsNative,
    /// Shell operations retain construction controls only natively.
    FeatureShellDefinitionPartial,
    /// A typed Shell assumes the inside and outside polarity of direction values 0 and 1
    /// and a total wall thickness, split in half per side, for value 2.
    FeatureShellDirectionAssumed,
    /// A typed Shell keeps its slot-10 extension only as a native record.
    FeatureShellExtensionNative,
    /// Attachment type-9 modes, Boolean controls, and states have no construction map.
    FeatureSheetMetalAttachmentControlsNative,
    /// Separate bends retain unresolved attachment and scalar controls.
    FeatureSheetMetalBendControlsNative,
    /// Corner topology transitions and construction operands remain native.
    FeatureCornerSeamNative,
    FeatureCornerSeamControlsAssumed,
    FeatureCornerSeamGapMeasureAssumed,
    /// Two selected edges read as the two walls of one corner.
    FeatureCornerSeamPairingAssumed,
    /// A corner with several attachment edges reads as unchanged because no generated name has its source.
    FeatureCornerUnchangedEdgesAssumed,
    /// A corner reads as unchanged from a control, relief, and secondary form whose effect is not proven.
    FeatureCornerTreatmentAssumed,
    FeatureSheetMetalCornerEffectNative,
    /// Sheet-metal corner rounds retain unresolved fillet operands.
    FeatureSheetMetalCornerRoundOperandsNative,
    /// Projected unchanged corners retain construction controls natively.
    FeatureSheetMetalCornerControlsRetained,
    /// Projected attached plates retain construction controls in native records.
    FeatureSheetMetalAttachmentControlsRetained,
    /// A wall states its profile and thickness while its joining edge stays unread.
    FeatureSheetMetalAttachmentUnresolved,
    /// A wall retains a thickness-side control without a mapped direction.
    FeatureSheetMetalThicknessSideUnresolved,
    /// A sheet-metal profile retains its native reference without neutral curves.
    FeatureSheetMetalProfileUnresolved,
    /// A bend states its inside radius while its developed line stays unread.
    FeatureSheetMetalBendLineUnresolved,
    /// Projected bends retain construction controls in native records.
    FeatureSheetMetalBendControlsRetained,
    /// Projected sheet-metal relief and transition forms remain in native style records.
    FeatureSheetMetalStyleFormsNative,
    /// The active unfold rule states no decimal K-factor; sheet-metal rules keep no allowance.
    FeatureSheetMetalUnfoldFactorNative,
    /// Relief forms and unadmitted relief dimensions retain native values.
    FeatureSheetMetalReliefNative,
    /// A style `KFactor` parameter differs from the active unfold-rule K-factor; the rule keeps no allowance.
    FeatureSheetMetalStyleFactorConflict,
    /// No active unfold rule resolves in a part with sheet-metal styles.
    FeatureSheetMetalUnfoldRuleUnresolved,
    /// A sheet-metal rule takes its K-factor from the style `KFactor` parameter without an active unfold rule.
    FeatureSheetMetalStyleFactorAssumed,
    /// An attached plate stays native; the note names the first refused admission check.
    FeatureSheetMetalPlateRefused,
    /// A plate-and-bend face record stores no attachment selection; the plate stays native.
    FeatureSheetMetalPlateAttachmentNotStored,
    /// A plate projects as a wall with an unread attachment; the note names the first refused attachment check.
    FeatureSheetMetalWallAttachmentRefused,
    /// Projected contour flanges retain construction controls and their bend and corner records natively.
    FeatureSheetMetalContourControlsRetained,
    /// Contour plate-side `(2, 1)` reads as the side opposite to `(2, 0)`.
    FeatureSheetMetalContourSideAssumed,
    /// An attached contour keeps its setback and width controls unresolved.
    FeatureSheetMetalContourPositionUnresolved,
    /// The legacy feature record of a contour flange stays native; the note
    /// names the first refused admission check.
    FeatureSheetMetalContourFlangeRefused,
    /// Projected Unfold and Refold features retain controls and face operands natively.
    FeatureSheetMetalFoldControlsRetained,
    /// A Refold record stores no reference to the Unfold whose bends it restores.
    FeatureSheetMetalRefoldSourceUnresolved,
    /// An Unfold or Refold stays native; the note names the first refused admission check.
    FeatureSheetMetalFoldRefused,
    /// A sheet-metal face plate without a bend stays native; the note names the first refused check.
    FeatureSheetMetalFaceRefused,
    /// A sheet-metal plate, bend, or corner stays native without another sheet-metal note; the note names the projection stage.
    FeatureSheetMetalNativeUnexplained,
    /// The edge-naming and stored-edge joins have no records; the note names the reason.
    FeatureEdgeInventoryUnavailable,
    /// A feature-label class has no recognized family; its features stay native and the note names the class.
    FeatureNativeClassUnrecognized,
    /// Face Draft operands stay in their native records.
    FeatureFaceDraftOperandsNative,
    /// Solid Bend Part operands have no admitted layout.
    FeatureBendPartOperandsNative,
    /// A sheet-metal style record has a segment version without a field layout; plates that need the style stay native.
    FeatureSheetMetalStyleVersionUnread,
    /// Revolve operands differ from the admitted construction forms.
    FeatureRevolveOperandsNative,
    /// `DeleteFace` Boolean construction roles remain unresolved.
    FeatureDeleteFaceOperandsNative,
    /// Fillet construction operands remain native.
    FeatureFilletOperandsNative,
    /// Variable-fillet interpolation and auxiliary controls retain the edge-fillet reading.
    FeatureVariableFilletControlsAssumed,
    /// A variable-fillet station is read as a point on the edge of its set
    /// without a comparison with the edge ends.
    FeatureVariableFilletStationAssumed,
    /// Chamfer construction operands remain native.
    FeatureChamferOperandsNative,
    /// Mirror operands differ from the identity-frame, zero-option construction.
    FeatureMirrorOperandsNative,
    /// Mirror Boolean construction roles remain unresolved.
    FeatureMirrorBooleanNative,
    /// Mirror instance maps or generated result operands remain native.
    FeatureMirrorInstanceMapNative,
    /// Split construction operands or result topology remain native.
    FeatureSplitOperandsNative,
    /// Split mode 1 retains its side and body-revision operands.
    FeatureSplitModeOneNative,
    /// Split mode 2 operands differ from the selected-face construction.
    FeatureSplitModeTwoNative,
    /// A sketch-tool body trim retains its unresolved kept side.
    FeatureSplitTrimSideNative,
    /// A surface-tool body trim reads its side Boolean against the tool's
    /// oriented normal.
    FeatureSplitTrimSideAssumed,
    /// A surface-tool body trim applies the segment-major-19 form to another
    /// segment major version.
    FeatureSplitTrimVersionAssumed,
    /// A solid Split or body trim reads its sketch tool as the selected curves
    /// projected along the sketch normal.
    FeatureSplitSketchToolAssumed,
    /// A solid Split reads more than two result bodies.
    FeatureSplitResultCountAssumed,
    /// A selected-face Split reads more than one face item.
    FeatureSplitFaceCountAssumed,
    /// Selected Split faces retain their historical selector identity.
    FeatureSplitFaceSelectionNative,
    /// Selected-face Split uses the segment-major-19 control reading.
    FeatureSplitFaceControlsAssumed,
    /// A persistent body wrapper has no exact current-model join.
    FeatureBodySelectionNative,
    /// A history work plane's stored in-plane axes are not orthonormal.
    FeatureWorkPlaneFrameNative,
    /// The flat-pattern model has no decoded fixed-face operand.
    FeatureFlatPatternFixedFaceUnstated,
    /// A flat-pattern definition reads as a flat-pattern operation.
    FeatureFlatPatternDefinitionAssumed,
    /// A history work axis stores a zero span and states no direction.
    FeatureWorkAxisSpanNative,
    /// A history work point stores an origin outside the finite model space.
    FeatureWorkPointOriginNative,
    /// A user coordinate system's stored axes are not a right-handed
    /// orthonormal frame.
    FeatureWorkFrameAxesNative,
    /// Revolve extents retain unresolved angular termination operands.
    FeatureRevolveExtentNative,
    /// Fixed-angle revolutions retain an unresolved direction control.
    FeatureRevolveDirectionNative,
    /// A fixed-angle revolve applies the most likely reading of its direction control.
    FeatureRevolveDirectionAssumed,
    /// A projected revolve retains an unresolved Boolean control natively.
    FeatureRevolveControlUnresolved,
    /// Sweep construction controls have no exact neutral interpretation.
    FeatureSweepControlsUnresolved,
    /// A sweep retains its path identity for a directed source curve join.
    FeatureSweepPathNative,
    /// A sweep wire assumes chain order from the stored first edge and chord tangents.
    FeatureSweepPathWireAssumed,
    /// Loft construction controls and section conditions have no exact neutral interpretation.
    FeatureLoftControlsUnresolved,
    /// Section scalar operands do not close a positional loft construction.
    FeatureLoftSectionScalarsNative,
    /// Solid-loft operands do not close the positional construction.
    FeatureLoftOperandsNative,
    /// Generated result operands do not close the solid-loft construction.
    FeatureLoftResultOperandsNative,
    /// Surface-loft section selections have no complete neutral construction.
    FeatureSurfaceLoftSectionsNative,
    /// A surface loft keeps its face-loop section selection native.
    FeatureSurfaceLoftFaceLoopNative,
    /// A solid loft keeps its face-loop section selection native.
    FeatureLoftFaceLoopNative,
    /// A surface loft reads part-operation value 5 as a new-body creation.
    FeatureSurfaceLoftOperationAssumed,
    /// A named face of the final model contradicts a loft that its history state proves.
    FeatureLoftFinalModelContradicts,
    /// Inventor operations retain unresolved suppression and dependency state.
    FeatureStateUnresolved,
    /// A derived feature keeps external document selection native when its
    /// label does not name exactly one external-reference path leaf, or when
    /// its result body is not stated (DE-11).
    FeatureDerivedSourceNative,
    /// Derived result-body operands absent from the current model stay native: no state introduces the key, the state does not decode, or the state views passed their work cap.
    FeatureDerivedResultNative,
    /// Stored-body Base results absent from the current model retain a history state that does not decode or passed its work cap.
    FeatureBaseResultStateNative,
    /// Derived-part tagging has no neutral construction rule.
    FeatureDerivedTaggingNative,
    /// Tagging selection effects remain native.
    FeatureTaggingNative,
    /// Stored-body composite selections retain unresolved construction controls.
    FeatureCompositeOperandsNative,
    /// Coil construction controls retain unresolved polarity.
    FeatureCoilOperandsNative,
    /// Coil axis direction uses the slot-3 reversal reading.
    FeatureCoilAxisAssumed,
    /// Coil end angular pairs use the transition-then-flat reading.
    FeatureCoilEndSpansAssumed,
    /// Neutral helical sweeps omit Coil flat end conditions.
    FeatureCoilEndsDropped,
    /// A typed loft retains native sections and unresolved construction controls.
    FeatureLoftDefinitionPartial,
    /// A loft keeps its guide-rail selections native; the rail effect on the
    /// surface is unresolved (DE-54).
    FeatureLoftGuideRailsNative,
    /// A loft reads its guide-rail selections as sketch curves; the rail
    /// effect on the surface is unresolved (DE-54).
    FeatureLoftGuideRailsEffectUnresolved,
    /// A loft keeps its centre-line selection native; the centre-line effect
    /// on the sections is unresolved (DE-54).
    FeatureLoftCenterlineNative,
    /// A loft reads its centre-line selection as sketch curves; the
    /// centre-line effect on the sections is unresolved (DE-54).
    FeatureLoftCenterlineEffectUnresolved,
    /// A loft reads its closed-loop Boolean as joining the last section to the
    /// first (DE-54).
    FeatureLoftClosedLoopAssumed,
    /// A loft keeps its mapped-point operand native; the operand record or one
    /// of its members is not a read point-map form (DE-54).
    FeatureLoftPointMapNative,
    /// A loft reads its mapped-point records; each member option names the
    /// retained native record, which holds the curve reference, and states the
    /// endpoint selector; how the points pair across the sections is
    /// unresolved (DE-54).
    FeatureLoftPointMapPairingUnresolved,
    /// A loft section keeps a non-free condition native; the condition meaning
    /// is unresolved (DE-54).
    FeatureLoftSectionConditionNative,
    /// An interior loft section condition 1 is read as free interpolation (DE-54).
    FeatureLoftInteriorConditionFreeAssumed,
    /// A typed sweep retains unread section and path selections and unresolved
    /// construction controls.
    FeatureSweepDefinitionPartial,
    /// A sweep keeps its guide-rail path selection native; the rail effect on
    /// the section is unresolved (DE-06).
    FeatureSweepGuideRailNative,
    /// A sweep reads its guide-rail path as sketch curves; the rail effect on
    /// the section is unresolved (DE-06).
    FeatureSweepGuideRailEffectUnresolved,
    /// Parameter records have a unit or expression graph that is not closed.
    ParameterGraphOpen,
    /// Parameter records have an expression whose text passes the local cap.
    ParameterExpressionBounded,
    /// Parameter records whose root literal has the undefined base-unit type carry their value and no expression text.
    ParameterExpressionNative,
    /// Parameter records whose root literal has a base-unit type read by record layout only carry their value and no expression text.
    ParameterUnitLayoutAssumed,
    /// Parameter records whose parameter table has no established owning
    /// model. An assembly parameter whose table node does not name the
    /// segment's browser root is here (AS-05).
    ParameterScopeUnresolved,
    /// Parameter records whose stored formula does not reproduce their stored
    /// value carry that value as a literal expression.
    ParameterFormulaValueMismatch,
    /// A parameter, or a literal whose unit record does not state a display
    /// unit, takes a display unit no settled document statement gives: the
    /// document states no unit code for the dimension, a code no rule maps,
    /// or a code whose unit is not settled. A literal whose unit record
    /// states a display unit uses that unit and is not counted here.
    ParameterDisplayUnitAssumed,
    /// A parameter takes the document's stated display unit against a unit
    /// record that states a different display unit. A literal whose unit
    /// record states a display unit uses that unit and is not counted here.
    ParameterDisplayUnitConflict,
    /// Sketch records that do not transfer. The count is those sketch records.
    /// Entity and constraint records that stay native do not charge this loss
    /// when every sketch record transferred.
    SketchGraphOpen,
    /// OLE property-set streams are malformed.
    PropertySetStreamMalformed,
    /// Text uses Windows-1252 when its section has no code-page property.
    PropertySetCodePageAssumed,
    /// A nonempty scalar on a root property-set stream has no neutral field.
    /// Nested property sets, settled summary fields, named properties, section
    /// parameters, and the design-tracking-control identifiers are outside this
    /// count.
    MetadataPropertyUnmapped,
    /// A source attribute leaves out the control characters that its text holds.
    HeaderControlsOmitted,
    /// The Protein package contains no decoded appearance assets.
    ProteinAppearanceAbsent,
    /// `PmApp` document-default appearance assignments did not resolve.
    AppearanceDefaultUnresolved,
    /// A Protein catalog GUID names different textures; its texture joins were
    /// refused.
    ProteinGuidAmbiguous,
    /// A Protein texture states a distance with no length conversion.
    MaterialDistanceUnitUntyped,
    /// A Protein appearance states a transparency outside the unit interval.
    MaterialTransparencyInvalid,
    /// `PmGraphics` face appearance overrides did not resolve.
    /// An empty style-collection member list is the document default and is
    /// outside this count.
    AppearanceFaceOverrideUnresolved,
    /// Additional collection members have no neutral presentation channel.
    AppearanceAdditionalStyleNative,
    /// The `UFRxDoc` external-reference table is malformed.
    UfrxTableMalformed,
    /// External component references remain unresolved.
    AssemblyComponentExternal,
    /// Assembly occurrence placements could not be transferred.
    AssemblyPlacementNotTransferred,
    /// Occurrences hidden below a root occurrence stay in native records.
    AssemblyVisibilityNestedNative,
    /// An occurrence record does not match the known layout, so the table read
    /// ends and the remaining bytes stay unread.
    AssemblyOccurrenceRecordUnread,
    /// An occurrence record stores a name block whose role is not stated: the
    /// name stays in the native occurrence record and is not used as an
    /// occurrence name.
    AssemblyOccurrenceNameBlockUnattributed,
    /// Extended level-of-detail table fields have no neutral interpretation.
    AssemblyLodTableUnattributed,
    /// An occurrence is read as suppressed from the occurrence state record's
    /// suppression bit, which no stored state of the document confirms.
    AssemblySuppressionAssumed,
    /// An occurrence identity record names no `UFRxDoc` occurrence: its count,
    /// placement, and hidden state stay in the native records.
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
    /// An assembly constraint's sides are a pair its kind's neutral joint
    /// mapping does not take. A line mate with a nonzero offset, only the
    /// side-2 turn bit, or a turned line mate whose status byte is not zero,
    /// and an explicit angle on one-step paths that this mapping does not
    /// take, stay here. The constraint stays in the native records.
    AssemblyConstraintOperandsNative,
    /// An assembly constraint side names a path the decode cannot place: the
    /// first occurrence is not placed or is ambiguous, or a path longer than
    /// one step stores no level matrix for a later step. An explicit angle
    /// whose path is longer than one step, and a line and plane mate whose
    /// path is longer than one step, stay here. An empty path or a longer
    /// path whose copy is not decoded, or whose sides are not a pair its
    /// kind maps, stays here too. A turned line mate with a nonzero offset,
    /// only the side-2 turn, or a nonzero status, and an ordinary angle
    /// outside one half turn, stay here when a path is not one step.
    /// The constraint stays in the native records.
    AssemblyConstraintPathNative,
    /// An assembly constraint side's geometry copy is a type the reader does
    /// not decode; the constraint stays in the native records.
    AssemblyConstraintGeometryNative,
    /// An assembly constraint stores limit parameters beside its value; the
    /// joint states the value and the limits stay in the native records.
    AssemblyConstraintLimitsNative,
    /// An assembly constraint's kind rule does not hold on its sides placed
    /// by the occurrences the decode transferred; the constraint stays in
    /// the native records.
    AssemblyConstraintNotSatisfied,
    /// An assembly feature item of the browser tree stays in the native
    /// records: its holder node, its feature nodes, or its participants did
    /// not join.
    AssemblyFeatureNative,
    /// An assembly feature projects as a history feature with its kind and
    /// its participants, but its construction inputs stay in the native
    /// records: the profile, extent, position, and edge records resolve to
    /// kernel entity links of the kernel carrier the design segment embeds
    /// and to geometry of the referenced parts, which the decoder does not
    /// read.
    AssemblyFeatureOperandsNative,
    /// An assembly sketch that a face-placement record names stays in the
    /// native records with its entities and constraints: the sketch sits on a
    /// face of a body, and the join from that face to a transferred occurrence
    /// is not established (AS-05).
    AssemblySketchFaceNative,
    /// The changed solids of an assembly's own features and the weld bead
    /// bodies of a weldment stay in the native records: the occurrence path,
    /// the body descriptor join, the weldment record join, or the kernel
    /// stream decode did not close, so no stored solid of the `AmBRep`
    /// segment is transferred.
    AssemblyChangedSolidNative,
    /// The cosmetic welds of a weldment stay in the native records: their
    /// body descriptor states kind 4 and names no solid, so the wire geometry
    /// they store is not transferred while the changed solids and the weld
    /// bead body of the same stream are.
    AssemblyCosmeticWeldNative,
    /// The document was read with a grammar its own declarations do not select.
    SourceDialectUnverified,
    /// The active kernel carrier used an unverified Spatial ACIS grammar band.
    KernelDialectUnverified,
    /// The selected kernel carrier did not expose a parseable kernel header.
    KernelCarrierUnparseable,
    /// Kernel records of kinds that the decoder does not read are not in the
    /// document.
    KernelRecordsUnread,
    /// An independently framed kernel product string is unreadable.
    KernelHeaderMetadataUnresolved,
    /// An optional kernel tolerance cannot enter document units.
    KernelHeaderToleranceUnresolved,
    /// The compound container uses an admitted noncanonical encoding.
    ContainerNoncanonical,
    /// The kernel carrier's `delta_state` chain does not frame or close.
    KernelHistoryUnclosed,
    /// The kernel carrier's `delta_state` chain passed the local scan cap.
    KernelHistoryBounded,
    /// A feature retains a history state from a naming tag whose stored schema differs from the carrier schema.
    KernelHistoryTagSchemaAssumed,
    /// Split and Base features have no bound history state.
    FeatureHistoryStateUnbound,
    /// A history state could not be materialized or decoded to the body of a
    /// Base or Split feature.
    FeatureHistoryBodyUndecoded,
    /// The body of a Base or Split feature in its history state is not a closed
    /// manifold solid.
    FeatureHistoryBodyNotClosed,
    /// A part passed the local cap of history bodies or of their materialization
    /// work, or the decode of a history state reached a resource limit.
    FeatureHistoryBodyBounded,
    /// The Base or Split feature of a decoded history body is not a projected
    /// feature, so the body has no origin to name.
    FeatureHistoryBodyUnlinked,
    /// No design record states which feature produces or consumes a history
    /// body, or the identifier of its state.
    FeatureHistoryBodyUnnamed,
    /// A naming-bound feature whose record states no result body has a state
    /// with one body, read as the feature result.
    FeatureResultBodyAssumed,
    /// The history state of a history body has no evaluation in the part's
    /// timeline.
    FeatureHistoryStateUnplaced,
    /// The decode of the source carrier of a Base feature reached a resource
    /// limit, so the feature keeps its native form.
    FeatureBaseSourceBounded,
    /// Drawing records retain unresolved semantics natively.
    DrawingNativeOnly,
    /// A dimension geometry intent names no unique active-body face or edge.
    PmiTargetUnresolved,
    /// A dimension value record stores a tolerance form outside the
    /// established codes.
    PmiToleranceUnresolved,
    /// A dimension owner or value record is outside the established grammar.
    PmiRecordMalformed,
    /// A feature control frame is outside the established grammar.
    PmiFrameNative,
    /// A leader annotation has unresolved text and target fields.
    PmiLeaderNative,
    /// A feature control frame names datums that do not resolve.
    PmiDatumSystemUnresolved,
    /// A plain hole note stores an earlier run of bytes, unaligned with its
    /// hole parameters, that also reads as four parameter references; the
    /// decoder takes the later run that the plain hole flags follow.
    PmiHoleParametersAssumed,
    /// A thread hole note states as its nominal diameter the size of its ISO
    /// metric designation, with no tolerance.
    PmiThreadDiameterAssumed,
    /// A `PmDc` record of a segment major version with class-offset words has
    /// no class-offset layout, or does not parse without its words; its
    /// stored bytes are retained unread.
    RsePmDcRecordUnread,
    /// A `PmDc` segment has a segment major version without a record grammar;
    /// its records, the feature timeline among them, are retained unread.
    RsePmDcVersionUnread,
    /// An RSe record selector has no paged index in its type table, and its
    /// low byte is read as the type index.
    RseRecordSelectorAssumed,
}
}

impl InventorLossCode {
    /// The stable string identifier. This is the gating contract.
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
            Self::SurfaceTorusSheetUnresolved => "surface.torus-sheet-unresolved",
            Self::SurfaceTorusSheetAssumed => "surface.torus-sheet-assumed",
            Self::GeometryHelixAxisAssumed => "geometry.helix-axis-assumed",
            Self::GeometryTolerantCoedgeExtensionUnsettled => {
                "geometry.tolerant-coedge-extension-unsettled"
            }
            Self::GeometryTolerantCoedgeExtensionTailUnread => {
                "geometry.tolerant-coedge-extension-tail-unread"
            }
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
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
            Self::SketchBoxMemberNative => "sketch.box-member-native",
            Self::SketchGroupMemberNative => "sketch.group-member-native",
            Self::SketchBoxRoleMismatch => "sketch.box-role-mismatch",
            Self::SketchMemberCurveNative => "sketch.member-curve-native",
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
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::ProteinAppearanceAbsent => "protein.appearance-absent",
            Self::AppearanceDefaultUnresolved => "appearance.default-unresolved",
            Self::ProteinGuidAmbiguous => "protein.guid-ambiguous",
            Self::MaterialDistanceUnitUntyped => "material.distance-unit-untyped",
            Self::MaterialTransparencyInvalid => "material.transparency-invalid",
            Self::AppearanceFaceOverrideUnresolved => "appearance.face-override-unresolved",
            Self::AppearanceAdditionalStyleNative => "appearance.additional-style-native",
            Self::UfrxTableMalformed => "ufrx.table-malformed",
            Self::AssemblyComponentExternal => "assembly.component-external",
            Self::AssemblyPlacementNotTransferred => "assembly.placement-not-transferred",
            Self::AssemblyVisibilityNestedNative => "assembly.visibility-nested-native",
            Self::AssemblyLodTableUnattributed => "assembly.lod-table-unattributed",
            Self::AssemblyOccurrenceRecordUnread => "assembly.occurrence-record-unread",
            Self::AssemblyOccurrenceNameBlockUnattributed => {
                "assembly.occurrence-name-block-unattributed"
            }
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
            Self::AssemblyChangedSolidNative => "assembly.changed-solid-native",
            Self::AssemblyCosmeticWeldNative => "assembly.cosmetic-weld-native",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::KernelDialectUnverified => "source.kernel-dialect-unverified",
            Self::KernelCarrierUnparseable => "source.kernel-carrier-unparseable",
            Self::KernelRecordsUnread => "source.kernel-records-unread",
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
            Self::FeatureHistoryBodyUnlinked => "feature.history-body-unlinked",
            Self::FeatureResultBodyAssumed => "feature.result-body-assumed",
            Self::FeatureHistoryBodyUnnamed => "feature.history-body-unnamed",
            Self::FeatureHistoryStateUnplaced => "feature.history-state-unplaced",
            Self::FeatureBaseSourceBounded => "feature.base-source-bounded",
            Self::DrawingNativeOnly => "drawing.native-only",
            Self::PmiTargetUnresolved => "pmi.target-unresolved",
            Self::PmiToleranceUnresolved => "pmi.tolerance-unresolved",
            Self::PmiRecordMalformed => "pmi.record-malformed",
            Self::PmiFrameNative => "pmi.frame-native",
            Self::PmiLeaderNative => "pmi.leader-native",
            Self::PmiDatumSystemUnresolved => "pmi.datum-system-unresolved",
            Self::PmiHoleParametersAssumed => "pmi.hole-parameters-assumed",
            Self::PmiThreadDiameterAssumed => "pmi.thread-diameter-assumed",
            Self::RsePmDcRecordUnread => "rse.pmdc-record-unread",
            Self::RsePmDcVersionUnread => "rse.pmdc-version-unread",
            Self::RseRecordSelectorAssumed => "rse.record-selector-assumed",
        }
    }

    /// The severity of this loss.
    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::GeometryKernelCarrierNotTransferred => Severity::Blocking,
            Self::TopologyFacesNotEmitted => Severity::Error,
            _ => Severity::Warning,
        }
    }

    /// The shared cross-codec category this loss reports under.
    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::PmiTargetUnresolved
            | Self::PmiToleranceUnresolved
            | Self::PmiRecordMalformed
            | Self::PmiLeaderNative
            | Self::PmiFrameNative
            | Self::PmiDatumSystemUnresolved => LossTaxonomy::PmiOmitted,
            Self::PmiHoleParametersAssumed | Self::PmiThreadDiameterAssumed => {
                LossTaxonomy::DecodeDiagnostic
            }
            Self::GeometryKernelCarrierNotTransferred
            | Self::GeometryProceduralSurfaceNotTransferred
            | Self::GeometryPcurveUndecoded
            | Self::GeometryUseCurveIntervalInvalid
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
            | Self::TopologyBodyOutsideFinalSolid => LossTaxonomy::TopologyNotTransferred,
            Self::DrawingNativeOnly
            | Self::RseSegmentPairUntyped
            | Self::RseAuxiliarySectionUntyped
            | Self::AssemblyLodTableUnattributed
            | Self::AssemblyOccurrenceNameBlockUnattributed
            | Self::RsePmDcRecordUnread
            | Self::RsePmDcVersionUnread => LossTaxonomy::RecordNotTyped,
            Self::FeatureRecordMalformed
            | Self::PropertySetStreamMalformed
            | Self::KernelHistoryUnclosed
            | Self::UfrxTableMalformed
            | Self::AssemblyOccurrenceRecordUnread
            | Self::GeometryHelixAxisAssumed
            | Self::GeometryTolerantCoedgeExtensionUnsettled
            | Self::GeometryTolerantCoedgeExtensionTailUnread
            | Self::SurfaceTorusSheetAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::KernelCarrierUnparseable | Self::KernelRecordsUnread => {
                LossTaxonomy::RecordNotTyped
            }
            Self::KernelHeaderMetadataUnresolved
            | Self::ContainerNoncanonical
            | Self::PropertySetCodePageAssumed
            | Self::RseRecordSelectorAssumed => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::KernelHeaderToleranceUnresolved => LossTaxonomy::GeometryNotTransferred,
            Self::FeatureOperationGraphOpen
            | Self::FeatureEdgeSelectionEmptyItemsNative
            | Self::FeatureEdgeSelectionNative
            | Self::FeatureFilletEmptyEdgeSetsOmitted
            | Self::FeatureFilletEmptyEdgeItemsOmitted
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
            | Self::SketchConstructionUnresolved
            | Self::SketchConstructionCarrierConflict
            | Self::SketchDegenerateLineNative
            | Self::SketchLineEndpointsRoundingAssumed
            | Self::SketchPairedAssociationUnprojected
            | Self::SketchProjectionSourceUnresolved
            | Self::SketchCurveNative
            | Self::SketchMemberNative
            | Self::SketchTextMemberNative
            | Self::SketchBoxMemberNative
            | Self::SketchGroupMemberNative
            | Self::SketchBoxRoleMismatch
            | Self::SketchMemberCurveWeightsNative
            | Self::SketchMemberCurveNative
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
            | Self::HeaderControlsOmitted
            | Self::FeatureLabelUnusable
            | Self::FeatureLabelNameReplaced => LossTaxonomy::MetadataNotTransferred,
            Self::ProteinAppearanceAbsent
            | Self::AppearanceDefaultUnresolved
            | Self::ProteinGuidAmbiguous
            | Self::MaterialDistanceUnitUntyped
            | Self::MaterialTransparencyInvalid
            | Self::AppearanceAdditionalStyleNative
            | Self::AppearanceFaceOverrideUnresolved => LossTaxonomy::MaterialNotTransferred,
            Self::AssemblyComponentExternal
            | Self::AssemblyVisibilityNestedNative
            | Self::AssemblyOccurrenceWithoutBlock => LossTaxonomy::AssemblyComponentsExternal,
            Self::AssemblyConstraintPathNative => LossTaxonomy::AssemblyComponentsExternal,
            Self::AssemblyConstraintKindNative
            | Self::AssemblyConstraintProjectionNative
            | Self::AssemblyConstraintOperandsNative
            | Self::AssemblyConstraintLimitsNative
            | Self::AssemblyFeatureNative
            | Self::AssemblyFeatureOperandsNative
            | Self::AssemblySketchFaceNative => LossTaxonomy::FeatureHistoryRetained,
            Self::AssemblyConstraintGeometryNative => LossTaxonomy::RecordNotTyped,
            Self::AssemblyConstraintNotSatisfied => LossTaxonomy::DecodeDiagnostic,
            Self::AssemblySuppressionAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::AssemblyPlacementNotTransferred => LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::SourceDialectUnverified | Self::KernelDialectUnverified => {
                LossTaxonomy::SourceDialectUnverified
            }
        }
    }

    /// Namespaced [`LossKind`] for this local code, classified by taxonomy.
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

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `inventor/<local>`. Severity comes from the local
    /// code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::InventorLossCode;

    /// Value-level golden: the stable string form of every code, pinned.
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
                "surface.torus-sheet-unresolved",
                "surface.torus-sheet-assumed",
                "geometry.helix-axis-assumed",
                "geometry.tolerant-coedge-extension-unsettled",
                "geometry.tolerant-coedge-extension-tail-unread",
                "topology.face-boundary-unstated",
                "topology.faces-not-emitted",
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
                "sketch.box-member-native",
                "sketch.group-member-native",
                "sketch.box-role-mismatch",
                "sketch.member-curve-native",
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
                "feature.label-name-replaced",
                "feature.operation-graph-open",
                "feature.edge-selection-empty-items-native",
                "feature.edge-selection-native",
                "feature.fillet-empty-edge-sets-omitted",
                "feature.fillet-empty-edge-items-omitted",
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
                "feature.sheet-metal-style-version-unread",
                "feature.revolve-operands-native",
                "feature.delete-face-operands-native",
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
                "metadata.header-controls-omitted",
                "protein.appearance-absent",
                "appearance.default-unresolved",
                "protein.guid-ambiguous",
                "material.distance-unit-untyped",
                "material.transparency-invalid",
                "appearance.face-override-unresolved",
                "appearance.additional-style-native",
                "ufrx.table-malformed",
                "assembly.component-external",
                "assembly.placement-not-transferred",
                "assembly.visibility-nested-native",
                "assembly.occurrence-record-unread",
                "assembly.occurrence-name-block-unattributed",
                "assembly.lod-table-unattributed",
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
                "assembly.changed-solid-native",
                "assembly.cosmetic-weld-native",
                "source.dialect-unverified",
                "source.kernel-dialect-unverified",
                "source.kernel-carrier-unparseable",
                "source.kernel-records-unread",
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
                "feature.history-body-unlinked",
                "feature.history-body-unnamed",
                "feature.result-body-assumed",
                "feature.history-state-unplaced",
                "feature.base-source-bounded",
                "drawing.native-only",
                "pmi.target-unresolved",
                "pmi.tolerance-unresolved",
                "pmi.record-malformed",
                "pmi.frame-native",
                "pmi.leader-native",
                "pmi.datum-system-unresolved",
                "pmi.hole-parameters-assumed",
                "pmi.thread-diameter-assumed",
                "rse.pmdc-record-unread",
                "rse.pmdc-version-unread",
                "rse.record-selector-assumed",
            ]
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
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

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in InventorLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert_eq!(note.code.namespace(), "inventor");
            assert_eq!(note.code.local_code(), code.code());
            assert!(note.provenance.is_none());
        }
    }
}
