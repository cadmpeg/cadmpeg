// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for STEP / `.stp` decoding and writing.
//!
//! Every fallback, approximation, and drop the codec reports carries a stable
//! machine-readable code from [`StepLossCode`]. Codes are the gating surface:
//! harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`StepLossCode::note`] is the single construction path for a
//! [`LossNote`] in this crate: it fixes the shared loss category and the
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller. Local codes appear on
//! [`LossNote::code`] under the `step` namespace.

use std::fmt::Display;

use cadmpeg_ir::declared_measures::DeclaredMeasure;
use cadmpeg_ir::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy},
    Severity,
};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("step");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum StepLossCode {
    /// Parser recovered noncanonical Part 21 syntax.
    ParseNoncanonicalSyntax,
    ParseRecordOmitted,
    ParsePreambleOmitted,
    /// A pre-standard exchange used the Part 21 instance grammar.
    ParseDraftGrammar,
    ParseEnvelopeIncomplete,
    ParsePresentationLiteralUnrepresentable,
    /// ZIP metadata violates the Part 21 profile without preventing root decoding.
    ContainerMemberNoncanonical,
    ContainerDirectoryRecovered,
    ContainerReferenceUnresolved,
    /// A declared archive root was excluded because another root was selected.
    ContainerRootExcluded,
    DecodeWarning,
    ByteAccountingUnclassified,
    OpaqueRecordPreserved,
    AnchorNameNotTransferred,
    MetadataStringInvalid,
    SchemaObjectIdentifierOutOfRange,
    /// The declared Part 21 implementation level has no implemented grammar.
    ImplementationLevelUnverified,
    HeaderMetadataNoncanonical,
    HeaderControlsOmitted,
    TextCharactersOmitted,
    SourceDialectUnverified,
    SourceSchemaEditionAssumed,
    AttributeStringInvalid,
    UserAttributeUnread,
    UserAttributeCountDiffers,
    UserAttributeCountUnread,
    DocumentLinkNotRepresented,
    ExternalLinkBesideComponents,
    PlacementReferenceInferred,
    ConflictingRepresentationUnits,
    UncertaintyLengthAmbiguous,
    UncertaintyLengthUnresolved,
    DocumentLengthUnitUnresolved,
    DocumentLengthUnitAssumed,
    DocumentAngleUnitAssumed,
    DocumentAngleUnitUnresolved,
    LineParameterScaleUnresolved,
    TopologyAliasRootNameDropped,
    OrientedShellOmitsCfsFaces,
    SeamEdgePcurveUnresolved,
    EdgeNoSurfaceOrCurveForPcurve,
    PcurveEndpointsDiscontinuous,
    PcurveLocusDiscontinuous,
    PcurveGlobalFidelityUnproved,
    PcurveAssociationAmbiguous,
    PcurveCandidatesCarrierUnresolved,
    FaceMultipleOuterBounds,
    ShellDisconnectedFaces,
    NauoPlacementUnresolved,
    BodyConflictingMappedPlacements,
    PresentationAnnotationTextUnordered,
    PresentationAnnotationPlacementAmbiguous,
    DimensionalNominalAmbiguous,
    DimensionalUnnamedMeasureAmbiguous,
    PmiLengthUnitUnresolved,
    PmiAngleUnitUnresolved,
    PmiZoneUnresolved,
    PmiDimensionModifierUnresolved,
    PmiDimensionKindQuantityMismatch,
    DimensionalLimitsOmitted,
    ConflictingScalarColors,
    SurfaceSideInvalid,
    SurfaceTransparencyConflict,
    SurfaceTransparencyMisplaced,
    /// A transparency is outside `0.0..=1.0`. A sole value is read as the
    /// nearer end of that range; beside a value inside it, it is not read.
    SurfaceTransparencyOutOfRange,
    DrawingFactUnstated,
    ViewAnnotationsUnnamed,
    ViewCountDiffers,
    DefaultViewUnstated,
    TessellationItemBodyUnresolved,
    TessellationItemUndeclared,
    TessellationPlacementUnresolved,
    TessellationPlacementAmbiguous,
    TessellationRowInvalid,
    ValidationItemUnsupported,
    AssemblyChildCountDiffers,
    PmiCountDiffers,
    MaterialPropertyUnread,
    NoExportableSolids,
    LayerItemWithoutCarrier,
    LayerHierarchyFlattened,
    /// A layer item of one placed instance is written for every instance.
    LayerItemInstanceWidened,
    OccurrenceUnresolvedParent,
    OccurrenceNoLocalProduct,
    OccurrencePlacementNotRigid,
    BodyNonRigidTransform,
    /// A scale or a reflection was written as a transformation operator, which
    /// some readers do not apply.
    PlacementOperator,
    HiddenBodyVisibilityUnsupported,
    HiddenAppearanceVisibilityUnsupported,
    HiddenPresentationLayerVisibilityUnsupported,
    HiddenPmiVisibilityUnsupported,
    WireShellFreeVertices,
    BodyWithoutProductRepresentation,
    SurfaceShellWireTopologyOmitted,
    /// Tessellations require an AP242 target.
    TessellationRequiresAp242,
    TessellationFeatureEdges,
    TessellationCornerNormals,
    TessellationTriangleGroups,
    TessellationTextureAssignments,
    TessellationInvalidCardinality,
    /// A tessellation body has no writable AP242 tessellation link.
    TessellationBodyLinkUnwritable,
    TessellationPmiUnwritable,
    TessellationDisplayOmitted,
    TessellationRoleUnresolved,
    TessellationMetadataReduced,
    TopologyUnreachableFromRegion,
    AnalyticSurfaceNormalized,
    EllipticalConeReduced,
    CurvelessEdgeOmitted,
    UnknownSurfaceFaceOmitted,
    GeometryCarrierNotWritten,
    GeometryConstructionCarrierNotWritten,
    PcurveCarrierUnwritable,
    PcurveOnFittedHelixSurface,
    PcurveOnEllipticalConeNet,
    PcurveOnRevolvedSphere,
    PcurveBeyondTwo,
    AssemblyOccurrenceOmittedNoParentProduct,
    RegionNoShellList,
    WireRegionNoConnectedEdgeSet,
    WireRegionMissingShell,
    HiddenBodyOmitted,
    HiddenPresentationLayerOmitted,
    AppearanceBindingMissingAsset,
    AppearanceBindingNoBaseColor,
    AppearanceBindingTargetConflict,
    AppearanceBindingInstanceOmitted,
    CoedgePcurveNoGeometry,
    CoedgePcurveNativeMetadata,
    PcurveUseNativeMetadata,
    CoedgeUseCurveNotRepresented,
    TopologyMetadataNotRepresented,
    SubdOmitted,
    ParametricDesignRecordsOmitted,
    DrawingPresentationRecordsOmitted,
    DrawingReduced,
    DrawingCameraAssumed,
    DocumentAssetOmitted,
    AssemblyJointOmitted,
    ProductNonPartKind,
    ProductBomPropertyOmitted,
    /// The summary title of a product definition was not represented.
    ProductTitleOmitted,
    /// A material or mass property has no written product definition or no
    /// STEP form.
    MaterialPropertyNotWritten,
    OccurrenceExternalProduct,
    ExternalDocumentReduced,
    OccurrenceNoWritableProduct,
    OccurrenceMetadataOmitted,
    OccurrenceSuppressedOmitted,
    OccurrenceRolledBackOmitted,
    InstanceDefinitionSplit,
    InstancePathUnresolved,
    InstancePrototypeBodiesOmitted,
    PmiAnnotationNotWritten,
    PmiAnnotationReduced,
    PmiDimensionKindAssumed,
    PmiAllAroundComponentsUnresolved,
    SourceAssociationOmitted,
    DisplayColorUnstyled,
    WireBodyTransparencyOmitted,
    AppearanceReducedToBaseColor,
    AppearanceBindingMetadataReduced,
    SourceAttributeNotWritten,
    DeclaredMeasureNotWritten,
    DeclaredMeasurePrecisionOmitted,
    ProceduralReducedToCarrier,
    HelixFittedToBspline,
    ProceduralSampledToBspline,
    HelixFitFailed,
    ProceduralDefinitionNotWritten,
    RegionNoWritableOuterShell,
    RegionOmittedVoidShell,
    RegionShellOrderAssumed,
    RegionVoidOwnerAssumed,
    RegionSolidReducedToSheet,
    RegionVerticesRecovered,
    RegionEdgesRecovered,
    NoGeometryWritten,
    EdgePcurveAgreementSampled,
    EdgePcurveSampledToBspline,
    ShellOmittedOuterFace,
    ShellOmittedUnclassifiedFace,
    FaceOmittedOuterLoop,
    FaceOmittedInnerLoop,
    FaceOmittedUnclassifiedLoop,
    FaceNoWritableBounds,
    FaceNormalNotWritten,
    RevolvedSphereUnresolved,
    FaceIncompleteBounds,
    FaceZeroAreaOmitted,
    FaceImplicitOuterBoundUnwritable,
    LoopRecordMissing,
    LoopVertexMissing,
    LoopCoedgeRecordMissing,
    LoopEdgeNotWritable,
    LoopNoWritableEdges,
    LoopDuplicateCoedge,
    LoopCoedgeMissingForOrder,
    LoopEdgeMissingForOrder,
    EdgeNo3dCurve,
    EdgeCurveNotWritable,
    EdgeCurveUnsupported,
    LoopNoContinuousOrdering,
    EdgeRecordMissing,
    EdgeStartVertexMissing,
    EdgeEndVertexMissing,
    EdgeNoVertex,
    OccurrenceExpansionOutputTruncated,
    NonManifoldEdgeSplit,
    OpenEdgeUnsplit,
    TopologyFaceBoundaryUnstated,
    /// An edge vertex lies off its own carrier by more than the document
    /// tolerance, and the edge's parameter range was derived anyway.
    ///
    /// The conic inversion takes the parameter from the IN-PLANE components of
    /// the vertex alone, so the axial and radial offsets cannot change the
    /// answer: the parameter is exact for any vertex off the axis. Refusing it
    /// on the total 3D distance rejects a correct parameter for a defect no
    /// parameter can repair, and costs the whole body downstream. The offset is
    /// reported here instead, with its measured value, because the cost is
    /// continuous and a threshold cannot express it.
    EdgeVertexOffCarrier,
    /// A plane-angle unit named degree states a radian factor other than
    /// `π/180`; the reader reads it as `π/180`.
    AngleUnitFactorCorrected,
    LengthUnitContradicted,
    OccurrencePlacementInferred,
    /// A weaker statement gives a usage another placement than the one it has.
    OccurrencePlacementContradicted,
    /// A record names a placed usage and no placement resolves for the record.
    OccurrencePlacementUnread,
    CompositeOmitted,
    CsgPlantOrientationAmbiguous,
    CsgPlantOrientationUnresolved,
    CsgSolidUnsynthesized,
    CsgBooleanUnevaluated,
    CsgProfileGapClosed,
    CsgDesignUnscoped,
    TorusSheetUnresolved,
    TorusSheetAssumed,
    /// A trim of a `TRIMMED_CURVE` is read from the selector that the source
    /// does not prefer, or without a stated preference.
    TrimSelectorAssumed,
    CalloutTextApart,
    PmiNoteUnread,
    PmiDimensionTextUnread,
    PmiNoteLineOrderAssumed,
    PmiAspectUnresolved,
    PmiAspectDirectionAssumed,
    PmiDatumFeatureItemsAssumed,
    PmiToleranceRelationshipUnmapped,
    PmiLeaderPathUnplaced,
    PmiValueFormatDisagreed,
    PmiOrientationAmbiguous,
    PmiLocationSidesUnstated,
    PmiDrawingFrameUnstated,
    PmiProductTargetUnresolved,
    PmiTypeQualifierUnread,
    PmiToleranceMagnitudeUnread,
    PmiDatumSystemUnresolved,
    PmiToleranceOnDimension,
    PmiDatumTargetParameterUnread,
    /// A modifier of a datum reference has a value that it cannot have or a name AP242 does not have.
    PmiDatumModifierUnread,
    PmiDimensionPathOmitted,
    PmiPresentationElementOmitted,
    CalloutVisibilityMixed,
    PmiAngleSelectionUnparsed,
    PmiPresentationUnchecked,
    PmiPresentationTextConflict,
    /// A locally refined spline entity or one of its bases, scales, weights, or knot refs is invalid.
    LocallyRefinedSplineInvalid,
    /// A target schema lacks `LOCAL_B_SPLINE` / `LOCALLY_REFINED_SPLINE_*` entities; editability is lost.
    LocallyRefinedSplineEditabilityLost,
    /// Shape deviation reported for a fallback curve or surface when local splines are lowered.
    LocallyRefinedSplineShapeDeviation,
    /// A locally refined volume cannot be exported to a schema lacking volume entities.
    LocallyRefinedSplineVolumeOmitted,
    /// A locally refined spline entity appears in a file whose declared schema lacks it.
    LocallyRefinedSplineSchemaMismatch,
    /// A manufacturing operation references a missing or unresolved work-instruction document.
    OperationDocumentUnresolved,
    /// A declared action precedence graph contains a cycle.
    OperationPrecedenceCycle,
    /// A target schema lacks an operation-to-document or assignment association.
    OperationAssociationUnavailable,
    /// A target schema cannot carry an AP242 Edition 4 task-method graph as a usable graph.
    TaskMethodGraphUnavailable,
    /// A task-method graph branch or concurrent structure was flattened on export.
    TaskMethodFlattened,
    /// A task-method graph element is missing a required exit or method-version link.
    TaskMethodLinkIncomplete,
    /// A task-method graph entity appears in a file whose declared schema lacks it.
    TaskMethodSchemaMismatch,
    /// A design-recipe expression graph contains a dependency cycle.
    DesignRecipeExpressionCycle,
    /// A design-recipe expression references a missing parameter or element.
    DesignRecipeMissingDependency,
    /// An unsupported design-recipe expression was kept inert without executing it.
    DesignRecipeUnsupportedExpressionInert,
    /// A paired evaluated shape does not match the current design-recipe revision.
    DesignRecipeStaleEvaluatedShape,
    /// A procedural design-recipe sequence references a missing or removed operation.
    DesignRecipeMissingOperationRef,
    /// A PMI tolerance attachment references a missing or removed recipe operation.
    DesignRecipeBrokenPmiAttachment,
    /// Retained opaque recipe data was kept distinct from editable recipe data.
    DesignRecipeOpaqueRecovery,
    /// A target schema lacks procedural/variational design-recipe entities.
    DesignRecipeSchemaUnavailable,
    /// Design-recipe entities appear in a file whose declared schema lacks them.
    DesignRecipeSchemaMismatch,
    /// Overlapping serial-number effectivity intervals make revision selection ambiguous.
    ConfigurationEffectivityAmbiguous,
    /// A configuration, effectivity, qualification, or approval references a missing target.
    ConfigurationMissingTarget,
    /// A security classification or risk record omits its responsible role or owner.
    ConfigurationMissingResponsibleRole,
    /// A security classification scope was narrowed or lost during conversion.
    ConfigurationScopeLost,
    /// A packaged delivery member or derivative signature could not be verified.
    ConfigurationDeliveryUnverified,
    /// An interface connector version link violates the same-product or endpoint constraint.
    ConfigurationInterfaceProductMismatch,
    /// Qualification links were exchanged or targeted an unpermitted entity kind.
    ConfigurationQualificationChanged,
    /// An approval assignment targeted an ACTION_METHOD instead of an EXECUTED_ACTION.
    ConfigurationApprovalWrongTargetType,
    /// A risk consequence scope violated formation applicability rules.
    ConfigurationRiskScopeViolation,
    /// A target schema cannot carry requested configuration-control or E4 governance links.
    ConfigurationSchemaUnavailable,
    /// Configuration-control or E4 governance entities appear under an earlier declared schema.
    ConfigurationSchemaMismatch,
    /// A kinematic joint is missing a required link or occurrence endpoint.
    KinematicsMissingEndpoint,
    /// A joint, limit, marker, constraint, or motion sample declares an unknown or incompatible unit.
    KinematicsUnknownUnit,
    /// A joint kind or coupling cannot be represented or evaluated by the codec.
    KinematicsUnsupportedCoupling,
    /// An XML actuation declaration violates schema-family rules (e.g. missing Name in DM 3-4 or invalid axis).
    KinematicsUnsupportedActuation,
    /// A semantic comparison detected an axis, kind (rotation vs translation), sense, or link mismatch.
    KinematicsActuationSemanticMismatch,
    /// A motion trajectory references a missing joint/link or cannot be represented.
    KinematicsMotionUnrepresentable,
    /// A kinematic loop is incomplete or references missing joints.
    KinematicsLoopUnresolved,
    /// An assembly mating constraint is missing an occurrence endpoint.
    KinematicsConstraintIncomplete,
    /// A target schema cannot carry AP242 kinematics or assembly constraints.
    KinematicsSchemaUnavailable,
    /// Kinematic or assembly constraint entities appear under a declared schema that lacks them.
    KinematicsSchemaMismatch,
    /// A wire endpoint references a missing connector occurrence or contact/pin.
    HarnessUnresolvedPin,
    /// A connector occurrence declares a duplicate contact local ID.
    HarnessDuplicatePinId,
    /// A wire's supplied cut length is invalid or shorter than its computed route length.
    HarnessRouteCutLengthDiverged,
    /// A wire or route references a missing physical route segment or node.
    HarnessSegmentMissing,
    /// A bundle, sleeve, protection, clamp, or clip grouping references missing members.
    HarnessGroupingUnrepresentable,
    /// A wire or route segment has no lossless mapping on the target schema.
    HarnessMappingUnsupported,
    /// A target schema cannot carry AP242 electrical wire harness exchange records.
    HarnessSchemaUnavailable,
    /// Electrical wire harness records or XML schema declarations mismatch the declared schema.
    HarnessSchemaMismatch,
    /// A build placement references a missing or ambiguous product definition or build platform.
    AdditiveMissingPlacementTarget,
    /// A support structure references a missing, ambiguous, or duplicate build placement or support ID.
    AdditiveAmbiguousSupportTarget,
    /// A product definition conflates exact B-rep and tessellated shape representation carriers.
    AdditiveShapeRoleConflated,
    /// An additive build setup was reduced on export or carries invalid setup parameters.
    AdditiveSetupReduced,
    /// A target schema lacks AP242 Edition 3/4 additive manufacturing build setup entities.
    AdditiveSchemaUnavailable,
    /// AP242 Edition 3/4 additive manufacturing entities appear under an earlier declared schema.
    AdditiveSchemaMismatch,
    /// A laminate ply or sequence layer is missing its material specification.
    LaminateMissingMaterial,
    /// A laminate ply or sequence layer is missing a valid local material orientation frame.
    LaminateMissingFrame,
    /// A composite instruction targets a missing ply or zone, or uses a duplicate ID.
    LaminateUnresolvedInstruction,
    /// A composite instruction references a missing or unsupported occurrence placement.
    LaminateUnsupportedPlacement,
    /// Declared composite validation properties or zone thickness disagree with the stack.
    LaminateValidationMismatch,
    /// An AP242 E4 point/line/area composite instruction cannot be carried natively by the target schema.
    LaminateInstructionReduced,
    /// Composite validation properties are reduced on export to the target schema.
    LaminatePropertyReduced,
    /// A target schema lacks AP242 composite laminate table support.
    LaminateSchemaUnavailable,
    /// AP242 E4 composite instruction entities appear under an earlier declared schema.
    LaminateSchemaMismatch,
}
}

impl StepLossCode {
    #[must_use]
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::ContainerMemberNoncanonical => "container.member-noncanonical",
            Self::ContainerDirectoryRecovered => "container.directory-recovered",
            Self::ContainerReferenceUnresolved => "container.reference-unresolved",
            Self::ContainerRootExcluded => "container.root-excluded",
            Self::ParseNoncanonicalSyntax => "parse.noncanonical-syntax",
            Self::ParseRecordOmitted => "parse.record-omitted",
            Self::ParsePreambleOmitted => "parse.preamble-omitted",
            Self::ParseDraftGrammar => "parse.draft-grammar",
            Self::ParseEnvelopeIncomplete => "parse.envelope-incomplete",
            Self::ParsePresentationLiteralUnrepresentable => {
                "parse.presentation-literal-unrepresentable"
            }
            Self::DecodeWarning => "decode.warning",
            Self::ByteAccountingUnclassified => "decode.byte-accounting-unclassified",
            Self::AnchorNameNotTransferred => "metadata.anchor-name-not-transferred",
            Self::OpaqueRecordPreserved => "decode.opaque-record-preserved",
            Self::MetadataStringInvalid => "metadata.string-invalid",
            Self::SchemaObjectIdentifierOutOfRange => {
                "metadata.schema-object-identifier-out-of-range"
            }
            Self::ImplementationLevelUnverified => "parse.implementation-level-unverified",
            Self::HeaderMetadataNoncanonical => "parse.header-metadata-noncanonical",
            Self::HeaderControlsOmitted => "metadata.header-controls-omitted",
            Self::TextCharactersOmitted => "metadata.text-characters-omitted",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::SourceSchemaEditionAssumed => "source.schema-edition-assumed",
            Self::AttributeStringInvalid => "attribute.string-invalid",
            Self::UserAttributeUnread => "user-attribute.unread",
            Self::UserAttributeCountDiffers => "user-attribute.count-differs",
            Self::UserAttributeCountUnread => "user-attribute.count-unread",
            Self::DocumentLinkNotRepresented => "document.link-not-represented",
            Self::ExternalLinkBesideComponents => "product.external-link-beside-components",
            Self::PlacementReferenceInferred => "geometry.placement-reference-inferred",
            Self::ConflictingRepresentationUnits => "geometry.conflicting-representation-units",
            Self::UncertaintyLengthAmbiguous => "geometry.uncertainty-length-ambiguous",
            Self::UncertaintyLengthUnresolved => "geometry.uncertainty-length-unresolved",
            Self::DocumentLengthUnitUnresolved => "geometry.document-length-unit-unresolved",
            Self::DocumentLengthUnitAssumed => "geometry.document-length-unit-assumed",
            Self::DocumentAngleUnitAssumed => "geometry.document-angle-unit-assumed",
            Self::DocumentAngleUnitUnresolved => "geometry.document-angle-unit-unresolved",
            Self::LineParameterScaleUnresolved => "geometry.line-parameter-scale-unresolved",
            Self::TopologyAliasRootNameDropped => "topology.alias-root-name-dropped",
            Self::OrientedShellOmitsCfsFaces => "topology.oriented-shell-omits-cfs-faces",
            Self::SeamEdgePcurveUnresolved => "topology.seam-edge-pcurve-unresolved",
            Self::EdgeNoSurfaceOrCurveForPcurve => "topology.edge-no-surface-or-curve-for-pcurve",
            Self::PcurveEndpointsDiscontinuous => "topology.pcurve-endpoints-discontinuous",
            Self::PcurveLocusDiscontinuous => "topology.pcurve-locus-discontinuous",
            Self::PcurveGlobalFidelityUnproved => "topology.pcurve-global-fidelity-unproved",
            Self::PcurveAssociationAmbiguous => "topology.pcurve-association-ambiguous",
            Self::PcurveCandidatesCarrierUnresolved => {
                "topology.pcurve-candidates-carrier-unresolved"
            }
            Self::FaceMultipleOuterBounds => "topology.face-multiple-outer-bounds",
            Self::ShellDisconnectedFaces => "topology.shell-disconnected-faces",
            Self::NauoPlacementUnresolved => "product.nauo-placement-unresolved",
            Self::BodyConflictingMappedPlacements => "product.body-conflicting-mapped-placements",
            Self::PresentationAnnotationTextUnordered => {
                "pmi.presentation-annotation-text-unordered"
            }
            Self::PresentationAnnotationPlacementAmbiguous => {
                "pmi.presentation-annotation-placement-ambiguous"
            }
            Self::DimensionalNominalAmbiguous => "pmi.dimensional-nominal-ambiguous",
            Self::DimensionalUnnamedMeasureAmbiguous => "pmi.dimensional-unnamed-measure-ambiguous",
            Self::PmiLengthUnitUnresolved => "pmi.length-unit-unresolved",
            Self::PmiAngleUnitUnresolved => "pmi.angle-unit-unresolved",
            Self::PmiZoneUnresolved => "pmi.zone-unresolved",
            Self::PmiDimensionModifierUnresolved => "pmi.dimension-modifier-unresolved",
            Self::PmiDimensionKindQuantityMismatch => "pmi.dimension-kind-quantity-mismatch",
            Self::DimensionalLimitsOmitted => "pmi.dimensional-limits-omitted",
            Self::ConflictingScalarColors => "presentation.conflicting-scalar-colors",
            Self::SurfaceSideInvalid => "presentation.surface-side-invalid",
            Self::SurfaceTransparencyConflict => "presentation.surface-transparency-conflict",
            Self::SurfaceTransparencyMisplaced => "presentation.surface-transparency-misplaced",
            Self::SurfaceTransparencyOutOfRange => "presentation.surface-transparency-out-of-range",
            Self::DrawingFactUnstated => "drawing.fact-unstated",
            Self::ViewAnnotationsUnnamed => "drawing.view-annotations-unnamed",
            Self::ViewCountDiffers => "drawing.view-count-differs",
            Self::DefaultViewUnstated => "drawing.default-view-unstated",
            Self::TessellationItemBodyUnresolved => "tessellation.item-body-unresolved",
            Self::TessellationItemUndeclared => "tessellation.item-undeclared",
            Self::TessellationPlacementUnresolved => "tessellation.placement-unresolved",
            Self::TessellationPlacementAmbiguous => "tessellation.placement-ambiguous",
            Self::TessellationRowInvalid => "tessellation.row-invalid",
            Self::ValidationItemUnsupported => "validation.item-unsupported",
            Self::AssemblyChildCountDiffers => "assembly.child-count-differs",
            Self::PmiCountDiffers => "pmi.count-differs",
            Self::MaterialPropertyUnread => "material.property-unread",
            Self::NoExportableSolids => "export.no-exportable-solids",
            Self::LayerItemWithoutCarrier => "layer.item-without-carrier",
            Self::LayerHierarchyFlattened => "layer.hierarchy-flattened",
            Self::LayerItemInstanceWidened => "layer.item-instance-widened",
            Self::OccurrenceUnresolvedParent => "occurrence.unresolved-parent",
            Self::OccurrenceNoLocalProduct => "occurrence.no-local-product",
            Self::OccurrencePlacementNotRigid => "occurrence.placement-not-rigid",
            Self::BodyNonRigidTransform => "body.non-rigid-transform",
            Self::PlacementOperator => "placement.transformation-operator",
            Self::HiddenBodyVisibilityUnsupported => "body.hidden-visibility-unsupported",
            Self::HiddenAppearanceVisibilityUnsupported => {
                "presentation.hidden-appearance-visibility-unsupported"
            }
            Self::HiddenPresentationLayerVisibilityUnsupported => {
                "presentation.hidden-layer-visibility-unsupported"
            }
            Self::HiddenPmiVisibilityUnsupported => "pmi.hidden-visibility-unsupported",
            Self::BodyWithoutProductRepresentation => "product.body-without-representation",
            Self::SurfaceShellWireTopologyOmitted => "topology.surface-shell-wire-omitted",
            Self::WireShellFreeVertices => "topology.wire-shell-free-vertices",
            Self::TessellationRequiresAp242 => "tessellation.requires-ap242",
            Self::TessellationFeatureEdges => "tessellation.feature-edges",
            Self::TessellationCornerNormals => "tessellation.corner-normals",
            Self::TessellationTriangleGroups => "tessellation.triangle-groups",
            Self::TessellationTextureAssignments => "tessellation.texture-assignments",
            Self::TessellationInvalidCardinality => "tessellation.invalid-cardinality",
            Self::TessellationBodyLinkUnwritable => "tessellation.body-link-unwritable",
            Self::TessellationPmiUnwritable => "tessellation.pmi-unwritable",
            Self::TessellationDisplayOmitted => "tessellation.display-omitted",
            Self::TessellationRoleUnresolved => "tessellation.role-unresolved",
            Self::TessellationMetadataReduced => "tessellation.metadata-reduced",
            Self::TopologyUnreachableFromRegion => "topology.unreachable-from-region",
            Self::AnalyticSurfaceNormalized => "geometry.analytic-surface-normalized",
            Self::EllipticalConeReduced => "geometry.elliptical-cone-reduced",
            Self::CurvelessEdgeOmitted => "geometry.curveless-edge-omitted",
            Self::UnknownSurfaceFaceOmitted => "geometry.unknown-surface-face-omitted",
            Self::GeometryCarrierNotWritten => "geometry.carrier-not-written",
            Self::GeometryConstructionCarrierNotWritten => {
                "geometry.construction-carrier-not-written"
            }
            Self::PcurveCarrierUnwritable => "pcurve.carrier-unwritable",
            Self::PcurveOnFittedHelixSurface => "pcurve.on-fitted-helix-surface",
            Self::PcurveOnEllipticalConeNet => "pcurve.on-elliptical-cone-net",
            Self::PcurveOnRevolvedSphere => "pcurve.on-revolved-sphere",
            Self::PcurveBeyondTwo => "pcurve.beyond-two",
            Self::AssemblyOccurrenceOmittedNoParentProduct => {
                "assembly.occurrence-omitted-no-parent-product"
            }
            Self::RegionNoShellList => "topology.region-no-shell-list",
            Self::WireRegionNoConnectedEdgeSet => "topology.wire-region-no-connected-edge-set",
            Self::WireRegionMissingShell => "topology.wire-region-missing-shell",
            Self::HiddenBodyOmitted => "body.hidden-omitted",
            Self::HiddenPresentationLayerOmitted => "presentation.hidden-layer-omitted",
            Self::AppearanceBindingMissingAsset => "appearance.binding-missing-asset",
            Self::AppearanceBindingNoBaseColor => "appearance.binding-no-base-color",
            Self::AppearanceBindingTargetConflict => "appearance.binding-target-conflict",
            Self::AppearanceBindingInstanceOmitted => "appearance.binding-instance-omitted",
            Self::CoedgePcurveNoGeometry => "pcurve.coedge-no-geometry",
            Self::CoedgePcurveNativeMetadata => "pcurve.coedge-native-metadata",
            Self::PcurveUseNativeMetadata => "pcurve.use-native-metadata",
            Self::CoedgeUseCurveNotRepresented => "topology.coedge-use-curve-not-represented",
            Self::TopologyMetadataNotRepresented => "topology.metadata-not-represented",
            Self::SubdOmitted => "geometry.subd-omitted",
            Self::ParametricDesignRecordsOmitted => "design.parametric-records-omitted",
            Self::DrawingPresentationRecordsOmitted => "presentation.drawing-records-omitted",
            Self::DrawingReduced => "presentation.drawing-reduced",
            Self::DrawingCameraAssumed => "presentation.drawing-camera-assumed",
            Self::DocumentAssetOmitted => "asset.document-omitted",
            Self::AssemblyJointOmitted => "assembly.joint-omitted",
            Self::ProductNonPartKind => "product.non-part-kind",
            Self::ProductBomPropertyOmitted => "product.bom-property-omitted",
            Self::ProductTitleOmitted => "product.title-omitted",
            Self::MaterialPropertyNotWritten => "material.property-not-written",
            Self::OccurrenceExternalProduct => "occurrence.external-product",
            Self::ExternalDocumentReduced => "product.external-document-reduced",
            Self::OccurrenceNoWritableProduct => "occurrence.no-writable-product",
            Self::OccurrenceMetadataOmitted => "occurrence.metadata-omitted",
            Self::OccurrenceSuppressedOmitted => "occurrence.suppressed-omitted",
            Self::OccurrenceRolledBackOmitted => "occurrence.rolled-back-omitted",
            Self::InstanceDefinitionSplit => "product.instance-definition-split",
            Self::InstancePathUnresolved => "product.instance-path-unresolved",
            Self::InstancePrototypeBodiesOmitted => "product.instance-prototype-bodies-omitted",
            Self::PmiAnnotationNotWritten => "pmi.annotation-not-written",
            Self::PmiAnnotationReduced => "pmi.annotation-reduced",
            Self::PmiDimensionKindAssumed => "pmi.dimension-kind-assumed",
            Self::PmiAllAroundComponentsUnresolved => "pmi.all-around-components-unresolved",
            Self::SourceAssociationOmitted => "source.association-omitted",
            Self::DisplayColorUnstyled => "appearance.display-color-unstyled",
            Self::WireBodyTransparencyOmitted => "appearance.wire-body-transparency-omitted",
            Self::AppearanceReducedToBaseColor => "appearance.reduced-to-base-color",
            Self::AppearanceBindingMetadataReduced => "appearance.binding-metadata-reduced",
            Self::SourceAttributeNotWritten => "attribute.source-record-not-written",
            Self::DeclaredMeasureNotWritten => "validation.declared-measure-not-written",
            Self::DeclaredMeasurePrecisionOmitted => {
                "validation.declared-measure-precision-omitted"
            }
            Self::ProceduralReducedToCarrier => "geometry.procedural-reduced-to-carrier",
            Self::HelixFittedToBspline => "geometry.helix-fitted-to-bspline",
            Self::ProceduralSampledToBspline => "geometry.procedural-sampled-to-bspline",
            Self::HelixFitFailed => "geometry.helix-fit-failed",
            Self::ProceduralDefinitionNotWritten => "geometry.procedural-definition-not-written",
            Self::RegionNoWritableOuterShell => "topology.region-no-writable-outer-shell",
            Self::RegionOmittedVoidShell => "topology.region-omitted-void-shell",
            Self::RegionShellOrderAssumed => "topology.region-shell-order-assumed",
            Self::RegionVoidOwnerAssumed => "topology.region-void-owner-assumed",
            Self::RegionSolidReducedToSheet => "topology.region-solid-reduced-to-sheet",
            Self::RegionVerticesRecovered => "topology.region-vertices-recovered",
            Self::RegionEdgesRecovered => "topology.region-edges-recovered",
            Self::NoGeometryWritten => "export.no-geometry-written",
            Self::EdgePcurveAgreementSampled => "geometry.edge-pcurve-agreement-sampled",
            Self::EdgePcurveSampledToBspline => "geometry.edge-pcurve-sampled-to-bspline",
            Self::ShellOmittedOuterFace => "topology.shell-omitted-outer-face",
            Self::ShellOmittedUnclassifiedFace => "topology.shell-omitted-unclassified-face",
            Self::FaceOmittedOuterLoop => "topology.face-omitted-outer-loop",
            Self::FaceOmittedInnerLoop => "topology.face-omitted-inner-loop",
            Self::FaceOmittedUnclassifiedLoop => "topology.face-omitted-unclassified-loop",
            Self::RevolvedSphereUnresolved => "geometry.revolved-sphere-unresolved",
            Self::FaceNoWritableBounds => "topology.face-no-writable-bounds",
            Self::FaceNormalNotWritten => "topology.face-normal-not-written",
            Self::FaceIncompleteBounds => "topology.face-incomplete-bounds",
            Self::FaceZeroAreaOmitted => "topology.face-zero-area-omitted",
            Self::FaceImplicitOuterBoundUnwritable => {
                "topology.face-implicit-outer-bound-unwritable"
            }
            Self::LoopRecordMissing => "topology.loop-record-missing",
            Self::LoopVertexMissing => "topology.loop-vertex-missing",
            Self::LoopCoedgeRecordMissing => "topology.loop-coedge-record-missing",
            Self::LoopEdgeNotWritable => "topology.loop-edge-not-writable",
            Self::LoopNoWritableEdges => "topology.loop-no-writable-edges",
            Self::LoopDuplicateCoedge => "topology.loop-duplicate-coedge",
            Self::LoopCoedgeMissingForOrder => "topology.loop-coedge-missing-for-order",
            Self::LoopEdgeMissingForOrder => "topology.loop-edge-missing-for-order",
            Self::EdgeNo3dCurve => "topology.edge-no-3d-curve",
            Self::EdgeCurveNotWritable => "topology.edge-curve-not-writable",
            Self::EdgeCurveUnsupported => "topology.edge-curve-unsupported",
            Self::LoopNoContinuousOrdering => "topology.loop-no-continuous-ordering",
            Self::EdgeRecordMissing => "topology.edge-record-missing",
            Self::EdgeStartVertexMissing => "topology.edge-start-vertex-missing",
            Self::EdgeEndVertexMissing => "topology.edge-end-vertex-missing",
            Self::EdgeNoVertex => "topology.edge-no-vertex",
            Self::OccurrenceExpansionOutputTruncated => "occurrence.expansion-output-truncated",
            Self::NonManifoldEdgeSplit => "topology.non-manifold-edge-split",
            Self::OpenEdgeUnsplit => "topology.open-edge-unsplit",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::EdgeVertexOffCarrier => "geometry.edge-vertex-off-carrier",
            Self::AngleUnitFactorCorrected => "geometry.angle-unit-factor-corrected",
            Self::LengthUnitContradicted => "geometry.length-unit-contradicted",
            Self::OccurrencePlacementInferred => "product.occurrence-placement-inferred",
            Self::OccurrencePlacementContradicted => "product.occurrence-placement-contradicted",
            Self::OccurrencePlacementUnread => "product.occurrence-placement-unread",
            Self::CompositeOmitted => "product.composite-omitted",
            Self::CsgPlantOrientationAmbiguous => "csg.plant-orientation-ambiguous",
            Self::CsgPlantOrientationUnresolved => "csg.plant-orientation-unresolved",
            Self::CsgSolidUnsynthesized => "csg.solid-unsynthesized",
            Self::CsgBooleanUnevaluated => "csg.boolean-unevaluated",
            Self::CsgProfileGapClosed => "csg.profile-gap-closed",
            Self::CsgDesignUnscoped => "csg.design-unscoped",
            Self::TorusSheetUnresolved => "geometry.torus-sheet-unresolved",
            Self::TorusSheetAssumed => "geometry.torus-sheet-assumed",
            Self::TrimSelectorAssumed => "geometry.trim-selector-assumed",
            Self::CalloutTextApart => "pmi.callout-text-apart",
            Self::PmiNoteUnread => "pmi.note-unread",
            Self::PmiDimensionTextUnread => "pmi.dimension-text-unread",
            Self::PmiNoteLineOrderAssumed => "pmi.note-line-order-assumed",
            Self::PmiAspectUnresolved => "pmi.aspect-unresolved",
            Self::PmiAspectDirectionAssumed => "pmi.aspect-direction-assumed",
            Self::PmiDatumFeatureItemsAssumed => "pmi.datum-feature-items-assumed",
            Self::PmiToleranceRelationshipUnmapped => "pmi.tolerance-relationship-unmapped",
            Self::PmiLeaderPathUnplaced => "pmi.leader-path-unplaced",
            Self::PmiValueFormatDisagreed => "pmi.value-format-disagreed",
            Self::PmiOrientationAmbiguous => "pmi.orientation-ambiguous",
            Self::PmiLocationSidesUnstated => "pmi.location-sides-unstated",
            Self::PmiDrawingFrameUnstated => "pmi.drawing-frame-unstated",
            Self::PmiProductTargetUnresolved => "pmi.product-target-unresolved",
            Self::PmiTypeQualifierUnread => "pmi.type-qualifier-unread",
            Self::PmiToleranceMagnitudeUnread => "pmi.tolerance-magnitude-unread",
            Self::PmiDatumSystemUnresolved => "pmi.datum-system-unresolved",
            Self::PmiToleranceOnDimension => "pmi.tolerance-on-dimension",
            Self::PmiDatumTargetParameterUnread => "pmi.datum-target-parameter-unread",
            Self::PmiDatumModifierUnread => "pmi.datum-modifier-unread",
            Self::PmiDimensionPathOmitted => "pmi.dimension-path-omitted",
            Self::PmiPresentationElementOmitted => "pmi.presentation-element-omitted",
            Self::CalloutVisibilityMixed => "pmi.callout-visibility-mixed",
            Self::PmiAngleSelectionUnparsed => "pmi.angle-selection-unparsed",
            Self::PmiPresentationUnchecked => "pmi.presentation-unchecked",
            Self::PmiPresentationTextConflict => "pmi.presentation-text-conflict",
            Self::LocallyRefinedSplineInvalid => "geometry.locally-refined-spline-invalid",
            Self::LocallyRefinedSplineEditabilityLost => {
                "geometry.locally-refined-spline-editability-lost"
            }
            Self::LocallyRefinedSplineShapeDeviation => {
                "geometry.locally-refined-spline-shape-deviation"
            }
            Self::LocallyRefinedSplineVolumeOmitted => {
                "geometry.locally-refined-spline-volume-omitted"
            }
            Self::LocallyRefinedSplineSchemaMismatch => {
                "geometry.locally-refined-spline-schema-mismatch"
            }
            Self::OperationDocumentUnresolved => "manufacturing.operation-document-unresolved",
            Self::OperationPrecedenceCycle => "manufacturing.operation-precedence-cycle",
            Self::OperationAssociationUnavailable => {
                "manufacturing.operation-association-unavailable"
            }
            Self::TaskMethodGraphUnavailable => "manufacturing.task-method-graph-unavailable",
            Self::TaskMethodFlattened => "manufacturing.task-method-flattened",
            Self::TaskMethodLinkIncomplete => "manufacturing.task-method-link-incomplete",
            Self::TaskMethodSchemaMismatch => "manufacturing.task-method-schema-mismatch",
            Self::DesignRecipeExpressionCycle => "design-recipe.expression-cycle",
            Self::DesignRecipeMissingDependency => "design-recipe.missing-dependency",
            Self::DesignRecipeUnsupportedExpressionInert => {
                "design-recipe.unsupported-expression-inert"
            }
            Self::DesignRecipeStaleEvaluatedShape => "design-recipe.stale-evaluated-shape",
            Self::DesignRecipeMissingOperationRef => "design-recipe.missing-operation-ref",
            Self::DesignRecipeBrokenPmiAttachment => "design-recipe.broken-pmi-attachment",
            Self::DesignRecipeOpaqueRecovery => "design-recipe.opaque-recovery",
            Self::DesignRecipeSchemaUnavailable => "design-recipe.schema-unavailable",
            Self::DesignRecipeSchemaMismatch => "design-recipe.schema-mismatch",
            Self::ConfigurationEffectivityAmbiguous => "configuration.effectivity-ambiguous",
            Self::ConfigurationMissingTarget => "configuration.missing-target",
            Self::ConfigurationMissingResponsibleRole => "configuration.missing-responsible-role",
            Self::ConfigurationScopeLost => "configuration.scope-lost",
            Self::ConfigurationDeliveryUnverified => "configuration.delivery-unverified",
            Self::ConfigurationInterfaceProductMismatch => {
                "configuration.interface-product-mismatch"
            }
            Self::ConfigurationQualificationChanged => "configuration.qualification-changed",
            Self::ConfigurationApprovalWrongTargetType => {
                "configuration.approval-wrong-target-type"
            }
            Self::ConfigurationRiskScopeViolation => "configuration.risk-scope-violation",
            Self::ConfigurationSchemaUnavailable => "configuration.schema-unavailable",
            Self::ConfigurationSchemaMismatch => "configuration.schema-mismatch",
            Self::KinematicsMissingEndpoint => "kinematics.missing-endpoint",
            Self::KinematicsUnknownUnit => "kinematics.unknown-unit",
            Self::KinematicsUnsupportedCoupling => "kinematics.unsupported-coupling",
            Self::KinematicsUnsupportedActuation => "kinematics.unsupported-actuation",
            Self::KinematicsActuationSemanticMismatch => "kinematics.actuation-semantic-mismatch",
            Self::KinematicsMotionUnrepresentable => "kinematics.motion-unrepresentable",
            Self::KinematicsLoopUnresolved => "kinematics.loop-unresolved",
            Self::KinematicsConstraintIncomplete => "kinematics.constraint-incomplete",
            Self::KinematicsSchemaUnavailable => "kinematics.schema-unavailable",
            Self::KinematicsSchemaMismatch => "kinematics.schema-mismatch",
            Self::HarnessUnresolvedPin => "harness.unresolved-pin",
            Self::HarnessDuplicatePinId => "harness.duplicate-pin-id",
            Self::HarnessRouteCutLengthDiverged => "harness.route-cut-length-diverged",
            Self::HarnessSegmentMissing => "harness.segment-missing",
            Self::HarnessGroupingUnrepresentable => "harness.grouping-unrepresentable",
            Self::HarnessMappingUnsupported => "harness.mapping-unsupported",
            Self::HarnessSchemaUnavailable => "harness.schema-unavailable",
            Self::HarnessSchemaMismatch => "harness.schema-mismatch",
            Self::AdditiveMissingPlacementTarget => "additive.missing-placement-target",
            Self::AdditiveAmbiguousSupportTarget => "additive.ambiguous-support-target",
            Self::AdditiveShapeRoleConflated => "additive.shape-role-conflated",
            Self::AdditiveSetupReduced => "additive.setup-reduced",
            Self::AdditiveSchemaUnavailable => "additive.schema-unavailable",
            Self::AdditiveSchemaMismatch => "additive.schema-mismatch",
            Self::LaminateMissingMaterial => "laminate.missing-material",
            Self::LaminateMissingFrame => "laminate.missing-frame",
            Self::LaminateUnresolvedInstruction => "laminate.unresolved-instruction",
            Self::LaminateUnsupportedPlacement => "laminate.unsupported-placement",
            Self::LaminateValidationMismatch => "laminate.validation-mismatch",
            Self::LaminateInstructionReduced => "laminate.instruction-reduced",
            Self::LaminatePropertyReduced => "laminate.property-reduced",
            Self::LaminateSchemaUnavailable => "laminate.schema-unavailable",
            Self::LaminateSchemaMismatch => "laminate.schema-mismatch",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::ByteAccountingUnclassified
            | Self::AssemblyChildCountDiffers
            | Self::DocumentLengthUnitUnresolved
            | Self::DocumentAngleUnitUnresolved
            | Self::LineParameterScaleUnresolved
            | Self::PcurveEndpointsDiscontinuous
            | Self::PcurveLocusDiscontinuous
            | Self::NauoPlacementUnresolved
            | Self::BodyConflictingMappedPlacements
            | Self::PmiLengthUnitUnresolved
            | Self::PmiAngleUnitUnresolved
            | Self::RegionNoShellList
            | Self::RegionNoWritableOuterShell
            | Self::RegionOmittedVoidShell
            | Self::RegionSolidReducedToSheet
            | Self::RegionVerticesRecovered
            | Self::RegionEdgesRecovered
            | Self::NoGeometryWritten
            | Self::ShellOmittedOuterFace
            | Self::ShellOmittedUnclassifiedFace
            | Self::FaceOmittedOuterLoop
            | Self::FaceOmittedUnclassifiedLoop
            | Self::FaceNoWritableBounds
            | Self::FaceIncompleteBounds
            | Self::FaceImplicitOuterBoundUnwritable
            | Self::LoopCoedgeRecordMissing
            | Self::LoopEdgeNotWritable
            | Self::LoopDuplicateCoedge
            | Self::LoopCoedgeMissingForOrder
            | Self::LoopEdgeMissingForOrder
            | Self::LoopNoContinuousOrdering => Severity::Error,
            Self::TessellationMetadataReduced
            | Self::CoedgePcurveNativeMetadata
            | Self::PcurveUseNativeMetadata
            | Self::CoedgeUseCurveNotRepresented
            | Self::TopologyMetadataNotRepresented
            | Self::ParametricDesignRecordsOmitted
            | Self::DrawingPresentationRecordsOmitted
            | Self::DocumentAssetOmitted
            | Self::AssemblyJointOmitted
            | Self::ProductNonPartKind
            | Self::ProductBomPropertyOmitted
            | Self::ProductTitleOmitted
            | Self::OccurrenceMetadataOmitted
            | Self::InstanceDefinitionSplit
            | Self::SourceAssociationOmitted
            | Self::DisplayColorUnstyled
            | Self::WireBodyTransparencyOmitted
            | Self::AppearanceReducedToBaseColor
            | Self::AppearanceBindingMetadataReduced
            | Self::SourceAttributeNotWritten
            | Self::DeclaredMeasureNotWritten
            | Self::DeclaredMeasurePrecisionOmitted
            | Self::ProceduralReducedToCarrier
            | Self::HelixFittedToBspline
            | Self::ProceduralSampledToBspline
            | Self::NonManifoldEdgeSplit
            | Self::GeometryConstructionCarrierNotWritten
            | Self::OccurrencePlacementInferred
            | Self::PlacementOperator => Severity::Info,
            _ => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::ContainerMemberNoncanonical
            | Self::ContainerDirectoryRecovered
            | Self::ParseNoncanonicalSyntax
            | Self::ParsePreambleOmitted
            | Self::ParseEnvelopeIncomplete
            | Self::ParseRecordOmitted
            | Self::OrientedShellOmitsCfsFaces
            | Self::HeaderMetadataNoncanonical => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::DecodeWarning
            | Self::AssemblyChildCountDiffers
            | Self::PmiCountDiffers
            | Self::ByteAccountingUnclassified
            | Self::PcurveGlobalFidelityUnproved
            | Self::OccurrenceExpansionOutputTruncated => LossTaxonomy::DecodeDiagnostic,
            Self::ParseDraftGrammar => LossTaxonomy::SourceDialectUnverified,
            Self::OpaqueRecordPreserved | Self::CompositeOmitted => LossTaxonomy::RecordNotTyped,
            Self::ImplementationLevelUnverified
            | Self::SourceDialectUnverified
            | Self::SourceSchemaEditionAssumed => LossTaxonomy::SourceDialectUnverified,
            Self::AnchorNameNotTransferred
            | Self::MetadataStringInvalid
            | Self::UserAttributeUnread
            | Self::UserAttributeCountDiffers
            | Self::UserAttributeCountUnread
            | Self::DocumentLinkNotRepresented
            | Self::ExternalLinkBesideComponents
            | Self::ExternalDocumentReduced
            | Self::TopologyAliasRootNameDropped
            | Self::SchemaObjectIdentifierOutOfRange
            | Self::PresentationAnnotationTextUnordered
            | Self::PresentationAnnotationPlacementAmbiguous
            | Self::DimensionalNominalAmbiguous
            | Self::DimensionalUnnamedMeasureAmbiguous
            | Self::ConflictingScalarColors
            | Self::SurfaceSideInvalid
            | Self::SurfaceTransparencyConflict
            | Self::SurfaceTransparencyMisplaced
            | Self::SurfaceTransparencyOutOfRange
            | Self::DrawingFactUnstated
            | Self::ViewAnnotationsUnnamed
            | Self::ViewCountDiffers
            | Self::DefaultViewUnstated
            | Self::ProductNonPartKind
            | Self::ProductBomPropertyOmitted
            | Self::ProductTitleOmitted
            | Self::MaterialPropertyNotWritten
            | Self::OccurrenceNoWritableProduct
            | Self::OccurrenceMetadataOmitted
            | Self::InstanceDefinitionSplit
            | Self::ValidationItemUnsupported
            | Self::MaterialPropertyUnread => LossTaxonomy::MetadataNotTransferred,
            Self::AttributeStringInvalid
            | Self::LayerItemWithoutCarrier
            | Self::LayerHierarchyFlattened
            | Self::LayerItemInstanceWidened
            | Self::HiddenBodyVisibilityUnsupported
            | Self::HiddenAppearanceVisibilityUnsupported
            | Self::HiddenPresentationLayerVisibilityUnsupported
            | Self::HiddenPmiVisibilityUnsupported
            | Self::HiddenPresentationLayerOmitted
            | Self::TessellationFeatureEdges
            | Self::TessellationCornerNormals
            | Self::TessellationTriangleGroups
            | Self::TessellationTextureAssignments
            | Self::TessellationMetadataReduced
            | Self::CoedgeUseCurveNotRepresented
            | Self::TopologyMetadataNotRepresented
            | Self::DrawingPresentationRecordsOmitted
            | Self::DrawingReduced
            | Self::DrawingCameraAssumed
            | Self::DisplayColorUnstyled
            | Self::SourceAttributeNotWritten
            | Self::DeclaredMeasureNotWritten
            | Self::DeclaredMeasurePrecisionOmitted => LossTaxonomy::AttributesNotTransferred,
            Self::PlacementReferenceInferred => LossTaxonomy::CarrierAxisInferred,
            Self::RegionShellOrderAssumed | Self::RegionVoidOwnerAssumed => {
                LossTaxonomy::TopologyGaugeSubstituted
            }
            Self::ConflictingRepresentationUnits
            | Self::UncertaintyLengthAmbiguous
            | Self::UncertaintyLengthUnresolved
            | Self::DocumentLengthUnitUnresolved
            | Self::DocumentAngleUnitUnresolved
            | Self::LineParameterScaleUnresolved
            | Self::PmiLengthUnitUnresolved
            | Self::PmiAngleUnitUnresolved
            | Self::GeometryCarrierNotWritten
            | Self::GeometryConstructionCarrierNotWritten
            | Self::HelixFitFailed
            | Self::InstancePrototypeBodiesOmitted
            | Self::ProceduralDefinitionNotWritten => LossTaxonomy::GeometryNotTransferred,
            Self::OccurrenceUnresolvedParent
            | Self::OccurrenceNoLocalProduct
            | Self::WireShellFreeVertices
            | Self::BodyWithoutProductRepresentation
            | Self::SurfaceShellWireTopologyOmitted
            | Self::TessellationBodyLinkUnwritable
            | Self::TopologyUnreachableFromRegion
            | Self::RegionNoShellList
            | Self::WireRegionNoConnectedEdgeSet
            | Self::WireRegionMissingShell
            | Self::RegionNoWritableOuterShell
            | Self::RegionOmittedVoidShell
            | Self::RegionSolidReducedToSheet
            | Self::RegionVerticesRecovered
            | Self::RegionEdgesRecovered
            | Self::ShellOmittedOuterFace
            | Self::ShellOmittedUnclassifiedFace
            | Self::FaceOmittedOuterLoop
            | Self::FaceOmittedUnclassifiedLoop
            | Self::FaceOmittedInnerLoop
            | Self::FaceNoWritableBounds
            | Self::FaceIncompleteBounds
            | Self::FaceZeroAreaOmitted
            | Self::FaceNormalNotWritten
            | Self::FaceImplicitOuterBoundUnwritable
            | Self::LoopRecordMissing
            | Self::LoopVertexMissing
            | Self::LoopCoedgeRecordMissing
            | Self::LoopEdgeNotWritable
            | Self::LoopNoWritableEdges
            | Self::LoopDuplicateCoedge
            | Self::LoopCoedgeMissingForOrder
            | Self::LoopEdgeMissingForOrder
            | Self::EdgeNo3dCurve
            | Self::EdgeCurveNotWritable
            | Self::EdgeCurveUnsupported
            | Self::LoopNoContinuousOrdering
            | Self::EdgeRecordMissing
            | Self::EdgeStartVertexMissing
            | Self::EdgeEndVertexMissing
            | Self::EdgeNoVertex
            | Self::NonManifoldEdgeSplit
            | Self::OpenEdgeUnsplit
            | Self::TopologyFaceBoundaryUnstated => LossTaxonomy::TopologyNotTransferred,
            Self::ContainerReferenceUnresolved
            | Self::SeamEdgePcurveUnresolved
            | Self::EdgeNoSurfaceOrCurveForPcurve
            | Self::PcurveAssociationAmbiguous
            | Self::PcurveCandidatesCarrierUnresolved
            | Self::TessellationItemBodyUnresolved
            | Self::TessellationItemUndeclared
            | Self::TessellationPlacementUnresolved
            | Self::TessellationPlacementAmbiguous => LossTaxonomy::ReferenceGraphNotClosed,
            Self::PcurveEndpointsDiscontinuous
            | Self::PcurveLocusDiscontinuous
            | Self::PcurveCarrierUnwritable
            | Self::PcurveOnFittedHelixSurface
            | Self::PcurveOnEllipticalConeNet
            | Self::PcurveOnRevolvedSphere
            | Self::PcurveBeyondTwo
            | Self::CoedgePcurveNoGeometry
            | Self::CoedgePcurveNativeMetadata
            | Self::PcurveUseNativeMetadata => LossTaxonomy::PcurveOmitted,
            Self::FaceMultipleOuterBounds
            | Self::ShellDisconnectedFaces
            | Self::EdgeVertexOffCarrier => LossTaxonomy::SourceTopologyInvalid,
            Self::CsgPlantOrientationAmbiguous | Self::CsgPlantOrientationUnresolved => {
                LossTaxonomy::BodyTransformNotApplied
            }
            Self::CsgSolidUnsynthesized | Self::CsgBooleanUnevaluated => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::CsgProfileGapClosed
            | Self::DocumentLengthUnitAssumed
            | Self::DocumentAngleUnitAssumed
            | Self::AngleUnitFactorCorrected
            | Self::LengthUnitContradicted
            | Self::OccurrencePlacementInferred
            | Self::OccurrencePlacementContradicted
            | Self::OccurrencePlacementUnread
            | Self::TorusSheetUnresolved
            | Self::RevolvedSphereUnresolved
            | Self::TorusSheetAssumed
            | Self::TrimSelectorAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::CsgDesignUnscoped
            | Self::ParsePresentationLiteralUnrepresentable
            | Self::HeaderControlsOmitted
            | Self::TextCharactersOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::NauoPlacementUnresolved
            | Self::BodyConflictingMappedPlacements
            | Self::AssemblyOccurrenceOmittedNoParentProduct
            | Self::OccurrenceSuppressedOmitted
            | Self::OccurrenceRolledBackOmitted
            | Self::InstancePathUnresolved
            | Self::AssemblyJointOmitted => LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::NoExportableSolids => LossTaxonomy::NoExportableSolids,
            Self::NoGeometryWritten => LossTaxonomy::GeometryNotTransferred,
            Self::EdgePcurveAgreementSampled | Self::EdgePcurveSampledToBspline => {
                LossTaxonomy::GeometryAgreementSampled
            }
            Self::OccurrencePlacementNotRigid
            | Self::BodyNonRigidTransform
            | Self::PlacementOperator => LossTaxonomy::BodyTransformNotApplied,
            Self::TessellationRequiresAp242
            | Self::TessellationInvalidCardinality
            | Self::TessellationRowInvalid
            | Self::TessellationPmiUnwritable
            | Self::TessellationDisplayOmitted => LossTaxonomy::TessellationOmitted,
            Self::TessellationRoleUnresolved => LossTaxonomy::ReferenceGraphNotClosed,
            Self::AnalyticSurfaceNormalized => LossTaxonomy::AnalyticSurfaceNormalized,
            Self::EllipticalConeReduced => LossTaxonomy::EllipticalConeReduced,
            Self::CurvelessEdgeOmitted => LossTaxonomy::CurvelessEdgeOmitted,
            Self::UnknownSurfaceFaceOmitted => LossTaxonomy::UnknownSurfaceFaceOmitted,
            Self::HiddenBodyOmitted => LossTaxonomy::HiddenBodyOmitted,
            Self::AppearanceBindingMissingAsset
            | Self::AppearanceBindingNoBaseColor
            | Self::AppearanceBindingTargetConflict
            | Self::AppearanceBindingInstanceOmitted
            | Self::WireBodyTransparencyOmitted => LossTaxonomy::MaterialNotTransferred,
            Self::SubdOmitted => LossTaxonomy::SubdOmitted,
            Self::ParametricDesignRecordsOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::PmiAnnotationNotWritten
            | Self::PmiAnnotationReduced
            | Self::PmiDimensionKindAssumed
            | Self::PmiAllAroundComponentsUnresolved
            | Self::PmiZoneUnresolved
            | Self::PmiDimensionModifierUnresolved
            | Self::PmiDimensionKindQuantityMismatch
            | Self::DimensionalLimitsOmitted
            | Self::CalloutTextApart
            | Self::PmiNoteUnread
            | Self::PmiDimensionTextUnread
            | Self::PmiNoteLineOrderAssumed
            | Self::PmiAspectUnresolved
            | Self::PmiAspectDirectionAssumed
            | Self::PmiDatumFeatureItemsAssumed
            | Self::PmiToleranceRelationshipUnmapped
            | Self::PmiLeaderPathUnplaced
            | Self::PmiValueFormatDisagreed
            | Self::PmiOrientationAmbiguous
            | Self::PmiLocationSidesUnstated
            | Self::PmiDrawingFrameUnstated
            | Self::PmiProductTargetUnresolved
            | Self::PmiTypeQualifierUnread
            | Self::PmiToleranceMagnitudeUnread
            | Self::PmiDatumSystemUnresolved
            | Self::PmiToleranceOnDimension
            | Self::PmiDatumTargetParameterUnread
            | Self::PmiDatumModifierUnread
            | Self::PmiDimensionPathOmitted
            | Self::PmiPresentationElementOmitted
            | Self::CalloutVisibilityMixed
            | Self::PmiAngleSelectionUnparsed
            | Self::PmiPresentationUnchecked
            | Self::PmiPresentationTextConflict => LossTaxonomy::PmiOmitted,
            Self::DocumentAssetOmitted => LossTaxonomy::AssetNotTransferred,
            Self::OccurrenceExternalProduct | Self::ContainerRootExcluded => {
                LossTaxonomy::AssemblyComponentsExternal
            }
            Self::SourceAssociationOmitted => LossTaxonomy::SourceAssociationOmitted,
            Self::AppearanceReducedToBaseColor | Self::AppearanceBindingMetadataReduced => {
                LossTaxonomy::AppearanceReduced
            }
            Self::ProceduralReducedToCarrier
            | Self::HelixFittedToBspline
            | Self::ProceduralSampledToBspline
            | Self::LocallyRefinedSplineEditabilityLost
            | Self::LocallyRefinedSplineShapeDeviation
            | Self::LocallyRefinedSplineVolumeOmitted => LossTaxonomy::ProceduralReduced,
            Self::LocallyRefinedSplineInvalid | Self::LocallyRefinedSplineSchemaMismatch => {
                LossTaxonomy::DecodeDiagnostic
            }
            Self::OperationDocumentUnresolved
            | Self::OperationPrecedenceCycle
            | Self::TaskMethodLinkIncomplete
            | Self::TaskMethodSchemaMismatch => LossTaxonomy::DecodeDiagnostic,
            Self::OperationAssociationUnavailable
            | Self::TaskMethodGraphUnavailable
            | Self::TaskMethodFlattened => LossTaxonomy::SourceAssociationOmitted,
            Self::DesignRecipeExpressionCycle
            | Self::DesignRecipeMissingDependency
            | Self::DesignRecipeUnsupportedExpressionInert
            | Self::DesignRecipeStaleEvaluatedShape
            | Self::DesignRecipeMissingOperationRef
            | Self::DesignRecipeBrokenPmiAttachment
            | Self::DesignRecipeSchemaMismatch => LossTaxonomy::DecodeDiagnostic,
            Self::DesignRecipeOpaqueRecovery => LossTaxonomy::RecordNotTyped,
            Self::DesignRecipeSchemaUnavailable => LossTaxonomy::ParametricRecordOmitted,
            Self::ConfigurationEffectivityAmbiguous
            | Self::ConfigurationMissingTarget
            | Self::ConfigurationMissingResponsibleRole
            | Self::ConfigurationDeliveryUnverified
            | Self::ConfigurationInterfaceProductMismatch
            | Self::ConfigurationQualificationChanged
            | Self::ConfigurationApprovalWrongTargetType
            | Self::ConfigurationRiskScopeViolation
            | Self::ConfigurationSchemaMismatch => LossTaxonomy::DecodeDiagnostic,
            Self::ConfigurationScopeLost | Self::ConfigurationSchemaUnavailable => {
                LossTaxonomy::SourceAssociationOmitted
            }
            Self::KinematicsMissingEndpoint
            | Self::KinematicsUnknownUnit
            | Self::KinematicsUnsupportedCoupling
            | Self::KinematicsUnsupportedActuation
            | Self::KinematicsActuationSemanticMismatch
            | Self::KinematicsMotionUnrepresentable
            | Self::KinematicsLoopUnresolved
            | Self::KinematicsConstraintIncomplete
            | Self::KinematicsSchemaMismatch => LossTaxonomy::DecodeDiagnostic,
            Self::KinematicsSchemaUnavailable => LossTaxonomy::SourceAssociationOmitted,
            Self::HarnessUnresolvedPin
            | Self::HarnessDuplicatePinId
            | Self::HarnessRouteCutLengthDiverged
            | Self::HarnessSegmentMissing
            | Self::HarnessGroupingUnrepresentable
            | Self::HarnessSchemaMismatch => LossTaxonomy::DecodeDiagnostic,
            Self::HarnessMappingUnsupported | Self::HarnessSchemaUnavailable => {
                LossTaxonomy::SourceAssociationOmitted
            }
            Self::AdditiveMissingPlacementTarget
            | Self::AdditiveAmbiguousSupportTarget
            | Self::AdditiveShapeRoleConflated
            | Self::AdditiveSchemaMismatch => LossTaxonomy::DecodeDiagnostic,
            Self::AdditiveSetupReduced | Self::AdditiveSchemaUnavailable => {
                LossTaxonomy::SourceAssociationOmitted
            }
            Self::LaminateMissingMaterial
            | Self::LaminateMissingFrame
            | Self::LaminateUnresolvedInstruction
            | Self::LaminateUnsupportedPlacement
            | Self::LaminateValidationMismatch
            | Self::LaminateSchemaMismatch => LossTaxonomy::DecodeDiagnostic,
            Self::LaminateInstructionReduced
            | Self::LaminatePropertyReduced
            | Self::LaminateSchemaUnavailable => LossTaxonomy::SourceAssociationOmitted,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        cadmpeg_ir::report::loss::NamespacedLossKind::new(
            NAMESPACE,
            self.code(),
            self.shared_taxonomy(),
        )
        .with_strict_floor(self.strict_floor())
        .into()
    }

    /// The strict floor `step.md` states for a recovery from input that
    /// breaks the format, where the decoder keeps output.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ParseNoncanonicalSyntax
            | Self::ParseRecordOmitted
            | Self::ParseEnvelopeIncomplete
            | Self::ContainerMemberNoncanonical
            | Self::ContainerDirectoryRecovered
            | Self::HeaderMetadataNoncanonical
            | Self::OrientedShellOmitsCfsFaces
            | Self::FaceMultipleOuterBounds
            | Self::PlacementReferenceInferred => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

/// What befell the records `ids`, each of which is a `noun`. `None` where there
/// are none.
pub(crate) fn told<I: Display>(
    code: StepLossCode,
    noun: &str,
    what: &str,
    ids: impl IntoIterator<Item = I>,
) -> Option<LossNote> {
    let mut count = 0_usize;
    let ids = listed(ids.into_iter().inspect(|_| count += 1));
    (count > 0).then(|| code.note(format!("{count} {noun} {what}: {ids}")))
}

pub(crate) fn listed<I: Display>(ids: impl IntoIterator<Item = I>) -> String {
    let ids = ids.into_iter().map(|id| id.to_string());
    ids.collect::<Vec<_>>().join(", ")
}

/// A record and the one that it names.
pub(crate) fn pair<A: Display, B: Display>((from, to): &(A, B)) -> String {
    format!("{from} -> {to}")
}

/// The loss of a declared measure that no geometric validation property states.
pub(crate) fn measure_not_written(measure: &DeclaredMeasure, reason: &str) -> LossNote {
    StepLossCode::DeclaredMeasureNotWritten.note(format!(
        "declared measure '{}' is not written as a geometric validation property: {reason}",
        measure.id
    ))
}

#[cfg(test)]
mod tests {
    use super::StepLossCode;
    use cadmpeg_ir::report::{strictness::Strictness, Severity};

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = StepLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "parse.noncanonical-syntax",
                "parse.record-omitted",
                "parse.preamble-omitted",
                "parse.draft-grammar",
                "parse.envelope-incomplete",
                "parse.presentation-literal-unrepresentable",
                "container.member-noncanonical",
                "container.directory-recovered",
                "container.reference-unresolved",
                "container.root-excluded",
                "decode.warning",
                "decode.byte-accounting-unclassified",
                "decode.opaque-record-preserved",
                "metadata.anchor-name-not-transferred",
                "metadata.string-invalid",
                "metadata.schema-object-identifier-out-of-range",
                "parse.implementation-level-unverified",
                "parse.header-metadata-noncanonical",
                "metadata.header-controls-omitted",
                "metadata.text-characters-omitted",
                "source.dialect-unverified",
                "source.schema-edition-assumed",
                "attribute.string-invalid",
                "user-attribute.unread",
                "user-attribute.count-differs",
                "user-attribute.count-unread",
                "document.link-not-represented",
                "product.external-link-beside-components",
                "geometry.placement-reference-inferred",
                "geometry.conflicting-representation-units",
                "geometry.uncertainty-length-ambiguous",
                "geometry.uncertainty-length-unresolved",
                "geometry.document-length-unit-unresolved",
                "geometry.document-length-unit-assumed",
                "geometry.document-angle-unit-assumed",
                "geometry.document-angle-unit-unresolved",
                "geometry.line-parameter-scale-unresolved",
                "topology.alias-root-name-dropped",
                "topology.oriented-shell-omits-cfs-faces",
                "topology.seam-edge-pcurve-unresolved",
                "topology.edge-no-surface-or-curve-for-pcurve",
                "topology.pcurve-endpoints-discontinuous",
                "topology.pcurve-locus-discontinuous",
                "topology.pcurve-global-fidelity-unproved",
                "topology.pcurve-association-ambiguous",
                "topology.pcurve-candidates-carrier-unresolved",
                "topology.face-multiple-outer-bounds",
                "topology.shell-disconnected-faces",
                "product.nauo-placement-unresolved",
                "product.body-conflicting-mapped-placements",
                "pmi.presentation-annotation-text-unordered",
                "pmi.presentation-annotation-placement-ambiguous",
                "pmi.dimensional-nominal-ambiguous",
                "pmi.dimensional-unnamed-measure-ambiguous",
                "pmi.length-unit-unresolved",
                "pmi.angle-unit-unresolved",
                "pmi.zone-unresolved",
                "pmi.dimension-modifier-unresolved",
                "pmi.dimension-kind-quantity-mismatch",
                "pmi.dimensional-limits-omitted",
                "presentation.conflicting-scalar-colors",
                "presentation.surface-side-invalid",
                "presentation.surface-transparency-conflict",
                "presentation.surface-transparency-misplaced",
                "presentation.surface-transparency-out-of-range",
                "drawing.fact-unstated",
                "drawing.view-annotations-unnamed",
                "drawing.view-count-differs",
                "drawing.default-view-unstated",
                "tessellation.item-body-unresolved",
                "tessellation.item-undeclared",
                "tessellation.placement-unresolved",
                "tessellation.placement-ambiguous",
                "tessellation.row-invalid",
                "validation.item-unsupported",
                "assembly.child-count-differs",
                "pmi.count-differs",
                "material.property-unread",
                "export.no-exportable-solids",
                "layer.item-without-carrier",
                "layer.hierarchy-flattened",
                "layer.item-instance-widened",
                "occurrence.unresolved-parent",
                "occurrence.no-local-product",
                "occurrence.placement-not-rigid",
                "body.non-rigid-transform",
                "placement.transformation-operator",
                "body.hidden-visibility-unsupported",
                "presentation.hidden-appearance-visibility-unsupported",
                "presentation.hidden-layer-visibility-unsupported",
                "pmi.hidden-visibility-unsupported",
                "topology.wire-shell-free-vertices",
                "product.body-without-representation",
                "topology.surface-shell-wire-omitted",
                "tessellation.requires-ap242",
                "tessellation.feature-edges",
                "tessellation.corner-normals",
                "tessellation.triangle-groups",
                "tessellation.texture-assignments",
                "tessellation.invalid-cardinality",
                "tessellation.body-link-unwritable",
                "tessellation.pmi-unwritable",
                "tessellation.display-omitted",
                "tessellation.role-unresolved",
                "tessellation.metadata-reduced",
                "topology.unreachable-from-region",
                "geometry.analytic-surface-normalized",
                "geometry.elliptical-cone-reduced",
                "geometry.curveless-edge-omitted",
                "geometry.unknown-surface-face-omitted",
                "geometry.carrier-not-written",
                "geometry.construction-carrier-not-written",
                "pcurve.carrier-unwritable",
                "pcurve.on-fitted-helix-surface",
                "pcurve.on-elliptical-cone-net",
                "pcurve.on-revolved-sphere",
                "pcurve.beyond-two",
                "assembly.occurrence-omitted-no-parent-product",
                "topology.region-no-shell-list",
                "topology.wire-region-no-connected-edge-set",
                "topology.wire-region-missing-shell",
                "body.hidden-omitted",
                "presentation.hidden-layer-omitted",
                "appearance.binding-missing-asset",
                "appearance.binding-no-base-color",
                "appearance.binding-target-conflict",
                "appearance.binding-instance-omitted",
                "pcurve.coedge-no-geometry",
                "pcurve.coedge-native-metadata",
                "pcurve.use-native-metadata",
                "topology.coedge-use-curve-not-represented",
                "topology.metadata-not-represented",
                "geometry.subd-omitted",
                "design.parametric-records-omitted",
                "presentation.drawing-records-omitted",
                "presentation.drawing-reduced",
                "presentation.drawing-camera-assumed",
                "asset.document-omitted",
                "assembly.joint-omitted",
                "product.non-part-kind",
                "product.bom-property-omitted",
                "product.title-omitted",
                "material.property-not-written",
                "occurrence.external-product",
                "product.external-document-reduced",
                "occurrence.no-writable-product",
                "occurrence.metadata-omitted",
                "occurrence.suppressed-omitted",
                "occurrence.rolled-back-omitted",
                "product.instance-definition-split",
                "product.instance-path-unresolved",
                "product.instance-prototype-bodies-omitted",
                "pmi.annotation-not-written",
                "pmi.annotation-reduced",
                "pmi.dimension-kind-assumed",
                "pmi.all-around-components-unresolved",
                "source.association-omitted",
                "appearance.display-color-unstyled",
                "appearance.wire-body-transparency-omitted",
                "appearance.reduced-to-base-color",
                "appearance.binding-metadata-reduced",
                "attribute.source-record-not-written",
                "validation.declared-measure-not-written",
                "validation.declared-measure-precision-omitted",
                "geometry.procedural-reduced-to-carrier",
                "geometry.helix-fitted-to-bspline",
                "geometry.procedural-sampled-to-bspline",
                "geometry.helix-fit-failed",
                "geometry.procedural-definition-not-written",
                "topology.region-no-writable-outer-shell",
                "topology.region-omitted-void-shell",
                "topology.region-shell-order-assumed",
                "topology.region-void-owner-assumed",
                "topology.region-solid-reduced-to-sheet",
                "topology.region-vertices-recovered",
                "topology.region-edges-recovered",
                "export.no-geometry-written",
                "geometry.edge-pcurve-agreement-sampled",
                "geometry.edge-pcurve-sampled-to-bspline",
                "topology.shell-omitted-outer-face",
                "topology.shell-omitted-unclassified-face",
                "topology.face-omitted-outer-loop",
                "topology.face-omitted-inner-loop",
                "topology.face-omitted-unclassified-loop",
                "topology.face-no-writable-bounds",
                "topology.face-normal-not-written",
                "geometry.revolved-sphere-unresolved",
                "topology.face-incomplete-bounds",
                "topology.face-zero-area-omitted",
                "topology.face-implicit-outer-bound-unwritable",
                "topology.loop-record-missing",
                "topology.loop-vertex-missing",
                "topology.loop-coedge-record-missing",
                "topology.loop-edge-not-writable",
                "topology.loop-no-writable-edges",
                "topology.loop-duplicate-coedge",
                "topology.loop-coedge-missing-for-order",
                "topology.loop-edge-missing-for-order",
                "topology.edge-no-3d-curve",
                "topology.edge-curve-not-writable",
                "topology.edge-curve-unsupported",
                "topology.loop-no-continuous-ordering",
                "topology.edge-record-missing",
                "topology.edge-start-vertex-missing",
                "topology.edge-end-vertex-missing",
                "topology.edge-no-vertex",
                "occurrence.expansion-output-truncated",
                "topology.non-manifold-edge-split",
                "topology.open-edge-unsplit",
                "topology.face-boundary-unstated",
                "geometry.edge-vertex-off-carrier",
                "geometry.angle-unit-factor-corrected",
                "geometry.length-unit-contradicted",
                "product.occurrence-placement-inferred",
                "product.occurrence-placement-contradicted",
                "product.occurrence-placement-unread",
                "product.composite-omitted",
                "csg.plant-orientation-ambiguous",
                "csg.plant-orientation-unresolved",
                "csg.solid-unsynthesized",
                "csg.boolean-unevaluated",
                "csg.profile-gap-closed",
                "csg.design-unscoped",
                "geometry.torus-sheet-unresolved",
                "geometry.torus-sheet-assumed",
                "geometry.trim-selector-assumed",
                "pmi.callout-text-apart",
                "pmi.note-unread",
                "pmi.dimension-text-unread",
                "pmi.note-line-order-assumed",
                "pmi.aspect-unresolved",
                "pmi.aspect-direction-assumed",
                "pmi.datum-feature-items-assumed",
                "pmi.tolerance-relationship-unmapped",
                "pmi.leader-path-unplaced",
                "pmi.value-format-disagreed",
                "pmi.orientation-ambiguous",
                "pmi.location-sides-unstated",
                "pmi.drawing-frame-unstated",
                "pmi.product-target-unresolved",
                "pmi.type-qualifier-unread",
                "pmi.tolerance-magnitude-unread",
                "pmi.datum-system-unresolved",
                "pmi.tolerance-on-dimension",
                "pmi.datum-target-parameter-unread",
                "pmi.datum-modifier-unread",
                "pmi.dimension-path-omitted",
                "pmi.presentation-element-omitted",
                "pmi.callout-visibility-mixed",
                "pmi.angle-selection-unparsed",
                "pmi.presentation-unchecked",
                "pmi.presentation-text-conflict",
                "geometry.locally-refined-spline-invalid",
                "geometry.locally-refined-spline-editability-lost",
                "geometry.locally-refined-spline-shape-deviation",
                "geometry.locally-refined-spline-volume-omitted",
                "geometry.locally-refined-spline-schema-mismatch",
                "manufacturing.operation-document-unresolved",
                "manufacturing.operation-precedence-cycle",
                "manufacturing.operation-association-unavailable",
                "manufacturing.task-method-graph-unavailable",
                "manufacturing.task-method-flattened",
                "manufacturing.task-method-link-incomplete",
                "manufacturing.task-method-schema-mismatch",
                "design-recipe.expression-cycle",
                "design-recipe.missing-dependency",
                "design-recipe.unsupported-expression-inert",
                "design-recipe.stale-evaluated-shape",
                "design-recipe.missing-operation-ref",
                "design-recipe.broken-pmi-attachment",
                "design-recipe.opaque-recovery",
                "design-recipe.schema-unavailable",
                "design-recipe.schema-mismatch",
                "configuration.effectivity-ambiguous",
                "configuration.missing-target",
                "configuration.missing-responsible-role",
                "configuration.scope-lost",
                "configuration.delivery-unverified",
                "configuration.interface-product-mismatch",
                "configuration.qualification-changed",
                "configuration.approval-wrong-target-type",
                "configuration.risk-scope-violation",
                "configuration.schema-unavailable",
                "configuration.schema-mismatch",
                "kinematics.missing-endpoint",
                "kinematics.unknown-unit",
                "kinematics.unsupported-coupling",
                "kinematics.unsupported-actuation",
                "kinematics.actuation-semantic-mismatch",
                "kinematics.motion-unrepresentable",
                "kinematics.loop-unresolved",
                "kinematics.constraint-incomplete",
                "kinematics.schema-unavailable",
                "kinematics.schema-mismatch",
                "harness.unresolved-pin",
                "harness.duplicate-pin-id",
                "harness.route-cut-length-diverged",
                "harness.segment-missing",
                "harness.grouping-unrepresentable",
                "harness.mapping-unsupported",
                "harness.schema-unavailable",
                "harness.schema-mismatch",
                "additive.missing-placement-target",
                "additive.ambiguous-support-target",
                "additive.shape-role-conflated",
                "additive.setup-reduced",
                "additive.schema-unavailable",
                "additive.schema-mismatch",
                "laminate.missing-material",
                "laminate.missing-frame",
                "laminate.unresolved-instruction",
                "laminate.unsupported-placement",
                "laminate.validation-mismatch",
                "laminate.instruction-reduced",
                "laminate.property-reduced",
                "laminate.schema-unavailable",
                "laminate.schema-mismatch",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            StepLossCode::ALL.iter().map(|code| code.code()),
            |byte| byte.is_ascii_lowercase() || byte.is_ascii_digit(),
        );
    }

    /// `step.md` states a strict floor Warning for each recovery from input
    /// that breaks the format, and for no other code.
    #[test]
    fn only_recoveries_from_format_breaks_pin_a_strict_floor() {
        let pinned = Strictness {
            pinned: true,
            ..Strictness::default()
        };
        let floored = [
            StepLossCode::ParseNoncanonicalSyntax,
            StepLossCode::ParseRecordOmitted,
            StepLossCode::ParseEnvelopeIncomplete,
            StepLossCode::ContainerMemberNoncanonical,
            StepLossCode::ContainerDirectoryRecovered,
            StepLossCode::HeaderMetadataNoncanonical,
            StepLossCode::OrientedShellOmitsCfsFaces,
            StepLossCode::FaceMultipleOuterBounds,
            StepLossCode::PlacementReferenceInferred,
        ];
        for code in StepLossCode::ALL {
            let expected = floored.contains(code).then_some(Severity::Warning);
            assert_eq!(code.kind().strict_floor(), expected, "{}", code.code());
        }
        for code in floored {
            assert!(pinned.refuses(&code.note("x"), false), "{}", code.code());
        }
        let substituted = StepLossCode::UncertaintyLengthAmbiguous.note("x");
        assert_eq!(substituted.severity, Severity::Warning);
        assert!(!pinned.refuses(&substituted, false));
    }
}
