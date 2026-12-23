// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for standalone transmit-file decoding and writing.
//!
//! Every fallback, assumption, and drop the reader and the writer report carries a code from
//! [`XtLossCode`]. The `family.detail` string is the contract; the message is
//! per-instance prose. [`XtLossCode::note`] is the single construction path
//! for a [`LossNote`] in this crate.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy},
    Severity,
};
use cadmpeg_parasolid::xt::driver::XtStats;
use cadmpeg_parasolid::xt::issue::{
    completion_bound_facts, exhausted_phases, XtLoss, XtProjectIssue,
};
use cadmpeg_parasolid::xt::transfer::assembly::{
    AssemblyIssue, AssumedCause, RootReading, UnplacedCause, TRANSFERRED_FAMILIES,
};

const NAMESPACE: LossNamespace<'static> = match LossNamespace::new("xt") {
    Ok(namespace) => namespace,
    Err(_) => panic!("reserved codec namespace"),
};

/// A stable, machine-readable identifier for one transmit-file transfer loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum XtLossCode {
    /// The preamble states no stream form; the stream is read as neutral
    /// binary because it opens with the transmit signature.
    HeaderFormatUndeclared,
    /// A preamble line is neither a section line nor a `KEY=value;` line.
    HeaderMetadataNoncanonical,
    /// The stream framed but decoded no surfaces, points, or faces.
    GeometryFramedWithoutCarriers,
    /// A framed node family has no neutral transfer.
    GeometryFamilyNotTransferred,
    /// A carrier record states values that construct no neutral carrier.
    GeometryCarrierNotTransferred,
    /// A carrier transfers under an assumption about an undocumented value.
    GeometryCarrierAssumed,
    /// A surface curve has no serialized parameter-space carrier.
    GeometryPcurveNotTransferred,
    /// A bounded geometry completion phase stopped at its work limit.
    GeometryCompletionBudgetExhausted,
    /// Intersection pcurve completion ended without a certified
    /// parameterization within its work limits.
    GeometryPcurveCompletionUnresolved,
    /// Topology, wire, or coedge-local material has no neutral transfer.
    TopologyNotTransferred,
    /// The stream holds FACE records, and no face of it is emitted.
    TopologyFacesNotEmitted,
    /// A FIN pcurve attaches without an evaluated edge-vertex incidence.
    TopologyFinPcurveIncidenceAssumed,
    /// A FIN pcurve whose ends miss its curved edge's vertices does not attach.
    TopologyFinPcurveRejected,
    /// An edge whose trim limits miss its vertices takes the range that the
    /// vertices give on its curve.
    TopologyEdgeIntervalReanchored,
    /// An edge keeps trim limits that evaluate to the points of an
    /// intersection chart closest to vertices off that chart.
    TopologyEdgeIntervalOffChart,
    /// An edge keeps its curve without the trim limits that no reading binds.
    TopologyEdgeIntervalDropped,
    /// The schema declares a base whose field lists are unestablished.
    KernelSchemaBaseUnestablished,
    /// A direct schema frames with the field lists of an established schema.
    KernelSchemaFieldsAssumed,
    /// The Parasolid kernel layer is recovered without a verified dialect.
    SourceKernelDialectUnverified,
    /// Two classified layers collide on one dialect key.
    SourceDialectLayerCollision,
    /// A text stream stops before its terminator; the later nodes are not
    /// transferred.
    SourceTextStreamStopped,
    /// A bare-binary stream does not convert to the neutral-binary form; its
    /// nodes are not transferred.
    SourceBareStreamUnframed,
    /// A text token reads with an encoding that the text form does not
    /// settle.
    KernelTextReadingAssumed,
    /// An XT attribute row or field does not resolve.
    MetadataAttributeUnresolved,
    /// An INSTANCE record places no occurrence.
    AssemblyInstanceUnplaced,
    /// An INSTANCE placement keeps a value under an assumption.
    AssemblyPlacementAssumed,
    /// A root ASSEMBLY whose INSTANCEs each place a distinct BODY by the
    /// identity reads as a root part that holds those bodies.
    AssemblyRootPartAssumed,
    /// A root ASSEMBLY whose one INSTANCE places its part by a TRANSFORM reads
    /// as the root occurrence of that part at that placement.
    AssemblyRootPlacementAssumed,
    /// The leading INSTANCEs of an ASSEMBLY each place a BODY by the identity,
    /// each BODY placed by no other INSTANCE, and read as bodies of the
    /// ASSEMBLY's part.
    AssemblyPartBodiesAssumed,
    /// A held BODY stores a `res_linear` that states no linear precision.
    BodyResolutionInvalid,
    /// No `res_linear` is read for a held BODY.
    BodyResolutionUnread,
    /// The writer states a procedural carrier as its solved cache, so the
    /// construction that defines the carrier is not written.
    WriterProceduralReducedToCarrier,
    /// The writer omits a carrier that no topology references and that has no
    /// XT record family.
    WriterUnreferencedCarrierOmitted,
    /// The writer omits a parameter-space curve use with no B-spline form from
    /// a coedge whose edge states a 3D curve.
    WriterPcurveOmitted,
    /// The writer states no INSTANCE or ASSEMBLY for an occurrence.
    WriterOccurrenceOmitted,
    /// The writer states an occurrence under an assumption.
    WriterOccurrenceAssumed,
    /// The writer states an occurrence of an external or unresolved prototype
    /// as an INSTANCE of an empty ASSEMBLY, without the document reference.
    WriterPrototypeReferenceOmitted,
    /// The writer states no name of an occurrence, definition, body, or face,
    /// and no occurrence visibility.
    WriterNamesOmitted,
    /// The writer states no part record, so the stream omits every product
    /// definition.
    WriterProductDefinitionOmitted,
    /// The writer states a blend radius with the sign of its first support's
    /// offset side.
    WriterBlendRadiusSignRestated,
    /// The writer omits a body with no B-Rep region, or a body whose every
    /// face it omits.
    WriterBodyOmitted,
    /// The writer states an edge on a degenerate curve with no curve.
    WriterDegenerateCurveOmitted,
    /// The writer states a procedural edge carrier as its solved cache, and
    /// the reader drops the edge interval on that B-curve.
    WriterEdgeIntervalDropped,
    /// The writer states no MESH record for a tessellation.
    WriterTessellationOmitted,
    /// The writer states a tessellation as a MESH record that holds no
    /// field for one of its properties.
    WriterMeshDetailOmitted,
    /// The writer states a mesh body, or a solid body that loses a face, with
    /// the kind its faces give a reader in place of its source kind.
    WriterBodyKindRestated,
    /// The writer states an open or non-manifold mesh as a loopless face.
    WriterOpenMeshAssumed,
    /// The writer states the sample index as the parameter of a polyline
    /// curve with no source parameters.
    WriterPolylineParameterAssumed,
    /// The writer omits a parameter-space curve use whose ends miss the edge
    /// vertices beyond the reader's endpoint allowance.
    WriterPcurveEndsUnreached,
    /// The writer states a linear sweep whose sweep vector is not a unit
    /// vector with the unit direction, and scales the sweep parameter of the
    /// parameter-space curves on the surface by the vector length.
    WriterSweepVectorRestated,
    /// The writer states an offset that ends its B-spline support at the knot
    /// rectangle as an offset that continues the support linearly outside it.
    WriterOffsetExtensionRestated,
    /// The writer omits a face whose surface is opaque or whose construction
    /// names an opaque carrier.
    WriterFaceOmitted,
    /// The writer states an edge whose curve is opaque or whose construction
    /// names an opaque carrier with no curve.
    WriterEdgeCurveOmitted,
    /// The writer states a polar parameter-space curve as a B-curve fitted on
    /// the same parameter.
    WriterPcurveFitted,
    /// The writer states an edge with no interval on a degree-1 B-curve whose
    /// domain ends are not the edge vertices, and the reader reads the
    /// interval that the vertices give.
    WriterEdgeIntervalFromVertices,
}

impl XtLossCode {
    /// Every code, in declaration order.
    #[cfg(test)]
    pub(crate) const ALL: &'static [Self] = &[
        Self::HeaderFormatUndeclared,
        Self::HeaderMetadataNoncanonical,
        Self::GeometryFramedWithoutCarriers,
        Self::GeometryFamilyNotTransferred,
        Self::GeometryCarrierNotTransferred,
        Self::GeometryCarrierAssumed,
        Self::GeometryPcurveNotTransferred,
        Self::GeometryCompletionBudgetExhausted,
        Self::GeometryPcurveCompletionUnresolved,
        Self::TopologyNotTransferred,
        Self::TopologyFacesNotEmitted,
        Self::TopologyFinPcurveIncidenceAssumed,
        Self::TopologyFinPcurveRejected,
        Self::TopologyEdgeIntervalReanchored,
        Self::TopologyEdgeIntervalOffChart,
        Self::TopologyEdgeIntervalDropped,
        Self::KernelSchemaBaseUnestablished,
        Self::KernelSchemaFieldsAssumed,
        Self::SourceKernelDialectUnverified,
        Self::SourceDialectLayerCollision,
        Self::SourceTextStreamStopped,
        Self::SourceBareStreamUnframed,
        Self::KernelTextReadingAssumed,
        Self::MetadataAttributeUnresolved,
        Self::AssemblyInstanceUnplaced,
        Self::AssemblyPlacementAssumed,
        Self::AssemblyRootPartAssumed,
        Self::AssemblyRootPlacementAssumed,
        Self::AssemblyPartBodiesAssumed,
        Self::BodyResolutionInvalid,
        Self::BodyResolutionUnread,
        Self::WriterProceduralReducedToCarrier,
        Self::WriterUnreferencedCarrierOmitted,
        Self::WriterPcurveOmitted,
        Self::WriterOccurrenceOmitted,
        Self::WriterOccurrenceAssumed,
        Self::WriterPrototypeReferenceOmitted,
        Self::WriterNamesOmitted,
        Self::WriterProductDefinitionOmitted,
        Self::WriterBlendRadiusSignRestated,
        Self::WriterBodyOmitted,
        Self::WriterDegenerateCurveOmitted,
        Self::WriterEdgeIntervalDropped,
        Self::WriterTessellationOmitted,
        Self::WriterMeshDetailOmitted,
        Self::WriterBodyKindRestated,
        Self::WriterOpenMeshAssumed,
        Self::WriterPolylineParameterAssumed,
        Self::WriterPcurveEndsUnreached,
        Self::WriterSweepVectorRestated,
        Self::WriterOffsetExtensionRestated,
        Self::WriterFaceOmitted,
        Self::WriterEdgeCurveOmitted,
        Self::WriterPcurveFitted,
        Self::WriterEdgeIntervalFromVertices,
    ];

    /// The stable string identifier. This is the gating contract.
    const fn code(self) -> &'static str {
        match self {
            Self::HeaderFormatUndeclared => "header.format-undeclared",
            Self::HeaderMetadataNoncanonical => "header.metadata-noncanonical",
            Self::GeometryFramedWithoutCarriers => "geometry.framed-without-carriers",
            Self::GeometryFamilyNotTransferred => "geometry.family-not-transferred",
            Self::GeometryCarrierNotTransferred => "geometry.carrier-not-transferred",
            Self::GeometryCarrierAssumed => "geometry.carrier-assumed",
            Self::GeometryPcurveNotTransferred => "geometry.pcurve-not-transferred",
            Self::GeometryCompletionBudgetExhausted => "geometry.completion-budget-exhausted",
            Self::GeometryPcurveCompletionUnresolved => "geometry.pcurve-completion-unresolved",
            Self::TopologyNotTransferred => "topology.not-transferred",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
            Self::TopologyFinPcurveIncidenceAssumed => "topology.fin-pcurve-incidence-assumed",
            Self::TopologyFinPcurveRejected => "topology.fin-pcurve-rejected",
            Self::TopologyEdgeIntervalReanchored => "topology.edge-interval-reanchored",
            Self::TopologyEdgeIntervalOffChart => "topology.edge-interval-off-chart",
            Self::TopologyEdgeIntervalDropped => "topology.edge-interval-dropped",
            Self::KernelSchemaBaseUnestablished => "kernel.schema-base-unestablished",
            Self::KernelSchemaFieldsAssumed => "kernel.schema-fields-assumed",
            Self::SourceKernelDialectUnverified => "source.kernel-dialect-unverified",
            Self::SourceDialectLayerCollision => "source.dialect-layer-collision",
            Self::SourceTextStreamStopped => "source.text-stream-stopped",
            Self::SourceBareStreamUnframed => "source.bare-stream-unframed",
            Self::KernelTextReadingAssumed => "kernel.text-reading-assumed",
            Self::MetadataAttributeUnresolved => "metadata.attribute-unresolved",
            Self::AssemblyInstanceUnplaced => "assembly.instance-unplaced",
            Self::AssemblyPlacementAssumed => "assembly.placement-assumed",
            Self::AssemblyRootPartAssumed => "assembly.root-part-assumed",
            Self::AssemblyRootPlacementAssumed => "assembly.root-placement-assumed",
            Self::AssemblyPartBodiesAssumed => "assembly.part-bodies-assumed",
            Self::BodyResolutionInvalid => "body.resolution-invalid",
            Self::BodyResolutionUnread => "body.resolution-unread",
            Self::WriterProceduralReducedToCarrier => "writer.procedural-reduced-to-carrier",
            Self::WriterUnreferencedCarrierOmitted => "writer.unreferenced-carrier-omitted",
            Self::WriterPcurveOmitted => "writer.pcurve-omitted",
            Self::WriterOccurrenceOmitted => "writer.occurrence-omitted",
            Self::WriterOccurrenceAssumed => "writer.occurrence-assumed",
            Self::WriterPrototypeReferenceOmitted => "writer.prototype-reference-omitted",
            Self::WriterNamesOmitted => "writer.names-omitted",
            Self::WriterProductDefinitionOmitted => "writer.product-definition-omitted",
            Self::WriterBlendRadiusSignRestated => "writer.blend-radius-sign-restated",
            Self::WriterBodyOmitted => "writer.body-omitted",
            Self::WriterDegenerateCurveOmitted => "writer.degenerate-curve-omitted",
            Self::WriterEdgeIntervalDropped => "writer.edge-interval-dropped",
            Self::WriterTessellationOmitted => "writer.tessellation-omitted",
            Self::WriterMeshDetailOmitted => "writer.mesh-detail-omitted",
            Self::WriterBodyKindRestated => "writer.body-kind-restated",
            Self::WriterOpenMeshAssumed => "writer.open-mesh-assumed",
            Self::WriterPolylineParameterAssumed => "writer.polyline-parameter-assumed",
            Self::WriterPcurveEndsUnreached => "writer.pcurve-ends-unreached",
            Self::WriterSweepVectorRestated => "writer.sweep-vector-restated",
            Self::WriterOffsetExtensionRestated => "writer.offset-extension-restated",
            Self::WriterFaceOmitted => "writer.face-omitted",
            Self::WriterEdgeCurveOmitted => "writer.edge-curve-omitted",
            Self::WriterPcurveFitted => "writer.pcurve-fitted",
            Self::WriterEdgeIntervalFromVertices => "writer.edge-interval-from-vertices",
        }
    }

    /// The severity of this loss.
    const fn severity(self) -> Severity {
        match self {
            Self::GeometryFramedWithoutCarriers => Severity::Blocking,
            Self::TopologyFacesNotEmitted => Severity::Error,
            Self::HeaderFormatUndeclared
            | Self::HeaderMetadataNoncanonical
            | Self::GeometryFamilyNotTransferred
            | Self::GeometryCarrierNotTransferred
            | Self::GeometryCarrierAssumed
            | Self::GeometryPcurveNotTransferred
            | Self::GeometryCompletionBudgetExhausted
            | Self::GeometryPcurveCompletionUnresolved
            | Self::TopologyNotTransferred
            | Self::TopologyFinPcurveIncidenceAssumed
            | Self::TopologyFinPcurveRejected
            | Self::TopologyEdgeIntervalReanchored
            | Self::TopologyEdgeIntervalOffChart
            | Self::TopologyEdgeIntervalDropped
            | Self::KernelSchemaBaseUnestablished
            | Self::KernelSchemaFieldsAssumed
            | Self::SourceKernelDialectUnverified
            | Self::SourceDialectLayerCollision
            | Self::SourceTextStreamStopped
            | Self::SourceBareStreamUnframed
            | Self::KernelTextReadingAssumed
            | Self::MetadataAttributeUnresolved
            | Self::AssemblyInstanceUnplaced
            | Self::AssemblyPlacementAssumed
            | Self::AssemblyRootPartAssumed
            | Self::AssemblyRootPlacementAssumed
            | Self::AssemblyPartBodiesAssumed
            | Self::BodyResolutionInvalid
            | Self::BodyResolutionUnread
            | Self::WriterProceduralReducedToCarrier
            | Self::WriterUnreferencedCarrierOmitted
            | Self::WriterPcurveOmitted
            | Self::WriterOccurrenceOmitted
            | Self::WriterOccurrenceAssumed
            | Self::WriterPrototypeReferenceOmitted
            | Self::WriterNamesOmitted
            | Self::WriterProductDefinitionOmitted
            | Self::WriterBlendRadiusSignRestated
            | Self::WriterBodyOmitted
            | Self::WriterDegenerateCurveOmitted
            | Self::WriterEdgeIntervalDropped
            | Self::WriterTessellationOmitted
            | Self::WriterMeshDetailOmitted
            | Self::WriterBodyKindRestated
            | Self::WriterOpenMeshAssumed
            | Self::WriterPolylineParameterAssumed
            | Self::WriterPcurveEndsUnreached
            | Self::WriterSweepVectorRestated
            | Self::WriterOffsetExtensionRestated
            | Self::WriterFaceOmitted
            | Self::WriterEdgeCurveOmitted
            | Self::WriterPcurveFitted
            | Self::WriterEdgeIntervalFromVertices => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::HeaderFormatUndeclared
            | Self::HeaderMetadataNoncanonical
            | Self::SourceDialectLayerCollision => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::SourceKernelDialectUnverified
            | Self::KernelSchemaFieldsAssumed
            | Self::KernelTextReadingAssumed => LossTaxonomy::SourceDialectUnverified,
            Self::GeometryFramedWithoutCarriers
            | Self::GeometryFamilyNotTransferred
            | Self::GeometryCarrierNotTransferred
            | Self::GeometryCarrierAssumed
            | Self::GeometryPcurveNotTransferred
            | Self::GeometryCompletionBudgetExhausted
            | Self::GeometryPcurveCompletionUnresolved
            | Self::TopologyNotTransferred
            | Self::TopologyFacesNotEmitted
            | Self::TopologyFinPcurveIncidenceAssumed
            | Self::TopologyFinPcurveRejected
            | Self::TopologyEdgeIntervalReanchored
            | Self::TopologyEdgeIntervalOffChart
            | Self::TopologyEdgeIntervalDropped
            | Self::KernelSchemaBaseUnestablished
            | Self::SourceTextStreamStopped
            | Self::SourceBareStreamUnframed
            | Self::MetadataAttributeUnresolved
            | Self::WriterUnreferencedCarrierOmitted
            | Self::WriterPcurveOmitted
            | Self::WriterBodyOmitted
            | Self::WriterDegenerateCurveOmitted
            | Self::WriterEdgeIntervalDropped
            | Self::WriterTessellationOmitted
            | Self::WriterMeshDetailOmitted
            | Self::WriterPolylineParameterAssumed
            | Self::WriterPcurveEndsUnreached
            | Self::WriterFaceOmitted
            | Self::WriterEdgeCurveOmitted
            | Self::WriterPcurveFitted
            | Self::WriterEdgeIntervalFromVertices => LossTaxonomy::GeometryNotTransferred,
            Self::AssemblyInstanceUnplaced
            | Self::AssemblyPlacementAssumed
            | Self::AssemblyRootPartAssumed
            | Self::AssemblyRootPlacementAssumed
            | Self::AssemblyPartBodiesAssumed
            | Self::WriterOccurrenceOmitted
            | Self::WriterOccurrenceAssumed
            | Self::WriterPrototypeReferenceOmitted
            | Self::WriterProductDefinitionOmitted => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
            Self::WriterProceduralReducedToCarrier
            | Self::WriterBlendRadiusSignRestated
            | Self::WriterSweepVectorRestated
            | Self::WriterOffsetExtensionRestated => LossTaxonomy::ProceduralReduced,
            Self::WriterNamesOmitted => LossTaxonomy::MetadataNotTransferred,
            Self::BodyResolutionInvalid => LossTaxonomy::SourceTopologyInvalid,
            Self::BodyResolutionUnread => LossTaxonomy::DecodeDiagnostic,
            Self::WriterBodyKindRestated | Self::WriterOpenMeshAssumed => {
                LossTaxonomy::TopologyGaugeSubstituted
            }
        }
    }

    /// Namespaced [`LossKind`] for this local code.
    pub(crate) fn kind(self) -> LossKind {
        LossKind::namespaced(NAMESPACE, self.code(), self.shared_taxonomy())
    }

    /// Build a [`LossNote`] for this code with the given per-instance message.
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

/// The loss text of one record or span the decode gives up.
pub(crate) fn give_up_note(fact: &XtLoss) -> LossNote {
    xt_loss(fact).unwrap_or_else(|| {
        XtLossCode::TopologyNotTransferred.note(format!("the decode gives up {fact:?}"))
    })
}

/// Maps one shared decode fact to the transmit-file loss vocabulary.
pub(crate) fn xt_loss(fact: &XtLoss) -> Option<LossNote> {
    use XtLossCode as Code;
    if !fact.states_loss() {
        return None;
    }
    let code = match fact {
        XtLoss::PrimaryFamilyUnread { kind, .. } if TRANSFERRED_FAMILIES.contains(kind) => {
            return None
        }
        XtLoss::PrimaryEdgeUnresolved { .. }
        | XtLoss::PrimaryNodeUnresolved { .. }
        | XtLoss::PrimaryFramingStopped { .. }
        | XtLoss::TopologyRecordUnresolved { .. }
        | XtLoss::TopologyShellWithheld { .. }
        | XtLoss::WireTopologyNotTransferred { .. }
        | XtLoss::CoedgeCurveUnresolved { .. }
        | XtLoss::CoedgeCurveOwnerAbsent { .. }
        | XtLoss::CoedgeCurveIntervalDegenerate { .. } => Code::TopologyNotTransferred,
        XtLoss::IntersectionRecordUnresolved { .. }
        | XtLoss::IntersectionIdentityDuplicated { .. }
        | XtLoss::CarrierMeshNotTransferred { .. }
        | XtLoss::CarrierPolylineNotTransferred { .. } => Code::GeometryCarrierNotTransferred,
        XtLoss::BodyResolutionInvalid { .. } => Code::BodyResolutionInvalid,
        XtLoss::BodyResolutionUnread { .. } => Code::BodyResolutionUnread,
        XtLoss::PrimaryFamilyUnread { .. } => Code::GeometryFamilyNotTransferred,
        XtLoss::SchemaBaseUnestablished { .. } => Code::KernelSchemaBaseUnestablished,
        XtLoss::SchemaFieldListsAssumed { .. } => Code::KernelSchemaFieldsAssumed,
        XtLoss::CarrierBlendSubtypeAssumed { .. }
        | XtLoss::CarrierSpunFrameAssumed { .. }
        | XtLoss::CarrierMeshReceiveAssumed { .. }
        | XtLoss::CarrierPolylineParameterAssumed { .. }
        | XtLoss::IntersectionSeamArcAssumed { .. }
        | XtLoss::IntersectionChartCountAssumed { .. }
        | XtLoss::IntersectionTerminatorChordAssumed { .. }
        | XtLoss::IntersectionLimitAbsent { .. }
        | XtLoss::IntersectionOffEdgeBoundaryAssumed { .. }
        | XtLoss::CarrierBlendSectionOrderAssumed { .. }
        | XtLoss::ChartTrimBounded { .. }
        | XtLoss::PcurveDomainExtended { .. } => Code::GeometryCarrierAssumed,
        XtLoss::SurfaceCurveUnserialized { .. }
        | XtLoss::SurfaceCurveParametersUnconverted { .. } => Code::GeometryPcurveNotTransferred,
        XtLoss::IntersectionCacheToleranceUnverified { .. } => {
            Code::GeometryCompletionBudgetExhausted
        }
        XtLoss::FinPcurveIncidenceAssumed { .. } => Code::TopologyFinPcurveIncidenceAssumed,
        XtLoss::FinPcurveRejected { .. } => Code::TopologyFinPcurveRejected,
        XtLoss::EdgeIntervalReanchored { .. } => Code::TopologyEdgeIntervalReanchored,
        XtLoss::EdgeIntervalOffChart { .. } => Code::TopologyEdgeIntervalOffChart,
        XtLoss::EdgeIntervalDropped { .. } => Code::TopologyEdgeIntervalDropped,
    };
    Some(code.note(fact.to_string()))
}

/// Maps one assembly transfer decision to the transmit-file loss vocabulary.
pub(crate) fn assembly_loss(issue: &AssemblyIssue) -> LossNote {
    match issue {
        AssemblyIssue::RootAssumed {
            offset, reading, ..
        } => match reading {
            RootReading::Part => XtLossCode::AssemblyRootPartAssumed.note(format!(
                "root ASSEMBLY at stream byte {offset} places its BODY(s) by the identity and reads \
                 as a root part that holds them"
            )),
            RootReading::Placement => XtLossCode::AssemblyRootPlacementAssumed.note(format!(
                "root ASSEMBLY at stream byte {offset} places one part by a TRANSFORM and reads \
                 as the root occurrence of that part at that placement"
            )),
        },
        AssemblyIssue::PartBodiesAssumed {
            offset, instances, ..
        } => XtLossCode::AssemblyPartBodiesAssumed.note(format!(
            "ASSEMBLY at stream byte {offset} leads its INSTANCE chain with {instances} \
             INSTANCE(s) that each place a BODY by the identity, each BODY placed by no other \
             INSTANCE; the BODYs read as bodies of the ASSEMBLY's part"
        )),
        AssemblyIssue::Unplaced { offset, cause, .. } => {
            let reason = match cause {
                UnplacedCause::PartNull => "its part pointer is null".to_owned(),
                UnplacedCause::PartUnresolved(part) => {
                    format!("its part {part} names neither a BODY nor an ASSEMBLY")
                }
                UnplacedCause::BodyNotTransferred(part) => {
                    format!("its part BODY {part} has no neutral body")
                }
                UnplacedCause::TransformUnresolved(transform) => {
                    format!("its transform {transform} names no TRANSFORM record")
                }
                UnplacedCause::TransformRefused(cause) => format!("its TRANSFORM {cause}"),
                UnplacedCause::AssemblyUnreached => {
                    "its owning assembly has no placed occurrence".to_owned()
                }
                UnplacedCause::Cycle(part) => {
                    format!("its part ASSEMBLY {part} already encloses the instance")
                }
                UnplacedCause::DepthLimit => {
                    "its occurrence path reaches the decode recursion limit".to_owned()
                }
            };
            XtLossCode::AssemblyInstanceUnplaced.note(format!(
                "INSTANCE at stream byte {offset} places no occurrence: {reason}"
            ))
        }
        AssemblyIssue::Assumed { offset, cause, .. } => {
            let reason = match cause {
                AssumedCause::Scale(scale) => {
                    format!("its TRANSFORM scale {scale} is applied as scale · R · p + t")
                }
                AssumedCause::Perspective(vector) => format!(
                    "its TRANSFORM perspective vector {vector:?} is dropped and the affine part \
                     is kept"
                ),
                AssumedCause::InstanceType(kind) => {
                    format!("its type {kind} is placed as type 1")
                }
            };
            XtLossCode::AssemblyPlacementAssumed.note(format!(
                "INSTANCE at stream byte {offset} is placed by assumption: {reason}"
            ))
        }
    }
}

/// Maps one shared projection decision to the transmit-file loss vocabulary.
pub(crate) fn project_issue_loss(issue: &XtProjectIssue) -> LossNote {
    let code = match issue {
        XtProjectIssue::FacesNotEmitted { .. } => XtLossCode::TopologyFacesNotEmitted,
        _ => XtLossCode::TopologyNotTransferred,
    };
    code.note(issue.to_string())
}

/// The losses for the bounded geometry phases that stopped at their limits
/// and for the intersection lanes geometric completion left incomplete.
pub(crate) fn completion_losses(ir: &CadIr, stats: &XtStats) -> Vec<LossNote> {
    let completion = &stats.completion;
    let facts = completion_bound_facts(
        ir,
        completion,
        &stats.lane_attempts,
        stats.adaptive_geometry_exhausted,
    );
    let mut stopped = exhausted_phases(completion, stats.adaptive_geometry_exhausted);
    if stopped.is_empty() && facts.reports_bounded_completion() {
        stopped.push("opposite-chart transfer lane slices");
    }
    let mut losses = Vec::new();
    if !stopped.is_empty() {
        let lanes = if facts.reports_bounded_completion() {
            format!(
                "; {} intersection pcurve lane(s) stopped at a work limit",
                facts.budget_stopped_lanes
            )
        } else {
            String::new()
        };
        losses.push(XtLossCode::GeometryCompletionBudgetExhausted.note(format!(
            "{} stopped at the work limit before every carrier completed{lanes}",
            stopped.join(", ")
        )));
    }
    if facts.reports_unresolved_completion() {
        losses.push(XtLossCode::GeometryPcurveCompletionUnresolved.note(format!(
            "{} intersection pcurve lane(s) have no certified parameterization: {}",
            facts.geometry_unresolved_count(),
            facts.unresolved_causes()
        )));
    }
    losses
}

#[cfg(test)]
mod tests;
