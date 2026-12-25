// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for CATIA V5 `.CATPart` decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`CatiaLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`CatiaLossCode::note`] is the single practical construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites. The
//! caller supplies the loss message.
//! Local codes appear on
//! [`LossNote::code`] under the `catia` namespace.
//!
//! [`CatiaLossCode::shared_taxonomy`] is an exhaustive match with no fall-through
//! arm. A default arm would silently assign a category to a code added later,
//! and the categories this codec spans (geometry, topology, history, attribute,
//! container) have no honest common default.
//!

use cadmpeg_ir::report::loss::LossKind;

use cadmpeg_ir::report::{
    loss::{LossNote, LossTaxonomy},
    Severity,
};

/// Render an identity population into the caller's loss message.
pub(crate) fn identity_statement<T: std::fmt::Display>(ids: &[T]) -> impl std::fmt::Display + '_ {
    struct Statement<'a, T>(&'a [T]);
    impl<T: std::fmt::Display> std::fmt::Display for Statement<'_, T> {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            const LISTED: usize = 8;
            for (index, id) in self.0.iter().take(LISTED).enumerate() {
                if index != 0 {
                    formatter.write_str(", ")?;
                }
                write!(formatter, "{id}")?;
            }
            if let Some(rest) = self.0.len().checked_sub(LISTED).filter(|rest| *rest > 0) {
                write!(formatter, " and {rest} more")?;
            }
            Ok(())
        }
    }
    Statement(ids)
}

cadmpeg_ir::loss_codes! {
/// A stable, machine-readable identifier for one CATIA V5 transfer loss.
///
/// Variants are grouped by the record family whose transfer degraded. The
/// string form (via [`CatiaLossCode::code`]) is the stable contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum CatiaLossCode {
    /// The storage layout matched no declared dialect's structural invariants.
    SourceDialectUnverified,
    /// A source attribute leaves out the control characters that its text holds.
    HeaderControlsOmitted,
    /// Container document kind is not a `.CATPart` (`CATProduct`, `CGR`, `CATShape`, or `CATDrawing`).
    SourceNonPartDocumentKind,
    /// A decode route refused source records and then transferred no model, so
    /// the decode continued to the next route or to the metadata fallback.
    SourceRouteFellThrough,
    /// Carrier populations assigned conflicting annotations to one identity.
    SourceAnnotationCollision,
    /// The `7C02` catalog scan skipped candidates at its walk allowance.
    SourceCatalogScanBounded,
    /// The `7C08` object-graph scan skipped candidates at its walk allowance.
    SourceObjectGraphScanBounded,
    /// Governing sheet geometry uses an inferred allocation-reference reading.
    SourceAllocationReferenceReadingInferred,
    /// Verbatim vertex points and analytic surface carriers were decoded.
    GeometryCarrierSummary,
    /// A sheet fit extends a rolling section past its stored transverse interval.
    GeometryRollingSheetExtended,
    /// A ruled sheet fit extends its stored V window to recover shared edges.
    GeometryRuledSheetExtended,
    /// A stated result V window differs from the retained rolling-ball chart.
    GeometryRollingResultWindowInferred,
    /// A rolling-ball tail inner-limit flag disagrees with the maximal U limits
    /// and the knot range, while the limits themselves are consistent.
    GeometryRollingTailFlagInferred,
    /// A rolling chart uses a reference-closed eight-reference construction.
    GeometryRollingConstructionReadingInferred,
    /// Native rolling result rails select the offset sign at each support layer.
    GeometryRollingOffsetReadingInferred,
    /// A padded pcurve carries an unassigned terminal control.
    GeometryPcurveTerminalReadingInferred,
    /// A corroborated shared vertex replaces an indirect reflected-circle station.
    GeometrySphericalStationReadingInferred,
    /// A primary spline station meets an indirectly selected mapped endpoint.
    GeometrySplineEndpointReadingInferred,
    /// Corroborated affine stations replace disagreeing fitted vertex positions.
    TopologyAffineVertexReconciled,
    /// A planar shared-edge lift uses a native parameter-map fit tolerance.
    GeometryParameterMapAccuracyInferred,
    /// Native local surface limits and affine chart maps remain outside the neutral carrier.
    GeometrySurfaceParametersNotTransferred,
    /// Native surface extrapolation controls remain outside the neutral carrier.
    GeometrySurfaceExtrapolationNotTransferred,
    /// Bounded native plane charts emit neutral plane supports without their intervals.
    GeometryPlaneBoundsNotTransferred,
    /// Extended rational weight-row controls use an inferred expansion.
    GeometrySurfaceWeightsInferred,
    /// A NURBS surface stores an unmarked weight grid or terminal suffix `01 00 01 00 07 01`.
    GeometrySurfaceWeightGridInferred,
    /// A degree-4 multi-span axis expands with interior multiplicity 2.
    GeometryNurbsDegree4InteriorInferred,
    /// A multi-span axis of a degree above 5 expands with an interior multiplicity of the degree
    /// less 2.
    GeometryNurbsInteriorMultiplicityInferred,
    /// A model-space curve supplies a bounded plane projection.
    GeometryPlanePcurveProjected,
    /// A witnessed conic branch exceeds the incident face bounds, or only these bounds give the
    /// half circle between the poles of a sphere.
    GeometryConicBranchBoundsInferred,
    /// No witness selected the interval of a circular or elliptic edge.
    GeometryConicBranchUnresolved,
    /// An antipodal semicircle pair fell back to loop ordering without an adjacent-face witness.
    GeometryAntipodalSemicircleInferred,
    /// A zero-thickness axis-aligned standard plane normal sign was inferred from part bounds.
    GeometryPlaneNormalInferred,
    /// A sheet face uses a fitted surface carrier.
    GeometrySheetSurfaceFitted,
    /// A transferred rolling-ball fit uses adjusted rail points.
    GeometryRollingBallRailsAdjusted,
    /// An extrusion or revolution directrix curve without an exact neutral form
    /// was fitted as a degree-5 NURBS curve within its stated tolerance (DF-4565).
    GeometryDirectrixCurveFitted,
    /// A collapsed rolling-ball station takes its angle from its chord.
    GeometryRollingBallAngleAssumed,
    /// A rolling-ball jet is read from the `u32le` form of its record.
    GeometryRollingBallWideFormAssumed,
    /// A swept surface takes its profile from the target curve of a sampled map (SN-4565H).
    GeometrySampledMapProfileAssumed,
    /// A face uses the class-`3d` copy of a base surface.
    GeometrySurfaceCopyAssumed,
    /// A stored loop vertex of a face lies off the surface of the face.
    GeometryFaceLoopOffSurface,
    /// A face uses a construction that has no exact NURBS form and no fit.
    GeometrySurfaceCacheNotTransferred,
    /// Planar circle-circle intersection vertices were snapped from stored f32 positions.
    GeometryPlanarCircleVertexRefined,
    /// Transferred model retains unresolved curve or surface carriers.
    GeometryUnresolvedCarriers,
    /// No B-rep geometry was transferred for this storage variant.
    GeometryBrepNotTransferred,
    /// The part stores no boundary representation (CN-4565A).
    GeometryBrepAbsent,
    /// Standard points remain separate from the wire edge endpoints.
    TopologyStandardPointsUnlinked,
    /// Plane surface records lacked valid tag-bridged parameter records.
    GeometryPlaneParametersInvalid,
    /// Analytic surface records had a non-finite or out-of-range payload.
    GeometryAnalyticPayloadInvalid,
    /// A record stated a parameter range that is non-finite, not increasing, or
    /// outside the knots of its curve.
    GeometryParameterRangeInvalid,
    /// Equivalent support charts produce non-finite pcurve coordinates.
    GeometryPcurveRechartNonFinite,
    /// A spherical UV chord leaves its source circle plane.
    GeometryPcurveCirclePlaneMismatch,
    /// A source-owned pcurve lacks a complete neutral boundary binding.
    GeometryPcurveSourceUseUntransferred,
    /// Face-local free-form carriers retain identity without aliased geometry.
    GeometryFaceLocalFreeformNotTransferred,
    /// A freeform roster core stores `ff ff` after the tag and is read with the `00 00` layout.
    GeometryFreeformCoreMidBytesAssumed,
    /// Revolution carriers retain profile identity without bound directrices.
    GeometryRevolutionProfileUnbound,
    /// Coedge pcurve uses were discarded when revolution wire winding flipped the edge arc.
    GeometryRevolutionWindingPcurvesDropped,
    /// Consolidated line-profile records were not transferred by the active route.
    GeometryLineProfileNotTransferred,
    /// A `0x60` spline support row stores discriminator `ff ff` and is read as the `00 00` form.
    TopologyCurveSupportSplineFormAssumed,
    /// The face roster is the first sequential `SurfacicReps` SURFACE walk.
    TopologySurfaceRosterSequentialAssumed,
    /// The face roster is the raw `00 33` analytic-prefix signature order.
    TopologySurfaceRosterSignatureAssumed,
    /// Detected FBB face rows were not emitted as a B-rep boundary graph (SN-4565E).
    TopologyBoundaryGraphNotEmitted,
    /// Candidate FBB face rows were withheld from the standard topology population.
    TopologyFbbRowsWithheld,
    /// B-rep topology graph was not built for this file.
    TopologyGraphNotBuilt,
    /// Closed sketch components and sheet bodies were inferred from a Fill boundary.
    TopologySheetComponentsInferred,
    /// A standard-family topology evidence search reached its local work bound.
    TopologyStandardSearchBounded,
    /// A planar face stated too many boundary points to classify its loops.
    TopologyPlanarBoundaryBounded,
    /// E5 carriers decoded, but the reference graph did not close.
    TopologyE5GraphUnclosed,
    /// The stored result coordinates do not select one of the E5 face rosters
    /// (E5-4565).
    ///
    /// The longest roster is the result, or the last of several in record order.
    TopologyE5StageTie,
    /// The boundary records of an E5 result face do not resolve, one of its
    /// vertices has no position, or it uses a shared edge in the same sense as
    /// its neighbour.
    ///
    /// The other faces transfer. The count is the number of missing faces.
    TopologyE5FaceUnread,
    /// The carrier record of a transferred E5 face has no reading, or its
    /// p-curves have no position on it (E5-4565D).
    ///
    /// The face keeps its loops, edges, and vertices on an unknown surface. The
    /// count is the number of these faces.
    GeometryE5FaceCarrierUnread,
    /// A class-`0xf4` face uses the surface named by its carrier reference.
    /// The record stores no evaluated offset, and the face is transferred on that surface.
    GeometryE5ReferencedCarrier,
    /// An edge has a curve that the store holds only as samples (SN-4565B), or no section that
    /// its adjacent surfaces resolve, and is the polyline of its display points.
    GeometryPointRunEdgeSampled,
    /// An edge without display points is the line or the section arc nearest to its chord, or the
    /// border of an adjacent NURBS surface.
    GeometryEdgeSectionAssumed,
    /// An edge has no 3D curve, because no stored curve, section, or display points resolve.
    GeometryEdgeCurveNotTransferred,
    /// The cone of a point-run face is fitted to two display vertices, because
    /// its record stores no half-angle (SN-4565B).
    GeometryPointRunConeFitted,
    /// A class-`0xd4` face uses the class-`0xe7` surface named by its reference.
    /// The record stores no evaluated offset, and the face is transferred on that surface (E5-4565A).
    GeometryE5ReferencedNurbs,
    /// Complete B5 topology transfers under an inferred face-orientation and body-kind gauge.
    TopologyB5GaugeSubstituted,
    /// The selection of an object-stream population, or the resolution of its
    /// surfaces, exceeded the bounded work slice.
    TopologyObjectStreamWorkSliceExhausted,
    /// Object-stream and NURBS carriers decoded, but the B5 graph did not close.
    TopologyB5GraphUnclosed,
    /// Fitted face subsets represent only part of a native body.
    TopologyOwnedPatchSubset,
    /// Unselected native body groups stay outside the transferred bodies.
    TopologyUnselectedBodiesRetained,
    /// Visible body references lack one complete allocation-scope resolution.
    TopologyBodySelectionUnresolved,
    /// Non-rolling-ball face sense uses inferred roster and chart parity.
    TopologyOwnedPatchSenseInferred,
    /// An endpoint station admits both first-scalar and final-scalar tag readings.
    TopologyEndpointStationReadingInferred,
    /// Filled a scalar trim record's varying interval from carrier bounds.
    TopologyTrimIntervalFromCarrierBounds,
    /// Disagreeing native shared boundaries were reconciled for sheet transfer.
    TopologySharedBoundaryReconciled,
    /// Two-edge pcurve binding and face sense use inferred relations.
    TopologyTwoEdgeBindingInferred,
    /// A bounded sheet search skipped later candidates.
    TopologySheetPatchSearchBounded,
    /// A B5 face's carrier sense or loop orientation withheld the topology plan.
    TopologyB5FacesWithheld,
    /// B5 topology runs were read without the isolated geometry they reference.
    TopologyB5PopulationBounded,
    /// The visible-body list of an object stream names no result body, and its
    /// one body root transferred as a hidden body.
    TopologyB5HiddenBodyAssumed,
    /// The stations of an object-stream vertex lie farther apart than the
    /// coincidence bound, and the vertex states their gap as its tolerance.
    TopologyB5VertexGapAssumed,
    /// Zero-entity support runs retain face-local occurrences without closed topology.
    TopologyZeroEntitySupportsRetained,
    /// The local source-bound endpoint contributor search reached its comparison limit.
    TopologyZeroEntityCandidatesBounded,
    /// Zero-entity topology transferred under a derived or source-bound gauge.
    TopologyZeroEntityGaugeSubstituted,
    /// Zero-entity loop members bind supports, but no neutral topology transferred.
    TopologyZeroEntityNotTransferred,
    /// Zero-entity wire loops transferred; face topology remains unresolved.
    TopologyZeroEntityFaceUnresolved,
    /// A face on a plane, cylinder, or cone states no loop, so it is stated partial.
    TopologyFaceBoundaryUnstated,
    /// A closed manifold owned-patch shell was promoted to solid without a body-kind enum.
    TopologyClosedShellSolidInferred,
    /// A row that repeats one face has no opposite run through its points on another face (SN-4565E).
    TopologyRepeatedOwnerSlotInferred,
    /// Vertex fans told stored vertices with one coordinate apart (SN-4565E).
    TopologyCoincidentVertexFanInferred,
    /// A visualization-point entry selected a stored vertex within the widened 1.5e-2 mm tolerance.
    TopologyTableVertexToleranceRelaxed,
    /// A trim packet without handles was read as a face without display triangles (SN-4565E).
    TopologyEmptyTrimPacketAssumed,
    /// A face boundary closes in both directions and no stored use directs it,
    /// so it runs with its first edge row (SN-4565E).
    TopologyBoundaryDirectionAssumed,
    /// The edge rows and the display boundary of a face do not close, so the
    /// face states no loop (SN-4565E).
    TopologyStoredBoundaryOpen,
    /// A boundary run took the only edge row between its ends, although the
    /// points between the ends differ (SN-4565E).
    TopologyBoundaryRunRowInferred,
    /// Outer declarations do not select one physically contained object graph.
    HistoryModelingScopeUnresolved,
    /// Modeling-scope object-graph field records remain unresolved.
    HistoryObjectRecordsUnresolved,
    /// Object heads have a reading in each of the two head forms, and the
    /// other heads of the document do not settle the form.
    HistoryObjectHeadFormAssumed,
    /// The relations of a legacy design run that is not the design of a part
    /// have no owner and no parameter.
    HistoryLegacyRunsUnresolved,
    /// Relations kept no parameter dependencies at their allowance.
    HistoryRelationDependenciesBounded,
    /// Formulas whose text has no reading, whose expression does not reproduce
    /// the stored value of their output, or that have no single input or output
    /// record do not transfer.
    HistoryFormulasUntransferred,
    /// A formula that reads or drives a parameter of another document does not
    /// transfer. Another relation that names one has no link to it, and a value
    /// that repeats one transfers without the link.
    /// Open item CN-4565E.
    HistoryExternalParameterUnlinked,
    /// Inactive formulas do not drive their outputs and do not transfer.
    HistoryFormulasInactive,
    /// Formulas with an operand or a function whose value is not read transfer
    /// their expression without a check against the stored value.
    HistoryFormulasUnchecked,
    /// The stored number of an `AREA`, `VOLUME`, `MASS`, or `DENSITY` value is
    /// read in units of the metre and the kilogram. Open item DI-4565C records
    /// the evidence.
    HistoryParameterUnitAssumed,
    /// The stored value of a named parameter has no reading, or a parameter-set
    /// member or legacy inline value cannot be transferred because its value
    /// has no reading or is not finite.
    HistoryParameterValueUnread,
    /// Inactive rules and laws, those whose signature does not name their
    /// outputs, and those that do not reproduce a stored output do not
    /// transfer.
    HistoryRulesUntransferred,
    /// Rules and laws with a construct or an operand without a value transfer
    /// without a check against each stored output.
    HistoryRulesUnchecked,
    /// A law transfers as a program over the stored values of its formal
    /// parameters.
    HistoryLawsAsPrograms,
    /// A check transfers as a Boolean parameter that holds its predicate.
    HistoryChecksAsParameters,
    /// Reactions, rule bases, and optimization sets have no neutral record.
    HistoryKnowledgeObjectsNative,
    /// The permitted values of a parameter have no neutral record.
    HistoryParameterDomainsNative,
    /// The quantity of a parameter has no neutral form.
    HistoryParameterQuantityNative,
    /// A `Tolerance` property of a parameter cannot be stated as neutral deviations (DI-18).
    HistoryParameterToleranceNative,
    /// The cells of a design table are read as rows below one header row.
    /// Open item DI-13 records the evidence.
    DesignTableRowsAssumed,
    /// A design table that binds parameters states no configuration.
    DesignTableRowsUnstated,
    /// No feature result is read, so the part's bodies are unproduced.
    HistoryFeaturesUnread,
    /// Object lists are read as complete without the token that closes them.
    HistoryObjectListEndAssumed,
    /// Object lists carry a nonzero opener selector that the payload field drops.
    HistoryObjectListOpenerAssumed,
    /// Legacy values do not transfer: a role, name, identity, text, or reading
    /// is absent or unresolved.
    HistoryLegacyNamesUnresolved,
    /// A legacy value whose role or type does not establish a physical
    /// quantity transfers as its stored real number without a unit.
    HistoryLegacyInlineQuantityUnread,
    /// Unread feature trees and omitted tree placements.
    DesignTreeRecordsUnstated,
    /// A stated container has an unread member list.
    DesignMemberListUnread,
    /// A Boolean feature has no stated body tool.
    DesignBooleanToolUnread,
    /// A stored solid is the one solid of the part, which no record joins to it.
    /// Open item DI-4565K.
    DesignStoredResultAssumed,
    /// A stored result names no body, because the part transfers no body of the
    /// state right after it. Open item DI-4565K.
    DesignStoredResultUnlinked,
    /// Features that no stated set lists are members of the part's group.
    DesignFeaturesUngrouped,
    /// Tree members whose record is unread keep their place as native
    /// placeholder features.
    DesignMembersUnread,
    /// Sets whose kind is unread are stated as unordered geometrical sets.
    DesignSetKindUnread,
    /// Sets that no read list holds are stated as roots of the part's scope.
    DesignSetsUnlisted,
    /// An unread in-work field, an unmatched in-work object, or a rollback
    /// before an unread member.
    DesignRollbackUnread,
    /// An element of a sketch's roster is unread, or the source, the offset, or
    /// the curve of a projected element is.
    DesignSketchEntitiesUnread,
    /// Sketch splines are stated through their fit points without the curve
    /// that their unread end conditions select (DI-20).
    DesignSketchSplineConditionsUnread,
    /// A feature stores a `Profile` or `ExtendedProfile` field that gives no
    /// profile (DI-23).
    DesignProfileUnread,
    /// The `ProfileList` of a feature's profile and the `_FtrList` of the body
    /// that lists the feature state different persistent identities for one
    /// sketch.
    DesignProfileIdentityMismatch,
    /// A solid feature whose `Activity` record is false and whose `ResultOUT`
    /// passes `ResultIN` through is stated as suppressed. The rule stays below
    /// the multi-design evidence bar (DI-23).
    DesignSuppressionAssumed,
    /// One or more solid features, bodies, sets, or sketches carry the
    /// update-pending flag `0x04` in their compact `7C06` prefix. Stored
    /// geometry can differ from the stated parameters.
    DesignStateStale,
    /// A compact sketch still holds a ConstraintDYS record that did not transfer.
    DesignSketchConstraintsUnstated,
    /// A limit kind other than a length is read as the last material, as a
    /// selected element, or as the stored depth of a hole. Open item DI-4565.
    DesignLimitKindAssumed,
    /// A limit of a kind with no reading transfers as its stored kind, and an
    /// end without a limit as unread. Open item DI-4565.
    DesignLimitUnread,
    /// The size of an edge set of a fillet or a chamfer is not read in full, or
    /// a variable ribbon has the size of the constant one before it.
    /// Open item DI-4565I.
    DesignBlendSizeUnread,
    /// A feature transfers without operands, because reading its operand lists
    /// or operand records exceeded the read budget.
    DesignOperandsUnread,
    /// The sense of a partial turn, a direction along an element, a rotation, a
    /// translation, a draft angle, or a pattern direction is assumed. Open item
    /// DI-4565A.
    DesignOperandSenseAssumed,
    /// The side on which a wall thickness lies is assumed. Open item DI-4565A.
    DesignThicknessSideAssumed,
    /// A counterbore transfers by its stored diameter and depth, a counterdrill
    /// also by the angle of its cone, a countersink by the two values that its
    /// mode names, and a taper by half of its stored angle, without a link to
    /// that angle. Open item DI-4565B.
    DesignHoleRecessAssumed,
    /// The recess of a hole has no reading. Open item DI-4565B.
    DesignHoleRecessUnread,
    /// A thread has an assumed right-hand sense, and a thread feature starts at
    /// its limit face. Open item DI-4565L.
    DesignThreadReadingAssumed,
    /// A stored mode number, a bend angle, or the role of a value of a
    /// sheet-metal feature has an assumed reading. Open item DI-4565M.
    DesignSheetMetalReadingAssumed,
    /// A selection of an edge or a face transfers without the stored limits
    /// that select a part of it. Open item DI-4565D.
    DesignPickLimitsUnread,
    /// A face or a selection keeps its native name, because its stored name
    /// has a part without a known meaning. Open item DI-4565E.
    DesignNamesUnstated,
    /// The name of a face or of a selection leaves out a part of the stored
    /// name, or the name of a selection has a form with an assumed reading.
    /// Open item DI-4565E.
    DesignNameFormAssumed,
    /// A feature selects an element of another document, which stays native.
    DesignPickExternal,
    /// The result of a body, of an ordered set, or of a member of an unordered
    /// set is a current state without a transferred body.
    DesignResultUntransferred,
    /// An extract or a boundary has an assumed continuity of the elements that
    /// extend its selection. Open item DI-4565J.
    DesignPropagationAssumed,
    /// The definition or the position of a point, a plane, an axis system, or a
    /// line has an assumed reading. Open item DI-4565F.
    DesignDatumDefinitionAssumed,
    /// Neither the definition of a point, a plane, an axis system, or a line,
    /// nor a sketch on it, nor its display, nor its stored geometry gives its
    /// position.
    DesignDatumUnplaced,
    /// The piece that a split surface keeps, or the side of an offset surface
    /// or curve, is assumed. Open item DI-4565G.
    DesignSurfaceSideAssumed,
    /// A stored mode number, or the role of an element, transfers under an
    /// assumed reading.
    /// Open item DI-4565H.
    DesignSurfaceReadingAssumed,
    /// A stored material name has no reading, or its owner is not the part or a
    /// transferred body, or a named material lacks its stored density,
    /// rendering, or texture.
    AttributesMaterialUntransferred,
    /// Source geometric-tolerance candidates lack a complete neutral transfer.
    AttributesPmiToleranceUntransferred,
    /// An active secondary tolerance value has no complete source production.
    AttributesPmiSecondaryToleranceUntransferred,
    /// The magnitude of a transferred tolerance was not read.
    AttributesPmiMagnitudeUnresolved,
    /// A tolerance datum-reference system has unbound source members.
    AttributesPmiDatumSystemUnresolved,
    /// A PMI target roster has unbound or unsupported source members.
    AttributesPmiTargetRosterUnresolved,
    /// Selected PMI shape aspects lack neutral topology bindings.
    AttributesPmiTopologyTargetUnresolved,
    /// Source geometric tolerances retain unassigned semantic fields.
    AttributesPmiSemanticsUnresolved,
    /// A tolerance field key remains unbound to a selected source member.
    AttributesPmiFieldKeyUnresolved,
    /// Composite tolerance segments lack a neutral relationship.
    AttributesPmiCompositeLinkUntransferred,
    /// A display color names no transferred face, body, or design record, or a
    /// display value has no neutral meaning.
    AttributesVisualizationUnbound,
    /// A class-`0x97` circle uses the 56-byte numeric remainder.
    ///
    /// That remainder stores one trailing marker whose value is 1, in place of
    /// the two tail scalars of the 64-byte remainder. The circle is transferred.
    GeometryE5ShortCircleRemainder,
    /// A class-`0x09` loop omits its surface reference.
    ///
    /// The face surface reference supplies the loop surface. The sign trailer
    /// keeps the standard prefix and omits the terminal zero word.
    TopologyE5LoopSurfaceOmitted,
    /// A stored result population has no E5 face roster on its vertices.
    ///
    /// The count is the number of counted vertex tables, or of compact display
    /// meshes, that the transferred bodies do not account for.
    TopologyE5ResultUnread,
    /// The transferred longest E5 roster leaves the stored vertex tables, and
    /// shorter rosters account for every table.
    TopologyE5UnstoredBody,
    /// Edge or face records of a transferred E5 result store tail content that
    /// is not read.
    ///
    /// The content is an edge attribute, a nonzero edge word, or a nonzero
    /// face byte (E5-4565C). The references and the sense of the record are read,
    /// and the edge or face is transferred.
    TopologyE5RecordTailUnread,
    /// A transferred E5 result reaches a mode-5 support whose sample count is `u32le`.
    ///
    /// The tail length `56+16*n` selects that count. The lanes and the mode-5
    /// checks are unchanged. The body is transferred.
    GeometryE5WideSampleCount,
    /// A transferred E5 result reaches a curve support with co-facets whose
    /// correspondence program does not match a production, or a curve support
    /// that names a line in model space as a facet.
    ///
    /// The support keeps its facet references. The edge takes its curve from
    /// its occurrence pcurve, and no parameter map is stated between the
    /// facets (E5-4565B). The body is transferred.
    GeometryE5SupportProgramUnread,
    /// An early geometry stream holds a record whose class has no known field
    /// layout in that stream form (E5-4565E), or bytes after its last readable
    /// record that are not the stream trailer. The other records are read.
    GeometryE5EarlyRecordUnread,
    /// A transferred E5 result reaches a NURBS record in a form with an
    /// unsettled reading.
    ///
    /// The forms are a class-`0xe7` surface with an extrapolated region, with a
    /// nonzero axis word, or without extrapolation descriptors, and a rational
    /// class-`0xaa` p-curve. The stored knots, poles, and weights are used as
    /// they stand (E5-11).
    GeometryE5NurbsFormAssumed,
    /// A transferred face uses an E5 surface or p-curve in a record form whose
    /// reading is assumed.
    ///
    /// The forms are a class-`0xd2` extrusion (including a class-`0x6e`
    /// parallel offset profile or a profile fitted on a non-planar carrier), a
    /// class-`0xd3` revolution, a class-`0xd7` offset surface, a class-`0xf3`
    /// ruled surface, a class-`0xf2` wrapper, a class-`0xf1` wrapper with more
    /// than five references, a class-`0xd6` result that is not a plane, a
    /// class-`0xd8` record with maximal limits wider than its section limits or
    /// with knots wider than its spine range, and a class-`0x98` or class-`0x9b`
    /// p-curve (E5-4565D). The count is the number of faces and p-curves. The
    /// faces are transferred, and every edge end on them agrees with its
    /// shared vertex.
    GeometryE5FormAssumed,
    /// A transferred E5 result reaches a class-`0xa0` jet whose native range
    /// is not the full knot domain.
    ///
    /// The two trailing scalars are the stored native range. The range is
    /// increasing and lies inside the knot domain. The jet is transferred.
    GeometryE5JetNativeRange,
    /// The E5 result has no face or is incomplete; the nested FBB population
    /// takes its place.
    ///
    /// The nested store admits a complete standard or FBB-only walk. The
    /// transferred vertices agree with the stored `05 08 01` rows at f32
    /// precision. The nested body has no fewer faces than the E5 result, and a
    /// vertex at each of its vertices.
    TopologyE5NestedSpineFallback,
    /// The E5 result has no face or is incomplete, and the nested FBB population
    /// decodes faces that fail the checks of the fallback.
    ///
    /// Its boundary graph does not close, a vertex lies on no stored `05 08 01`
    /// row, or it does not cover the E5 result. The E5 result stays.
    TopologyE5NestedSpineWithheld,
    /// An E5 edge has no occurrence on the reference facet of its curve support.
    ///
    /// The edge takes the curve of a co-facet occurrence. The locus is
    /// stored; the parameterization is assumed. The body is transferred.
    GeometryE5CofacetCurveAssumed,
    /// An edge end misses an E5 vertex by more than the endpoint tolerance.
    ///
    /// The vertex takes its tolerance from the map accuracy of the curve
    /// supports of its edges that repeat it as the fit tolerance. The count is
    /// the number of these vertices.
    GeometryE5VertexToleranceAssumed,
    /// A product instance has no transferred placement.
    ///
    /// `docs/formats/catia.md` §3.7. Charged once when the representation of
    /// a transferred instance stores no rigid position. The open remainder is
    /// CN-01.
    AssemblyPlacementsNotTransferred,
    /// A product stores a component instance that this decode does not transfer.
    ///
    /// `docs/formats/catia.md` §3.7. Charged once when a component field names
    /// an identity without a record, or an instance that places a definition
    /// inside itself, or when the field has no reading.
    AssemblyInstancesNotTransferred,
    /// An instance names its component by a link that this decode does not read.
    ///
    /// `docs/formats/catia.md` §3.7.5. Charged once when the link names an
    /// entity that is not a definition or is a stored identity of another
    /// form. The instance places an external component without an identity.
    AssemblyComponentLinkUnread,
    /// A component takes the part number that its instance recorded.
    ///
    /// `docs/formats/catia.md` §3.7. Charged once when a transferred instance
    /// places a component that the document does not store. The part number of
    /// that component can differ from the recorded one.
    AssemblyInstancePartNumberAssumed,
    /// The path of a component is the first of several stored filenames.
    ///
    /// `docs/formats/catia.md` §3.7. Counts the components whose filenames have
    /// one stem and whose stated kind selects none of them.
    AssemblyComponentPathAssumed,
    /// A connection between components of a product was not transferred.
    ///
    /// `docs/formats/catia.md` §3.7.9. Charged once with the number of
    /// connections. The open remainder is CN-4565B.
    AssemblyConstraintsNotTransferred,
    /// A transferred constraint names an attribute that this decode does not
    /// read.
    ///
    /// `docs/formats/catia.md` §3.7.7. Charged once with the number of
    /// constraints. A constraint without a read activity transfers as active,
    /// and a joint without a read orientation has no alignment.
    AssemblyConstraintAttributeUnread,
    /// A connection holds the inputs of an assembly feature, which does not
    /// transfer.
    ///
    /// `docs/formats/catia.md` §3.7.6. Charged once with the number of
    /// connections. The open remainder is CN-4565B.
    AssemblyFeatureInputsNotTransferred,
    /// The relation of a constraint type is assumed.
    ///
    /// `docs/formats/catia.md` §3.7.7. Charged once with the number of
    /// constraints. The joint transfers with the stored type number. Open item
    /// CN-4565G.
    AssemblyConstraintKindAssumed,
    /// The stored geometry of a picked element has no reading.
    ///
    /// `docs/formats/catia.md` §3.7.8. Charged once with the number of
    /// elements. The connector names the element without its geometry. The
    /// open remainder is CN-4565B.
    AssemblyConnectorGeometryUnread,
    /// The outward sense of a picked face is assumed.
    ///
    /// `docs/formats/catia.md` §3.7.8. Charged once with the number of faces
    /// whose proxy is not stored. The plane of the connector is stored.
    AssemblyConnectorSenseAssumed,
    /// A product holds the data of another application.
    ///
    /// `docs/formats/catia.md` §3.7. Charged once with the number of container
    /// classes.
    AssemblyApplicationDataNotTransferred,
    /// The color of a product component has a rank that this decode assumes.
    ///
    /// `docs/formats/catia.md` §7.4. Charged once with the number of colors. A
    /// color that its record passes to the content overrides the colors in the
    /// content, and another one yields to them. Open item CN-4565C.
    AssemblyComponentColorRankAssumed,
    /// The position of an instance inside a component transfers in the frame of
    /// the component.
    ///
    /// `docs/formats/catia.md` §3.7.4. Charged once with the number of
    /// positions. Open item CN-4565D.
    AssemblyNestedPlacementAssumed,
    /// An instance inside a component states a position, a show state, or an
    /// activation state that does not transfer.
    ///
    /// `docs/formats/catia.md` §3.7.5. Charged once with the number of
    /// instances: the way to the instance has no reading, another instance with
    /// the same way has another state, the state is that of the bill of
    /// materials, or the component is flexible.
    AssemblyNestedStateNotTransferred,
    /// An instance with an activation state of zero is read as left out of the
    /// product or of the bill of materials.
    ///
    /// `docs/formats/catia.md` §3.7.2. Charged once with the number of
    /// instances. Open item CN-4565F.
    AssemblyActivationAssumed,
    /// A component instance of an older product stores no position.
    ///
    /// `docs/formats/catia.md` §3.7.4. Charged once when a transferred instance
    /// of a legacy run takes the frame of the definition that lists it.
    AssemblyInstancePlacementAssumed,
    /// A trim face uses handles outside the admitted visualization coordinate table.
    ///
    /// The face is omitted from the display tessellation. The note's leading
    /// count is the number of omitted faces.
    GeometryDisplayMeshFacesUnmapped,
    /// Several complete indexed visualization-point tables store different
    /// points, and neither the face runs nor a declared trim chain reads them.
    ///
    /// `docs/formats/catia.md` §5.4.2. The display tessellation is omitted.
    GeometryDisplayMeshTableUnreadable,
    /// A compact face record does not close as an upfront triangle, strip, or fan run.
    ///
    /// `docs/formats/catia.md` §5.4.3. The face is omitted from the compact
    /// tessellation. The note's leading count is the number of omitted faces.
    GeometryDisplayMeshCompactFaceUnread,
    /// A compact face-mesh node admits no closed oriented triangle on the stored geometry.
    ///
    /// `docs/formats/catia.md` §5.4.3. The compact tessellation is omitted.
    GeometryDisplayMeshCompactUnreadable,
    /// A compact face mesh used a one-byte count, color `b0`, or a `51` record
    /// that omits the color header.
    ///
    /// `docs/formats/catia.md` §5.4.3. The mesh is emitted.
    GeometryDisplayMeshCompactFormAssumed,
    /// A display face run closed on delimiter `10 14 04 ff ff 00 00 00` outside
    /// the standard and FBB walks of §5.2.
    ///
    /// `docs/formats/catia.md` §5.4.2. The mesh is emitted.
    GeometryDisplayMeshDelimiterAssumed,
    /// The curve of a standard edge misses its stored vertices (SN-4565F).
    ///
    /// The edge keeps the curve and states the miss as its tolerance, or keeps
    /// the curve without a parameter range.
    TopologyEdgeCurveMissesVertex,
    /// An E5 surfacic face mesh used the stored form after a closed
    /// visualization-point table.
    ///
    /// `docs/formats/catia.md` §5.4.4. The mesh is emitted.
    GeometryDisplayMeshSurfacicFormAssumed,
    /// A surfacic visualization table admits no held display mesh.
    ///
    /// `docs/formats/catia.md` §5.4.4. The surfacic tessellation is omitted.
    /// Open item SN-4565C records the unread remainder.
    GeometryDisplayMeshSurfacicUnreadable,
}
}

impl CatiaLossCode {
    /// The stable string identifier. This is the gating contract.
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::TopologyStandardSearchBounded => "topology.standard-search-bounded",
            Self::TopologyPlanarBoundaryBounded => "topology.planar-boundary-bounded",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::SourceNonPartDocumentKind => "source.non-part-document-kind",
            Self::AssemblyPlacementsNotTransferred => "assembly.placements-not-transferred",
            Self::AssemblyInstancesNotTransferred => "assembly.instances-not-transferred",
            Self::AssemblyComponentLinkUnread => "assembly.component-link-unread",
            Self::AssemblyInstancePartNumberAssumed => "assembly.instance-part-number-assumed",
            Self::AssemblyComponentPathAssumed => "assembly.component-path-assumed",
            Self::AssemblyConstraintAttributeUnread => "assembly.constraint-attribute-unread",
            Self::AssemblyConstraintsNotTransferred => "assembly.constraints-not-transferred",
            Self::AssemblyFeatureInputsNotTransferred => "assembly.feature-inputs-not-transferred",
            Self::AssemblyConstraintKindAssumed => "assembly.constraint-kind-assumed",
            Self::AssemblyConnectorGeometryUnread => "assembly.connector-geometry-unread",
            Self::AssemblyConnectorSenseAssumed => "assembly.connector-sense-assumed",
            Self::AssemblyApplicationDataNotTransferred => {
                "assembly.application-data-not-transferred"
            }
            Self::AssemblyComponentColorRankAssumed => "assembly.component-color-rank-assumed",
            Self::AssemblyNestedPlacementAssumed => "assembly.nested-placement-assumed",
            Self::AssemblyNestedStateNotTransferred => "assembly.nested-state-not-transferred",
            Self::AssemblyActivationAssumed => "assembly.activation-assumed",
            Self::AssemblyInstancePlacementAssumed => "assembly.instance-placement-assumed",
            Self::SourceRouteFellThrough => "source.route-fell-through",
            Self::SourceAnnotationCollision => "source.annotation-identity-collision",
            Self::SourceCatalogScanBounded => "source.catalog-scan-bounded",
            Self::SourceObjectGraphScanBounded => "source.object-graph-scan-bounded",
            Self::SourceAllocationReferenceReadingInferred => {
                "source.allocation-reference-reading-inferred"
            }
            Self::GeometryCarrierSummary => "geometry.carrier-summary",
            Self::GeometryRuledSheetExtended => "geometry.ruled-sheet-extended",
            Self::GeometryRollingSheetExtended => "geometry.rolling-sheet-extended",
            Self::GeometryRollingResultWindowInferred => "geometry.rolling-result-window-inferred",
            Self::GeometryRollingTailFlagInferred => "geometry.rolling-tail-flag-inferred",
            Self::GeometryRollingConstructionReadingInferred => {
                "geometry.rolling-construction-reading-inferred"
            }
            Self::GeometryRollingOffsetReadingInferred => {
                "geometry.rolling-offset-reading-inferred"
            }
            Self::GeometryPcurveTerminalReadingInferred => {
                "geometry.pcurve-terminal-reading-inferred"
            }
            Self::GeometrySphericalStationReadingInferred => {
                "geometry.spherical-station-reading-inferred"
            }
            Self::GeometrySplineEndpointReadingInferred => {
                "geometry.spline-endpoint-reading-inferred"
            }
            Self::TopologyAffineVertexReconciled => "topology.affine-vertex-reconciled",
            Self::GeometryConicBranchBoundsInferred => "geometry.conic-branch-bounds-inferred",
            Self::GeometryConicBranchUnresolved => "geometry.conic-branch-unresolved",
            Self::GeometryAntipodalSemicircleInferred => "geometry.antipodal-semicircle-inferred",
            Self::GeometryPlaneNormalInferred => "geometry.plane-normal-inferred",
            Self::GeometryParameterMapAccuracyInferred => {
                "geometry.parameter-map-accuracy-inferred"
            }
            Self::GeometrySurfaceParametersNotTransferred => {
                "geometry.surface-parameters-not-transferred"
            }
            Self::GeometrySurfaceExtrapolationNotTransferred => {
                "geometry.surface-extrapolation-not-transferred"
            }
            Self::GeometryPlaneBoundsNotTransferred => "geometry.plane-bounds-not-transferred",
            Self::GeometrySurfaceWeightsInferred => "geometry.surface-weights-inferred",
            Self::GeometrySurfaceWeightGridInferred => "geometry.surface-weight-grid-inferred",
            Self::GeometryNurbsDegree4InteriorInferred => {
                "geometry.nurbs-degree4-interior-inferred"
            }
            Self::GeometryNurbsInteriorMultiplicityInferred => {
                "geometry.nurbs-interior-multiplicity-inferred"
            }
            Self::GeometryPlanePcurveProjected => "geometry.plane-pcurve-projected",
            Self::GeometrySheetSurfaceFitted => "geometry.sheet-surface-fitted",
            Self::GeometryDirectrixCurveFitted => "geometry.directrix-curve-fitted",
            Self::GeometryRollingBallRailsAdjusted => "geometry.rolling-ball-rails-adjusted",
            Self::GeometryRollingBallAngleAssumed => "geometry.rolling-ball-angle-assumed",
            Self::GeometryRollingBallWideFormAssumed => "geometry.rolling-ball-wide-form-assumed",
            Self::GeometrySampledMapProfileAssumed => "geometry.sampled-map-profile-assumed",
            Self::GeometrySurfaceCopyAssumed => "geometry.surface-copy-assumed",
            Self::GeometryFaceLoopOffSurface => "geometry.face-loop-off-surface",
            Self::GeometrySurfaceCacheNotTransferred => "geometry.surface-cache-not-transferred",
            Self::GeometryPlanarCircleVertexRefined => "geometry.planar-circle-vertex-refined",
            Self::GeometryUnresolvedCarriers => "geometry.unresolved-carriers",
            Self::TopologyStandardPointsUnlinked => "topology.standard-points-unlinked",
            Self::GeometryBrepNotTransferred => "geometry.brep-not-transferred",
            Self::GeometryBrepAbsent => "geometry.brep-absent",
            Self::GeometryPlaneParametersInvalid => "geometry.plane-parameters-invalid",
            Self::GeometryAnalyticPayloadInvalid => "geometry.analytic-payload-invalid",
            Self::GeometryParameterRangeInvalid => "geometry.parameter-range-invalid",
            Self::GeometryPcurveRechartNonFinite => "geometry.pcurve-rechart-non-finite",
            Self::GeometryPcurveCirclePlaneMismatch => "geometry.pcurve-circle-plane-mismatch",
            Self::GeometryPcurveSourceUseUntransferred => {
                "geometry.pcurve-source-use-untransferred"
            }
            Self::GeometryFaceLocalFreeformNotTransferred => {
                "geometry.face-local-freeform-not-transferred"
            }
            Self::GeometryFreeformCoreMidBytesAssumed => "geometry.freeform-core-mid-bytes-assumed",
            Self::TopologyCurveSupportSplineFormAssumed => {
                "topology.curve-support-spline-form-assumed"
            }
            Self::TopologySurfaceRosterSequentialAssumed => {
                "topology.surface-roster-sequential-assumed"
            }
            Self::TopologySurfaceRosterSignatureAssumed => {
                "topology.surface-roster-signature-assumed"
            }
            Self::GeometryRevolutionProfileUnbound => "geometry.revolution-profile-unbound",
            Self::GeometryRevolutionWindingPcurvesDropped => {
                "geometry.revolution-winding-pcurves-dropped"
            }
            Self::GeometryLineProfileNotTransferred => "geometry.line-profile-not-transferred",
            Self::TopologyBoundaryGraphNotEmitted => "topology.boundary-graph-not-emitted",
            Self::TopologyFbbRowsWithheld => "topology.fbb-rows-withheld",
            Self::TopologyGraphNotBuilt => "topology.graph-not-built",
            Self::TopologySheetComponentsInferred => "topology.sheet-components-inferred",
            Self::TopologyE5GraphUnclosed => "topology.e5-graph-unclosed",
            Self::TopologyE5StageTie => "topology.e5-stage-tie",
            Self::TopologyE5FaceUnread => "topology.e5-face-unread",
            Self::GeometryE5FaceCarrierUnread => "geometry.e5-face-carrier-unread",
            Self::GeometryE5ReferencedCarrier => "geometry.e5-referenced-carrier",
            Self::GeometryPointRunEdgeSampled => "geometry.point-run-edge-sampled",
            Self::GeometryEdgeSectionAssumed => "geometry.edge-section-assumed",
            Self::GeometryEdgeCurveNotTransferred => "geometry.edge-curve-not-transferred",
            Self::GeometryPointRunConeFitted => "geometry.point-run-cone-fitted",
            Self::GeometryE5ReferencedNurbs => "geometry.e5-referenced-nurbs",
            Self::TopologyB5GaugeSubstituted => "topology.b5-gauge-substituted",
            Self::TopologyObjectStreamWorkSliceExhausted => {
                "topology.object-stream-work-slice-exhausted"
            }
            Self::TopologyB5GraphUnclosed => "topology.b5-graph-unclosed",
            Self::TopologyOwnedPatchSubset => "topology.owned-patch-subset",
            Self::TopologyUnselectedBodiesRetained => "topology.unselected-bodies-retained",
            Self::TopologyBodySelectionUnresolved => "topology.body-selection-unresolved",
            Self::TopologyOwnedPatchSenseInferred => "topology.owned-patch-sense-inferred",
            Self::TopologyEndpointStationReadingInferred => {
                "topology.endpoint-station-reading-inferred"
            }
            Self::TopologySharedBoundaryReconciled => "topology.shared-boundary-reconciled",
            Self::TopologyTrimIntervalFromCarrierBounds => {
                "topology.trim-interval-from-carrier-bounds"
            }
            Self::TopologyTwoEdgeBindingInferred => "topology.two-edge-binding-inferred",
            Self::TopologySheetPatchSearchBounded => "topology.sheet-patch-search-bounded",
            Self::TopologyB5FacesWithheld => "topology.b5-faces-withheld",
            Self::TopologyB5PopulationBounded => "topology.b5-population-bounded",
            Self::TopologyB5HiddenBodyAssumed => "topology.b5-hidden-body-assumed",
            Self::TopologyB5VertexGapAssumed => "topology.b5-vertex-gap-assumed",
            Self::TopologyZeroEntitySupportsRetained => "topology.zero-entity-supports-retained",
            Self::TopologyZeroEntityCandidatesBounded => "topology.zero-entity-candidates-bounded",
            Self::TopologyZeroEntityGaugeSubstituted => "topology.zero-entity-gauge-substituted",
            Self::TopologyZeroEntityNotTransferred => "topology.zero-entity-not-transferred",
            Self::TopologyZeroEntityFaceUnresolved => "topology.zero-entity-face-unresolved",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyClosedShellSolidInferred => "topology.closed-shell-solid-inferred",
            Self::TopologyRepeatedOwnerSlotInferred => "topology.repeated-owner-slot-inferred",
            Self::TopologyCoincidentVertexFanInferred => "topology.coincident-vertex-fan-inferred",
            Self::TopologyTableVertexToleranceRelaxed => "topology.table-vertex-tolerance-relaxed",
            Self::TopologyEmptyTrimPacketAssumed => "topology.empty-trim-packet-assumed",
            Self::TopologyBoundaryDirectionAssumed => "topology.boundary-direction-assumed",
            Self::TopologyStoredBoundaryOpen => "topology.stored-boundary-open",
            Self::TopologyBoundaryRunRowInferred => "topology.boundary-run-row-inferred",
            Self::HistoryModelingScopeUnresolved => "history.modeling-scope-unresolved",
            Self::HistoryObjectRecordsUnresolved => "history.object-records-unresolved",
            Self::HistoryObjectHeadFormAssumed => "history.object-head-form-assumed",
            Self::HistoryLegacyRunsUnresolved => "history.legacy-runs-unresolved",
            Self::HistoryRelationDependenciesBounded => "history.relation-dependencies-bounded",
            Self::HistoryFormulasUntransferred => "history.formulas-untransferred",
            Self::HistoryExternalParameterUnlinked => "history.external-parameter-unlinked",
            Self::HistoryFormulasInactive => "history.formulas-inactive",
            Self::HistoryFormulasUnchecked => "history.formulas-unchecked",
            Self::HistoryParameterUnitAssumed => "history.parameter-unit-assumed",
            Self::HistoryParameterValueUnread => "history.parameter-value-unread",
            Self::HistoryRulesUntransferred => "history.rules-untransferred",
            Self::HistoryRulesUnchecked => "history.rules-unchecked",
            Self::HistoryLawsAsPrograms => "history.laws-as-programs",
            Self::HistoryChecksAsParameters => "history.checks-as-parameters",
            Self::HistoryKnowledgeObjectsNative => "history.knowledge-objects-native",
            Self::HistoryParameterDomainsNative => "history.parameter-domains-native",
            Self::HistoryParameterQuantityNative => "history.parameter-quantity-native",
            Self::HistoryParameterToleranceNative => "history.parameter-tolerance-native",
            Self::DesignTableRowsAssumed => "design.table-rows-assumed",
            Self::DesignTableRowsUnstated => "design.table-rows-unstated",
            Self::HistoryFeaturesUnread => "history.features-unread",
            Self::HistoryObjectListEndAssumed => "history.object-list-end-assumed",
            Self::HistoryObjectListOpenerAssumed => "history.object-list-opener-assumed",
            Self::HistoryLegacyNamesUnresolved => "history.legacy-names-unresolved",
            Self::HistoryLegacyInlineQuantityUnread => "history.legacy-inline-quantity-unread",
            Self::DesignTreeRecordsUnstated => "design.tree-records-unstated",
            Self::DesignMemberListUnread => "design.member-list-unread",
            Self::DesignBooleanToolUnread => "design.boolean-tool-unread",
            Self::DesignStoredResultAssumed => "design.stored-result-assumed",
            Self::DesignStoredResultUnlinked => "design.stored-result-unlinked",
            Self::DesignFeaturesUngrouped => "design.features-ungrouped",
            Self::DesignMembersUnread => "design.members-unread",
            Self::DesignSetKindUnread => "design.set-kind-unread",
            Self::DesignSetsUnlisted => "design.sets-unlisted",
            Self::DesignRollbackUnread => "design.rollback-unread",
            Self::DesignSketchEntitiesUnread => "design.sketch-entities-unread",
            Self::DesignSketchSplineConditionsUnread => "design.sketch-spline-conditions-unread",
            Self::DesignProfileUnread => "design.profile-unread",
            Self::DesignProfileIdentityMismatch => "design.profile-identity-mismatch",
            Self::DesignSuppressionAssumed => "design.suppression-assumed",
            Self::DesignStateStale => "design.state-stale",
            Self::DesignSketchConstraintsUnstated => "design.sketch-constraints-unstated",
            Self::DesignLimitKindAssumed => "design.limit-kind-assumed",
            Self::DesignLimitUnread => "design.limit-unread",
            Self::DesignBlendSizeUnread => "design.blend-size-unread",
            Self::DesignOperandsUnread => "design.operands-unread",
            Self::DesignOperandSenseAssumed => "design.operand-sense-assumed",
            Self::DesignThicknessSideAssumed => "design.thickness-side-assumed",
            Self::DesignHoleRecessAssumed => "design.hole-recess-assumed",
            Self::DesignHoleRecessUnread => "design.hole-recess-unread",
            Self::DesignThreadReadingAssumed => "design.thread-reading-assumed",
            Self::DesignSheetMetalReadingAssumed => "design.sheet-metal-reading-assumed",
            Self::DesignPickLimitsUnread => "design.pick-limits-unread",
            Self::DesignNamesUnstated => "design.names-unstated",
            Self::DesignNameFormAssumed => "design.name-form-assumed",
            Self::DesignPickExternal => "design.pick-external",
            Self::DesignResultUntransferred => "design.result-untransferred",
            Self::DesignPropagationAssumed => "design.propagation-assumed",
            Self::DesignDatumDefinitionAssumed => "design.datum-definition-assumed",
            Self::DesignDatumUnplaced => "design.datum-unplaced",
            Self::DesignSurfaceSideAssumed => "design.surface-side-assumed",
            Self::DesignSurfaceReadingAssumed => "design.surface-reading-assumed",
            Self::AttributesMaterialUntransferred => "attributes.material-untransferred",
            Self::AttributesPmiToleranceUntransferred => "attributes.pmi-tolerance-untransferred",
            Self::AttributesPmiSecondaryToleranceUntransferred => {
                "attributes.pmi-secondary-tolerance-untransferred"
            }
            Self::AttributesPmiMagnitudeUnresolved => "attributes.pmi-magnitude-unresolved",
            Self::AttributesPmiDatumSystemUnresolved => "attributes.pmi-datum-system-unresolved",
            Self::AttributesPmiTargetRosterUnresolved => "attributes.pmi-target-roster-unresolved",
            Self::AttributesPmiTopologyTargetUnresolved => {
                "attributes.pmi-topology-target-unresolved"
            }
            Self::AttributesPmiSemanticsUnresolved => "attributes.pmi-semantics-unresolved",
            Self::AttributesPmiFieldKeyUnresolved => "attributes.pmi-field-key-unresolved",
            Self::AttributesPmiCompositeLinkUntransferred => {
                "attributes.pmi-composite-link-untransferred"
            }
            Self::AttributesVisualizationUnbound => "attributes.visualization-unbound",
            Self::GeometryE5ShortCircleRemainder => "geometry.e5-short-circle-remainder",
            Self::TopologyE5LoopSurfaceOmitted => "topology.e5-loop-surface-omitted",
            Self::TopologyE5ResultUnread => "topology.e5-result-unread",
            Self::TopologyE5UnstoredBody => "topology.e5-unstored-body",
            Self::TopologyE5RecordTailUnread => "topology.e5-record-tail-unread",
            Self::TopologyE5NestedSpineFallback => "topology.e5-nested-spine-fallback",
            Self::TopologyE5NestedSpineWithheld => "topology.e5-nested-spine-withheld",
            Self::GeometryE5CofacetCurveAssumed => "geometry.e5-cofacet-curve-assumed",
            Self::GeometryE5VertexToleranceAssumed => "geometry.e5-vertex-tolerance-assumed",
            Self::GeometryE5WideSampleCount => "geometry.e5-wide-sample-count",
            Self::GeometryE5SupportProgramUnread => "geometry.e5-support-program-unread",
            Self::GeometryE5EarlyRecordUnread => "geometry.e5-early-record-unread",
            Self::GeometryE5NurbsFormAssumed => "geometry.e5-nurbs-form-assumed",
            Self::GeometryE5FormAssumed => "geometry.e5-form-assumed",
            Self::GeometryE5JetNativeRange => "geometry.e5-jet-native-range",
            Self::GeometryDisplayMeshFacesUnmapped => "geometry.display-mesh-face-unmapped",
            Self::GeometryDisplayMeshTableUnreadable => "geometry.display-mesh-table-unreadable",
            Self::GeometryDisplayMeshCompactFaceUnread => {
                "geometry.display-mesh-compact-face-unread"
            }
            Self::GeometryDisplayMeshCompactUnreadable => {
                "geometry.display-mesh-compact-unreadable"
            }
            Self::GeometryDisplayMeshCompactFormAssumed => {
                "geometry.display-mesh-compact-form-assumed"
            }
            Self::GeometryDisplayMeshDelimiterAssumed => "geometry.display-mesh-delimiter-assumed",
            Self::TopologyEdgeCurveMissesVertex => "topology.edge-curve-misses-vertex",
            Self::GeometryDisplayMeshSurfacicFormAssumed => {
                "geometry.display-mesh-surfacic-form-assumed"
            }
            Self::GeometryDisplayMeshSurfacicUnreadable => {
                "geometry.display-mesh-surfacic-unreadable"
            }
        }
    }

    /// The severity of this loss.
    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::GeometryCarrierSummary | Self::GeometryBrepAbsent => Severity::Info,
            Self::GeometryUnresolvedCarriers
            | Self::GeometryBrepNotTransferred
            | Self::TopologyBoundaryGraphNotEmitted
            | Self::TopologyFbbRowsWithheld
            | Self::TopologyGraphNotBuilt
            | Self::TopologyE5GraphUnclosed
            | Self::TopologyObjectStreamWorkSliceExhausted
            | Self::TopologyB5GraphUnclosed
            | Self::TopologyZeroEntityNotTransferred
            | Self::TopologyZeroEntityFaceUnresolved
            | Self::HistoryModelingScopeUnresolved
            | Self::HistoryObjectRecordsUnresolved
            | Self::HistoryLegacyRunsUnresolved => Severity::Blocking,
            _ => Severity::Warning,
        }
    }

    /// The shared cross-codec category this loss reports under.
    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::HeaderControlsOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::SourceRouteFellThrough
            | Self::SourceAnnotationCollision
            | Self::SourceCatalogScanBounded
            | Self::SourceObjectGraphScanBounded
            | Self::SourceNonPartDocumentKind
            | Self::SourceAllocationReferenceReadingInferred
            | Self::TopologySheetComponentsInferred
            | Self::HistoryFormulasUnchecked
            | Self::HistoryParameterUnitAssumed
            | Self::HistoryRulesUnchecked
            | Self::HistoryLawsAsPrograms
            | Self::HistoryChecksAsParameters
            | Self::DesignTableRowsAssumed
            | Self::HistoryObjectListEndAssumed
            | Self::HistoryObjectListOpenerAssumed
            | Self::HistoryLegacyInlineQuantityUnread
            | Self::GeometryRollingResultWindowInferred
            | Self::GeometryRollingTailFlagInferred
            | Self::GeometryRollingConstructionReadingInferred
            | Self::GeometryRollingOffsetReadingInferred
            | Self::GeometrySplineEndpointReadingInferred
            | Self::GeometrySphericalStationReadingInferred
            | Self::GeometryPcurveTerminalReadingInferred
            | Self::GeometryE5ShortCircleRemainder
            | Self::TopologyE5LoopSurfaceOmitted
            | Self::TopologyE5ResultUnread
            | Self::TopologyE5UnstoredBody
            | Self::TopologyE5RecordTailUnread
            | Self::TopologyE5NestedSpineFallback
            | Self::GeometryE5CofacetCurveAssumed
            | Self::GeometryE5VertexToleranceAssumed
            | Self::TopologyE5StageTie
            | Self::GeometryE5WideSampleCount
            | Self::GeometryE5SupportProgramUnread
            | Self::GeometryE5EarlyRecordUnread
            | Self::GeometryE5NurbsFormAssumed
            | Self::GeometryE5FormAssumed
            | Self::GeometryE5JetNativeRange
            | Self::GeometryDisplayMeshCompactFormAssumed
            | Self::GeometryDisplayMeshDelimiterAssumed
            | Self::GeometryDisplayMeshSurfacicFormAssumed
            | Self::GeometryFreeformCoreMidBytesAssumed
            | Self::TopologyCurveSupportSplineFormAssumed
            | Self::TopologySurfaceRosterSequentialAssumed
            | Self::TopologySurfaceRosterSignatureAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::GeometryCarrierSummary => LossTaxonomy::CarrierSummary,
            Self::GeometryRollingSheetExtended
            | Self::GeometryRuledSheetExtended
            | Self::GeometryParameterMapAccuracyInferred
            | Self::GeometrySurfaceWeightsInferred
            | Self::GeometrySurfaceWeightGridInferred
            | Self::GeometryNurbsDegree4InteriorInferred
            | Self::GeometryNurbsInteriorMultiplicityInferred
            | Self::GeometryPlanePcurveProjected
            | Self::GeometryConicBranchBoundsInferred
            | Self::GeometryAntipodalSemicircleInferred
            | Self::GeometryPlaneNormalInferred
            | Self::GeometrySheetSurfaceFitted
            | Self::GeometryDirectrixCurveFitted
            | Self::GeometryRollingBallRailsAdjusted
            | Self::GeometryRollingBallAngleAssumed
            | Self::GeometryRollingBallWideFormAssumed
            | Self::GeometrySampledMapProfileAssumed
            | Self::GeometrySurfaceCopyAssumed
            | Self::GeometryFaceLoopOffSurface
            | Self::GeometryPlanarCircleVertexRefined
            | Self::GeometryE5ReferencedCarrier
            | Self::GeometryPointRunEdgeSampled
            | Self::GeometryPointRunConeFitted
            | Self::GeometryEdgeSectionAssumed
            | Self::GeometryE5ReferencedNurbs => LossTaxonomy::GeometryAgreementSampled,
            Self::GeometrySurfaceParametersNotTransferred
            | Self::GeometrySurfaceExtrapolationNotTransferred
            | Self::GeometryPlaneBoundsNotTransferred
            | Self::GeometryUnresolvedCarriers
            | Self::GeometryE5FaceCarrierUnread
            | Self::GeometryBrepNotTransferred
            | Self::GeometryDisplayMeshFacesUnmapped
            | Self::GeometryDisplayMeshTableUnreadable
            | Self::GeometryDisplayMeshCompactFaceUnread
            | Self::GeometryDisplayMeshCompactUnreadable
            | Self::GeometryDisplayMeshSurfacicUnreadable
            | Self::GeometryPlaneParametersInvalid
            | Self::GeometryAnalyticPayloadInvalid
            | Self::GeometryParameterRangeInvalid
            | Self::GeometryPcurveRechartNonFinite
            | Self::GeometryPcurveCirclePlaneMismatch
            | Self::GeometryPcurveSourceUseUntransferred
            | Self::GeometryFaceLocalFreeformNotTransferred
            | Self::GeometryRevolutionProfileUnbound
            | Self::GeometryRevolutionWindingPcurvesDropped
            | Self::GeometryConicBranchUnresolved
            | Self::GeometryEdgeCurveNotTransferred
            | Self::GeometrySurfaceCacheNotTransferred
            | Self::GeometryLineProfileNotTransferred
            | Self::GeometryBrepAbsent => LossTaxonomy::GeometryNotTransferred,
            Self::TopologyStandardSearchBounded
            | Self::TopologyPlanarBoundaryBounded
            | Self::TopologyBoundaryGraphNotEmitted
            | Self::TopologyFbbRowsWithheld
            | Self::TopologyGraphNotBuilt
            | Self::TopologyE5GraphUnclosed
            | Self::TopologyE5FaceUnread
            | Self::TopologyE5NestedSpineWithheld
            | Self::TopologyB5GaugeSubstituted
            | Self::TopologyObjectStreamWorkSliceExhausted
            | Self::TopologyB5GraphUnclosed
            | Self::TopologyOwnedPatchSubset
            | Self::TopologyBodySelectionUnresolved
            | Self::TopologySheetPatchSearchBounded
            | Self::TopologyB5FacesWithheld
            | Self::TopologyB5PopulationBounded
            | Self::TopologyB5HiddenBodyAssumed
            | Self::TopologyB5VertexGapAssumed
            | Self::TopologyZeroEntityCandidatesBounded
            | Self::TopologyZeroEntitySupportsRetained
            | Self::TopologyZeroEntityNotTransferred
            | Self::TopologyZeroEntityFaceUnresolved
            | Self::TopologyStandardPointsUnlinked
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyStoredBoundaryOpen => LossTaxonomy::TopologyNotTransferred,
            Self::TopologyZeroEntityGaugeSubstituted
            | Self::TopologyAffineVertexReconciled
            | Self::TopologyOwnedPatchSenseInferred
            | Self::TopologyEndpointStationReadingInferred
            | Self::TopologyTrimIntervalFromCarrierBounds
            | Self::TopologySharedBoundaryReconciled
            | Self::TopologyTwoEdgeBindingInferred
            | Self::TopologyClosedShellSolidInferred
            | Self::TopologyRepeatedOwnerSlotInferred
            | Self::TopologyCoincidentVertexFanInferred
            | Self::TopologyTableVertexToleranceRelaxed
            | Self::TopologyEmptyTrimPacketAssumed
            | Self::TopologyBoundaryDirectionAssumed
            | Self::TopologyBoundaryRunRowInferred
            | Self::TopologyEdgeCurveMissesVertex => LossTaxonomy::TopologyGaugeSubstituted,
            Self::AttributesMaterialUntransferred
            | Self::AttributesPmiToleranceUntransferred
            | Self::AttributesPmiSecondaryToleranceUntransferred
            | Self::AttributesPmiMagnitudeUnresolved
            | Self::AttributesPmiDatumSystemUnresolved
            | Self::AttributesPmiTargetRosterUnresolved
            | Self::AttributesPmiTopologyTargetUnresolved
            | Self::AttributesPmiSemanticsUnresolved
            | Self::AttributesPmiFieldKeyUnresolved
            | Self::AttributesPmiCompositeLinkUntransferred
            | Self::AssemblyComponentColorRankAssumed
            | Self::AttributesVisualizationUnbound => LossTaxonomy::AttributesNotTransferred,
            Self::AssemblyPlacementsNotTransferred
            | Self::AssemblyNestedPlacementAssumed
            | Self::AssemblyNestedStateNotTransferred
            | Self::AssemblyActivationAssumed
            | Self::AssemblyInstancePlacementAssumed => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
            Self::AssemblyInstancesNotTransferred
            | Self::AssemblyComponentLinkUnread
            | Self::AssemblyInstancePartNumberAssumed
            | Self::AssemblyComponentPathAssumed => LossTaxonomy::AssemblyComponentsExternal,
            Self::HistoryModelingScopeUnresolved
            | Self::HistoryObjectRecordsUnresolved
            | Self::HistoryObjectHeadFormAssumed
            | Self::HistoryLegacyRunsUnresolved
            | Self::HistoryLegacyNamesUnresolved
            | Self::HistoryRelationDependenciesBounded
            | Self::HistoryFormulasUntransferred
            | Self::HistoryExternalParameterUnlinked
            | Self::HistoryFormulasInactive
            | Self::HistoryParameterValueUnread
            | Self::HistoryRulesUntransferred
            | Self::HistoryKnowledgeObjectsNative
            | Self::HistoryParameterDomainsNative
            | Self::HistoryParameterQuantityNative
            | Self::HistoryParameterToleranceNative
            | Self::DesignTableRowsUnstated
            | Self::HistoryFeaturesUnread
            | Self::TopologyUnselectedBodiesRetained
            | Self::AssemblyConstraintsNotTransferred
            | Self::AssemblyConstraintAttributeUnread
            | Self::AssemblyFeatureInputsNotTransferred
            | Self::AssemblyConstraintKindAssumed
            | Self::AssemblyConnectorGeometryUnread
            | Self::AssemblyConnectorSenseAssumed
            | Self::AssemblyApplicationDataNotTransferred => LossTaxonomy::FeatureHistoryRetained,
            Self::DesignTreeRecordsUnstated
            | Self::DesignMemberListUnread
            | Self::DesignBooleanToolUnread
            | Self::DesignStoredResultAssumed
            | Self::DesignStoredResultUnlinked
            | Self::DesignFeaturesUngrouped
            | Self::DesignMembersUnread
            | Self::DesignSetKindUnread
            | Self::DesignSetsUnlisted
            | Self::DesignRollbackUnread
            | Self::DesignSketchEntitiesUnread
            | Self::DesignSketchSplineConditionsUnread
            | Self::DesignSuppressionAssumed
            | Self::DesignStateStale
            | Self::DesignSketchConstraintsUnstated
            | Self::DesignLimitKindAssumed
            | Self::DesignLimitUnread
            | Self::DesignProfileUnread
            | Self::DesignProfileIdentityMismatch
            | Self::DesignBlendSizeUnread
            | Self::DesignOperandsUnread
            | Self::DesignOperandSenseAssumed
            | Self::DesignThicknessSideAssumed
            | Self::DesignHoleRecessAssumed
            | Self::DesignHoleRecessUnread
            | Self::DesignThreadReadingAssumed
            | Self::DesignSheetMetalReadingAssumed
            | Self::DesignPickLimitsUnread
            | Self::DesignNamesUnstated
            | Self::DesignNameFormAssumed
            | Self::DesignPickExternal
            | Self::DesignResultUntransferred
            | Self::DesignPropagationAssumed
            | Self::DesignDatumDefinitionAssumed
            | Self::DesignDatumUnplaced
            | Self::DesignSurfaceSideAssumed
            | Self::DesignSurfaceReadingAssumed => LossTaxonomy::FeatureHistoryRetained,
        }
    }

    /// Namespaced [`LossKind`] for this local code, classified by taxonomy.
    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        LossKind::namespaced(
            cadmpeg_ir::loss_namespace!("catia"),
            self.code(),
            self.shared_taxonomy(),
        )
    }

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `catia/<local>`. Severity comes from the local
    /// code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::CatiaLossCode;

    /// Value-level golden: the stable string form of every code, pinned.
    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = CatiaLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "source.dialect-unverified",
                "metadata.header-controls-omitted",
                "source.non-part-document-kind",
                "source.route-fell-through",
                "source.annotation-identity-collision",
                "source.catalog-scan-bounded",
                "source.object-graph-scan-bounded",
                "source.allocation-reference-reading-inferred",
                "geometry.carrier-summary",
                "geometry.rolling-sheet-extended",
                "geometry.ruled-sheet-extended",
                "geometry.rolling-result-window-inferred",
                "geometry.rolling-tail-flag-inferred",
                "geometry.rolling-construction-reading-inferred",
                "geometry.rolling-offset-reading-inferred",
                "geometry.pcurve-terminal-reading-inferred",
                "geometry.spherical-station-reading-inferred",
                "geometry.spline-endpoint-reading-inferred",
                "topology.affine-vertex-reconciled",
                "geometry.parameter-map-accuracy-inferred",
                "geometry.surface-parameters-not-transferred",
                "geometry.surface-extrapolation-not-transferred",
                "geometry.plane-bounds-not-transferred",
                "geometry.surface-weights-inferred",
                "geometry.surface-weight-grid-inferred",
                "geometry.nurbs-degree4-interior-inferred",
                "geometry.nurbs-interior-multiplicity-inferred",
                "geometry.plane-pcurve-projected",
                "geometry.conic-branch-bounds-inferred",
                "geometry.conic-branch-unresolved",
                "geometry.antipodal-semicircle-inferred",
                "geometry.plane-normal-inferred",
                "geometry.sheet-surface-fitted",
                "geometry.rolling-ball-rails-adjusted",
                "geometry.directrix-curve-fitted",
                "geometry.rolling-ball-angle-assumed",
                "geometry.rolling-ball-wide-form-assumed",
                "geometry.sampled-map-profile-assumed",
                "geometry.surface-copy-assumed",
                "geometry.face-loop-off-surface",
                "geometry.surface-cache-not-transferred",
                "geometry.planar-circle-vertex-refined",
                "geometry.unresolved-carriers",
                "geometry.brep-not-transferred",
                "geometry.brep-absent",
                "topology.standard-points-unlinked",
                "geometry.plane-parameters-invalid",
                "geometry.analytic-payload-invalid",
                "geometry.parameter-range-invalid",
                "geometry.pcurve-rechart-non-finite",
                "geometry.pcurve-circle-plane-mismatch",
                "geometry.pcurve-source-use-untransferred",
                "geometry.face-local-freeform-not-transferred",
                "geometry.freeform-core-mid-bytes-assumed",
                "geometry.revolution-profile-unbound",
                "geometry.revolution-winding-pcurves-dropped",
                "geometry.line-profile-not-transferred",
                "topology.curve-support-spline-form-assumed",
                "topology.surface-roster-sequential-assumed",
                "topology.surface-roster-signature-assumed",
                "topology.boundary-graph-not-emitted",
                "topology.fbb-rows-withheld",
                "topology.graph-not-built",
                "topology.sheet-components-inferred",
                "topology.standard-search-bounded",
                "topology.planar-boundary-bounded",
                "topology.e5-graph-unclosed",
                "topology.e5-stage-tie",
                "topology.e5-face-unread",
                "geometry.e5-face-carrier-unread",
                "geometry.e5-referenced-carrier",
                "geometry.point-run-edge-sampled",
                "geometry.edge-section-assumed",
                "geometry.edge-curve-not-transferred",
                "geometry.point-run-cone-fitted",
                "geometry.e5-referenced-nurbs",
                "topology.b5-gauge-substituted",
                "topology.object-stream-work-slice-exhausted",
                "topology.b5-graph-unclosed",
                "topology.owned-patch-subset",
                "topology.unselected-bodies-retained",
                "topology.body-selection-unresolved",
                "topology.owned-patch-sense-inferred",
                "topology.endpoint-station-reading-inferred",
                "topology.trim-interval-from-carrier-bounds",
                "topology.shared-boundary-reconciled",
                "topology.two-edge-binding-inferred",
                "topology.sheet-patch-search-bounded",
                "topology.b5-faces-withheld",
                "topology.b5-population-bounded",
                "topology.b5-hidden-body-assumed",
                "topology.b5-vertex-gap-assumed",
                "topology.zero-entity-supports-retained",
                "topology.zero-entity-candidates-bounded",
                "topology.zero-entity-gauge-substituted",
                "topology.zero-entity-not-transferred",
                "topology.zero-entity-face-unresolved",
                "topology.face-boundary-unstated",
                "topology.closed-shell-solid-inferred",
                "topology.repeated-owner-slot-inferred",
                "topology.coincident-vertex-fan-inferred",
                "topology.table-vertex-tolerance-relaxed",
                "topology.empty-trim-packet-assumed",
                "topology.boundary-direction-assumed",
                "topology.stored-boundary-open",
                "topology.boundary-run-row-inferred",
                "history.modeling-scope-unresolved",
                "history.object-records-unresolved",
                "history.object-head-form-assumed",
                "history.legacy-runs-unresolved",
                "history.relation-dependencies-bounded",
                "history.formulas-untransferred",
                "history.external-parameter-unlinked",
                "history.formulas-inactive",
                "history.formulas-unchecked",
                "history.parameter-unit-assumed",
                "history.parameter-value-unread",
                "history.rules-untransferred",
                "history.rules-unchecked",
                "history.laws-as-programs",
                "history.checks-as-parameters",
                "history.knowledge-objects-native",
                "history.parameter-domains-native",
                "history.parameter-quantity-native",
                "history.parameter-tolerance-native",
                "design.table-rows-assumed",
                "design.table-rows-unstated",
                "history.features-unread",
                "history.object-list-end-assumed",
                "history.object-list-opener-assumed",
                "history.legacy-names-unresolved",
                "history.legacy-inline-quantity-unread",
                "design.tree-records-unstated",
                "design.member-list-unread",
                "design.boolean-tool-unread",
                "design.stored-result-assumed",
                "design.stored-result-unlinked",
                "design.features-ungrouped",
                "design.members-unread",
                "design.set-kind-unread",
                "design.sets-unlisted",
                "design.rollback-unread",
                "design.sketch-entities-unread",
                "design.sketch-spline-conditions-unread",
                "design.profile-unread",
                "design.profile-identity-mismatch",
                "design.suppression-assumed",
                "design.state-stale",
                "design.sketch-constraints-unstated",
                "design.limit-kind-assumed",
                "design.limit-unread",
                "design.blend-size-unread",
                "design.operands-unread",
                "design.operand-sense-assumed",
                "design.thickness-side-assumed",
                "design.hole-recess-assumed",
                "design.hole-recess-unread",
                "design.thread-reading-assumed",
                "design.sheet-metal-reading-assumed",
                "design.pick-limits-unread",
                "design.names-unstated",
                "design.name-form-assumed",
                "design.pick-external",
                "design.result-untransferred",
                "design.propagation-assumed",
                "design.datum-definition-assumed",
                "design.datum-unplaced",
                "design.surface-side-assumed",
                "design.surface-reading-assumed",
                "attributes.material-untransferred",
                "attributes.pmi-tolerance-untransferred",
                "attributes.pmi-secondary-tolerance-untransferred",
                "attributes.pmi-magnitude-unresolved",
                "attributes.pmi-datum-system-unresolved",
                "attributes.pmi-target-roster-unresolved",
                "attributes.pmi-topology-target-unresolved",
                "attributes.pmi-semantics-unresolved",
                "attributes.pmi-field-key-unresolved",
                "attributes.pmi-composite-link-untransferred",
                "attributes.visualization-unbound",
                "geometry.e5-short-circle-remainder",
                "topology.e5-loop-surface-omitted",
                "topology.e5-result-unread",
                "topology.e5-unstored-body",
                "topology.e5-record-tail-unread",
                "geometry.e5-wide-sample-count",
                "geometry.e5-support-program-unread",
                "geometry.e5-early-record-unread",
                "geometry.e5-nurbs-form-assumed",
                "geometry.e5-form-assumed",
                "geometry.e5-jet-native-range",
                "topology.e5-nested-spine-fallback",
                "topology.e5-nested-spine-withheld",
                "geometry.e5-cofacet-curve-assumed",
                "geometry.e5-vertex-tolerance-assumed",
                "assembly.placements-not-transferred",
                "assembly.instances-not-transferred",
                "assembly.component-link-unread",
                "assembly.instance-part-number-assumed",
                "assembly.component-path-assumed",
                "assembly.constraints-not-transferred",
                "assembly.constraint-attribute-unread",
                "assembly.feature-inputs-not-transferred",
                "assembly.constraint-kind-assumed",
                "assembly.connector-geometry-unread",
                "assembly.connector-sense-assumed",
                "assembly.application-data-not-transferred",
                "assembly.component-color-rank-assumed",
                "assembly.nested-placement-assumed",
                "assembly.nested-state-not-transferred",
                "assembly.activation-assumed",
                "assembly.instance-placement-assumed",
                "geometry.display-mesh-face-unmapped",
                "geometry.display-mesh-table-unreadable",
                "geometry.display-mesh-compact-face-unread",
                "geometry.display-mesh-compact-unreadable",
                "geometry.display-mesh-compact-form-assumed",
                "geometry.display-mesh-delimiter-assumed",
                "topology.edge-curve-misses-vertex",
                "geometry.display-mesh-surfacic-form-assumed",
                "geometry.display-mesh-surfacic-unreadable",
            ]
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            CatiaLossCode::ALL.iter().map(|code| code.code()),
            |byte| byte.is_ascii_lowercase() || byte.is_ascii_digit(),
        );
    }

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in CatiaLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert!(note.provenance.is_none());
        }
    }
}
