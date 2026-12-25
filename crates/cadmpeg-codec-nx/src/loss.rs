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
    /// Stable NX transfer-loss identifier.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub(crate) enum NxLossCode {
    /// A JT display graph failed native admission.
    DisplayJtGraphRejected => ("container.display-jt-graph-rejected", Blocking, DecodeDiagnostic),
    /// A roll-forward table failed native admission.
    RollForwardTableRejected => ("history.roll-forward-table-rejected", Blocking, DecodeDiagnostic),
    /// An embedded kernel dialect had no declared grammar and was recovered as residual.
    KernelDialectUnverified => ("source.kernel-dialect-unverified", Warning, SourceDialectUnverified),
    /// A Parasolid stream declares a schema base without established field lists.
    KernelSchemaBaseUnestablished => ("source.kernel-schema-base-unestablished", Warning, SourceDialectUnverified),
    /// A direct Parasolid schema frames with the field lists of an established schema.
    KernelSchemaFieldsAssumed => ("source.kernel-schema-fields-assumed", Warning, SourceDialectUnverified),
    /// Two embedded kernel carriers resolved to one dialect-layer identity.
    DialectLayerCollision => ("source.dialect-layer-collision", Warning, DecodeDiagnostic),
    /// Census of decoded Parasolid POINT and analytic curve/surface carriers.
    CarrierAnalyticCensus => ("carrier.analytic-census", Info, CarrierSummary),
    /// Census of decoded embedded JT display tessellations.
    CarrierTessellationCensus => ("carrier.tessellation-census", Info, CarrierSummary),
    /// B-rep topology graph was not reconstructed from surviving typed records.
    TopologyGraphNotReconstructed => ("topology.graph-not-reconstructed", Blocking, TopologyNotTransferred),
    /// A complete primary EDGE has no admitted typed projection.
    PrimaryEdgeUnresolved => ("topology.primary-edge-unresolved", Warning, TopologyNotTransferred),
    /// A complete primary node of a supported non-EDGE kind has no admitted
    /// typed projection.
    PrimaryNodeUnresolved => ("topology.primary-node-unresolved", Warning, TopologyNotTransferred),
    /// A framed primary node family has no typed or auxiliary consumer.
    PrimaryFamilyUnread => ("topology.primary-family-unread", Warning, TopologyNotTransferred),
    /// A FIN pcurve attaches by the FIN reference alone; its support surface
    /// does not evaluate at the pcurve ends.
    FinPcurveIncidenceAssumed => ("topology.fin-pcurve-incidence-assumed", Warning, TopologyNotTransferred),
    /// A FIN pcurve whose ends evaluate and miss the vertices of its curved
    /// edge does not attach.
    FinPcurveRejected => ("topology.fin-pcurve-rejected", Warning, PcurveOmitted),
    /// An edge whose trim limits evaluate to ends that miss its vertices takes
    /// the range that the vertices give on its curve.
    EdgeIntervalReanchored => ("topology.edge-interval-reanchored", Warning, TopologyNotTransferred),
    /// An edge keeps trim limits that evaluate to the points of an
    /// intersection chart closest to vertices off that chart.
    EdgeIntervalOffChart => ("topology.edge-interval-off-chart", Warning, TopologyNotTransferred),
    /// An edge keeps its curve without the trim limits that no reading binds.
    EdgeIntervalDropped => ("topology.edge-interval-dropped", Warning, TopologyNotTransferred),
    /// A blend surface of an undocumented subtype transferred as a circular
    /// rolling-ball blend.
    CarrierBlendSubtypeAssumed => ("carrier.blend-subtype-assumed", Warning, ObjectRecordsUntransferred),
    /// A rolling-ball blend whose support contacts never both evaluate takes
    /// its `s = 0` rail on its first serialized support.
    CarrierBlendSectionOrderAssumed => ("carrier.blend-section-order-assumed", Warning, ObjectRecordsUntransferred),
    /// A degree-1 pcurve whose trim interval leaves its knot domain extends
    /// linearly to cover that interval.
    CarrierLinearPcurveExtensionAssumed => ("carrier.linear-pcurve-extension-assumed", Warning, ObjectRecordsUntransferred),
    /// A spun surface transferred as the full revolution about its profile;
    /// the serialized frame and angular limits were not applied.
    CarrierSpunFrameAssumed => ("carrier.spun-frame-assumed", Warning, ObjectRecordsUntransferred),
    /// A MESH record received its PSM mesh from the `MESH FILE` stream that
    /// follows its transmit stream, through the entry its receive index names.
    CarrierMeshReceiveAssumed => ("carrier.mesh-receive-assumed", Warning, ObjectRecordsUntransferred),
    /// POLYLINE records transferred with the parameter `base_parm + i` at
    /// position `i`.
    CarrierPolylineParameterAssumed => ("carrier.polyline-parameter-assumed", Warning, ObjectRecordsUntransferred),
    /// An intersection chart that ends at a terminator branch point extends
    /// by the chord to the terminator singularity.
    IntersectionTerminatorChordAssumed => ("intersection.terminator-chord-assumed", Warning, ObjectRecordsUntransferred),
    /// An intersection chart reads the first `chart_count` rows of a longer Hvec array.
    IntersectionChartCountAssumed => ("intersection.chart-count-assumed", Warning, ObjectRecordsUntransferred),
    /// An open intersection chart end whose LIMIT is absent keeps the chart
    /// endpoint as the exact end.
    IntersectionLimitAbsentAssumed => ("intersection.limit-absent-assumed", Warning, ObjectRecordsUntransferred),
    /// The stored senses run an edge through the seam of its closed
    /// intersection chart, and the edge takes that arc.
    IntersectionSeamArcAssumed => ("intersection.seam-arc-assumed", Warning, ObjectRecordsUntransferred),
    /// An intersection chart that states points without parameters keeps the
    /// accumulated chords, because its supports give no tangent at each point.
    IntersectionChartParametersAssumed => ("intersection.chart-parameters-assumed", Warning, ObjectRecordsUntransferred),
    /// A trimmed curve whose stored parameters leave the knot domain of its
    /// intersection chart takes the chart between those parameters.
    IntersectionChartTrimBoundAssumed => ("intersection.chart-trim-bound-assumed", Warning, ObjectRecordsUntransferred),
    /// An intersection lane on a rolling-ball blend places a chart sample
    /// outside every edge of its curve on the section boundary of the
    /// opposite support at the nearest spine parameter.
    IntersectionOffEdgeBoundaryAssumed => ("intersection.off-edge-boundary-assumed", Warning, ObjectRecordsUntransferred),
    /// A completed intersection lane whose end check stops at its work slice
    /// takes its effective fit tolerance as the cache tolerance.
    IntersectionCacheToleranceUnverified => ("intersection.cache-tolerance-unverified", Warning, ObjectRecordsUntransferred),
    /// Surface-intersection records lack a validated chart and term-endpoint witness.
    IntersectionRecordsOpaque => ("intersection.records-opaque", Warning, ObjectRecordsUntransferred),
    /// Two or more surface-intersection records of a stream share one
    /// identity, and each is withheld.
    IntersectionIdentityDuplicated => ("intersection.identity-duplicated", Warning, ObjectRecordsUntransferred),
    /// A surface-intersection record's references state no construction,
    /// and the record is withheld.
    IntersectionRecordUnresolved => ("intersection.record-unresolved", Warning, ObjectRecordsUntransferred),
    /// Geometric completion reached a declared work bound before all
    /// intersection pcurve lanes were complete.
    IntersectionPcurveCompletionBounded => ("intersection.pcurve-completion-bounded", Warning, ObjectRecordsUntransferred),
    /// Geometric completion of intersection pcurve lanes ended without a
    /// certified parameterization within its work bounds.
    IntersectionPcurveCompletionUnresolved => ("intersection.pcurve-completion-unresolved", Warning, ObjectRecordsUntransferred),
    /// Adaptive geometry certification reached its model-wide work bound.
    GeometryAdaptiveWorkBounded => ("geometry.adaptive-work-bounded", Warning, ObjectRecordsUntransferred),
    /// A Deltas stream does not replay from its partition to the initial mark,
    /// or bytes after its main line are unread.
    DeltasSelectionUnresolved => ("deltas.selection-unresolved", Warning, DecodeDiagnostic),
    /// Sub-body partitions remain; Boolean history does not resolve every image.
    SubBodyCompositionUnresolved => ("history.sub-body-composition-unresolved", Warning, FeatureHistoryRetained),
    /// Plain cached-body images are withheld because the part also has partition-stream bodies.
    PlainHistoryImagesWithheld => ("history.plain-images-withheld", Warning, FeatureHistoryRetained),
    /// A referenced Parasolid attribute value relation did not resolve.
    AttributeValueUnresolved => ("attribute.value-unresolved", Warning, AttributesNotTransferred),
    /// A topology attribute list reaches an omitted type-81 record or an unresolved type-80 class.
    AttributeListUnresolved => ("attribute.list-unresolved", Warning, AttributesNotTransferred),
    /// A type-80 declaration or type-81 record does not resolve, so its
    /// attributes do not transfer.
    AttributeRecordUnresolved => ("attribute.record-unresolved", Warning, AttributesNotTransferred),
    /// Feature-history suppression state remains unresolved.
    FeatureSuppressionUnresolved => ("feature.suppression-unresolved", Warning, FeatureHistoryRetained),
    /// Configuration activation, body membership, or evaluated state is incomplete.
    ConfigurationStateUnresolved => ("configuration.state-unresolved", Warning, FeatureHistoryRetained),
    /// Expression parameter evaluation or dependency semantics are incomplete.
    ExpressionParameterIncomplete => ("expression.parameter-incomplete", Warning, FeatureHistoryRetained),
    /// Feature-history operations remain native-only without neutral semantics.
    FeatureNativeKindRetained => ("feature.native-kind-retained", Warning, FeatureHistoryRetained),
    /// A native operation value cannot be stated in the design layer.
    FeatureNativeValueOmitted => ("feature.native-value-omitted", Warning, FeatureHistoryRetained),
    /// Feature family identities transferred; construction semantics unresolved.
    FeatureFamilyConstructionUnresolved => ("feature.family-construction-unresolved", Warning, FeatureHistoryRetained),
    /// Typed feature output lineage is missing, duplicated, or unresolved.
    FeatureOutputLineageIncomplete => ("feature.output-lineage-incomplete", Warning, FeatureHistoryRetained),
    /// Typed feature operations have incomplete neutral construction fields.
    FeatureConstructionIncomplete => ("feature.construction-incomplete", Warning, FeatureHistoryRetained),
    /// A combine tool resolves to a current body, so its disposition is unstated.
    CombineToolDispositionUnresolved => ("feature.combine-tool-disposition-unresolved", Warning, FeatureHistoryRetained),
    /// Sketch geometry or constraint records remain native-only.
    SketchNativeSemantics => ("sketch.native-semantics", Warning, FeatureHistoryRetained),
    /// Bounded offset-store control blocks have no admitted complete grammar.
    OffsetStoreControlUntyped => ("container.offset-store-control-untyped", Warning, RecordNotTyped),
    /// A named container stream is retained byte-exact without typed fields.
    ContainerStreamOpaque => ("container.stream-opaque", Info, RecordNotTyped),
    /// The compound file of a legacy part uses an admitted noncanonical encoding,
    /// or the chain of a stream other than the part cannot be followed.
    ContainerNoncanonical => ("container.noncanonical", Warning, NoncanonicalSourceSyntax),
    /// A classified non-Parasolid stream was not transferred.
    NonParasolidStreamOmitted => ("stream.non-parasolid-omitted", Info, PassthroughRecordOmitted),
    /// Assembly `.prt` has no inline geometry; children live in external parts.
    AssemblyComponentsExternal => ("assembly.components-external", Blocking, AssemblyComponentsExternal),
    /// `FastLoad` component uses have no corresponding native placement frames.
    AssemblyOccurrencesUnresolved => ("assembly.occurrences-unresolved", Blocking, AssemblyPlacementsNotTransferred),
    /// Native assembly placements lack a unique prototype or an established translation unit.
    AssemblyPlacementFrameUnresolved => ("assembly.placement-frame-unresolved", Blocking, AssemblyPlacementsNotTransferred),
    /// Emitted placement translations take the length unit of the part's expressions.
    AssemblyPlacementUnitFromExpressions => ("assembly.placement-unit-from-expressions", Warning, DecodeDiagnostic),
    /// Emitted placements are direct children of the assembly root.
    AssemblyPlacementParentAssumed => ("assembly.placement-parent-assumed", Warning, DecodeDiagnostic),
    /// Emitted placement translations take millimetres in a part that declares no length expression.
    AssemblyPlacementUnitAssumed => ("assembly.placement-unit-assumed", Warning, DecodeDiagnostic),
    /// Placements select their child parts after `O` children without an `R` entry leave the order.
    AssemblyPlacementPrototypeOrderAssumed => ("assembly.placement-prototype-order-assumed", Warning, DecodeDiagnostic),
    /// The part-reference child order names another child than the `FastLoad` roster; placements outside the roster keep the order's child.
    AssemblyPlacementOrderContradicted => ("assembly.placement-order-contradicted", Warning, DecodeDiagnostic),
    /// External component filenames join roster names while directories remain unknown.
    AssemblyExternalFilenameAssumed => ("assembly.external-filename-assumed", Warning, DecodeDiagnostic),
    /// A roster prototype has no unique retained external document filename.
    AssemblyExternalDocumentUnresolved => ("assembly.external-document-unresolved", Warning, MetadataNotTransferred),
    /// A MESH record states no usable embedded mesh surface.
    CarrierMeshNotTransferred => ("carrier.mesh-not-transferred", Warning, ObjectRecordsUntransferred),
    /// A POLYLINE record states no usable polyline curve.
    CarrierPolylineNotTransferred => ("carrier.polyline-not-transferred", Warning, ObjectRecordsUntransferred),
    /// No gate-passing analytic carrier was found in the Parasolid streams.
    GeometryNotTransferred => ("geometry.not-transferred", Blocking, GeometryNotTransferred),
    /// A face loop states no resolvable coedge ring: it is omitted, and its face
    /// is stated partial.
    TopologyLoopRingUnresolved => ("topology.loop-ring-unresolved", Warning, TopologyNotTransferred),
    /// A face loop's FIN ring follows its closed backward links because a FIN
    /// forward link names no reciprocal backward link of the loop: the
    /// unpaired forward link is not read.
    TopologyFinLinkUnpairedAssumed => ("topology.fin-link-unpaired-assumed", Warning, TopologyGaugeSubstituted),
    /// A face's linked loop boundary cannot be admitted: it is omitted, and the
    /// face is stated partial.
    TopologyFaceLoopUnresolved => ("topology.face-loop-unresolved", Warning, TopologyNotTransferred),
    /// A vertex loop whose FIN names no decoded VERTEX: it is omitted, and
    /// its face is stated partial.
    TopologyVertexLoopUnresolved => ("topology.vertex-loop-unresolved", Warning, TopologyNotTransferred),
    /// A face states no loop on a plane, cylinder, or cone, which no face
    /// covers whole: its boundary is unstated, and the face is stated partial.
    TopologyFaceBoundaryUnstated => ("topology.face-boundary-unstated", Warning, TopologyNotTransferred),
    /// A FACE whose sense byte is neither `+` nor `-` keeps the forward sense.
    TopologyFaceSenseInvalid => ("topology.face-sense-invalid", Warning, DecodeDiagnostic),
    /// A BODY that a SHELL names, that has no emitted SHELL, and that the
    /// stream graph does not hold as a node is withheld.
    TopologyShellWithheld => ("topology.shell-withheld", Warning, TopologyNotTransferred),
    /// A Parasolid stream holds FACE records, and no face of it is emitted.
    TopologyFacesNotEmitted => ("topology.faces-not-emitted", Error, TopologyNotTransferred),
    /// An emitted BODY holds a non-null `lattice`, `mesh`, `polyline`,
    /// `boundary_lattice`, `boundary_mesh`, `boundary_polyline`,
    /// `mesh_offset_data`, or a `child` whose list the decoder does not read
    /// as the parts of the BODY, or a nonzero `lowest_node_id`, which has no
    /// projected role: the value is not transferred.
    TopologyBodyFieldsUnprojected => ("topology.body-fields-unprojected", Warning, TopologyNotTransferred),
    /// A BODY that a read SHELL names lists child BODY nodes, each the owner
    /// of one REGION of the BODY with that region's SHELL: the decoder reads
    /// each child as the part of the BODY in that REGION and projects no child
    /// body.
    TopologyBodyChildPartsAssumed => ("topology.body-child-parts-assumed", Warning, TopologyNotTransferred),
    /// A topology record names a record that does not resolve: it is withheld
    /// with the records that need it.
    TopologyRecordUnresolved => ("topology.record-unresolved", Warning, TopologyNotTransferred),
    /// Wire bodies, wireframe edges, or free vertices state no resolvable
    /// endpoint, position, or transferable shell.
    TopologyWireNotTransferred => ("topology.wire-not-transferred", Warning, TopologyNotTransferred),
    /// A coedge-local 3D curve has no resolvable carrier, coedge, or interval.
    TopologyCoedgeCurveUnresolved => ("topology.coedge-curve-unresolved", Warning, TopologyNotTransferred),
    /// A surface curve states a null parameter-space curve reference.
    GeometryPcurveNotTransferred => ("geometry.pcurve-not-transferred", Warning, PcurveOmitted),
    /// A record search reached its local work bound and skipped the records
    /// it was locating.
    SourceScanBounded => ("source.scan-bounded", Warning, ObjectRecordsUntransferred),
    /// Indexed OM object records reached the identity graph work bound and
    /// were kept without a stable identity.
    ObjectRecordIdentityBounded => ("native.record-identity-bounded", Warning, MetadataNotTransferred),
    /// An arithmetic-coded Display-JT lane reached its decoder work bound and
    /// was left undecoded.
    DisplayJtArithmeticLaneBounded => ("container.display-jt-arithmetic-lane-bounded", Warning, ObjectRecordsUntransferred),
    /// A Display-JT polygon mesh did not resolve to a tessellation and was
    /// skipped.
    DisplayJtTessellationsDropped => ("carrier.display-jt-tessellations-dropped", Warning, ObjectRecordsUntransferred),
    /// A sketch states no entity, since the decoder reads none of its records.
    SketchDesignUnprojected => ("sketch.design-unprojected", Warning, ParametricRecordOmitted),
    /// An expression stores a blank name, and a design parameter requires a
    /// name.
    ParameterUnnamed => ("expression.parameter-unnamed", Warning, ParametricRecordOmitted),
    /// A BODY stores a `res_linear` that states no linear precision
    /// (`parasolid.md` §4).
    BodyResolutionInvalid => ("body.resolution-invalid", Warning, SourceTopologyInvalid),
    /// A BODY's `res_linear` is in a node the primary records do not read.
    BodyResolutionUnread => ("body.resolution-unread", Warning, DecodeDiagnostic),
    /// The feature recognisers compare evaluated geometry at a floor coarser
    /// than the document tolerances.
    FeatureRecognitionToleranceFloor => ("feature.recognition-tolerance-floor", Warning, DecodeDiagnostic),
    /// A current entity is a member of the result GROUPs of several
    /// features in no stated order, and its name is the merge of their
    /// generated names.
    NameMergedFromGroups => ("history.name-merged-from-groups", Warning, FeatureHistoryRetained),
    /// A stored Parasolid state that holds topology and is not the current
    /// state is no design evaluation.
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

    /// Namespaced [`LossKind`] for this local code.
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

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `nx/<local>`. Severity comes from the local
    /// code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

/// The loss `code` of one shared fact, with the ordinal of its stream.
fn stream_note(code: NxLossCode, stream: Option<usize>, text: &impl std::fmt::Display) -> LossNote {
    match stream {
        Some(stream) => code.note(format!("parasolid#{stream} {text}")),
        None => code.note(text.to_string()),
    }
}

/// The loss of one shared projection issue.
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

/// The loss of one shared per-record stream fact.
pub(crate) fn xt_loss(fact: &cadmpeg_parasolid::xt::issue::XtLoss) -> LossNote {
    use cadmpeg_parasolid::xt::issue::XtLoss;
    let code = match fact {
        XtLoss::PrimaryEdgeUnresolved { .. } | XtLoss::PrimaryFramingStopped { .. } => {
            NxLossCode::PrimaryEdgeUnresolved
        }
        XtLoss::PrimaryNodeUnresolved { .. } => NxLossCode::PrimaryNodeUnresolved,
        XtLoss::PrimaryFamilyUnread { .. } => NxLossCode::PrimaryFamilyUnread,
        XtLoss::IntersectionRecordUnresolved { .. } => NxLossCode::IntersectionRecordUnresolved,
        XtLoss::IntersectionIdentityDuplicated { .. } => NxLossCode::IntersectionIdentityDuplicated,
        XtLoss::BodyResolutionInvalid { .. } => NxLossCode::BodyResolutionInvalid,
        XtLoss::BodyResolutionUnread { .. } => NxLossCode::BodyResolutionUnread,
        XtLoss::TopologyRecordUnresolved { .. } => NxLossCode::TopologyRecordUnresolved,
        XtLoss::TopologyShellWithheld { .. } => NxLossCode::TopologyShellWithheld,
        XtLoss::SchemaBaseUnestablished { .. } => NxLossCode::KernelSchemaBaseUnestablished,
        XtLoss::SchemaFieldListsAssumed { .. } => NxLossCode::KernelSchemaFieldsAssumed,
        XtLoss::CarrierBlendSubtypeAssumed { .. } => NxLossCode::CarrierBlendSubtypeAssumed,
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
        XtLoss::ChartParametersAssumed { .. } => NxLossCode::IntersectionChartParametersAssumed,
        XtLoss::ChartTrimBounded { .. } => NxLossCode::IntersectionChartTrimBoundAssumed,
        XtLoss::PcurveDomainExtended { .. } => NxLossCode::CarrierLinearPcurveExtensionAssumed,
    };
    stream_note(code, fact.stream(), fact)
}

/// The losses of the unresolved XT attribute facts of one decode.
///
/// Facts aggregate into one note per code: field values that do not resolve,
/// topology attribute lists that do not transfer, and declarations or records
/// that do not resolve.
pub(crate) fn attribute_fact_losses(
    facts: &[(usize, cadmpeg_parasolid::xt::attribute::AttributeUnresolved)],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use cadmpeg_parasolid::xt::attribute::AttributeUnresolved;
    let mut values = 0_usize;
    let mut lists = 0_usize;
    let mut records = 0_usize;
    for (_, fact) in facts {
        match fact {
            AttributeUnresolved::ValueUnresolved { .. } => values += 1,
            AttributeUnresolved::ListUnresolved { .. } => lists += 1,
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

    /// Value-level golden: the stable string form of every code, pinned.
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
                "topology.fin-pcurve-incidence-assumed",
                "topology.fin-pcurve-rejected",
                "topology.edge-interval-reanchored",
                "topology.edge-interval-off-chart",
                "topology.edge-interval-dropped",
                "carrier.blend-subtype-assumed",
                "carrier.blend-section-order-assumed",
                "carrier.linear-pcurve-extension-assumed",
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
                "intersection.cache-tolerance-unverified",
                "intersection.records-opaque",
                "intersection.identity-duplicated",
                "intersection.record-unresolved",
                "intersection.pcurve-completion-bounded",
                "intersection.pcurve-completion-unresolved",
                "geometry.adaptive-work-bounded",
                "deltas.selection-unresolved",
                "history.sub-body-composition-unresolved",
                "history.plain-images-withheld",
                "attribute.value-unresolved",
                "attribute.list-unresolved",
                "attribute.record-unresolved",
                "feature.suppression-unresolved",
                "configuration.state-unresolved",
                "expression.parameter-incomplete",
                "feature.native-kind-retained",
                "feature.native-value-omitted",
                "feature.family-construction-unresolved",
                "feature.output-lineage-incomplete",
                "feature.construction-incomplete",
                "feature.combine-tool-disposition-unresolved",
                "sketch.native-semantics",
                "container.offset-store-control-untyped",
                "container.stream-opaque",
                "container.noncanonical",
                "stream.non-parasolid-omitted",
                "assembly.components-external",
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
                "topology.wire-not-transferred",
                "topology.coedge-curve-unresolved",
                "geometry.pcurve-not-transferred",
                "source.scan-bounded",
                "native.record-identity-bounded",
                "container.display-jt-arithmetic-lane-bounded",
                "carrier.display-jt-tessellations-dropped",
                "sketch.design-unprojected",
                "expression.parameter-unnamed",
                "body.resolution-invalid",
                "body.resolution-unread",
                "feature.recognition-tolerance-floor",
                "history.name-merged-from-groups",
                "history.stored-state-unread",
            ]
        );
    }

    /// The unread-family fact maps to its typed code and names the family.
    #[test]
    fn primary_family_unread_names_the_family_and_count() {
        let note = super::xt_loss(&cadmpeg_parasolid::xt::issue::XtLoss::PrimaryFamilyUnread {
            stream: 2,
            kind: 10,
            count: 3,
        });
        assert_eq!(
            note.code.local_code(),
            "topology.primary-family-unread",
            "{note:?}"
        );
        assert!(note.message.contains("3 ASSEMBLY (10)"), "{}", note.message);
        assert!(
            note.message.contains("no neutral transfer"),
            "{}",
            note.message
        );
        let unnamed = super::xt_loss(&cadmpeg_parasolid::xt::issue::XtLoss::PrimaryFamilyUnread {
            stream: 0,
            kind: 999,
            count: 1,
        });
        assert!(
            unnamed.message.contains("node type 999"),
            "{}",
            unnamed.message
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            NxLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in NxLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert!(note.provenance.is_none());
        }
    }

    /// The NX codes of a reading that departs from the file pin a strict floor,
    /// Warning (`siemens_nx.md` §10).
    #[test]
    fn only_an_invalid_resolution_and_a_noncanonical_container_pin_a_strict_floor() {
        for code in NxLossCode::ALL {
            let floor = match code {
                NxLossCode::BodyResolutionInvalid | NxLossCode::ContainerNoncanonical => {
                    Some(cadmpeg_ir::report::Severity::Warning)
                }
                _ => None,
            };
            assert_eq!(code.kind().strict_floor(), floor, "{}", code.code());
        }
    }

    /// Each shared fact maps to the NX code that names its reading.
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
                    count: 2,
                },
                NxLossCode::EdgeIntervalReanchored,
            ),
            (
                XtLoss::EdgeIntervalOffChart {
                    stream: 1,
                    count: 2,
                    gap: 0.5,
                },
                NxLossCode::EdgeIntervalOffChart,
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

    /// Every unresolved attribute declaration or record counts toward one
    /// `attribute.record-unresolved` loss.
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
