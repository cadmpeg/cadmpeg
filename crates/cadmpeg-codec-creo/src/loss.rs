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
use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum CreoLossCode {
    ContainerCensus,
    /// A byte-bounded compressed section has invalid or incomplete LZW data.
    CompressedSectionUnexpanded,
    PhysicalGeometryOwnerUnresolved,
    SurfaceRowRepeated,
    ConstructionPlaneUnread,
    ConstructionPlaneEnvelopeAssumed,
    ReferenceConicPrefixUnresolved,
    SourceDialectUnverified,
    HeaderControlsOmitted,
    /// Legacy type-3 or type-4 byte-string retains non-UTF-8 source bytes.
    LegacyByteStringEncodingRetained,
    /// Legacy type-0 object array element count differs from declared extents.
    LegacyObjectArrayIncomplete,
    /// Legacy type-0 value row uses an undefined object payload form.
    LegacyObjectPayloadUndefined,
    /// Legacy type-10 string array element count differs from its first extent.
    LegacyStringArrayIncomplete,
    /// Legacy type-10 value row uses an undefined continuation form.
    LegacyStringContinuationUndefined,
    /// Legacy type-10 string element retains non-UTF-8 source bytes.
    LegacyStringEncodingRetained,
    GeometryLengthUnitAssumed,
    GeometryLengthScaleOverflow,
    SurfaceCarrierConflict,
    RevolvedRowExtentAssumed,
    PmiAssociationsUnresolved,
    PmiRecordUnresolved,
    PmiModifiersUnresolved,
    PmiLengthUnitAssumed,
    PmiAttributeUnitAssumed,
    PmiTextMagnitudeInferred,
    PmiDatumIdentityInferred,
    PmiDatumLabelUnresolved,
    PmiFirstAttributeAssumed,
    PmiDatumTargetInferred,
    PmiToleranceTargetInferred,
    PmiDimensionTargetInferred,
    PmiTargetNamespaceAmbiguous,
    PmiDatumTargetUnresolved,
    PmiDatumTagBoundaryAssumed,
    PmiDatumDefinitionSlotAssumed,
    PmiDimensionKindInferred,
    PmiAngularUnitAssumed,
    PmiDimensionLimitFormAssumed,
    TriangleStripRepresentationConflict,
    BrepTransferIncomplete,
    BrepCompactFrameComponentUnresolved,
    BrepCompactFrameBoundaryUnresolved,
    SectionSplineUnresolved,
    SplineRowExtentsAssumed,
    SurfacePrototypeFieldRetained,
    PlaneCompactFrameUnresolved,
    PlaneAngularFrameUnresolved,
    AngularEndpointLiteralUnresolved,
    CylinderRotationEnvelopeUnresolved,
    CylinderPointOutlineAssumed,
    PlaneOutlineAssumed,
    CylinderPositionAssumed,
    ActiveBoundaryPlaneUnresolved,
    RevolutionCarrierUnresolved,
    RevolutionBoundaryIntervalUnresolved,
    ExtrusionBodyRejected,
    GeometryInstanceCarriersGated,
    VisibGeomSurfaceUntransferred,
    PlaneLocalSystemUnresolved,
    PlaneEnvelopeUnresolved,
    PlaneCarrierUnresolved,
    PrototypeLocalSystemUnresolved,
    CylinderRotationFrameUnresolved,
    TwoChartScalarFrameUnresolved,
    PcurveScalarFrameUnresolved,
    PcurveChartUnresolved,
    SampledPcurveCarrierUnresolved,
    CylinderIntersectionPcurveUnresolved,
    CountFramedCurveCarrierUnverified,
    HoleCircleIntervalUnresolved,
    HoleGeneratorUnresolved,
    SweepEnvelopeReplayUnresolved,
    PcurveSampleCoordinatesDropped,
    AngularPcurvePairUnresolved,
    SampledPcurveEvaluationUnresolved,
    VisibGeomCurveUntransferred,
    NovisGeomCurveUntransferred,
    CrossSectionCurveBodyOpaque,
    RoundCarrierOwnerUnresolved,
    PeriodicTwinCarrierAssumed,
    NonVisibleCarrierVisibilityNotStated,
    GeneralToleranceUnresolved,
    LegacySurfaceCarrierUnresolved,
    NurbsBoundaryCarrierUnresolved,
    VisibGeomSurfaceAmbiguous,
    SurfaceRowPackedReading,
    SurfaceRowCompactReading,
    VisibGeomCurveAmbiguous,
    SectionSegmentGeometryUnresolved,
    CarrierVisibGeomPlanes,
    CarrierTopologyBoundPlanes,
    CarrierTopologyBoundCylinders,
    CarrierFirstInstancePrototypes,
    CarrierPairedEnvelopeSpheres,
    CarrierPositionalTori,
    CarrierSweepEnvelopeReplays,
    CarrierSampledSweepCircles,
    CarrierPositionalCylinders,
    CarrierPositionalCones,
    CarrierLineExtrusionPlanes,
    CarrierTabulatedCylinderExtrusions,
    CarrierDatumPlanes,
    CarrierReferenceLines,
    CarrierReferenceCircles,
    CarrierReferenceEllipses,
    CarrierTopologicalPoints,
    CarrierTopologicalEdges,
    CarrierAnalyticPcurves,
    CarrierExtrusionBoundaryCurves,
    CarrierExtrusionSectionGenerators,
    CarrierSharedExtrusionGenerators,
    CarrierTorusParameterRetention,
    TopologyIncompleteComponents,
    TopologyUnownedComponent,
    TopologyNonBodyComponent,
    TopologyExplicitUnownedSurface,
    TopologyRowOwnersInferred,
    TopologyVertexIdentifierUnstatable,
    TopologyFaceBoundaryUnstated,
    TopologyRulingSlitNative,
    FeatureNeutralSemanticsIncomplete,
    FeatureSweepIncomplete,
    FeatureDatumPlaneUnplaced,
    ExtrudeDirectionUnresolved,
    ExtrudeStartUnresolved,
    ExtrudeExtentUnresolved,
    FeatureSurfaceOperationIncomplete,
    FeatureConstructionIncomplete,
    FeatureRecognizedIncomplete,
    FeatureChamferDistanceAssumed,
    FeatureRoundRadiusAssumed,
    FeatureHoleDirectionAssumed,
    FeatureShellDirectionInferred,
    FeatureSweepProfileInferred,
    FeatureShellRemovedFaceAssumed,
    FeatureShellDefinitionIncomplete,
    FeatureNativeSemantics,
    FeatureStateSelectionUnresolved,
    FeatureConstructionUnresolved,
    FeatureWallOperandsUnresolved,
    FeatureFlangeOperandsUnresolved,
    /// An owner-bound type-10 dimension supplies the assumed flange sweep.
    FeatureFlangeAngleAssumed,
    DesignParameterReferenceAsText,
    DesignParameterKindUnresolved,
    SectionSegmentMissing,
    SectionRelationMissing,
    SectionRelationTableMalformed,
    SectionIncidenceMissing,
    SectionRelationJoinMissing,
    SectionIncidenceNative,
    SectionRelationNative,
    SectionFrameUnresolved,
    SectionOwnerInferred,
    SectionRelationLocusUnplaced,
    SectionRelationSinglePoint,
    SectionRelationValueUnread,
    SectionVariableScalarOpaque,
    SectionSolverVariableMissing,
    SectionSolverVariableCountExceeded,
    SectionDimensionValueUnresolved,
    SectionDiameterValueUnresolved,
    SectionDimensionBindingContradiction,
    ConfigurationDriverUnresolved,
    CurveExpressionProhibited,
    CurveExpressionSolveUnresolved,
    CurveExpressionSolveControlUnresolved,
    CurveExpressionKindProhibited,
    PlaneSupportVariantsCapped,
    InlineFrameReadingsCapped,
    SectionSignBranchesCapped,
    CurveExpressionTextCapped,
    CurveExpressionTextNotUnicode,
    TocScanCapped,
    AssemblyComponentsExternal,
    AssemblyConfigurationNameAssumed,
    AssemblyMemberTableIncomplete,
    AssemblyMemberTableUnread,
    AssemblyMemberReferenceUnresolved,
    AssemblyConstraintsNotTransferred,
    DrawingContentNotTransferred,
    DrawingReferencedModelsExternal,
    DrawingViewsNotTransferred,
    DrawingSheetSizeUnresolved,
}
}

impl CreoLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::ContainerCensus => "container.census",
            Self::CompressedSectionUnexpanded => "container.compressed-section-unexpanded",
            Self::PhysicalGeometryOwnerUnresolved => "container.physical-geometry-owner-unresolved",
            Self::ConstructionPlaneUnread => "geometry.construction-plane-unread",
            Self::ConstructionPlaneEnvelopeAssumed => {
                "geometry.construction-plane-envelope-assumed"
            }
            Self::SurfaceRowRepeated => "container.surface-row-repeated",
            Self::ReferenceConicPrefixUnresolved => "reference.conic-prefix-unresolved",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::LegacyByteStringEncodingRetained => "legacy.byte-string-encoding-retained",
            Self::LegacyObjectArrayIncomplete => "legacy.object-array-incomplete",
            Self::LegacyObjectPayloadUndefined => "legacy.object-payload-undefined",
            Self::LegacyStringArrayIncomplete => "legacy.string-array-incomplete",
            Self::LegacyStringContinuationUndefined => "legacy.string-continuation-undefined",
            Self::LegacyStringEncodingRetained => "legacy.string-encoding-retained",
            Self::GeometryLengthUnitAssumed => "geometry.length-unit-assumed",
            Self::GeometryLengthScaleOverflow => "geometry.length-scale-overflow",
            Self::SurfaceCarrierConflict => "geometry.surface-carrier-conflict",
            Self::RevolvedRowExtentAssumed => "geometry.revolved-row-extent-assumed",
            Self::PmiAssociationsUnresolved => "pmi.associations-unresolved",
            Self::PmiRecordUnresolved => "pmi.record-unresolved",
            Self::PmiModifiersUnresolved => "pmi.modifiers-unresolved",
            Self::PmiLengthUnitAssumed => "pmi.length-unit-assumed",
            Self::PmiAttributeUnitAssumed => "pmi.attribute-unit-assumed",
            Self::PmiTextMagnitudeInferred => "pmi.text-magnitude-inferred",
            Self::PmiDatumIdentityInferred => "pmi.datum-identity-inferred",
            Self::PmiDatumLabelUnresolved => "pmi.datum-label-unresolved",
            Self::PmiFirstAttributeAssumed => "pmi.first-attribute-assumed",
            Self::PmiDatumTargetInferred => "pmi.datum-target-inferred",
            Self::PmiToleranceTargetInferred => "pmi.tolerance-target-inferred",
            Self::PmiDimensionTargetInferred => "pmi.dimension-target-inferred",
            Self::PmiTargetNamespaceAmbiguous => "pmi.target-namespace-ambiguous",
            Self::PmiDatumTargetUnresolved => "pmi.datum-target-unresolved",
            Self::PmiDatumTagBoundaryAssumed => "pmi.datum-tag-boundary-assumed",
            Self::PmiDatumDefinitionSlotAssumed => "pmi.datum-definition-slot-assumed",
            Self::PmiDimensionKindInferred => "pmi.dimension-kind-inferred",
            Self::PmiAngularUnitAssumed => "pmi.angular-unit-assumed",
            Self::PmiDimensionLimitFormAssumed => "pmi.dimension-limit-form-assumed",
            Self::TriangleStripRepresentationConflict => "geometry.triangle-strip-conflict",
            Self::BrepTransferIncomplete => "geometry.brep-incomplete",
            Self::BrepCompactFrameComponentUnresolved => {
                "geometry.brep-compact-frame-component-unresolved"
            }
            Self::BrepCompactFrameBoundaryUnresolved => {
                "geometry.brep-compact-frame-boundary-unresolved"
            }
            Self::SplineRowExtentsAssumed => "geometry.spline-row-extents-assumed",
            Self::SectionSplineUnresolved => "geometry.section-spline-unresolved",
            Self::SurfacePrototypeFieldRetained => "geometry.surface-prototype-field-retained",
            Self::SweepEnvelopeReplayUnresolved => "geometry.sweep-envelope-replay-unresolved",
            Self::PcurveSampleCoordinatesDropped => "geometry.pcurve-sample-coordinates-dropped",
            Self::AngularPcurvePairUnresolved => "geometry.angular-pcurve-pair-unresolved",
            Self::PlaneCompactFrameUnresolved => "geometry.plane-compact-frame-unresolved",
            Self::PlaneAngularFrameUnresolved => "geometry.plane-angular-frame-unresolved",
            Self::AngularEndpointLiteralUnresolved => {
                "geometry.angular-endpoint-literal-unresolved"
            }
            Self::CylinderRotationEnvelopeUnresolved => {
                "geometry.cylinder-rotation-envelope-unresolved"
            }
            Self::ActiveBoundaryPlaneUnresolved => "geometry.active-boundary-plane-unresolved",
            Self::RevolutionCarrierUnresolved => "geometry.revolution-carrier-unresolved",
            Self::RevolutionBoundaryIntervalUnresolved => {
                "geometry.revolution-boundary-interval-unresolved"
            }
            Self::ExtrusionBodyRejected => "topology.extrusion-body-rejected",
            Self::GeometryInstanceCarriersGated => "geometry.instance-carriers-gated",
            Self::VisibGeomSurfaceUntransferred => "geometry.visibgeom-surface-untransferred",
            Self::PlaneLocalSystemUnresolved => "geometry.plane-local-system-unresolved",
            Self::PlaneEnvelopeUnresolved => "geometry.plane-envelope-unresolved",
            Self::PlaneCarrierUnresolved => "geometry.plane-carrier-unresolved",
            Self::PrototypeLocalSystemUnresolved => "geometry.prototype-local-system-unresolved",
            Self::CylinderPointOutlineAssumed => "geometry.cylinder-point-outline-assumed",
            Self::PlaneOutlineAssumed => "geometry.plane-outline-assumed",
            Self::CylinderPositionAssumed => "geometry.cylinder-position-assumed",
            Self::CylinderRotationFrameUnresolved => "geometry.cylinder-rotation-frame-unresolved",
            Self::TwoChartScalarFrameUnresolved => "geometry.two-chart-scalar-frame-unresolved",
            Self::PcurveScalarFrameUnresolved => "geometry.pcurve-scalar-frame-unresolved",
            Self::PcurveChartUnresolved => "geometry.pcurve-chart-unresolved",
            Self::SampledPcurveCarrierUnresolved => "geometry.sampled-pcurve-carrier-unresolved",
            Self::CylinderIntersectionPcurveUnresolved => {
                "geometry.cylinder-intersection-pcurve-unresolved"
            }
            Self::CountFramedCurveCarrierUnverified => {
                "geometry.count-framed-curve-carrier-unverified"
            }
            Self::HoleCircleIntervalUnresolved => "geometry.hole-circle-interval-unresolved",
            Self::HoleGeneratorUnresolved => "geometry.hole-generator-unresolved",
            Self::SampledPcurveEvaluationUnresolved => {
                "geometry.sampled-pcurve-evaluation-unresolved"
            }
            Self::VisibGeomCurveUntransferred => "geometry.visibgeom-curve-untransferred",
            Self::NovisGeomCurveUntransferred => "geometry.novisgeom-curve-untransferred",
            Self::CrossSectionCurveBodyOpaque => "curve.cross-section-body-opaque",
            Self::RoundCarrierOwnerUnresolved => "geometry.round-carrier-owner-unresolved",
            Self::PeriodicTwinCarrierAssumed => "geometry.periodic-twin-carrier-assumed",
            Self::GeneralToleranceUnresolved => "product.general-tolerance-unresolved",
            Self::NonVisibleCarrierVisibilityNotStated => {
                "presentation.non-visible-carrier-visibility-not-stated"
            }
            Self::LegacySurfaceCarrierUnresolved => "geometry.legacy-surface-carrier-unresolved",
            Self::NurbsBoundaryCarrierUnresolved => "geometry.nurbs-boundary-carrier-unresolved",
            Self::VisibGeomSurfaceAmbiguous => "geometry.visibgeom-surface-ambiguous",
            Self::SurfaceRowPackedReading => "geometry.surface-row-packed-reading",
            Self::SurfaceRowCompactReading => "geometry.surface-row-compact-reading",
            Self::VisibGeomCurveAmbiguous => "geometry.visibgeom-curve-ambiguous",
            Self::SectionSegmentGeometryUnresolved => "geometry.section-segment-unresolved",
            Self::CarrierVisibGeomPlanes => "carrier.visibgeom-planes",
            Self::CarrierTopologyBoundPlanes => "carrier.topology-bound-planes",
            Self::CarrierTopologyBoundCylinders => "carrier.topology-bound-cylinders",
            Self::CarrierFirstInstancePrototypes => "carrier.first-instance-prototypes",
            Self::CarrierPairedEnvelopeSpheres => "carrier.paired-envelope-spheres",
            Self::CarrierSweepEnvelopeReplays => "carrier.sweep-envelope-replays",
            Self::CarrierSampledSweepCircles => "carrier.sampled-sweep-circles",
            Self::CarrierPositionalTori => "carrier.positional-tori",
            Self::CarrierPositionalCylinders => "carrier.positional-cylinders",
            Self::CarrierPositionalCones => "carrier.positional-cones",
            Self::CarrierLineExtrusionPlanes => "carrier.line-extrusion-planes",
            Self::CarrierTabulatedCylinderExtrusions => "carrier.tabulated-cylinder-extrusions",
            Self::CarrierDatumPlanes => "carrier.datum-planes",
            Self::CarrierReferenceLines => "carrier.reference-lines",
            Self::CarrierReferenceCircles => "carrier.reference-circles",
            Self::CarrierReferenceEllipses => "carrier.reference-ellipses",
            Self::CarrierTopologicalPoints => "carrier.topological-points",
            Self::CarrierTopologicalEdges => "carrier.topological-edges",
            Self::CarrierAnalyticPcurves => "carrier.analytic-pcurves",
            Self::CarrierExtrusionBoundaryCurves => "carrier.extrusion-boundary-curves",
            Self::CarrierExtrusionSectionGenerators => "carrier.extrusion-section-generators",
            Self::CarrierSharedExtrusionGenerators => "carrier.shared-extrusion-generators",
            Self::CarrierTorusParameterRetention => "carrier.torus-parameter-retention",
            Self::TopologyIncompleteComponents => "topology.incomplete-components",
            Self::TopologyUnownedComponent => "topology.unowned-component",
            Self::TopologyNonBodyComponent => "topology.non-body-component",
            Self::TopologyExplicitUnownedSurface => "topology.explicit-unowned-surface",
            Self::TopologyRowOwnersInferred => "topology.row-owners-inferred",
            Self::TopologyVertexIdentifierUnstatable => "topology.vertex-identifier-unstatable",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyRulingSlitNative => "topology.ruling-slit-native",
            Self::FeatureNeutralSemanticsIncomplete => "feature.neutral-semantics-incomplete",
            Self::FeatureSweepIncomplete => "feature.sweep-incomplete",
            Self::FeatureDatumPlaneUnplaced => "feature.datum-plane-unplaced",
            Self::ExtrudeDirectionUnresolved => "feature.extrude-direction-unresolved",
            Self::ExtrudeStartUnresolved => "feature.extrude-start-unresolved",
            Self::ExtrudeExtentUnresolved => "feature.extrude-extent-unresolved",
            Self::FeatureSurfaceOperationIncomplete => "feature.surface-operation-incomplete",
            Self::FeatureConstructionIncomplete => "feature.construction-incomplete",
            Self::FeatureRecognizedIncomplete => "feature.recognized-incomplete",
            Self::FeatureChamferDistanceAssumed => "feature.chamfer-distance-assumed",
            Self::FeatureRoundRadiusAssumed => "feature.round-radius-assumed",
            Self::FeatureHoleDirectionAssumed => "feature.hole-direction-assumed",
            Self::FeatureShellDirectionInferred => "feature.shell-direction-inferred",
            Self::FeatureSweepProfileInferred => "feature.sweep-profile-inferred",
            Self::FeatureShellRemovedFaceAssumed => "feature.shell-removed-face-assumed",
            Self::FeatureShellDefinitionIncomplete => "feature.shell-definition-incomplete",
            Self::FeatureNativeSemantics => "feature.native-semantics",
            Self::FeatureStateSelectionUnresolved => "feature.state-selection-unresolved",
            Self::FeatureConstructionUnresolved => "feature.construction-unresolved",
            Self::FeatureWallOperandsUnresolved => "feature.wall-operands-unresolved",
            Self::FeatureFlangeOperandsUnresolved => "feature.flange-operands-unresolved",
            Self::FeatureFlangeAngleAssumed => "feature.flange-angle-assumed",
            Self::DesignParameterReferenceAsText => "design.parameter-reference-as-text",
            Self::DesignParameterKindUnresolved => "design.parameter-kind-unresolved",
            Self::SectionSegmentMissing => "section.segment-missing",
            Self::SectionRelationMissing => "section.relation-missing",
            Self::SectionRelationTableMalformed => "section.relation-table-malformed",
            Self::SectionIncidenceMissing => "section.incidence-missing",
            Self::SectionRelationJoinMissing => "section.relation-join-missing",
            Self::SectionIncidenceNative => "section.incidence-native",
            Self::SectionRelationNative => "section.relation-native",
            Self::SectionFrameUnresolved => "section.frame-unresolved",
            Self::SectionOwnerInferred => "section.owner-inferred",
            Self::SectionRelationLocusUnplaced => "section.relation-locus-unplaced",
            Self::SectionRelationSinglePoint => "section.relation-single-point",
            Self::SectionRelationValueUnread => "section.relation-value-unread",
            Self::SectionVariableScalarOpaque => "section.variable-scalar-opaque",
            Self::SectionSolverVariableMissing => "section.solver-variable-missing",
            Self::SectionSolverVariableCountExceeded => "section.solver-variable-count-exceeded",
            Self::SectionDimensionValueUnresolved => "section.dimension-value-unresolved",
            Self::SectionDimensionBindingContradiction => "section.dimension-binding-contradiction",
            Self::SectionDiameterValueUnresolved => "section.diameter-value-unresolved",
            Self::ConfigurationDriverUnresolved => "configuration.driver-unresolved",
            Self::CurveExpressionProhibited => "curve-expression.prohibited",
            Self::CurveExpressionSolveUnresolved => "curve-expression.solve-unresolved",
            Self::CurveExpressionSolveControlUnresolved => {
                "curve-expression.solve-control-unresolved"
            }
            Self::CurveExpressionKindProhibited => "curve-expression.kind-prohibited",
            Self::PlaneSupportVariantsCapped => "geometry.plane-support-variants-capped",
            Self::InlineFrameReadingsCapped => "geometry.inline-frame-readings-capped",
            Self::SectionSignBranchesCapped => "section.sign-branches-capped",
            Self::CurveExpressionTextCapped => "curve-expression.text-capped",
            Self::CurveExpressionTextNotUnicode => "curve-expression.text-not-unicode",
            Self::TocScanCapped => "container.toc-scan-capped",
            Self::AssemblyComponentsExternal => "assembly.components-external",
            Self::AssemblyConfigurationNameAssumed => "assembly.configuration-name-assumed",
            Self::AssemblyMemberTableIncomplete => "assembly.member-table-incomplete",
            Self::AssemblyMemberTableUnread => "assembly.member-table-unread",
            Self::AssemblyMemberReferenceUnresolved => "assembly.member-reference-unresolved",
            Self::AssemblyConstraintsNotTransferred => "assembly.constraints-not-transferred",
            Self::DrawingContentNotTransferred => "drawing.content-not-transferred",
            Self::DrawingReferencedModelsExternal => "drawing.referenced-models-external",
            Self::DrawingViewsNotTransferred => "drawing.views-not-transferred",
            Self::DrawingSheetSizeUnresolved => "drawing.sheet-size-unresolved",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::ContainerCensus
            | Self::VisibGeomSurfaceAmbiguous
            | Self::SurfaceRowPackedReading
            | Self::SurfaceRowCompactReading
            | Self::VisibGeomCurveAmbiguous
            | Self::CarrierVisibGeomPlanes
            | Self::CarrierTopologyBoundPlanes
            | Self::CarrierTopologyBoundCylinders
            | Self::CarrierFirstInstancePrototypes
            | Self::CarrierPairedEnvelopeSpheres
            | Self::CarrierSweepEnvelopeReplays
            | Self::CarrierSampledSweepCircles
            | Self::CarrierPositionalTori
            | Self::CarrierPositionalCylinders
            | Self::CarrierPositionalCones
            | Self::CarrierLineExtrusionPlanes
            | Self::CarrierTabulatedCylinderExtrusions
            | Self::CarrierDatumPlanes
            | Self::CarrierReferenceLines
            | Self::CarrierReferenceCircles
            | Self::CarrierReferenceEllipses
            | Self::CarrierTopologicalPoints
            | Self::CarrierTopologicalEdges
            | Self::CarrierAnalyticPcurves
            | Self::CarrierExtrusionBoundaryCurves
            | Self::CarrierExtrusionSectionGenerators
            | Self::CarrierSharedExtrusionGenerators
            | Self::CarrierTorusParameterRetention
            | Self::AssemblyComponentsExternal
            | Self::DrawingReferencedModelsExternal => Severity::Info,
            Self::BrepTransferIncomplete
            | Self::BrepCompactFrameComponentUnresolved
            | Self::BrepCompactFrameBoundaryUnresolved
            | Self::GeometryInstanceCarriersGated
            | Self::TopologyIncompleteComponents
            | Self::TopologyUnownedComponent
            | Self::TopologyNonBodyComponent
            | Self::TopologyExplicitUnownedSurface
            | Self::TopologyVertexIdentifierUnstatable
            | Self::ExtrusionBodyRejected => Severity::Blocking,
            Self::ConstructionPlaneEnvelopeAssumed
            | Self::GeometryLengthUnitAssumed
            | Self::GeometryLengthScaleOverflow
            | Self::SurfaceCarrierConflict
            | Self::TopologyRowOwnersInferred
            | Self::RevolvedRowExtentAssumed
            | Self::PmiAssociationsUnresolved
            | Self::PmiRecordUnresolved
            | Self::PmiModifiersUnresolved
            | Self::PmiLengthUnitAssumed
            | Self::PmiAttributeUnitAssumed
            | Self::PmiTextMagnitudeInferred
            | Self::PmiDatumIdentityInferred
            | Self::PmiDatumLabelUnresolved
            | Self::PmiFirstAttributeAssumed
            | Self::PmiDatumTargetInferred
            | Self::PmiToleranceTargetInferred
            | Self::PmiDimensionTargetInferred
            | Self::PmiTargetNamespaceAmbiguous
            | Self::PmiDatumTargetUnresolved
            | Self::PmiDatumTagBoundaryAssumed
            | Self::PmiDatumDefinitionSlotAssumed
            | Self::PmiDimensionKindInferred
            | Self::PmiAngularUnitAssumed
            | Self::PmiDimensionLimitFormAssumed
            | Self::SectionSplineUnresolved
            | Self::SplineRowExtentsAssumed
            | Self::CompressedSectionUnexpanded
            | Self::PhysicalGeometryOwnerUnresolved
            | Self::ConstructionPlaneUnread
            | Self::SurfaceRowRepeated
            | Self::ReferenceConicPrefixUnresolved
            | Self::SurfacePrototypeFieldRetained
            | Self::SweepEnvelopeReplayUnresolved
            | Self::PcurveSampleCoordinatesDropped
            | Self::AngularPcurvePairUnresolved
            | Self::PlaneCompactFrameUnresolved
            | Self::PlaneAngularFrameUnresolved
            | Self::AngularEndpointLiteralUnresolved
            | Self::CylinderRotationEnvelopeUnresolved
            | Self::CylinderPointOutlineAssumed
            | Self::PlaneOutlineAssumed
            | Self::CylinderPositionAssumed
            | Self::ActiveBoundaryPlaneUnresolved
            | Self::RevolutionCarrierUnresolved
            | Self::RevolutionBoundaryIntervalUnresolved
            | Self::SourceDialectUnverified
            | Self::HeaderControlsOmitted
            | Self::LegacyByteStringEncodingRetained
            | Self::LegacyObjectArrayIncomplete
            | Self::LegacyObjectPayloadUndefined
            | Self::LegacyStringArrayIncomplete
            | Self::LegacyStringContinuationUndefined
            | Self::LegacyStringEncodingRetained
            | Self::TriangleStripRepresentationConflict
            | Self::VisibGeomSurfaceUntransferred
            | Self::PlaneLocalSystemUnresolved
            | Self::PlaneEnvelopeUnresolved
            | Self::PlaneCarrierUnresolved
            | Self::PrototypeLocalSystemUnresolved
            | Self::CylinderRotationFrameUnresolved
            | Self::TwoChartScalarFrameUnresolved
            | Self::PcurveScalarFrameUnresolved
            | Self::PcurveChartUnresolved
            | Self::SampledPcurveCarrierUnresolved
            | Self::CylinderIntersectionPcurveUnresolved
            | Self::CountFramedCurveCarrierUnverified
            | Self::HoleCircleIntervalUnresolved
            | Self::HoleGeneratorUnresolved
            | Self::SampledPcurveEvaluationUnresolved
            | Self::VisibGeomCurveUntransferred
            | Self::NovisGeomCurveUntransferred
            | Self::CrossSectionCurveBodyOpaque
            | Self::RoundCarrierOwnerUnresolved
            | Self::PeriodicTwinCarrierAssumed
            | Self::LegacySurfaceCarrierUnresolved
            | Self::NurbsBoundaryCarrierUnresolved
            | Self::SectionSegmentGeometryUnresolved
            | Self::FeatureNeutralSemanticsIncomplete
            | Self::FeatureSweepIncomplete
            | Self::FeatureDatumPlaneUnplaced
            | Self::ExtrudeDirectionUnresolved
            | Self::ExtrudeStartUnresolved
            | Self::ExtrudeExtentUnresolved
            | Self::FeatureSurfaceOperationIncomplete
            | Self::FeatureConstructionIncomplete
            | Self::FeatureRecognizedIncomplete
            | Self::FeatureChamferDistanceAssumed
            | Self::FeatureRoundRadiusAssumed
            | Self::FeatureHoleDirectionAssumed
            | Self::FeatureShellDirectionInferred
            | Self::FeatureSweepProfileInferred
            | Self::FeatureShellRemovedFaceAssumed
            | Self::FeatureShellDefinitionIncomplete
            | Self::FeatureNativeSemantics
            | Self::FeatureStateSelectionUnresolved
            | Self::FeatureWallOperandsUnresolved
            | Self::FeatureFlangeOperandsUnresolved
            | Self::FeatureFlangeAngleAssumed
            | Self::FeatureConstructionUnresolved
            | Self::SectionSegmentMissing
            | Self::SectionRelationMissing
            | Self::SectionRelationTableMalformed
            | Self::SectionIncidenceMissing
            | Self::SectionRelationJoinMissing
            | Self::SectionIncidenceNative
            | Self::SectionRelationNative
            | Self::SectionOwnerInferred
            | Self::SectionFrameUnresolved
            | Self::SectionRelationLocusUnplaced
            | Self::SectionRelationSinglePoint
            | Self::SectionRelationValueUnread
            | Self::SectionVariableScalarOpaque
            | Self::SectionSolverVariableMissing
            | Self::SectionSolverVariableCountExceeded
            | Self::SectionDimensionValueUnresolved
            | Self::SectionDimensionBindingContradiction
            | Self::SectionDiameterValueUnresolved
            | Self::ConfigurationDriverUnresolved
            | Self::CurveExpressionProhibited
            | Self::CurveExpressionSolveUnresolved
            | Self::CurveExpressionSolveControlUnresolved
            | Self::CurveExpressionKindProhibited
            | Self::PlaneSupportVariantsCapped
            | Self::InlineFrameReadingsCapped
            | Self::SectionSignBranchesCapped
            | Self::CurveExpressionTextCapped
            | Self::CurveExpressionTextNotUnicode
            | Self::TocScanCapped
            | Self::AssemblyMemberTableIncomplete
            | Self::AssemblyMemberTableUnread
            | Self::AssemblyMemberReferenceUnresolved
            | Self::AssemblyConstraintsNotTransferred
            | Self::AssemblyConfigurationNameAssumed
            | Self::DrawingContentNotTransferred
            | Self::DrawingViewsNotTransferred
            | Self::DrawingSheetSizeUnresolved
            | Self::DesignParameterReferenceAsText
            | Self::DesignParameterKindUnresolved
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyRulingSlitNative
            | Self::NonVisibleCarrierVisibilityNotStated
            | Self::GeneralToleranceUnresolved => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::ContainerCensus
            | Self::CarrierVisibGeomPlanes
            | Self::CarrierTopologyBoundPlanes
            | Self::CarrierTopologyBoundCylinders
            | Self::CarrierFirstInstancePrototypes
            | Self::CarrierPairedEnvelopeSpheres
            | Self::CarrierSweepEnvelopeReplays
            | Self::CarrierSampledSweepCircles
            | Self::CarrierPositionalTori
            | Self::CarrierPositionalCylinders
            | Self::CarrierPositionalCones
            | Self::CarrierLineExtrusionPlanes
            | Self::CarrierTabulatedCylinderExtrusions
            | Self::CarrierDatumPlanes
            | Self::CarrierReferenceLines
            | Self::CarrierReferenceCircles
            | Self::CarrierReferenceEllipses
            | Self::CarrierTopologicalPoints
            | Self::CarrierTopologicalEdges
            | Self::CarrierAnalyticPcurves
            | Self::CarrierExtrusionBoundaryCurves
            | Self::CarrierExtrusionSectionGenerators
            | Self::CarrierSharedExtrusionGenerators
            | Self::CarrierTorusParameterRetention => LossTaxonomy::CarrierSummary,
            Self::PmiAssociationsUnresolved
            | Self::PmiRecordUnresolved
            | Self::PmiModifiersUnresolved
            | Self::PmiDatumLabelUnresolved
            | Self::PmiDatumTargetUnresolved
            | Self::PmiTargetNamespaceAmbiguous => LossTaxonomy::PmiOmitted,
            Self::ConstructionPlaneEnvelopeAssumed
            | Self::GeometryLengthUnitAssumed
            | Self::GeometryLengthScaleOverflow
            | Self::SurfaceCarrierConflict
            | Self::TopologyRowOwnersInferred
            | Self::RevolvedRowExtentAssumed
            | Self::PmiDimensionLimitFormAssumed
            | Self::PmiLengthUnitAssumed
            | Self::PmiAttributeUnitAssumed
            | Self::PmiTextMagnitudeInferred
            | Self::PmiDatumIdentityInferred
            | Self::PmiFirstAttributeAssumed
            | Self::PmiDatumTargetInferred
            | Self::PmiToleranceTargetInferred
            | Self::PmiDimensionTargetInferred
            | Self::PmiDatumTagBoundaryAssumed
            | Self::PmiDatumDefinitionSlotAssumed
            | Self::PmiDimensionKindInferred
            | Self::PmiAngularUnitAssumed
            | Self::SurfaceRowPackedReading
            | Self::SurfaceRowCompactReading => LossTaxonomy::DecodeDiagnostic,
            Self::CompressedSectionUnexpanded
            | Self::PhysicalGeometryOwnerUnresolved
            | Self::ConstructionPlaneUnread
            | Self::SurfaceRowRepeated
            | Self::ReferenceConicPrefixUnresolved
            | Self::TocScanCapped
            | Self::LegacyObjectArrayIncomplete
            | Self::LegacyObjectPayloadUndefined
            | Self::LegacyStringArrayIncomplete
            | Self::LegacyStringContinuationUndefined => LossTaxonomy::RecordNotTyped,
            Self::LegacyByteStringEncodingRetained | Self::LegacyStringEncodingRetained => {
                LossTaxonomy::AttributesNotTransferred
            }
            Self::TriangleStripRepresentationConflict
            | Self::BrepTransferIncomplete
            | Self::BrepCompactFrameComponentUnresolved
            | Self::BrepCompactFrameBoundaryUnresolved
            | Self::GeometryInstanceCarriersGated
            | Self::VisibGeomSurfaceUntransferred
            | Self::PlaneLocalSystemUnresolved
            | Self::PlaneEnvelopeUnresolved
            | Self::PlaneCarrierUnresolved
            | Self::PrototypeLocalSystemUnresolved
            | Self::CylinderRotationFrameUnresolved
            | Self::TwoChartScalarFrameUnresolved
            | Self::PcurveScalarFrameUnresolved
            | Self::PcurveChartUnresolved
            | Self::SampledPcurveCarrierUnresolved
            | Self::CylinderIntersectionPcurveUnresolved
            | Self::HoleCircleIntervalUnresolved
            | Self::HoleGeneratorUnresolved
            | Self::SampledPcurveEvaluationUnresolved
            | Self::VisibGeomCurveUntransferred
            | Self::NovisGeomCurveUntransferred
            | Self::CrossSectionCurveBodyOpaque
            | Self::RoundCarrierOwnerUnresolved
            | Self::LegacySurfaceCarrierUnresolved
            | Self::NurbsBoundaryCarrierUnresolved
            | Self::VisibGeomSurfaceAmbiguous
            | Self::VisibGeomCurveAmbiguous
            | Self::SectionSegmentGeometryUnresolved
            | Self::SectionSplineUnresolved
            | Self::SurfacePrototypeFieldRetained
            | Self::SweepEnvelopeReplayUnresolved
            | Self::PcurveSampleCoordinatesDropped
            | Self::AngularPcurvePairUnresolved
            | Self::PlaneCompactFrameUnresolved
            | Self::PlaneAngularFrameUnresolved
            | Self::AngularEndpointLiteralUnresolved
            | Self::CylinderRotationEnvelopeUnresolved
            | Self::ActiveBoundaryPlaneUnresolved
            | Self::RevolutionCarrierUnresolved
            | Self::RevolutionBoundaryIntervalUnresolved
            | Self::PlaneSupportVariantsCapped
            | Self::InlineFrameReadingsCapped => LossTaxonomy::GeometryNotTransferred,
            Self::CountFramedCurveCarrierUnverified
            | Self::PeriodicTwinCarrierAssumed
            | Self::CylinderPointOutlineAssumed
            | Self::PlaneOutlineAssumed
            | Self::CylinderPositionAssumed
            | Self::SplineRowExtentsAssumed => LossTaxonomy::CarrierAxisInferred,
            Self::TopologyIncompleteComponents
            | Self::TopologyUnownedComponent
            | Self::TopologyNonBodyComponent
            | Self::TopologyExplicitUnownedSurface
            | Self::TopologyVertexIdentifierUnstatable
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyRulingSlitNative
            | Self::ExtrusionBodyRejected => LossTaxonomy::TopologyNotTransferred,
            Self::FeatureNeutralSemanticsIncomplete
            | Self::FeatureSweepIncomplete
            | Self::FeatureDatumPlaneUnplaced
            | Self::ExtrudeDirectionUnresolved
            | Self::ExtrudeStartUnresolved
            | Self::ExtrudeExtentUnresolved
            | Self::FeatureSurfaceOperationIncomplete
            | Self::FeatureConstructionIncomplete
            | Self::FeatureRecognizedIncomplete
            | Self::FeatureChamferDistanceAssumed
            | Self::FeatureRoundRadiusAssumed
            | Self::FeatureHoleDirectionAssumed
            | Self::FeatureShellDirectionInferred
            | Self::FeatureSweepProfileInferred
            | Self::FeatureShellRemovedFaceAssumed
            | Self::FeatureShellDefinitionIncomplete
            | Self::FeatureNativeSemantics
            | Self::FeatureStateSelectionUnresolved
            | Self::FeatureWallOperandsUnresolved
            | Self::FeatureFlangeOperandsUnresolved
            | Self::FeatureFlangeAngleAssumed
            | Self::FeatureConstructionUnresolved
            | Self::SectionSegmentMissing
            | Self::SectionRelationMissing
            | Self::SectionRelationTableMalformed
            | Self::SectionIncidenceMissing
            | Self::SectionRelationJoinMissing
            | Self::SectionIncidenceNative
            | Self::SectionRelationNative
            | Self::SectionOwnerInferred
            | Self::SectionFrameUnresolved
            | Self::SectionRelationLocusUnplaced
            | Self::SectionRelationSinglePoint
            | Self::SectionRelationValueUnread
            | Self::SectionVariableScalarOpaque
            | Self::SectionSolverVariableMissing
            | Self::SectionSolverVariableCountExceeded
            | Self::SectionDimensionValueUnresolved
            | Self::SectionDimensionBindingContradiction
            | Self::SectionDiameterValueUnresolved
            | Self::ConfigurationDriverUnresolved
            | Self::CurveExpressionProhibited
            | Self::CurveExpressionSolveUnresolved
            | Self::CurveExpressionSolveControlUnresolved
            | Self::CurveExpressionKindProhibited
            | Self::SectionSignBranchesCapped
            | Self::CurveExpressionTextCapped
            | Self::CurveExpressionTextNotUnicode => LossTaxonomy::FeatureHistoryRetained,
            Self::AssemblyComponentsExternal | Self::AssemblyMemberReferenceUnresolved => {
                LossTaxonomy::AssemblyComponentsExternal
            }
            Self::DesignParameterReferenceAsText | Self::DesignParameterKindUnresolved => {
                LossTaxonomy::ParametricRecordOmitted
            }
            Self::NonVisibleCarrierVisibilityNotStated
            | Self::GeneralToleranceUnresolved
            | Self::HeaderControlsOmitted
            | Self::AssemblyConfigurationNameAssumed
            | Self::DrawingContentNotTransferred
            | Self::DrawingReferencedModelsExternal
            | Self::DrawingViewsNotTransferred
            | Self::DrawingSheetSizeUnresolved => LossTaxonomy::MetadataNotTransferred,
            Self::AssemblyMemberTableIncomplete
            | Self::AssemblyMemberTableUnread
            | Self::AssemblyConstraintsNotTransferred => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
        }
    }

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

    /// The notes that say `text` of `names` and name each of them, eight in
    /// one note.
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
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = CreoLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "container.census",
                "container.compressed-section-unexpanded",
                "container.physical-geometry-owner-unresolved",
                "container.surface-row-repeated",
                "geometry.construction-plane-unread",
                "geometry.construction-plane-envelope-assumed",
                "reference.conic-prefix-unresolved",
                "source.dialect-unverified",
                "metadata.header-controls-omitted",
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
                "pmi.associations-unresolved",
                "pmi.record-unresolved",
                "pmi.modifiers-unresolved",
                "pmi.length-unit-assumed",
                "pmi.attribute-unit-assumed",
                "pmi.text-magnitude-inferred",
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
                "geometry.triangle-strip-conflict",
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
                "geometry.legacy-surface-carrier-unresolved",
                "geometry.nurbs-boundary-carrier-unresolved",
                "geometry.visibgeom-surface-ambiguous",
                "geometry.surface-row-packed-reading",
                "geometry.surface-row-compact-reading",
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
                "topology.vertex-identifier-unstatable",
                "topology.face-boundary-unstated",
                "topology.ruling-slit-native",
                "feature.neutral-semantics-incomplete",
                "feature.sweep-incomplete",
                "feature.datum-plane-unplaced",
                "feature.extrude-direction-unresolved",
                "feature.extrude-start-unresolved",
                "feature.extrude-extent-unresolved",
                "feature.surface-operation-incomplete",
                "feature.construction-incomplete",
                "feature.recognized-incomplete",
                "feature.chamfer-distance-assumed",
                "feature.round-radius-assumed",
                "feature.hole-direction-assumed",
                "feature.shell-direction-inferred",
                "feature.sweep-profile-inferred",
                "feature.shell-removed-face-assumed",
                "feature.shell-definition-incomplete",
                "feature.native-semantics",
                "feature.state-selection-unresolved",
                "feature.construction-unresolved",
                "feature.wall-operands-unresolved",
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
                "section.relation-native",
                "section.frame-unresolved",
                "section.owner-inferred",
                "section.relation-locus-unplaced",
                "section.relation-single-point",
                "section.relation-value-unread",
                "section.variable-scalar-opaque",
                "section.solver-variable-missing",
                "section.solver-variable-count-exceeded",
                "section.dimension-value-unresolved",
                "section.diameter-value-unresolved",
                "section.dimension-binding-contradiction",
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
