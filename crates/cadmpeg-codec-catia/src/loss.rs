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
    /// Container document kind is not a `.CATPart` (`CATProduct`, `CGR`, `CATShape`, or `CATDrawing`).
    SourceNonPartDocumentKind,
    /// A decode route refused source records and then transferred no model, so
    /// the decode continued to the next route or to the metadata fallback.
    SourceRouteFellThrough,
    /// Carrier populations assigned conflicting annotations to one identity.
    SourceAnnotationCollision,
    /// The `7C02` catalog scan skipped candidates at its walk allowance.
    SourceCatalogScanBounded,
    /// Consolidated allocation journal stepped backward on signed header tokens.
    SourceAllocationBackwardDeltaInferred,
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
    /// A rolling chart uses a reference-closed eight-reference construction.
    GeometryRollingConstructionReadingInferred,
    /// Native rolling result rails select the offset sign at each support layer.
    GeometryRollingOffsetReadingInferred,
    /// A padded single-span pcurve carries an unassigned terminal control.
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
    /// A model-space curve supplies a bounded plane projection.
    GeometryPlanePcurveProjected,
    /// A witnessed conic branch exceeds the incident face bounds.
    GeometryConicBranchBoundsInferred,
    /// An antipodal semicircle pair fell back to loop ordering without an adjacent-face witness.
    GeometryAntipodalSemicircleInferred,
    /// A zero-thickness axis-aligned standard plane normal sign was inferred from part bounds.
    GeometryPlaneNormalInferred,
    /// A sheet face uses a fitted surface carrier.
    GeometrySheetSurfaceFitted,
    /// A transferred rolling-ball fit uses adjusted rail points.
    GeometryRollingBallRailsAdjusted,
    /// Planar circle-circle intersection vertices were snapped from stored f32 positions.
    GeometryPlanarCircleVertexRefined,
    /// Transferred model retains unresolved curve or surface carriers.
    GeometryUnresolvedCarriers,
    /// No B-rep geometry was transferred for this storage variant.
    GeometryBrepNotTransferred,
    /// Standard points remain separate from the wire edge endpoints.
    TopologyStandardPointsUnlinked,
    /// Plane surface records lacked valid tag-bridged parameter records.
    GeometryPlaneParametersInvalid,
    /// Analytic surface records had a non-finite or out-of-range payload.
    GeometryAnalyticPayloadInvalid,
    /// A record stated a parameter range that is non-finite or not increasing.
    GeometryParameterRangeInvalid,
    /// Equivalent support charts produce non-finite pcurve coordinates.
    GeometryPcurveRechartNonFinite,
    /// A spherical UV chord leaves its source circle plane.
    GeometryPcurveCirclePlaneMismatch,
    /// A source-owned pcurve lacks a complete neutral boundary binding.
    GeometryPcurveSourceUseUntransferred,
    /// Face-local free-form carriers retain identity without aliased geometry.
    GeometryFaceLocalFreeformNotTransferred,
    /// Revolution carriers retain profile identity without bound directrices.
    GeometryRevolutionProfileUnbound,
    /// Coedge pcurve uses were discarded when revolution wire winding flipped the edge arc.
    GeometryRevolutionWindingPcurvesDropped,
    /// Consolidated line-profile records were not transferred by the active route.
    GeometryLineProfileNotTransferred,
    /// Detected FBB face rows were not emitted as a B-rep boundary graph.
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
    /// Two class-`0x01` bodies share the longest face roster (E5-12).
    TopologyE5StageTie,
    /// A class-`0xf4` face uses the surface named by its carrier reference.
    /// The record stores no evaluated offset, and the face is transferred on that surface.
    GeometryE5ReferencedCarrier,
    /// Complete B5 topology transfers under an inferred face-orientation and body-kind gauge.
    TopologyB5GaugeSubstituted,
    /// Object-stream graph exceeded the bounded work slice.
    TopologyObjectStreamWorkSliceExhausted,
    /// Object-stream and NURBS carriers decoded, but the B5 graph did not close.
    TopologyB5GraphUnclosed,
    /// Fitted face subsets represent only part of a native body.
    TopologyOwnedPatchSubset,
    /// Unselected native body rosters stay outside the neutral bounded subset.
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
    /// Endpoint surface membership used the widened 1.5e-2 mm face-bounds tolerance.
    TopologySurfaceMembershipToleranceRelaxed,
    /// Native endpoint pair was retained after incident-face checks rejected all pairs.
    TopologyNativeEndpointPairOnFaceUnverified,
    /// Outer declarations do not select one physically contained object graph.
    HistoryModelingScopeUnresolved,
    /// Modeling-scope object-graph field records remain unresolved.
    HistoryObjectRecordsUnresolved,
    /// Legacy design runs keep unresolved selectors and relations. A mapped
    /// class suffix transfers the feature; its operands stay unresolved.
    HistoryLegacyRunsUnresolved,
    /// Configuration-row links kept no intervening entities at their allowance.
    HistoryConfigurationRowOrderBounded,
    /// Relations kept no parameter dependencies at their allowance.
    HistoryRelationDependenciesBounded,
    /// Typed two-definition value chains stay native without a neutral parameter.
    HistoryDefinitionChainsRetained,
    /// No feature result is read, so the part's bodies are unproduced.
    HistoryFeaturesUnread,
    /// Design parameters and `Range` nominals read stored `E7` and `E8` literals
    /// as the values one and zero.
    HistoryParameterLiteralAssumed,
    /// A feature-suffix `ANGLE` magnitude is read as degrees and transferred
    /// in radians. Open item DI-37 records the unit.
    HistoryFeatureAngleUnitAssumed,
    /// A legacy inline role value whose role does not establish a physical
    /// quantity transfers as its stored real number without a unit.
    HistoryLegacyInlineQuantityUnread,
    /// Parameters that hold an input parameter the decoder resolved as text,
    /// or omit it, and state no dependency on that parameter.
    DesignParameterReferenceAsText,
    /// Unread feature trees and omitted tree placements.
    DesignTreeRecordsUnstated,
    /// A stated container has an unread member list.
    DesignMemberListUnread,
    /// A Boolean feature has no stated body tool.
    DesignBooleanToolUnread,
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
    /// Roster point and line curves, construction, and profile membership
    /// stay unread.
    DesignSketchEntitiesUnread,
    /// Sketch constraints of a kind other than native are not restated.
    DesignSketchConstraintsUnstated,
    /// Materials, unbound NURBS caches, and document metadata were not transferred.
    AttributesMaterialsMetadataNotTransferred,
    /// Dimension scalars retain no admitted physical-quantity discriminator.
    AttributesDimensionQuantityUnresolved,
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
    /// Visualization value blocks lack a proven typed face or body target.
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
    /// A product instance has no transferred placement.
    ///
    /// `docs/formats/catia.md` §3.7. The occurrence records the instance name
    /// and no placement. Charged once when a product transfers an instance.
    /// The open remainder is CN-01.
    AssemblyPlacementsNotTransferred,
    /// A trim face uses handles outside the admitted visualization coordinate table.
    ///
    /// The face is omitted from the display tessellation. The note's leading
    /// count is the number of omitted faces.
    GeometryDisplayMeshFacesUnmapped,
    /// An indexed visualization-point header does not admit one coordinate table.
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
            Self::SourceNonPartDocumentKind => "source.non-part-document-kind",
            Self::AssemblyPlacementsNotTransferred => "assembly.placements-not-transferred",
            Self::SourceRouteFellThrough => "source.route-fell-through",
            Self::SourceAnnotationCollision => "source.annotation-identity-collision",
            Self::SourceCatalogScanBounded => "source.catalog-scan-bounded",
            Self::SourceAllocationBackwardDeltaInferred => {
                "source.allocation-backward-delta-inferred"
            }
            Self::SourceAllocationReferenceReadingInferred => {
                "source.allocation-reference-reading-inferred"
            }
            Self::GeometryCarrierSummary => "geometry.carrier-summary",
            Self::GeometryRuledSheetExtended => "geometry.ruled-sheet-extended",
            Self::GeometryRollingSheetExtended => "geometry.rolling-sheet-extended",
            Self::GeometryRollingResultWindowInferred => "geometry.rolling-result-window-inferred",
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
            Self::GeometryPlanePcurveProjected => "geometry.plane-pcurve-projected",
            Self::GeometrySheetSurfaceFitted => "geometry.sheet-surface-fitted",
            Self::GeometryRollingBallRailsAdjusted => "geometry.rolling-ball-rails-adjusted",
            Self::GeometryPlanarCircleVertexRefined => "geometry.planar-circle-vertex-refined",
            Self::GeometryUnresolvedCarriers => "geometry.unresolved-carriers",
            Self::TopologyStandardPointsUnlinked => "topology.standard-points-unlinked",
            Self::GeometryBrepNotTransferred => "geometry.brep-not-transferred",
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
            Self::GeometryE5ReferencedCarrier => "geometry.e5-referenced-carrier",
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
            Self::TopologyZeroEntitySupportsRetained => "topology.zero-entity-supports-retained",
            Self::TopologyZeroEntityCandidatesBounded => "topology.zero-entity-candidates-bounded",
            Self::TopologyZeroEntityGaugeSubstituted => "topology.zero-entity-gauge-substituted",
            Self::TopologyZeroEntityNotTransferred => "topology.zero-entity-not-transferred",
            Self::TopologyZeroEntityFaceUnresolved => "topology.zero-entity-face-unresolved",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyClosedShellSolidInferred => "topology.closed-shell-solid-inferred",
            Self::TopologySurfaceMembershipToleranceRelaxed => {
                "topology.surface-membership-tolerance-relaxed"
            }
            Self::TopologyNativeEndpointPairOnFaceUnverified => {
                "topology.native-endpoint-pair-on-face-unverified"
            }
            Self::HistoryModelingScopeUnresolved => "history.modeling-scope-unresolved",
            Self::HistoryObjectRecordsUnresolved => "history.object-records-unresolved",
            Self::HistoryLegacyRunsUnresolved => "history.legacy-runs-unresolved",
            Self::HistoryConfigurationRowOrderBounded => "history.configuration-row-order-bounded",
            Self::HistoryRelationDependenciesBounded => "history.relation-dependencies-bounded",
            Self::HistoryDefinitionChainsRetained => "history.definition-chains-retained",
            Self::HistoryFeaturesUnread => "history.features-unread",
            Self::HistoryParameterLiteralAssumed => "history.parameter-literal-assumed",
            Self::HistoryFeatureAngleUnitAssumed => "history.feature-angle-unit-assumed",
            Self::HistoryLegacyInlineQuantityUnread => "history.legacy-inline-quantity-unread",
            Self::DesignParameterReferenceAsText => "design.parameter-reference-as-text",
            Self::DesignTreeRecordsUnstated => "design.tree-records-unstated",
            Self::DesignMemberListUnread => "design.member-list-unread",
            Self::DesignBooleanToolUnread => "design.boolean-tool-unread",
            Self::DesignFeaturesUngrouped => "design.features-ungrouped",
            Self::DesignMembersUnread => "design.members-unread",
            Self::DesignSetKindUnread => "design.set-kind-unread",
            Self::DesignSetsUnlisted => "design.sets-unlisted",
            Self::DesignRollbackUnread => "design.rollback-unread",
            Self::DesignSketchEntitiesUnread => "design.sketch-entities-unread",
            Self::DesignSketchConstraintsUnstated => "design.sketch-constraints-unstated",
            Self::AttributesMaterialsMetadataNotTransferred => {
                "attributes.materials-metadata-not-transferred"
            }
            Self::AttributesDimensionQuantityUnresolved => {
                "attributes.dimension-quantity-unresolved"
            }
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
            Self::GeometryDisplayMeshFacesUnmapped => "geometry.display-mesh-face-unmapped",
            Self::GeometryDisplayMeshTableUnreadable => "geometry.display-mesh-table-unreadable",
            Self::GeometryDisplayMeshCompactFaceUnread => {
                "geometry.display-mesh-compact-face-unread"
            }
            Self::GeometryDisplayMeshCompactUnreadable => {
                "geometry.display-mesh-compact-unreadable"
            }
        }
    }

    /// The severity of this loss.
    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::GeometryCarrierSummary => Severity::Info,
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
            Self::SourceRouteFellThrough
            | Self::SourceAnnotationCollision
            | Self::SourceCatalogScanBounded
            | Self::SourceNonPartDocumentKind
            | Self::SourceAllocationBackwardDeltaInferred
            | Self::SourceAllocationReferenceReadingInferred
            | Self::TopologySheetComponentsInferred
            | Self::HistoryParameterLiteralAssumed
            | Self::HistoryFeatureAngleUnitAssumed
            | Self::HistoryLegacyInlineQuantityUnread
            | Self::GeometryRollingResultWindowInferred
            | Self::GeometryRollingConstructionReadingInferred
            | Self::GeometryRollingOffsetReadingInferred
            | Self::GeometrySplineEndpointReadingInferred
            | Self::GeometrySphericalStationReadingInferred
            | Self::GeometryPcurveTerminalReadingInferred
            | Self::GeometryE5ShortCircleRemainder
            | Self::TopologyE5LoopSurfaceOmitted => LossTaxonomy::DecodeDiagnostic,
            Self::GeometryCarrierSummary => LossTaxonomy::CarrierSummary,
            Self::GeometryRollingSheetExtended
            | Self::GeometryRuledSheetExtended
            | Self::GeometryParameterMapAccuracyInferred
            | Self::GeometrySurfaceWeightsInferred
            | Self::GeometrySurfaceWeightGridInferred
            | Self::GeometryNurbsDegree4InteriorInferred
            | Self::GeometryPlanePcurveProjected
            | Self::GeometryConicBranchBoundsInferred
            | Self::GeometryAntipodalSemicircleInferred
            | Self::GeometryPlaneNormalInferred
            | Self::GeometrySheetSurfaceFitted
            | Self::GeometryRollingBallRailsAdjusted
            | Self::GeometryPlanarCircleVertexRefined
            | Self::GeometryE5ReferencedCarrier => LossTaxonomy::GeometryAgreementSampled,
            Self::GeometrySurfaceParametersNotTransferred
            | Self::GeometrySurfaceExtrapolationNotTransferred
            | Self::GeometryPlaneBoundsNotTransferred
            | Self::GeometryUnresolvedCarriers
            | Self::GeometryBrepNotTransferred
            | Self::GeometryDisplayMeshFacesUnmapped
            | Self::GeometryDisplayMeshTableUnreadable
            | Self::GeometryDisplayMeshCompactFaceUnread
            | Self::GeometryDisplayMeshCompactUnreadable
            | Self::GeometryPlaneParametersInvalid
            | Self::GeometryAnalyticPayloadInvalid
            | Self::GeometryParameterRangeInvalid
            | Self::GeometryPcurveRechartNonFinite
            | Self::GeometryPcurveCirclePlaneMismatch
            | Self::GeometryPcurveSourceUseUntransferred
            | Self::GeometryFaceLocalFreeformNotTransferred
            | Self::GeometryRevolutionProfileUnbound
            | Self::GeometryRevolutionWindingPcurvesDropped
            | Self::GeometryLineProfileNotTransferred => LossTaxonomy::GeometryNotTransferred,
            Self::TopologyStandardSearchBounded
            | Self::TopologyPlanarBoundaryBounded
            | Self::TopologyBoundaryGraphNotEmitted
            | Self::TopologyFbbRowsWithheld
            | Self::TopologyGraphNotBuilt
            | Self::TopologyE5GraphUnclosed
            | Self::TopologyE5StageTie
            | Self::TopologyB5GaugeSubstituted
            | Self::TopologyObjectStreamWorkSliceExhausted
            | Self::TopologyB5GraphUnclosed
            | Self::TopologyOwnedPatchSubset
            | Self::TopologyBodySelectionUnresolved
            | Self::TopologySheetPatchSearchBounded
            | Self::TopologyB5FacesWithheld
            | Self::TopologyB5PopulationBounded
            | Self::TopologyZeroEntityCandidatesBounded
            | Self::TopologyZeroEntitySupportsRetained
            | Self::TopologyZeroEntityNotTransferred
            | Self::TopologyZeroEntityFaceUnresolved
            | Self::TopologyStandardPointsUnlinked
            | Self::TopologyFaceBoundaryUnstated => LossTaxonomy::TopologyNotTransferred,
            Self::TopologyZeroEntityGaugeSubstituted
            | Self::TopologyAffineVertexReconciled
            | Self::TopologyOwnedPatchSenseInferred
            | Self::TopologyEndpointStationReadingInferred
            | Self::TopologyTrimIntervalFromCarrierBounds
            | Self::TopologySharedBoundaryReconciled
            | Self::TopologyTwoEdgeBindingInferred
            | Self::TopologyClosedShellSolidInferred
            | Self::TopologySurfaceMembershipToleranceRelaxed
            | Self::TopologyNativeEndpointPairOnFaceUnverified => {
                LossTaxonomy::TopologyGaugeSubstituted
            }
            Self::AttributesMaterialsMetadataNotTransferred
            | Self::AttributesDimensionQuantityUnresolved
            | Self::AttributesPmiToleranceUntransferred
            | Self::AttributesPmiSecondaryToleranceUntransferred
            | Self::AttributesPmiMagnitudeUnresolved
            | Self::AttributesPmiDatumSystemUnresolved
            | Self::AttributesPmiTargetRosterUnresolved
            | Self::AttributesPmiTopologyTargetUnresolved
            | Self::AttributesPmiSemanticsUnresolved
            | Self::AttributesPmiFieldKeyUnresolved
            | Self::AttributesPmiCompositeLinkUntransferred
            | Self::AttributesVisualizationUnbound => LossTaxonomy::AttributesNotTransferred,
            Self::AssemblyPlacementsNotTransferred => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
            Self::HistoryModelingScopeUnresolved
            | Self::HistoryObjectRecordsUnresolved
            | Self::HistoryLegacyRunsUnresolved
            | Self::HistoryConfigurationRowOrderBounded
            | Self::HistoryRelationDependenciesBounded
            | Self::HistoryDefinitionChainsRetained
            | Self::HistoryFeaturesUnread => LossTaxonomy::FeatureHistoryRetained,
            Self::TopologyUnselectedBodiesRetained => LossTaxonomy::FeatureHistoryRetained,
            Self::DesignParameterReferenceAsText => LossTaxonomy::ParametricRecordOmitted,
            Self::DesignTreeRecordsUnstated
            | Self::DesignMemberListUnread
            | Self::DesignBooleanToolUnread
            | Self::DesignFeaturesUngrouped
            | Self::DesignMembersUnread
            | Self::DesignSetKindUnread
            | Self::DesignSetsUnlisted
            | Self::DesignRollbackUnread
            | Self::DesignSketchEntitiesUnread
            | Self::DesignSketchConstraintsUnstated => LossTaxonomy::FeatureHistoryRetained,
        }
    }

    /// Namespaced [`LossKind`] for this local code, classified by taxonomy.
    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        LossKind::namespaced(
            const {
                match cadmpeg_ir::report::loss::LossNamespace::new("catia") {
                    Ok(namespace) => namespace,
                    Err(_) => panic!("reserved codec namespace"),
                }
            },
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
    use std::collections::BTreeSet;

    /// Value-level golden: the stable string form of every code, pinned.
    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = CatiaLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "source.dialect-unverified",
                "source.non-part-document-kind",
                "source.route-fell-through",
                "source.annotation-identity-collision",
                "source.catalog-scan-bounded",
                "source.allocation-backward-delta-inferred",
                "source.allocation-reference-reading-inferred",
                "geometry.carrier-summary",
                "geometry.rolling-sheet-extended",
                "geometry.ruled-sheet-extended",
                "geometry.rolling-result-window-inferred",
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
                "geometry.plane-pcurve-projected",
                "geometry.conic-branch-bounds-inferred",
                "geometry.antipodal-semicircle-inferred",
                "geometry.plane-normal-inferred",
                "geometry.sheet-surface-fitted",
                "geometry.rolling-ball-rails-adjusted",
                "geometry.planar-circle-vertex-refined",
                "geometry.unresolved-carriers",
                "geometry.brep-not-transferred",
                "topology.standard-points-unlinked",
                "geometry.plane-parameters-invalid",
                "geometry.analytic-payload-invalid",
                "geometry.parameter-range-invalid",
                "geometry.pcurve-rechart-non-finite",
                "geometry.pcurve-circle-plane-mismatch",
                "geometry.pcurve-source-use-untransferred",
                "geometry.face-local-freeform-not-transferred",
                "geometry.revolution-profile-unbound",
                "geometry.revolution-winding-pcurves-dropped",
                "geometry.line-profile-not-transferred",
                "topology.boundary-graph-not-emitted",
                "topology.fbb-rows-withheld",
                "topology.graph-not-built",
                "topology.sheet-components-inferred",
                "topology.standard-search-bounded",
                "topology.planar-boundary-bounded",
                "topology.e5-graph-unclosed",
                "topology.e5-stage-tie",
                "geometry.e5-referenced-carrier",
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
                "topology.zero-entity-supports-retained",
                "topology.zero-entity-candidates-bounded",
                "topology.zero-entity-gauge-substituted",
                "topology.zero-entity-not-transferred",
                "topology.zero-entity-face-unresolved",
                "topology.face-boundary-unstated",
                "topology.closed-shell-solid-inferred",
                "topology.surface-membership-tolerance-relaxed",
                "topology.native-endpoint-pair-on-face-unverified",
                "history.modeling-scope-unresolved",
                "history.object-records-unresolved",
                "history.legacy-runs-unresolved",
                "history.configuration-row-order-bounded",
                "history.relation-dependencies-bounded",
                "history.definition-chains-retained",
                "history.features-unread",
                "history.parameter-literal-assumed",
                "history.feature-angle-unit-assumed",
                "history.legacy-inline-quantity-unread",
                "design.parameter-reference-as-text",
                "design.tree-records-unstated",
                "design.member-list-unread",
                "design.boolean-tool-unread",
                "design.features-ungrouped",
                "design.members-unread",
                "design.set-kind-unread",
                "design.sets-unlisted",
                "design.rollback-unread",
                "design.sketch-entities-unread",
                "design.sketch-constraints-unstated",
                "attributes.materials-metadata-not-transferred",
                "attributes.dimension-quantity-unresolved",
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
                "assembly.placements-not-transferred",
                "geometry.display-mesh-face-unmapped",
                "geometry.display-mesh-table-unreadable",
                "geometry.display-mesh-compact-face-unread",
                "geometry.display-mesh-compact-unreadable",
            ]
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
    #[test]
    fn codes_are_unique_and_well_formed() {
        let mut seen = BTreeSet::new();
        for code in CatiaLossCode::ALL {
            let text = code.code();
            assert!(seen.insert(text), "duplicate code {text}");
            let (family, detail) = text.split_once('.').expect("family.detail shape");
            assert!(!family.is_empty() && !detail.is_empty());
            assert!(
                text.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'.'
                    || b == b'-'),
                "code {text} is not lowercase kebab"
            );
        }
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
