// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for Creo / Pro/ENGINEER `.prt` decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`CreoLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`CreoLossCode::note`] is the single practical construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller.
//!
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, NamespacedLossKind},
    Severity,
};

/// Takes the entity from each of `losses` that names no record of `ir`, the
/// finished document. A note can name a record before the decoder knows whether
/// the document holds it.
pub(crate) fn name_held_records(ir: &CadIr, losses: &mut [LossNote]) {
    let held = cadmpeg_ir::codec::write::record_ids(ir);
    for loss in losses {
        loss.entity = loss.entity.take().filter(|entity| held.contains(entity));
    }
}

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum CreoLossCode {
    ContainerCensus => ("container.census", Info, CarrierSummary),
    /// A byte-bounded compressed section has invalid or incomplete LZW data.
    CompressedSectionUnexpanded => ("container.compressed-section-unexpanded", Warning, RecordNotTyped),
    PhysicalGeometryOwnerUnresolved => ("container.physical-geometry-owner-unresolved", Warning, RecordNotTyped),
    SurfaceRowRepeated => ("container.surface-row-repeated", Warning, RecordNotTyped),
    /// A counted `srf_array` frame holds more rows than it declares, so its rows are withheld.
    SurfaceArrayOverfull => ("container.surface-array-overfull", Warning, RecordNotTyped),
    /// A counted `lo_array` frame holds more rows than it declares, so its rows are withheld.
    LoopArrayOverfull => ("container.loop-array-overfull", Warning, RecordNotTyped),
    /// A `dim_array` table could not be read completely, so its rows are withheld.
    DimensionTableUnread => ("feature.dimension-table-unread", Warning, FeatureHistoryRetained),
    SurfaceContourChainUnresolved => ("geometry.surface-contour-chain-unresolved", Warning, GeometryNotTransferred),
    TabulatedCylinderReplayUnresolved => ("geometry.tabulated-cylinder-replay-unresolved", Warning, GeometryNotTransferred),
    /// A complete `tab_cyl` row states a chart or corners that its surface does not have.
    TabulatedCylinderRowUnverified => ("geometry.tabulated-cylinder-row-unverified", Warning, GeometryNotTransferred),
    ConstructionPlaneUnread => ("geometry.construction-plane-unread", Warning, RecordNotTyped),
    ConstructionPlaneEnvelopeAssumed => ("geometry.construction-plane-envelope-assumed", Warning, DecodeDiagnostic),
    ReferenceConicPrefixUnresolved => ("reference.conic-prefix-unresolved", Warning, RecordNotTyped),
    /// A row of a reference list states no curve.
    ReferenceRowUnread => ("reference.row-unread", Warning, GeometryNotTransferred),
    /// A feature reference list breaks off before its stored count.
    ReferenceListIncomplete => ("reference.list-incomplete", Warning, RecordNotTyped),
    /// A conic row reads, and its fields give no curve.
    ReferenceConicWithoutCurve => ("reference.conic-without-curve", Warning, GeometryNotTransferred),
    SourceDialectUnverified => ("source.dialect-unverified", Warning, SourceDialectUnverified),
    HeaderControlsOmitted => ("metadata.header-controls-omitted", Warning, MetadataNotTransferred),
    MetadataUnread => ("metadata.record-unresolved", Warning, MetadataNotTransferred),
    MetadataUnitUnresolved => ("metadata.unit-unresolved", Warning, MetadataNotTransferred),
    MetadataDensityFlagAssumed => ("metadata.density-flag-assumed", Warning, DecodeDiagnostic),
    /// The program's own symbols are told from a person's by table, class, and attribute bits.
    MetadataParameterOriginAssumed => ("metadata.parameter-origin-assumed", Warning, DecodeDiagnostic),
    /// A parameter unit identifier has no stored unit name.
    MetadataParameterUnitAssumed => ("metadata.parameter-unit-assumed", Warning, DecodeDiagnostic),
    /// Legacy type-3 or type-4 byte-string retains non-UTF-8 source bytes.
    LegacyByteStringEncodingRetained => ("legacy.byte-string-encoding-retained", Warning, AttributesNotTransferred),
    /// Legacy type-0 object array element count differs from declared extents.
    LegacyObjectArrayIncomplete => ("legacy.object-array-incomplete", Warning, RecordNotTyped),
    /// Legacy type-0 value row uses an undefined object payload form.
    LegacyObjectPayloadUndefined => ("legacy.object-payload-undefined", Warning, RecordNotTyped),
    /// Legacy type-10 string array element count differs from its first extent.
    LegacyStringArrayIncomplete => ("legacy.string-array-incomplete", Warning, RecordNotTyped),
    /// Legacy type-10 value row uses an undefined continuation form.
    LegacyStringContinuationUndefined => ("legacy.string-continuation-undefined", Warning, RecordNotTyped),
    /// Legacy type-10 string element retains non-UTF-8 source bytes.
    LegacyStringEncodingRetained => ("legacy.string-encoding-retained", Warning, AttributesNotTransferred),
    GeometryLengthUnitAssumed => ("geometry.length-unit-assumed", Warning, DecodeDiagnostic),
    GeometryLengthScaleOverflow => ("geometry.length-scale-overflow", Warning, DecodeDiagnostic),
    SurfaceCarrierConflict => ("geometry.surface-carrier-conflict", Warning, DecodeDiagnostic),
    RevolvedRowExtentAssumed => ("geometry.revolved-row-extent-assumed", Warning, DecodeDiagnostic),
    RuledArcEndBoundAssumed => ("geometry.ruled-arc-end-bound-assumed", Warning, DecodeDiagnostic),
    PmiAssociationsUnresolved => ("pmi.associations-unresolved", Warning, PmiOmitted),
    PmiRecordUnresolved => ("pmi.record-unresolved", Warning, PmiOmitted),
    PmiModifiersUnresolved => ("pmi.modifiers-unresolved", Warning, PmiOmitted),
    PmiLengthUnitAssumed => ("pmi.length-unit-assumed", Warning, DecodeDiagnostic),
    PmiAttributeUnitAssumed => ("pmi.attribute-unit-assumed", Warning, DecodeDiagnostic),
    PmiTextMagnitudeInferred => ("pmi.text-magnitude-inferred", Warning, DecodeDiagnostic),
    PmiTextLengthUnitAssumed => ("pmi.text-length-unit-assumed", Warning, DecodeDiagnostic),
    PmiTangentPlaneDisplayAssumed => ("pmi.tangent-plane-display-assumed", Warning, DecodeDiagnostic),
    PmiNoteTextUnresolved => ("pmi.note-text-unresolved", Warning, PmiOmitted),
    PmiNoteTextAssumed => ("pmi.note-text-assumed", Warning, DecodeDiagnostic),
    PmiNoteOwnerUnresolved => ("pmi.note-owner-unresolved", Warning, PmiOmitted),
    PmiNoteTargetUnresolved => ("pmi.note-target-unresolved", Warning, PmiOmitted),
    PmiNoteTargetInferred => ("pmi.note-target-inferred", Warning, DecodeDiagnostic),
    PmiSymbolUnresolved => ("pmi.symbol-unresolved", Warning, PmiOmitted),
    PmiDatumIdentityInferred => ("pmi.datum-identity-inferred", Warning, DecodeDiagnostic),
    PmiDatumLabelUnresolved => ("pmi.datum-label-unresolved", Warning, PmiOmitted),
    PmiFirstAttributeAssumed => ("pmi.first-attribute-assumed", Warning, DecodeDiagnostic),
    PmiDatumTargetInferred => ("pmi.datum-target-inferred", Warning, DecodeDiagnostic),
    PmiToleranceTargetInferred => ("pmi.tolerance-target-inferred", Warning, DecodeDiagnostic),
    PmiDimensionTargetInferred => ("pmi.dimension-target-inferred", Warning, DecodeDiagnostic),
    PmiTargetNamespaceAmbiguous => ("pmi.target-namespace-ambiguous", Warning, PmiOmitted),
    PmiDatumTargetUnresolved => ("pmi.datum-target-unresolved", Warning, PmiOmitted),
    PmiDatumTagBoundaryAssumed => ("pmi.datum-tag-boundary-assumed", Warning, DecodeDiagnostic),
    PmiDatumDefinitionSlotAssumed => ("pmi.datum-definition-slot-assumed", Warning, DecodeDiagnostic),
    PmiDimensionKindInferred => ("pmi.dimension-kind-inferred", Warning, DecodeDiagnostic),
    PmiAngularUnitAssumed => ("pmi.angular-unit-assumed", Warning, DecodeDiagnostic),
    PmiDimensionLimitFormAssumed => ("pmi.dimension-limit-form-assumed", Warning, DecodeDiagnostic),
    /// A legacy surface or curve row, or the array that holds the rows, does not read.
    LegacyGeometryUnread => ("geometry.legacy-row-unread", Warning, GeometryNotTransferred),
    /// Two legacy round features state one feature identity.
    LegacyRoundRepeated => ("feature.legacy-round-repeated", Warning, FeatureHistoryRetained),
    TriangleStripRepresentationConflict => ("geometry.triangle-strip-conflict", Warning, GeometryNotTransferred),
    TriangleStripUnread => ("geometry.triangle-strip-unread", Warning, GeometryNotTransferred),
    BrepTransferIncomplete => ("geometry.brep-incomplete", Blocking, GeometryNotTransferred),
    BrepCompactFrameComponentUnresolved => ("geometry.brep-compact-frame-component-unresolved", Blocking, GeometryNotTransferred),
    BrepCompactFrameBoundaryUnresolved => ("geometry.brep-compact-frame-boundary-unresolved", Blocking, GeometryNotTransferred),
    SectionSplineUnresolved => ("geometry.section-spline-unresolved", Warning, GeometryNotTransferred),
    SplineRowExtentsAssumed => ("geometry.spline-row-extents-assumed", Warning, CarrierAxisInferred),
    SurfacePrototypeFieldRetained => ("geometry.surface-prototype-field-retained", Warning, GeometryNotTransferred),
    PlaneCompactFrameUnresolved => ("geometry.plane-compact-frame-unresolved", Warning, GeometryNotTransferred),
    PlaneAngularFrameUnresolved => ("geometry.plane-angular-frame-unresolved", Warning, GeometryNotTransferred),
    AngularEndpointLiteralUnresolved => ("geometry.angular-endpoint-literal-unresolved", Warning, GeometryNotTransferred),
    CylinderRotationEnvelopeUnresolved => ("geometry.cylinder-rotation-envelope-unresolved", Warning, GeometryNotTransferred),
    CylinderPointOutlineAssumed => ("geometry.cylinder-point-outline-assumed", Warning, CarrierAxisInferred),
    PlaneOutlineAssumed => ("geometry.plane-outline-assumed", Warning, CarrierAxisInferred),
    CylinderPositionAssumed => ("geometry.cylinder-position-assumed", Warning, CarrierAxisInferred),
    ActiveBoundaryPlaneUnresolved => ("geometry.active-boundary-plane-unresolved", Warning, GeometryNotTransferred),
    RevolutionCarrierUnresolved => ("geometry.revolution-carrier-unresolved", Warning, GeometryNotTransferred),
    RevolutionBoundaryIntervalUnresolved => ("geometry.revolution-boundary-interval-unresolved", Warning, GeometryNotTransferred),
    ExtrusionBodyRejected => ("topology.extrusion-body-rejected", Blocking, TopologyNotTransferred),
    GeometryInstanceCarriersGated => ("geometry.instance-carriers-gated", Blocking, GeometryNotTransferred),
    VisibGeomSurfaceUntransferred => ("geometry.visibgeom-surface-untransferred", Warning, GeometryNotTransferred),
    PlaneLocalSystemUnresolved => ("geometry.plane-local-system-unresolved", Warning, GeometryNotTransferred),
    PlaneEnvelopeUnresolved => ("geometry.plane-envelope-unresolved", Warning, GeometryNotTransferred),
    PlaneCarrierUnresolved => ("geometry.plane-carrier-unresolved", Warning, GeometryNotTransferred),
    PrototypeLocalSystemUnresolved => ("geometry.prototype-local-system-unresolved", Warning, GeometryNotTransferred),
    CylinderRotationFrameUnresolved => ("geometry.cylinder-rotation-frame-unresolved", Warning, GeometryNotTransferred),
    TwoChartScalarFrameUnresolved => ("geometry.two-chart-scalar-frame-unresolved", Warning, GeometryNotTransferred),
    PcurveScalarFrameUnresolved => ("geometry.pcurve-scalar-frame-unresolved", Warning, GeometryNotTransferred),
    PcurveChartUnresolved => ("geometry.pcurve-chart-unresolved", Warning, GeometryNotTransferred),
    SampledPcurveCarrierUnresolved => ("geometry.sampled-pcurve-carrier-unresolved", Warning, GeometryNotTransferred),
    CylinderIntersectionPcurveUnresolved => ("geometry.cylinder-intersection-pcurve-unresolved", Warning, GeometryNotTransferred),
    CountFramedCurveCarrierUnverified => ("geometry.count-framed-curve-carrier-unverified", Warning, CarrierAxisInferred),
    HoleCircleIntervalUnresolved => ("geometry.hole-circle-interval-unresolved", Warning, GeometryNotTransferred),
    ConicIntervalUnresolved => ("geometry.conic-interval-unresolved", Warning, GeometryNotTransferred),
    ConicIntervalSingleChart => ("geometry.conic-interval-single-chart", Warning, CarrierAxisInferred),
    HoleGeneratorUnresolved => ("geometry.hole-generator-unresolved", Warning, GeometryNotTransferred),
    SweepEnvelopeReplayUnresolved => ("geometry.sweep-envelope-replay-unresolved", Warning, GeometryNotTransferred),
    PcurveSampleCoordinatesDropped => ("geometry.pcurve-sample-coordinates-dropped", Warning, GeometryNotTransferred),
    AngularPcurvePairUnresolved => ("geometry.angular-pcurve-pair-unresolved", Warning, GeometryNotTransferred),
    SampledPcurveEvaluationUnresolved => ("geometry.sampled-pcurve-evaluation-unresolved", Warning, GeometryNotTransferred),
    VisibGeomCurveUntransferred => ("geometry.visibgeom-curve-untransferred", Warning, GeometryNotTransferred),
    NovisGeomCurveUntransferred => ("geometry.novisgeom-curve-untransferred", Warning, GeometryNotTransferred),
    CrossSectionCurveBodyOpaque => ("curve.cross-section-body-opaque", Warning, GeometryNotTransferred),
    RoundCarrierOwnerUnresolved => ("geometry.round-carrier-owner-unresolved", Warning, GeometryNotTransferred),
    PeriodicTwinCarrierAssumed => ("geometry.periodic-twin-carrier-assumed", Warning, CarrierAxisInferred),
    NonVisibleCarrierVisibilityNotStated => ("presentation.non-visible-carrier-visibility-not-stated", Warning, MetadataNotTransferred),
    GeneralToleranceUnresolved => ("product.general-tolerance-unresolved", Warning, MetadataNotTransferred),
    AppearanceTableUnread => ("appearance.table-unread", Warning, MetadataNotTransferred),
    AppearanceElementUnresolved => ("appearance.element-unresolved", Warning, MetadataNotTransferred),
    AppearanceComponentUnresolved => ("appearance.component-unresolved", Warning, MetadataNotTransferred),
    AppearanceNameUnresolved => ("appearance.name-unresolved", Warning, MetadataNotTransferred),
    AppearanceNameInferred => ("appearance.name-inferred", Warning, MetadataNotTransferred),
    AppearancePartOwnerAssumed => ("appearance.part-owner-assumed", Warning, MetadataNotTransferred),
    AppearanceColorUnbound => ("appearance.color-unbound", Warning, MetadataNotTransferred),
    LegacySurfaceCarrierUnresolved => ("geometry.legacy-surface-carrier-unresolved", Warning, GeometryNotTransferred),
    NurbsBoundaryCarrierUnresolved => ("geometry.nurbs-boundary-carrier-unresolved", Warning, GeometryNotTransferred),
    VisibGeomSurfaceAmbiguous => ("geometry.visibgeom-surface-ambiguous", Info, GeometryNotTransferred),
    SurfaceRowPackedReading => ("geometry.surface-row-packed-reading", Info, DecodeDiagnostic),
    SurfaceRowCompactReading => ("geometry.surface-row-compact-reading", Info, DecodeDiagnostic),
    /// A surface array has more row headers than its count. The edges name those
    /// at row starts, and the others are read as bytes of row bodies.
    SurfaceRowStartReading => ("geometry.surface-row-start-reading", Info, DecodeDiagnostic),
    VisibGeomCurveAmbiguous => ("geometry.visibgeom-curve-ambiguous", Info, GeometryNotTransferred),
    SectionSegmentGeometryUnresolved => ("geometry.section-segment-unresolved", Warning, GeometryNotTransferred),
    CarrierVisibGeomPlanes => ("carrier.visibgeom-planes", Info, CarrierSummary),
    CarrierTopologyBoundPlanes => ("carrier.topology-bound-planes", Info, CarrierSummary),
    CarrierTopologyBoundCylinders => ("carrier.topology-bound-cylinders", Info, CarrierSummary),
    CarrierFirstInstancePrototypes => ("carrier.first-instance-prototypes", Info, CarrierSummary),
    CarrierPairedEnvelopeSpheres => ("carrier.paired-envelope-spheres", Info, CarrierSummary),
    CarrierPositionalTori => ("carrier.positional-tori", Info, CarrierSummary),
    CarrierSweepEnvelopeReplays => ("carrier.sweep-envelope-replays", Info, CarrierSummary),
    CarrierSampledSweepCircles => ("carrier.sampled-sweep-circles", Info, CarrierSummary),
    CarrierPositionalCylinders => ("carrier.positional-cylinders", Info, CarrierSummary),
    CarrierPositionalCones => ("carrier.positional-cones", Info, CarrierSummary),
    CarrierLineExtrusionPlanes => ("carrier.line-extrusion-planes", Info, CarrierSummary),
    CarrierTabulatedCylinderExtrusions => ("carrier.tabulated-cylinder-extrusions", Info, CarrierSummary),
    CarrierDatumPlanes => ("carrier.datum-planes", Info, CarrierSummary),
    CarrierReferenceLines => ("carrier.reference-lines", Info, CarrierSummary),
    CarrierReferenceCircles => ("carrier.reference-circles", Info, CarrierSummary),
    CarrierReferenceEllipses => ("carrier.reference-ellipses", Info, CarrierSummary),
    CarrierTopologicalPoints => ("carrier.topological-points", Info, CarrierSummary),
    CarrierTopologicalEdges => ("carrier.topological-edges", Info, CarrierSummary),
    CarrierAnalyticPcurves => ("carrier.analytic-pcurves", Info, CarrierSummary),
    CarrierExtrusionBoundaryCurves => ("carrier.extrusion-boundary-curves", Info, CarrierSummary),
    CarrierExtrusionSectionGenerators => ("carrier.extrusion-section-generators", Info, CarrierSummary),
    CarrierSharedExtrusionGenerators => ("carrier.shared-extrusion-generators", Info, CarrierSummary),
    CarrierTorusParameterRetention => ("carrier.torus-parameter-retention", Info, CarrierSummary),
    TopologyIncompleteComponents => ("topology.incomplete-components", Blocking, TopologyNotTransferred),
    TopologyUnownedComponent => ("topology.unowned-component", Blocking, TopologyNotTransferred),
    TopologyNonBodyComponent => ("topology.non-body-component", Blocking, TopologyNotTransferred),
    TopologyExplicitUnownedSurface => ("topology.explicit-unowned-surface", Blocking, TopologyNotTransferred),
    TopologyRowOwnersInferred => ("topology.row-owners-inferred", Warning, DecodeDiagnostic),
    /// A next edge of a curve row does not name the face that the row reads. A
    /// longer identifier replaces the face, or the face is kept in doubt.
    TopologyCurveFaceContradicted => ("topology.curve-face-contradicted", Warning, DecodeDiagnostic),
    /// An end of a visible curve row has no certain vertex with a known position,
    /// and so the row gives no edge.
    TopologyEdgeEndsUnresolved => ("topology.edge-ends-unresolved", Warning, TopologyNotTransferred),
    TopologyVertexIdentifierUnstatable => ("topology.vertex-identifier-unstatable", Blocking, TopologyNotTransferred),
    TopologyFaceBoundaryUnstated => ("topology.face-boundary-unstated", Warning, TopologyNotTransferred),
    TopologyRulingSlitNative => ("topology.ruling-slit-native", Warning, TopologyNotTransferred),
    FeatureNeutralSemanticsIncomplete => ("feature.neutral-semantics-incomplete", Warning, FeatureHistoryRetained),
    FeatureSweepIncomplete => ("feature.sweep-incomplete", Warning, FeatureHistoryRetained),
    FeatureDatumPlaneUnplaced => ("feature.datum-plane-unplaced", Warning, FeatureHistoryRetained),
    DatumRecordUnread => ("feature.datum-record-unread", Warning, FeatureHistoryRetained),
    DatumRecordBoundaryAssumed => ("feature.datum-record-boundary-assumed", Warning, FeatureHistoryRetained),
    FeatureDatumDefinitionUnread => ("feature.datum-definition-unread", Warning, FeatureHistoryRetained),
    FeatureDatumSourcesDiffer => ("feature.datum-sources-differ", Warning, FeatureHistoryRetained),
    /// The reference names of a feature disagree, so its step has no name.
    FeatureReferenceNamesDiffer => ("feature.reference-names-differ", Warning, FeatureHistoryRetained),
    /// A mirrored copy is read as a mirror that follows its source, and no read field states it.
    FeatureMirrorCopyAssumed => ("feature.mirror-copy-assumed", Warning, FeatureHistoryRetained),
    /// A mirrored copy cannot be stated as a mirror, so its step stays as its own operation.
    FeatureMirrorCopyUnread => ("feature.mirror-copy-unread", Warning, FeatureHistoryRetained),
    /// A mirror step has the plane of its transform, but not the datum plane that it names.
    FeatureMirrorPlaneReferenceUnread => ("feature.mirror-plane-reference-unread", Warning, FeatureHistoryRetained),
    FeatureCoordinateSystemAxesAssumed => ("feature.coordinate-system-axes-assumed", Warning, FeatureHistoryRetained),
    ExtrudeDirectionUnresolved => ("feature.extrude-direction-unresolved", Warning, FeatureHistoryRetained),
    ExtrudeStartUnresolved => ("feature.extrude-start-unresolved", Warning, FeatureHistoryRetained),
    ExtrudeExtentUnresolved => ("feature.extrude-extent-unresolved", Warning, FeatureHistoryRetained),
    FeatureSurfaceOperationIncomplete => ("feature.surface-operation-incomplete", Warning, FeatureHistoryRetained),
    FeatureConstructionIncomplete => ("feature.construction-incomplete", Warning, FeatureHistoryRetained),
    FeatureRecognizedIncomplete => ("feature.recognized-incomplete", Warning, FeatureHistoryRetained),
    FeatureBlendEdgesUnresolved => ("feature.blend-edges-unresolved", Warning, FeatureHistoryRetained),
    FeatureBlendEdgesInferred => ("feature.blend-edges-inferred", Warning, FeatureHistoryRetained),
    FeatureBlendEdgesConflict => ("feature.blend-edges-conflict", Warning, FeatureHistoryRetained),
    FeatureBlendSizeUnresolved => ("feature.blend-size-unresolved", Warning, FeatureHistoryRetained),
    FeatureChamferDistanceAssumed => ("feature.chamfer-distance-assumed", Warning, FeatureHistoryRetained),
    FeatureChamferReferenceInferred => ("feature.chamfer-reference-inferred", Warning, FeatureHistoryRetained),
    FeatureChamferReferenceUnread => ("feature.chamfer-reference-unread", Warning, FeatureHistoryRetained),
    FeatureRoundRadiusAssumed => ("feature.round-radius-assumed", Warning, FeatureHistoryRetained),
    FeatureHoleDirectionAssumed => ("feature.hole-direction-assumed", Warning, FeatureHistoryRetained),
    FeatureHolePlacementConflict => ("feature.hole-placement-conflict", Warning, FeatureHistoryRetained),
    FeatureHoleStartOperandsUnread => ("feature.hole-start-operands-unread", Warning, FeatureHistoryRetained),
    FeatureHoleDepthComputed => ("feature.hole-depth-computed", Warning, FeatureHistoryRetained),
    FeatureHoleLengthInferred => ("feature.hole-length-inferred", Warning, FeatureHistoryRetained),
    FeatureHoleSectionUnresolved => ("feature.hole-section-unresolved", Warning, FeatureHistoryRetained),
    FeatureShellDirectionInferred => ("feature.shell-direction-inferred", Warning, FeatureHistoryRetained),
    FeatureSweepProfileInferred => ("feature.sweep-profile-inferred", Warning, FeatureHistoryRetained),
    FeatureSweepPathInferred => ("feature.sweep-path-inferred", Warning, FeatureHistoryRetained),
    FeatureSweepPathUnresolved => ("feature.sweep-path-unresolved", Warning, FeatureHistoryRetained),
    FeatureSweepSectionConstantAssumed => ("feature.sweep-section-constant-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepFormAssumed => ("feature.sweep-form-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepSolidInferred => ("feature.sweep-solid-inferred", Warning, FeatureHistoryRetained),
    FeatureSectionConstructionInferred => ("feature.section-construction-inferred", Warning, DecodeDiagnostic),
    FeatureShellRemovedFaceAssumed => ("feature.shell-removed-face-assumed", Warning, FeatureHistoryRetained),
    FeatureShellDefinitionIncomplete => ("feature.shell-definition-incomplete", Warning, FeatureHistoryRetained),
    FeatureNativeSemantics => ("feature.native-semantics", Warning, FeatureHistoryRetained),
    FeatureStateSelectionUnresolved => ("feature.state-selection-unresolved", Warning, FeatureHistoryRetained),
    FeatureConstructionUnresolved => ("feature.construction-unresolved", Warning, FeatureHistoryRetained),
    FeatureWallOperandsUnresolved => ("feature.wall-operands-unresolved", Warning, FeatureHistoryRetained),
    FeatureClassOperandsUnresolved => ("feature.class-operands-unresolved", Warning, FeatureHistoryRetained),
    FeatureDivideToolInferred => ("feature.divide-tool-inferred", Warning, FeatureHistoryRetained),
    FeatureFirstBodyAssumed => ("feature.first-body-assumed", Warning, FeatureHistoryRetained),
    FeatureThreadFacesInferred => ("feature.thread-faces-inferred", Warning, FeatureHistoryRetained),
    FeatureFlangeOperandsUnresolved => ("feature.flange-operands-unresolved", Warning, FeatureHistoryRetained),
    /// An owner-bound type-10 dimension supplies the assumed flange sweep.
    FeatureFlangeAngleAssumed => ("feature.flange-angle-assumed", Warning, FeatureHistoryRetained),
    DesignParameterReferenceAsText => ("design.parameter-reference-as-text", Warning, ParametricRecordOmitted),
    DesignParameterKindUnresolved => ("design.parameter-kind-unresolved", Warning, ParametricRecordOmitted),
    SectionSegmentMissing => ("section.segment-missing", Warning, FeatureHistoryRetained),
    SectionRelationMissing => ("section.relation-missing", Warning, FeatureHistoryRetained),
    SectionRelationTableMalformed => ("section.relation-table-malformed", Warning, FeatureHistoryRetained),
    SectionIncidenceMissing => ("section.incidence-missing", Warning, FeatureHistoryRetained),
    SectionRelationJoinMissing => ("section.relation-join-missing", Warning, FeatureHistoryRetained),
    SectionIncidenceNative => ("section.incidence-native", Warning, FeatureHistoryRetained),
    /// A relation of an inactive incidence supplies a section coordinate.
    SectionInactiveRelationAssumed => ("section.inactive-relation-assumed", Warning, FeatureHistoryRetained),
    /// Other section rows contradict a line direction or the line of a section reference.
    SectionLineEvidenceContradiction => ("section.line-evidence-contradiction", Warning, FeatureHistoryRetained),
    SectionRelationNative => ("section.relation-native", Warning, FeatureHistoryRetained),
    SectionFrameUnresolved => ("section.frame-unresolved", Warning, FeatureHistoryRetained),
    SectionOwnerInferred => ("section.owner-inferred", Warning, FeatureHistoryRetained),
    SectionRelationLocusUnplaced => ("section.relation-locus-unplaced", Warning, FeatureHistoryRetained),
    SectionRelationSinglePoint => ("section.relation-single-point", Warning, FeatureHistoryRetained),
    SectionRelationValueUnread => ("section.relation-value-unread", Warning, FeatureHistoryRetained),
    SectionEndpointUnjoined => ("section.endpoint-unjoined", Warning, FeatureHistoryRetained),
    SectionVariableScalarOpaque => ("section.variable-scalar-opaque", Warning, FeatureHistoryRetained),
    SectionSolverVariableMissing => ("section.solver-variable-missing", Warning, FeatureHistoryRetained),
    SectionSolverVariableCountExceeded => ("section.solver-variable-count-exceeded", Warning, FeatureHistoryRetained),
    SectionDimensionValueUnresolved => ("section.dimension-value-unresolved", Warning, FeatureHistoryRetained),
    SectionDiameterValueUnresolved => ("section.diameter-value-unresolved", Warning, FeatureHistoryRetained),
    SectionDimensionBindingContradiction => ("section.dimension-binding-contradiction", Warning, FeatureHistoryRetained),
    SectionConstraintDropped => ("section.constraint-dropped", Warning, FeatureHistoryRetained),
    ConfigurationDriverUnresolved => ("configuration.driver-unresolved", Warning, FeatureHistoryRetained),
    CurveExpressionProhibited => ("curve-expression.prohibited", Warning, FeatureHistoryRetained),
    CurveExpressionSolveUnresolved => ("curve-expression.solve-unresolved", Warning, FeatureHistoryRetained),
    CurveExpressionSolveControlUnresolved => ("curve-expression.solve-control-unresolved", Warning, FeatureHistoryRetained),
    CurveExpressionKindProhibited => ("curve-expression.kind-prohibited", Warning, FeatureHistoryRetained),
    PlaneSupportVariantsCapped => ("geometry.plane-support-variants-capped", Warning, GeometryNotTransferred),
    InlineFrameReadingsCapped => ("geometry.inline-frame-readings-capped", Warning, GeometryNotTransferred),
    SectionSignBranchesCapped => ("section.sign-branches-capped", Warning, FeatureHistoryRetained),
    CurveExpressionTextCapped => ("curve-expression.text-capped", Warning, FeatureHistoryRetained),
    CurveExpressionTextNotUnicode => ("curve-expression.text-not-unicode", Warning, FeatureHistoryRetained),
    TocScanCapped => ("container.toc-scan-capped", Warning, RecordNotTyped),
    AssemblyComponentsExternal => ("assembly.components-external", Info, AssemblyComponentsExternal),
    AssemblyConfigurationNameAssumed => ("assembly.configuration-name-assumed", Warning, MetadataNotTransferred),
    AssemblyMemberTableIncomplete => ("assembly.member-table-incomplete", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMemberTableUnread => ("assembly.member-table-unread", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMemberReferenceUnresolved => ("assembly.member-reference-unresolved", Warning, AssemblyComponentsExternal),
    AssemblyConstraintsNotTransferred => ("assembly.constraints-not-transferred", Warning, AssemblyPlacementsNotTransferred),
    DrawingContentNotTransferred => ("drawing.content-not-transferred", Warning, MetadataNotTransferred),
    DrawingReferencedModelsExternal => ("drawing.referenced-models-external", Info, MetadataNotTransferred),
    DrawingViewsNotTransferred => ("drawing.views-not-transferred", Warning, MetadataNotTransferred),
    DrawingSheetSizeUnresolved => ("drawing.sheet-size-unresolved", Warning, MetadataNotTransferred),
}
}

impl CreoLossCode {
    /// The strict floor `creo_prt.md` §10 states: a legacy array or a
    /// component table whose element or row count breaks its stated count,
    /// which the decoder reads past, pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::LegacyObjectArrayIncomplete
            | Self::LegacyStringArrayIncomplete
            | Self::AssemblyMemberTableIncomplete => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("creo"),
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

    pub(crate) fn push(self, losses: &mut Vec<LossNote>, message: impl std::fmt::Display) {
        losses.push(self.note(message.to_string()));
    }

    /// One note for each of `records`, the ids of records, that says `text` of
    /// that record.
    pub(crate) fn notes_about<'a>(
        self,
        text: &'a str,
        records: &'a [String],
    ) -> impl Iterator<Item = LossNote> + 'a {
        records.iter().map(move |record| {
            self.note(format!("{text}: {record}"))
                .with_entity(record.as_str())
        })
    }

    /// The notes that say `text` of `names`, which are not records of the
    /// document, and name each of them, eight in one note.
    pub(crate) fn notes_naming<'a>(
        self,
        text: &'a str,
        names: &'a [String],
    ) -> impl Iterator<Item = LossNote> + 'a {
        names
            .chunks(8)
            .map(move |names| self.note(format!("{text}: {}", names.join(", "))))
    }
}

#[cfg(test)]
mod tests {
    use super::CreoLossCode;

    #[test]
    fn each_record_of_a_list_has_its_own_note() {
        let records = ["creo:model:feature#1", "creo:model:feature#2"].map(str::to_owned);
        let notes = CreoLossCode::FeatureHoleDirectionAssumed
            .notes_about("The direction is assumed", &records)
            .collect::<Vec<_>>();
        assert!(notes
            .iter()
            .map(|note| note.entity.as_deref())
            .eq(records.iter().map(|record| Some(record.as_str()))));
    }

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = CreoLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "container.census",
                "container.compressed-section-unexpanded",
                "container.physical-geometry-owner-unresolved",
                "container.surface-row-repeated",
                "container.surface-array-overfull",
                "container.loop-array-overfull",
                "feature.dimension-table-unread",
                "geometry.surface-contour-chain-unresolved",
                "geometry.tabulated-cylinder-replay-unresolved",
                "geometry.tabulated-cylinder-row-unverified",
                "geometry.construction-plane-unread",
                "geometry.construction-plane-envelope-assumed",
                "reference.conic-prefix-unresolved",
                "reference.row-unread",
                "reference.list-incomplete",
                "reference.conic-without-curve",
                "source.dialect-unverified",
                "metadata.header-controls-omitted",
                "metadata.record-unresolved",
                "metadata.unit-unresolved",
                "metadata.density-flag-assumed",
                "metadata.parameter-origin-assumed",
                "metadata.parameter-unit-assumed",
                "legacy.byte-string-encoding-retained",
                "legacy.object-array-incomplete",
                "legacy.object-payload-undefined",
                "legacy.string-array-incomplete",
                "legacy.string-continuation-undefined",
                "legacy.string-encoding-retained",
                "geometry.length-unit-assumed",
                "geometry.length-scale-overflow",
                "geometry.surface-carrier-conflict",
                "geometry.revolved-row-extent-assumed",
                "geometry.ruled-arc-end-bound-assumed",
                "pmi.associations-unresolved",
                "pmi.record-unresolved",
                "pmi.modifiers-unresolved",
                "pmi.length-unit-assumed",
                "pmi.attribute-unit-assumed",
                "pmi.text-magnitude-inferred",
                "pmi.text-length-unit-assumed",
                "pmi.tangent-plane-display-assumed",
                "pmi.note-text-unresolved",
                "pmi.note-text-assumed",
                "pmi.note-owner-unresolved",
                "pmi.note-target-unresolved",
                "pmi.note-target-inferred",
                "pmi.symbol-unresolved",
                "pmi.datum-identity-inferred",
                "pmi.datum-label-unresolved",
                "pmi.first-attribute-assumed",
                "pmi.datum-target-inferred",
                "pmi.tolerance-target-inferred",
                "pmi.dimension-target-inferred",
                "pmi.target-namespace-ambiguous",
                "pmi.datum-target-unresolved",
                "pmi.datum-tag-boundary-assumed",
                "pmi.datum-definition-slot-assumed",
                "pmi.dimension-kind-inferred",
                "pmi.angular-unit-assumed",
                "pmi.dimension-limit-form-assumed",
                "geometry.legacy-row-unread",
                "feature.legacy-round-repeated",
                "geometry.triangle-strip-conflict",
                "geometry.triangle-strip-unread",
                "geometry.brep-incomplete",
                "geometry.brep-compact-frame-component-unresolved",
                "geometry.brep-compact-frame-boundary-unresolved",
                "geometry.section-spline-unresolved",
                "geometry.spline-row-extents-assumed",
                "geometry.surface-prototype-field-retained",
                "geometry.plane-compact-frame-unresolved",
                "geometry.plane-angular-frame-unresolved",
                "geometry.angular-endpoint-literal-unresolved",
                "geometry.cylinder-rotation-envelope-unresolved",
                "geometry.cylinder-point-outline-assumed",
                "geometry.plane-outline-assumed",
                "geometry.cylinder-position-assumed",
                "geometry.active-boundary-plane-unresolved",
                "geometry.revolution-carrier-unresolved",
                "geometry.revolution-boundary-interval-unresolved",
                "topology.extrusion-body-rejected",
                "geometry.instance-carriers-gated",
                "geometry.visibgeom-surface-untransferred",
                "geometry.plane-local-system-unresolved",
                "geometry.plane-envelope-unresolved",
                "geometry.plane-carrier-unresolved",
                "geometry.prototype-local-system-unresolved",
                "geometry.cylinder-rotation-frame-unresolved",
                "geometry.two-chart-scalar-frame-unresolved",
                "geometry.pcurve-scalar-frame-unresolved",
                "geometry.pcurve-chart-unresolved",
                "geometry.sampled-pcurve-carrier-unresolved",
                "geometry.cylinder-intersection-pcurve-unresolved",
                "geometry.count-framed-curve-carrier-unverified",
                "geometry.hole-circle-interval-unresolved",
                "geometry.conic-interval-unresolved",
                "geometry.conic-interval-single-chart",
                "geometry.hole-generator-unresolved",
                "geometry.sweep-envelope-replay-unresolved",
                "geometry.pcurve-sample-coordinates-dropped",
                "geometry.angular-pcurve-pair-unresolved",
                "geometry.sampled-pcurve-evaluation-unresolved",
                "geometry.visibgeom-curve-untransferred",
                "geometry.novisgeom-curve-untransferred",
                "curve.cross-section-body-opaque",
                "geometry.round-carrier-owner-unresolved",
                "geometry.periodic-twin-carrier-assumed",
                "presentation.non-visible-carrier-visibility-not-stated",
                "product.general-tolerance-unresolved",
                "appearance.table-unread",
                "appearance.element-unresolved",
                "appearance.component-unresolved",
                "appearance.name-unresolved",
                "appearance.name-inferred",
                "appearance.part-owner-assumed",
                "appearance.color-unbound",
                "geometry.legacy-surface-carrier-unresolved",
                "geometry.nurbs-boundary-carrier-unresolved",
                "geometry.visibgeom-surface-ambiguous",
                "geometry.surface-row-packed-reading",
                "geometry.surface-row-compact-reading",
                "geometry.surface-row-start-reading",
                "geometry.visibgeom-curve-ambiguous",
                "geometry.section-segment-unresolved",
                "carrier.visibgeom-planes",
                "carrier.topology-bound-planes",
                "carrier.topology-bound-cylinders",
                "carrier.first-instance-prototypes",
                "carrier.paired-envelope-spheres",
                "carrier.positional-tori",
                "carrier.sweep-envelope-replays",
                "carrier.sampled-sweep-circles",
                "carrier.positional-cylinders",
                "carrier.positional-cones",
                "carrier.line-extrusion-planes",
                "carrier.tabulated-cylinder-extrusions",
                "carrier.datum-planes",
                "carrier.reference-lines",
                "carrier.reference-circles",
                "carrier.reference-ellipses",
                "carrier.topological-points",
                "carrier.topological-edges",
                "carrier.analytic-pcurves",
                "carrier.extrusion-boundary-curves",
                "carrier.extrusion-section-generators",
                "carrier.shared-extrusion-generators",
                "carrier.torus-parameter-retention",
                "topology.incomplete-components",
                "topology.unowned-component",
                "topology.non-body-component",
                "topology.explicit-unowned-surface",
                "topology.row-owners-inferred",
                "topology.curve-face-contradicted",
                "topology.edge-ends-unresolved",
                "topology.vertex-identifier-unstatable",
                "topology.face-boundary-unstated",
                "topology.ruling-slit-native",
                "feature.neutral-semantics-incomplete",
                "feature.sweep-incomplete",
                "feature.datum-plane-unplaced",
                "feature.datum-record-unread",
                "feature.datum-record-boundary-assumed",
                "feature.datum-definition-unread",
                "feature.datum-sources-differ",
                "feature.reference-names-differ",
                "feature.mirror-copy-assumed",
                "feature.mirror-copy-unread",
                "feature.mirror-plane-reference-unread",
                "feature.coordinate-system-axes-assumed",
                "feature.extrude-direction-unresolved",
                "feature.extrude-start-unresolved",
                "feature.extrude-extent-unresolved",
                "feature.surface-operation-incomplete",
                "feature.construction-incomplete",
                "feature.recognized-incomplete",
                "feature.blend-edges-unresolved",
                "feature.blend-edges-inferred",
                "feature.blend-edges-conflict",
                "feature.blend-size-unresolved",
                "feature.chamfer-distance-assumed",
                "feature.chamfer-reference-inferred",
                "feature.chamfer-reference-unread",
                "feature.round-radius-assumed",
                "feature.hole-direction-assumed",
                "feature.hole-placement-conflict",
                "feature.hole-start-operands-unread",
                "feature.hole-depth-computed",
                "feature.hole-length-inferred",
                "feature.hole-section-unresolved",
                "feature.shell-direction-inferred",
                "feature.sweep-profile-inferred",
                "feature.sweep-path-inferred",
                "feature.sweep-path-unresolved",
                "feature.sweep-section-constant-assumed",
                "feature.sweep-form-assumed",
                "feature.sweep-solid-inferred",
                "feature.section-construction-inferred",
                "feature.shell-removed-face-assumed",
                "feature.shell-definition-incomplete",
                "feature.native-semantics",
                "feature.state-selection-unresolved",
                "feature.construction-unresolved",
                "feature.wall-operands-unresolved",
                "feature.class-operands-unresolved",
                "feature.divide-tool-inferred",
                "feature.first-body-assumed",
                "feature.thread-faces-inferred",
                "feature.flange-operands-unresolved",
                "feature.flange-angle-assumed",
                "design.parameter-reference-as-text",
                "design.parameter-kind-unresolved",
                "section.segment-missing",
                "section.relation-missing",
                "section.relation-table-malformed",
                "section.incidence-missing",
                "section.relation-join-missing",
                "section.incidence-native",
                "section.inactive-relation-assumed",
                "section.line-evidence-contradiction",
                "section.relation-native",
                "section.frame-unresolved",
                "section.owner-inferred",
                "section.relation-locus-unplaced",
                "section.relation-single-point",
                "section.relation-value-unread",
                "section.endpoint-unjoined",
                "section.variable-scalar-opaque",
                "section.solver-variable-missing",
                "section.solver-variable-count-exceeded",
                "section.dimension-value-unresolved",
                "section.diameter-value-unresolved",
                "section.dimension-binding-contradiction",
                "section.constraint-dropped",
                "configuration.driver-unresolved",
                "curve-expression.prohibited",
                "curve-expression.solve-unresolved",
                "curve-expression.solve-control-unresolved",
                "curve-expression.kind-prohibited",
                "geometry.plane-support-variants-capped",
                "geometry.inline-frame-readings-capped",
                "section.sign-branches-capped",
                "curve-expression.text-capped",
                "curve-expression.text-not-unicode",
                "container.toc-scan-capped",
                "assembly.components-external",
                "assembly.configuration-name-assumed",
                "assembly.member-table-incomplete",
                "assembly.member-table-unread",
                "assembly.member-reference-unresolved",
                "assembly.constraints-not-transferred",
                "drawing.content-not-transferred",
                "drawing.referenced-models-external",
                "drawing.views-not-transferred",
                "drawing.sheet-size-unresolved",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            CreoLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    /// The floor codes `creo_prt.md` §10 lists pin Warning, and no other
    /// code pins a floor.
    #[test]
    fn strict_floors_are_the_listed_codes() {
        use cadmpeg_ir::report::Severity;
        let floored: Vec<_> = CreoLossCode::ALL
            .iter()
            .filter_map(|code| code.kind().strict_floor().map(|floor| (code.code(), floor)))
            .collect();
        assert_eq!(
            floored,
            [
                ("legacy.object-array-incomplete", Severity::Warning),
                ("legacy.string-array-incomplete", Severity::Warning),
                ("assembly.member-table-incomplete", Severity::Warning),
            ]
        );
    }
}
