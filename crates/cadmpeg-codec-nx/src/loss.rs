// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for NX `.prt` decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`NxLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`NxLossCode::note`] is the single practical construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller. Local codes appear on
//! [`LossNote::code`] under the `nx` namespace.
//!
//! [`NxLossCode::shared_taxonomy`] is an exhaustive match with no fall-through
//! arm. A default arm would silently assign a category to a code added later,
//! and the categories this codec spans (carrier, topology, history, container)
//! have no honest common default.

use cadmpeg_ir::report::{
    loss::{LossKind, LossNote},
    Severity,
};

cadmpeg_ir::loss_codes! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub(crate) enum NxLossCode {
    DisplayJtGraphRejected => ("container.display-jt-graph-rejected", Blocking, DecodeDiagnostic),
    RollForwardTableRejected => ("history.roll-forward-table-rejected", Blocking, DecodeDiagnostic),
    KernelDialectUnverified => ("source.kernel-dialect-unverified", Warning, SourceDialectUnverified),
    KernelSchemaBaseUnestablished => ("source.kernel-schema-base-unestablished", Warning, SourceDialectUnverified),
    KernelSchemaFieldsAssumed => ("source.kernel-schema-fields-assumed", Warning, SourceDialectUnverified),
    DialectLayerCollision => ("source.dialect-layer-collision", Warning, DecodeDiagnostic),
    CarrierAnalyticCensus => ("carrier.analytic-census", Info, CarrierSummary),
    CarrierTessellationCensus => ("carrier.tessellation-census", Info, CarrierSummary),
    TopologyGraphNotReconstructed => ("topology.graph-not-reconstructed", Blocking, TopologyNotTransferred),
    PrimaryEdgeUnresolved => ("topology.primary-edge-unresolved", Warning, TopologyNotTransferred),
    PrimaryNodeUnresolved => ("topology.primary-node-unresolved", Warning, TopologyNotTransferred),
    PrimaryFamilyUnread => ("topology.primary-family-unread", Warning, TopologyNotTransferred),
    PrimaryUserFieldsUnread => ("topology.primary-user-fields-unread", Warning, GeometryNotTransferred),
    FinPcurveIncidenceAssumed => ("topology.fin-pcurve-incidence-assumed", Warning, TopologyNotTransferred),
    FinPcurveRejected => ("topology.fin-pcurve-rejected", Warning, PcurveOmitted),
    EdgeIntervalReanchored => ("topology.edge-interval-reanchored", Warning, TopologyNotTransferred),
    EdgeIntervalOffChart => ("topology.edge-interval-off-chart", Warning, TopologyNotTransferred),
    EdgeIntervalDropped => ("topology.edge-interval-dropped", Warning, TopologyNotTransferred),
    EdgeIntervalCurveAbsent => ("topology.edge-interval-curve-absent", Warning, TopologyNotTransferred),
    EdgeIntervalUnresolved => ("topology.edge-interval-unresolved", Warning, TopologyNotTransferred),
    RingEdgeStartConflict => ("topology.ring-edge-start-conflict", Warning, TopologyNotTransferred),
    PcurveIntervalDropped => ("topology.pcurve-interval-dropped", Warning, TopologyNotTransferred),
    CarrierBlendSubtypeAssumed => ("carrier.blend-subtype-assumed", Warning, ObjectRecordsUntransferred),
    CarrierBlendSectionOrderAssumed => ("carrier.blend-section-order-assumed", Warning, ObjectRecordsUntransferred),
    CarrierLinearPcurveExtensionAssumed => ("carrier.linear-pcurve-extension-assumed", Warning, ObjectRecordsUntransferred),
    /// A swept surface with a stated scale transferred as the sweep at unit
    /// parameter speed.
    CarrierSweptScaleAssumed => ("carrier.swept-scale-assumed", Warning, ObjectRecordsUntransferred),
    CarrierSurfaceProfileUnresolved => ("carrier.surface-profile-unresolved", Warning, ObjectRecordsUntransferred),
    CarrierReferenceNull => ("carrier.reference-null", Warning, ObjectRecordsUntransferred),
    CarrierSpunFrameAssumed => ("carrier.spun-frame-assumed", Warning, ObjectRecordsUntransferred),
    CarrierMeshReceiveAssumed => ("carrier.mesh-receive-assumed", Warning, ObjectRecordsUntransferred),
    CarrierPolylineParameterAssumed => ("carrier.polyline-parameter-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionTerminatorChordAssumed => ("intersection.terminator-chord-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionChartCountAssumed => ("intersection.chart-count-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionLimitAbsentAssumed => ("intersection.limit-absent-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionSeamArcAssumed => ("intersection.seam-arc-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionChartParametersAssumed => ("intersection.chart-parameters-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionChartTrimBoundAssumed => ("intersection.chart-trim-bound-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionOffEdgeBoundaryAssumed => ("intersection.off-edge-boundary-assumed", Warning, ObjectRecordsUntransferred),
    IntersectionCacheToleranceRaised => ("intersection.cache-tolerance-raised", Warning, ObjectRecordsUntransferred),
    IntersectionCacheToleranceUnverified => ("intersection.cache-tolerance-unverified", Warning, ObjectRecordsUntransferred),
    IntersectionRecordsOpaque => ("intersection.records-opaque", Warning, ObjectRecordsUntransferred),
    IntersectionIdentityDuplicated => ("intersection.identity-duplicated", Warning, ObjectRecordsUntransferred),
    IntersectionRecordUnresolved => ("intersection.record-unresolved", Warning, ObjectRecordsUntransferred),
    IntersectionPcurveCompletionBounded => ("intersection.pcurve-completion-bounded", Warning, ObjectRecordsUntransferred),
    IntersectionPcurveCompletionUnresolved => ("intersection.pcurve-completion-unresolved", Warning, ObjectRecordsUntransferred),
    GeometryAdaptiveWorkBounded => ("geometry.adaptive-work-bounded", Warning, ObjectRecordsUntransferred),
    DeltasSelectionUnresolved => ("deltas.selection-unresolved", Warning, DecodeDiagnostic),
    SubBodyCompositionUnresolved => ("history.sub-body-composition-unresolved", Warning, FeatureHistoryRetained),
    /// The body records select the current bodies, and the reading of a record
    /// value or of an image without a record is an assumption.
    BodyRecordStateAssumed => ("history.body-record-state-assumed", Warning, FeatureHistoryRetained),
    PlainHistoryImagesWithheld => ("history.plain-images-withheld", Warning, FeatureHistoryRetained),
    AttributeValueUnresolved => ("attribute.value-unresolved", Warning, AttributesNotTransferred),
    /// The color of a body or face record is not decoded, or its face is not in the stream.
    DisplayColorUnresolved => ("attribute.display-color-unresolved", Warning, AttributesNotTransferred),
    AttributeListUnresolved => ("attribute.list-unresolved", Warning, AttributesNotTransferred),
    AttributeRecordUnresolved => ("attribute.record-unresolved", Warning, AttributesNotTransferred),
    PartAttributesSchemaAssumed => ("attribute.part-schema-assumed", Warning, NoncanonicalSourceSyntax),
    FeatureSuppressionUnresolved => ("feature.suppression-unresolved", Warning, FeatureHistoryRetained),
    FeatureStateOmitted => ("feature.state-omitted", Warning, FeatureHistoryRetained),
    ConfigurationStateUnresolved => ("configuration.state-unresolved", Warning, FeatureHistoryRetained),
    ExpressionParameterIncomplete => ("expression.parameter-incomplete", Warning, FeatureHistoryRetained),
    FeatureNativeKindRetained => ("feature.native-kind-retained", Warning, FeatureHistoryRetained),
    FeatureNativeValueOmitted => ("feature.native-value-omitted", Warning, FeatureHistoryRetained),
    FeatureFamilyConstructionUnresolved => ("feature.family-construction-unresolved", Warning, FeatureHistoryRetained),
    FeatureOutputLineageIncomplete => ("feature.output-lineage-incomplete", Warning, FeatureHistoryRetained),
    FeatureConstructionIncomplete => ("feature.construction-incomplete", Warning, FeatureHistoryRetained),
    /// A `DATUM_CSYS` or a `DATUM_PLANE` states an input or a value that the
    /// decoder does not read or does not understand.
    FeatureDatumInputUnread => ("feature.datum-input-unread", Warning, FeatureHistoryRetained),
    CombineToolDispositionUnresolved => ("feature.combine-tool-disposition-unresolved", Warning, FeatureHistoryRetained),
    SketchNativeSemantics => ("sketch.native-semantics", Warning, FeatureHistoryRetained),
    SketchConstraintsUnread => ("sketch.constraints-unread", Warning, FeatureHistoryRetained),
    OffsetStoreControlUntyped => ("container.offset-store-control-untyped", Warning, RecordNotTyped),
    ContainerStreamOpaque => ("container.stream-opaque", Info, RecordNotTyped),
    ContainerNoncanonical => ("container.noncanonical", Warning, NoncanonicalSourceSyntax),
    NonParasolidStreamOmitted => ("stream.non-parasolid-omitted", Info, PassthroughRecordOmitted),
    AssemblyComponentsExternal => ("assembly.components-external", Blocking, AssemblyComponentsExternal),
    AssemblyExternalComponentsNotOpened => ("assembly.external-components-not-opened", Warning, AssemblyComponentsExternal),
    AssemblyOccurrencesUnresolved => ("assembly.occurrences-unresolved", Blocking, AssemblyPlacementsNotTransferred),
    AssemblyPlacementFrameUnresolved => ("assembly.placement-frame-unresolved", Blocking, AssemblyPlacementsNotTransferred),
    AssemblyPlacementUnitFromExpressions => ("assembly.placement-unit-from-expressions", Warning, DecodeDiagnostic),
    AssemblyPlacementParentAssumed => ("assembly.placement-parent-assumed", Warning, DecodeDiagnostic),
    AssemblyPlacementUnitAssumed => ("assembly.placement-unit-assumed", Warning, DecodeDiagnostic),
    AssemblyPlacementPrototypeOrderAssumed => ("assembly.placement-prototype-order-assumed", Warning, DecodeDiagnostic),
    AssemblyPlacementOrderContradicted => ("assembly.placement-order-contradicted", Warning, DecodeDiagnostic),
    AssemblyExternalFilenameAssumed => ("assembly.external-filename-assumed", Warning, DecodeDiagnostic),
    AssemblyExternalDocumentUnresolved => ("assembly.external-document-unresolved", Warning, MetadataNotTransferred),
    CarrierMeshNotTransferred => ("carrier.mesh-not-transferred", Warning, ObjectRecordsUntransferred),
    CarrierPolylineNotTransferred => ("carrier.polyline-not-transferred", Warning, ObjectRecordsUntransferred),
    GeometryNotTransferred => ("geometry.not-transferred", Blocking, GeometryNotTransferred),
    GeometryCarrierNotTransferred => ("geometry.carrier-not-transferred", Warning, GeometryNotTransferred),
    PartBodyless => ("part.bodyless", Info, DecodeDiagnostic),
    TopologyLoopRingUnresolved => ("topology.loop-ring-unresolved", Warning, TopologyNotTransferred),
    TopologyFinLinkUnpairedAssumed => ("topology.fin-link-unpaired-assumed", Warning, TopologyGaugeSubstituted),
    TopologyFaceLoopUnresolved => ("topology.face-loop-unresolved", Warning, TopologyNotTransferred),
    TopologyVertexLoopUnresolved => ("topology.vertex-loop-unresolved", Warning, TopologyNotTransferred),
    TopologyFaceBoundaryUnstated => ("topology.face-boundary-unstated", Warning, TopologyNotTransferred),
    TopologyFaceSenseInvalid => ("topology.face-sense-invalid", Warning, DecodeDiagnostic),
    TopologyShellWithheld => ("topology.shell-withheld", Warning, TopologyNotTransferred),
    TopologyFacesNotEmitted => ("topology.faces-not-emitted", Error, TopologyNotTransferred),
    TopologyBodyFieldsUnprojected => ("topology.body-fields-unprojected", Warning, TopologyNotTransferred),
    TopologyBodyChildPartsAssumed => ("topology.body-child-parts-assumed", Warning, TopologyNotTransferred),
    TopologyRecordUnresolved => ("topology.record-unresolved", Warning, TopologyNotTransferred),
    /// A Parasolid GROUP has an ambiguous node identity or a broken membership chain.
    GroupMembershipUnresolved => ("topology.group-membership-unresolved", Warning, TopologyNotTransferred),
    TopologyWireNotTransferred => ("topology.wire-not-transferred", Warning, TopologyNotTransferred),
    TopologyCoedgeCurveUnresolved => ("topology.coedge-curve-unresolved", Warning, TopologyNotTransferred),
    GeometryPcurveNotTransferred => ("geometry.pcurve-not-transferred", Warning, PcurveOmitted),
    SurfaceTorusSheetUnresolved => ("surface.torus-sheet-unresolved", Warning, GeometryNotTransferred),
    SurfaceTorusSheetAssumed => ("surface.torus-sheet-assumed", Warning, DecodeDiagnostic),
    SourceScanBounded => ("source.scan-bounded", Warning, ObjectRecordsUntransferred),
    ObjectRecordIdentityBounded => ("native.record-identity-bounded", Warning, MetadataNotTransferred),
    DisplayJtArithmeticLaneBounded => ("container.display-jt-arithmetic-lane-bounded", Warning, ObjectRecordsUntransferred),
    DisplayJtTessellationsDropped => ("carrier.display-jt-tessellations-dropped", Warning, ObjectRecordsUntransferred),
    DisplayJtUnread => ("container.display-jt-unread", Warning, ObjectRecordsUntransferred),
    SketchDesignUnprojected => ("sketch.design-unprojected", Warning, ParametricRecordOmitted),
    ParameterUnnamed => ("expression.parameter-unnamed", Warning, ParametricRecordOmitted),
    /// A BODY stores a `res_linear` that states no linear precision
    /// (`parasolid.md` §4).
    BodyResolutionInvalid => ("body.resolution-invalid", Warning, SourceTopologyInvalid),
    BodyResolutionUnread => ("body.resolution-unread", Warning, DecodeDiagnostic),
    FeatureRecognitionToleranceFloor => ("feature.recognition-tolerance-floor", Warning, DecodeDiagnostic),
    NameMergedFromGroups => ("history.name-merged-from-groups", Warning, FeatureHistoryRetained),
    /// A view record of a `model` section does not read, or the view belongs to
    /// a drawing sheet.
    ViewNotTransferred => ("view.not-transferred", Warning, ObjectRecordsUntransferred),
    /// The camera of a section view transferred without its cutting plane.
    ViewSectionNotTransferred => ("view.section-not-transferred", Warning, ObjectRecordsUntransferred),
    /// A view has a parallel camera, because the field that states a perspective
    /// projection is not known.
    ViewProjectionAssumed => ("view.projection-assumed", Warning, DecodeDiagnostic),
    /// A view of subtype 7 has no cutting plane, because the field that states
    /// one is not known.
    ViewSectionAbsentAssumed => ("view.section-absent-assumed", Warning, DecodeDiagnostic),
    ViewLengthUnitAssumed => ("view.length-unit-assumed", Warning, DecodeDiagnostic),
    /// The header record of the part has another length, or its description has
    /// a length or a letter without a reading.
    DescriptionUnread => ("metadata.description-unread", Warning, MetadataNotTransferred),
    DescriptionEncodingAssumed => ("metadata.description-encoding-assumed", Warning, DecodeDiagnostic),
    /// A material record does not read.
    MaterialNotTransferred => ("material.not-transferred", Warning, MetadataNotTransferred),
    /// A material names a body that the decoder does not find, or one of
    /// several bodies that share a stream.
    MaterialBodyUnresolved => ("material.body-unresolved", Warning, MetadataNotTransferred),
    MaterialValuesNotTransferred => ("material.values-not-transferred", Warning, MetadataNotTransferred),
    /// A picture in the part has an unknown form.
    ImageNotTransferred => ("image.not-transferred", Warning, ObjectRecordsUntransferred),
    ImagePlacementNotTransferred => ("image.placement-not-transferred", Warning, ObjectRecordsUntransferred),
    FamilyLinkUnread => ("part.family-link-unread", Warning, MetadataNotTransferred),
    /// The part names its part family, and the row of the family is not known.
    FamilyRowNotTransferred => ("part.family-row-not-transferred", Warning, MetadataNotTransferred),
    AssemblySuppressionUnread => ("assembly.suppression-unread", Warning, ObjectRecordsUntransferred),
    /// A change of a component of a sub-assembly that is not a suppression, or
    /// whose override is missing or does not resolve.
    AssemblyOverrideNotTransferred => ("assembly.override-not-transferred", Warning, ObjectRecordsUntransferred),
    StoredStateUnread => ("history.stored-state-unread", Warning, FeatureHistoryRetained),
    }
}

impl NxLossCode {
    /// The strict floor `siemens_nx.md` §10 states: a `res_linear` that breaks
    /// the rule of `parasolid.md` §4, and a compound file that breaks the rules
    /// of its format, pin Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::BodyResolutionInvalid | Self::ContainerNoncanonical => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        cadmpeg_ir::report::loss::NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("nx"),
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
}

fn stream_note(code: NxLossCode, stream: Option<usize>, text: &impl std::fmt::Display) -> LossNote {
    match stream {
        Some(stream) => code.note(format!("parasolid#{stream} {text}")),
        None => code.note(text.to_string()),
    }
}

pub(crate) fn project_issue_loss(issue: &cadmpeg_parasolid::xt::issue::XtProjectIssue) -> LossNote {
    use cadmpeg_parasolid::xt::issue::XtProjectIssue;
    use cadmpeg_parasolid::xt::topology::FaceLoopFailure;
    let code = match issue {
        XtProjectIssue::LoopRingUnresolved { .. } => NxLossCode::TopologyLoopRingUnresolved,
        XtProjectIssue::FinForwardLinkUnpaired { .. } => NxLossCode::TopologyFinLinkUnpairedAssumed,
        XtProjectIssue::FaceLoopUnresolved {
            failure: FaceLoopFailure::UnresolvedLoopVertex { .. },
            ..
        } => NxLossCode::TopologyVertexLoopUnresolved,
        XtProjectIssue::FaceLoopUnresolved { .. } => NxLossCode::TopologyFaceLoopUnresolved,
        XtProjectIssue::FaceBoundaryUnstated { .. } => NxLossCode::TopologyFaceBoundaryUnstated,
        XtProjectIssue::FaceSenseUnstated { .. } => NxLossCode::TopologyFaceSenseInvalid,
        XtProjectIssue::BodyWithheld { .. } => NxLossCode::TopologyShellWithheld,
        XtProjectIssue::FacesNotEmitted { .. } => NxLossCode::TopologyFacesNotEmitted,
        XtProjectIssue::BodyFieldsUnprojected { .. } => NxLossCode::TopologyBodyFieldsUnprojected,
        XtProjectIssue::BodyChildPartsAssumed { .. } => NxLossCode::TopologyBodyChildPartsAssumed,
    };
    stream_note(code, Some(issue.stream()), issue)
}

pub(crate) fn xt_loss(fact: &cadmpeg_parasolid::xt::issue::XtLoss) -> LossNote {
    use cadmpeg_parasolid::xt::issue::XtLoss;
    let code = match fact {
        XtLoss::PrimaryEdgeUnresolved { .. } | XtLoss::PrimaryFramingStopped { .. } => {
            NxLossCode::PrimaryEdgeUnresolved
        }
        XtLoss::PrimaryNodeUnresolved { .. } => NxLossCode::PrimaryNodeUnresolved,
        XtLoss::PrimaryFamilyUnread { .. } => NxLossCode::PrimaryFamilyUnread,
        XtLoss::PrimaryUserFieldsUnread { .. } => NxLossCode::PrimaryUserFieldsUnread,
        XtLoss::IntersectionRecordUnresolved { .. } => NxLossCode::IntersectionRecordUnresolved,
        XtLoss::IntersectionIdentityDuplicated { .. } => NxLossCode::IntersectionIdentityDuplicated,
        XtLoss::BodyResolutionInvalid { .. } => NxLossCode::BodyResolutionInvalid,
        XtLoss::BodyResolutionUnread { .. } => NxLossCode::BodyResolutionUnread,
        XtLoss::TopologyRecordUnresolved { .. } => NxLossCode::TopologyRecordUnresolved,
        XtLoss::TopologyShellWithheld { .. } => NxLossCode::TopologyShellWithheld,
        XtLoss::SchemaBaseUnestablished { .. } => NxLossCode::KernelSchemaBaseUnestablished,
        XtLoss::SchemaFieldListsAssumed { .. } => NxLossCode::KernelSchemaFieldsAssumed,
        XtLoss::CarrierBlendSubtypeAssumed { .. } => NxLossCode::CarrierBlendSubtypeAssumed,
        XtLoss::CarrierSweptScaleAssumed { .. } => NxLossCode::CarrierSweptScaleAssumed,
        XtLoss::CarrierSurfaceProfileUnresolved { .. } => {
            NxLossCode::CarrierSurfaceProfileUnresolved
        }
        XtLoss::CarrierReferenceNull { .. } => NxLossCode::CarrierReferenceNull,
        XtLoss::CarrierSpunFrameAssumed { .. } => NxLossCode::CarrierSpunFrameAssumed,
        XtLoss::CarrierMeshReceiveAssumed { .. } => NxLossCode::CarrierMeshReceiveAssumed,
        XtLoss::CarrierMeshNotTransferred { .. } => NxLossCode::CarrierMeshNotTransferred,
        XtLoss::CarrierPolylineParameterAssumed { .. } => {
            NxLossCode::CarrierPolylineParameterAssumed
        }
        XtLoss::IntersectionChartCountAssumed { .. } => NxLossCode::IntersectionChartCountAssumed,
        XtLoss::IntersectionLimitAbsent { .. } => NxLossCode::IntersectionLimitAbsentAssumed,
        XtLoss::IntersectionSeamArcAssumed { .. } => NxLossCode::IntersectionSeamArcAssumed,
        XtLoss::IntersectionTerminatorChordAssumed { .. } => {
            NxLossCode::IntersectionTerminatorChordAssumed
        }
        XtLoss::CarrierPolylineNotTransferred { .. } => NxLossCode::CarrierPolylineNotTransferred,
        XtLoss::WireTopologyNotTransferred { .. } => NxLossCode::TopologyWireNotTransferred,
        XtLoss::CoedgeCurveUnresolved { .. }
        | XtLoss::CoedgeCurveOwnerAbsent { .. }
        | XtLoss::CoedgeCurveIntervalDegenerate { .. } => NxLossCode::TopologyCoedgeCurveUnresolved,
        XtLoss::SurfaceCurveUnserialized { .. }
        | XtLoss::SurfaceCurveParametersUnconverted { .. } => {
            NxLossCode::GeometryPcurveNotTransferred
        }
        XtLoss::FinPcurveIncidenceAssumed { .. } => NxLossCode::FinPcurveIncidenceAssumed,
        XtLoss::IntersectionOffEdgeBoundaryAssumed { .. } => {
            NxLossCode::IntersectionOffEdgeBoundaryAssumed
        }
        XtLoss::IntersectionCacheToleranceRaised { .. } => {
            NxLossCode::IntersectionCacheToleranceRaised
        }
        XtLoss::IntersectionCacheToleranceUnverified { .. } => {
            NxLossCode::IntersectionCacheToleranceUnverified
        }
        XtLoss::CarrierBlendSectionOrderAssumed { .. } => {
            NxLossCode::CarrierBlendSectionOrderAssumed
        }
        XtLoss::FinPcurveRejected { .. } => NxLossCode::FinPcurveRejected,
        XtLoss::EdgeIntervalReanchored { .. } => NxLossCode::EdgeIntervalReanchored,
        XtLoss::EdgeIntervalOffChart { .. } => NxLossCode::EdgeIntervalOffChart,
        XtLoss::EdgeIntervalDropped { .. } => NxLossCode::EdgeIntervalDropped,
        XtLoss::EdgeIntervalCurveAbsent { .. } => NxLossCode::EdgeIntervalCurveAbsent,
        XtLoss::EdgeIntervalUnresolved { .. } => NxLossCode::EdgeIntervalUnresolved,
        XtLoss::RingEdgeStartConflict { .. } => NxLossCode::RingEdgeStartConflict,
        XtLoss::PcurveIntervalDropped { .. } => NxLossCode::PcurveIntervalDropped,
        XtLoss::ChartParametersAssumed { .. } => NxLossCode::IntersectionChartParametersAssumed,
        XtLoss::ChartTrimBounded { .. } => NxLossCode::IntersectionChartTrimBoundAssumed,
        XtLoss::PcurveDomainExtended { .. } => NxLossCode::CarrierLinearPcurveExtensionAssumed,
    };
    stream_note(code, fact.stream(), fact)
}

pub(crate) fn attribute_fact_losses(
    facts: &[(usize, cadmpeg_parasolid::xt::attribute::AttributeUnresolved)],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use cadmpeg_parasolid::xt::attribute::AttributeUnresolved;
    let mut values = 0_usize;
    let mut lists = 0_usize;
    let mut records = 0_usize;
    let mut alphas = 0_usize;
    for (_, fact) in facts {
        match fact {
            AttributeUnresolved::ValueUnresolved { .. } => values += 1,
            AttributeUnresolved::ListUnresolved { .. } => lists += 1,
            AttributeUnresolved::ColourAlphaRefused { .. } => alphas += 1,
            AttributeUnresolved::DefinitionRefused { .. }
            | AttributeUnresolved::InstanceRefused { .. }
            | AttributeUnresolved::ClassUnresolved { .. }
            | AttributeUnresolved::FieldNamesUnresolved { .. }
            | AttributeUnresolved::OwnerFlagExtentUnresolved { .. } => records += 1,
        }
    }
    let mut losses = Vec::new();
    if values > 0 {
        losses.push(NxLossCode::AttributeValueUnresolved.note(format!(
            "{values} Parasolid attribute field value(s) name no unique value record and were not transferred."
        )));
    }
    if lists > 0 {
        losses.push(NxLossCode::AttributeListUnresolved.note(format!(
            "{lists} Parasolid topology attribute list(s) reach a type-81 record that did not decode or a type-81 record without a resolved type-80 definition; their attributes were not transferred."
        )));
    }
    if alphas > 0 {
        losses.push(NxLossCode::AttributeValueUnresolved.note(format!(
            "{alphas} Parasolid system colour record(s) state an alpha outside 0 to 1; the colour is kept opaque."
        )));
    }
    if records > 0 {
        losses.push(NxLossCode::AttributeRecordUnresolved.note(format!(
            "{records} Parasolid attribute declaration(s) or record(s) did not resolve; their attributes, field names, or owner extents were not transferred."
        )));
    }
    losses
}

#[cfg(test)]
mod tests {
    use super::NxLossCode;

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = NxLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "container.display-jt-graph-rejected",
                "history.roll-forward-table-rejected",
                "source.kernel-dialect-unverified",
                "source.kernel-schema-base-unestablished",
                "source.kernel-schema-fields-assumed",
                "source.dialect-layer-collision",
                "carrier.analytic-census",
                "carrier.tessellation-census",
                "topology.graph-not-reconstructed",
                "topology.primary-edge-unresolved",
                "topology.primary-node-unresolved",
                "topology.primary-family-unread",
                "topology.primary-user-fields-unread",
                "topology.fin-pcurve-incidence-assumed",
                "topology.fin-pcurve-rejected",
                "topology.edge-interval-reanchored",
                "topology.edge-interval-off-chart",
                "topology.edge-interval-dropped",
                "topology.edge-interval-curve-absent",
                "topology.edge-interval-unresolved",
                "topology.ring-edge-start-conflict",
                "topology.pcurve-interval-dropped",
                "carrier.blend-subtype-assumed",
                "carrier.blend-section-order-assumed",
                "carrier.linear-pcurve-extension-assumed",
                "carrier.swept-scale-assumed",
                "carrier.surface-profile-unresolved",
                "carrier.reference-null",
                "carrier.spun-frame-assumed",
                "carrier.mesh-receive-assumed",
                "carrier.polyline-parameter-assumed",
                "intersection.terminator-chord-assumed",
                "intersection.chart-count-assumed",
                "intersection.limit-absent-assumed",
                "intersection.seam-arc-assumed",
                "intersection.chart-parameters-assumed",
                "intersection.chart-trim-bound-assumed",
                "intersection.off-edge-boundary-assumed",
                "intersection.cache-tolerance-raised",
                "intersection.cache-tolerance-unverified",
                "intersection.records-opaque",
                "intersection.identity-duplicated",
                "intersection.record-unresolved",
                "intersection.pcurve-completion-bounded",
                "intersection.pcurve-completion-unresolved",
                "geometry.adaptive-work-bounded",
                "deltas.selection-unresolved",
                "history.sub-body-composition-unresolved",
                "history.body-record-state-assumed",
                "history.plain-images-withheld",
                "attribute.value-unresolved",
                "attribute.display-color-unresolved",
                "attribute.list-unresolved",
                "attribute.record-unresolved",
                "attribute.part-schema-assumed",
                "feature.suppression-unresolved",
                "feature.state-omitted",
                "configuration.state-unresolved",
                "expression.parameter-incomplete",
                "feature.native-kind-retained",
                "feature.native-value-omitted",
                "feature.family-construction-unresolved",
                "feature.output-lineage-incomplete",
                "feature.construction-incomplete",
                "feature.datum-input-unread",
                "feature.combine-tool-disposition-unresolved",
                "sketch.native-semantics",
                "sketch.constraints-unread",
                "container.offset-store-control-untyped",
                "container.stream-opaque",
                "container.noncanonical",
                "stream.non-parasolid-omitted",
                "assembly.components-external",
                "assembly.external-components-not-opened",
                "assembly.occurrences-unresolved",
                "assembly.placement-frame-unresolved",
                "assembly.placement-unit-from-expressions",
                "assembly.placement-parent-assumed",
                "assembly.placement-unit-assumed",
                "assembly.placement-prototype-order-assumed",
                "assembly.placement-order-contradicted",
                "assembly.external-filename-assumed",
                "assembly.external-document-unresolved",
                "carrier.mesh-not-transferred",
                "carrier.polyline-not-transferred",
                "geometry.not-transferred",
                "geometry.carrier-not-transferred",
                "part.bodyless",
                "topology.loop-ring-unresolved",
                "topology.fin-link-unpaired-assumed",
                "topology.face-loop-unresolved",
                "topology.vertex-loop-unresolved",
                "topology.face-boundary-unstated",
                "topology.face-sense-invalid",
                "topology.shell-withheld",
                "topology.faces-not-emitted",
                "topology.body-fields-unprojected",
                "topology.body-child-parts-assumed",
                "topology.record-unresolved",
                "topology.group-membership-unresolved",
                "topology.wire-not-transferred",
                "topology.coedge-curve-unresolved",
                "geometry.pcurve-not-transferred",
                "surface.torus-sheet-unresolved",
                "surface.torus-sheet-assumed",
                "source.scan-bounded",
                "native.record-identity-bounded",
                "container.display-jt-arithmetic-lane-bounded",
                "carrier.display-jt-tessellations-dropped",
                "container.display-jt-unread",
                "sketch.design-unprojected",
                "expression.parameter-unnamed",
                "body.resolution-invalid",
                "body.resolution-unread",
                "feature.recognition-tolerance-floor",
                "history.name-merged-from-groups",
                "view.not-transferred",
                "view.section-not-transferred",
                "view.projection-assumed",
                "view.section-absent-assumed",
                "view.length-unit-assumed",
                "metadata.description-unread",
                "metadata.description-encoding-assumed",
                "material.not-transferred",
                "material.body-unresolved",
                "material.values-not-transferred",
                "image.not-transferred",
                "image.placement-not-transferred",
                "part.family-link-unread",
                "part.family-row-not-transferred",
                "assembly.suppression-unread",
                "assembly.override-not-transferred",
                "history.stored-state-unread",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            NxLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    #[test]
    fn shared_facts_map_to_their_nx_codes() {
        use cadmpeg_parasolid::records::AssumedFieldLists;
        use cadmpeg_parasolid::xt::issue::XtLoss;

        let cases = [
            (
                XtLoss::SchemaFieldListsAssumed {
                    stream: 1,
                    schema: 16_100,
                    lists: AssumedFieldLists::V16100,
                },
                NxLossCode::KernelSchemaFieldsAssumed,
            ),
            (
                XtLoss::PrimaryFamilyUnread {
                    stream: 1,
                    kind: 10,
                    count: 2,
                },
                NxLossCode::PrimaryFamilyUnread,
            ),
            (
                XtLoss::PrimaryUserFieldsUnread {
                    stream: 1,
                    words: 2,
                },
                NxLossCode::PrimaryUserFieldsUnread,
            ),
            (
                XtLoss::FinPcurveIncidenceAssumed {
                    stream: 1,
                    count: 2,
                },
                NxLossCode::FinPcurveIncidenceAssumed,
            ),
            (
                XtLoss::FinPcurveRejected {
                    stream: 1,
                    count: 2,
                },
                NxLossCode::FinPcurveRejected,
            ),
            (
                XtLoss::EdgeIntervalReanchored {
                    stream: 1,
                    edge: cadmpeg_ir::ids::EdgeId::mint("nx:s1:edge#2").expect("edge id"),
                    trim: cadmpeg_parasolid::xt::issue::TrimFailure::Missed,
                    source: cadmpeg_parasolid::xt::issue::EdgeRangeSource::Vertices,
                },
                NxLossCode::EdgeIntervalReanchored,
            ),
            (
                XtLoss::EdgeIntervalOffChart {
                    stream: 1,
                    edge: cadmpeg_ir::ids::EdgeId::mint("nx:s1:edge#3").expect("edge id"),
                    gap: 0.5,
                },
                NxLossCode::EdgeIntervalOffChart,
            ),
            (
                XtLoss::EdgeIntervalDropped {
                    stream: 1,
                    edge: cadmpeg_ir::ids::EdgeId::mint("nx:s1:edge#4").expect("edge id"),
                    trim: cadmpeg_parasolid::xt::issue::TrimFailure::Missed,
                    fallback: None,
                },
                NxLossCode::EdgeIntervalDropped,
            ),
            (
                XtLoss::EdgeIntervalCurveAbsent {
                    stream: 1,
                    edge: cadmpeg_ir::ids::EdgeId::mint("nx:s1:edge#5").expect("edge id"),
                },
                NxLossCode::EdgeIntervalCurveAbsent,
            ),
            (
                XtLoss::EdgeIntervalUnresolved {
                    stream: 1,
                    edge: cadmpeg_ir::ids::EdgeId::mint("nx:s1:edge#6").expect("edge id"),
                    reason: cadmpeg_parasolid::xt::issue::UnresolvedRangeReason::VertexPassedMultipleTimes,
                },
                NxLossCode::EdgeIntervalUnresolved,
            ),
            (
                XtLoss::RingEdgeStartConflict {
                    stream: 1,
                    count: 2,
                    gap: 0.5,
                },
                NxLossCode::RingEdgeStartConflict,
            ),
            (
                XtLoss::PcurveIntervalDropped {
                    stream: 1,
                    count: 2,
                },
                NxLossCode::PcurveIntervalDropped,
            ),
            (
                XtLoss::PcurveDomainExtended {
                    stream: 1,
                    count: 2,
                },
                NxLossCode::CarrierLinearPcurveExtensionAssumed,
            ),
            (
                XtLoss::IntersectionChartCountAssumed {
                    stream: 1,
                    offset: 40,
                },
                NxLossCode::IntersectionChartCountAssumed,
            ),
            (
                XtLoss::IntersectionSeamArcAssumed {
                    stream: 1,
                    offset: 40,
                },
                NxLossCode::IntersectionSeamArcAssumed,
            ),
            (
                XtLoss::CarrierMeshNotTransferred {
                    stream: 1,
                    offset: 40,
                    cause: "states no facet",
                },
                NxLossCode::CarrierMeshNotTransferred,
            ),
            (
                XtLoss::CarrierPolylineNotTransferred {
                    stream: 1,
                    offset: 40,
                    cause: "states no point",
                },
                NxLossCode::CarrierPolylineNotTransferred,
            ),
            (
                XtLoss::WireTopologyNotTransferred {
                    stream: 1,
                    bodies: 1,
                    edges: 2,
                    vertices: 3,
                },
                NxLossCode::TopologyWireNotTransferred,
            ),
            (
                XtLoss::CoedgeCurveUnresolved {
                    stream: 1,
                    count: 2,
                },
                NxLossCode::TopologyCoedgeCurveUnresolved,
            ),
            (
                XtLoss::CoedgeCurveOwnerAbsent {
                    stream: 1,
                    fin_xmt: 7,
                },
                NxLossCode::TopologyCoedgeCurveUnresolved,
            ),
            (
                XtLoss::CoedgeCurveIntervalDegenerate {
                    stream: 1,
                    fin_xmt: 7,
                },
                NxLossCode::TopologyCoedgeCurveUnresolved,
            ),
            (
                XtLoss::SurfaceCurveUnserialized {
                    stream: 1,
                    count: 2,
                },
                NxLossCode::GeometryPcurveNotTransferred,
            ),
            (
                XtLoss::SurfaceCurveParametersUnconverted {
                    stream: 1,
                    count: 2,
                },
                NxLossCode::GeometryPcurveNotTransferred,
            ),
        ];
        for (fact, code) in cases {
            let note = super::xt_loss(&fact);
            assert_eq!(note.code, code.kind(), "{fact:?}");
            assert_eq!(note.severity, code.severity(), "{fact:?}");
            assert!(note.message.starts_with("parasolid#1 "), "{}", note.message);
        }
    }

    #[test]
    fn unresolved_attribute_records_charge_one_record_loss() {
        use cadmpeg_parasolid::xt::attribute::AttributeUnresolved;

        let facts = [
            (
                0,
                AttributeUnresolved::DefinitionRefused { offset: 10, xmt: 3 },
            ),
            (
                0,
                AttributeUnresolved::InstanceRefused { offset: 20, xmt: 4 },
            ),
            (
                1,
                AttributeUnresolved::ClassUnresolved {
                    instance_offset: 30,
                    definition_xmt: 5,
                },
            ),
            (
                1,
                AttributeUnresolved::FieldNamesUnresolved {
                    definition_offset: 40,
                    field_names_xmt: 6,
                },
            ),
            (
                1,
                AttributeUnresolved::OwnerFlagExtentUnresolved { offset: 50, xmt: 5 },
            ),
        ];
        let losses = super::attribute_fact_losses(&facts);
        let [note] = losses.as_slice() else {
            panic!("the facts charge one loss");
        };
        assert_eq!(note.code, NxLossCode::AttributeRecordUnresolved.kind());
        assert!(note.message.starts_with("5 "), "{}", note.message);
    }
}
