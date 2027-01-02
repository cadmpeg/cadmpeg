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
use cadmpeg_parasolid::xt::issue::{self, XtCompletionLoss, XtLoss, XtProjectIssue};
use cadmpeg_parasolid::xt::transfer::assembly::{
    AssemblyIssue, AssumedCause, RootReading, UnplacedCause, TRANSFERRED_FAMILIES,
};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("xt");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum XtLossCode {
    HeaderFormatUndeclared,
    HeaderMetadataNoncanonical,
    GeometryFramedWithoutCarriers,
    GeometryFamilyNotTransferred,
    GeometryCarrierNotTransferred,
    GeometryCarrierAssumed,
    GeometryPcurveNotTransferred,
    GeometryCompletionBudgetExhausted,
    GeometryPcurveCompletionUnresolved,
    SurfaceTorusSheetUnresolved,
    SurfaceTorusSheetAssumed,
    TopologyNotTransferred,
    TopologyFacesNotEmitted,
    TopologyFinPcurveIncidenceAssumed,
    TopologyFinPcurveRejected,
    TopologyEdgeIntervalReanchored,
    TopologyEdgeIntervalOffChart,
    TopologyEdgeIntervalDropped,
    TopologyEdgeIntervalCurveAbsent,
    TopologyEdgeIntervalUnresolved,
    TopologyRingEdgeStartConflict,
    TopologyPcurveIntervalDropped,
    KernelSchemaBaseUnestablished,
    KernelSchemaFieldsAssumed,
    SourceKernelDialectUnverified,
    SourceTextStreamStopped,
    SourceBareStreamUnframed,
    SourceUserFieldsNotTransferred,
    SourceNonTransmitGuise,
    KernelTextReadingAssumed,
    MetadataAttributeUnresolved,
    MetadataAttributeTextNonUtf8,
    AssemblyInstanceUnplaced,
    AssemblyPlacementAssumed,
    AssemblyRootPartAssumed,
    AssemblyRootPlacementAssumed,
    AssemblyPartBodiesAssumed,
    BodyResolutionInvalid,
    BodyResolutionUnread,
    WriterProceduralReducedToCarrier,
    WriterUnreferencedCarrierOmitted,
    WriterPcurveOmitted,
    WriterOccurrenceOmitted,
    WriterOccurrenceAssumed,
    WriterPrototypeReferenceOmitted,
    WriterNamesOmitted,
    WriterProductDefinitionOmitted,
    WriterBlendRadiusSignRestated,
    WriterBodyOmitted,
    WriterDegenerateCurveOmitted,
    WriterEdgeIntervalDropped,
    WriterTessellationOmitted,
    WriterMeshDetailOmitted,
    WriterBodyKindRestated,
    WriterOpenMeshAssumed,
    WriterPolylineParameterAssumed,
    WriterPcurveEndsUnreached,
    WriterSweepVectorRestated,
    WriterOffsetExtensionRestated,
    WriterFaceOmitted,
    WriterEdgeCurveOmitted,
    WriterPcurveFitted,
    WriterCurveFitted,
    WriterEdgeIntervalFromVertices,
}

impl XtLossCode {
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
        Self::SurfaceTorusSheetUnresolved,
        Self::SurfaceTorusSheetAssumed,
        Self::TopologyNotTransferred,
        Self::TopologyFacesNotEmitted,
        Self::TopologyFinPcurveIncidenceAssumed,
        Self::TopologyFinPcurveRejected,
        Self::TopologyEdgeIntervalReanchored,
        Self::TopologyEdgeIntervalOffChart,
        Self::TopologyEdgeIntervalDropped,
        Self::TopologyEdgeIntervalCurveAbsent,
        Self::TopologyEdgeIntervalUnresolved,
        Self::TopologyRingEdgeStartConflict,
        Self::TopologyPcurveIntervalDropped,
        Self::KernelSchemaBaseUnestablished,
        Self::KernelSchemaFieldsAssumed,
        Self::SourceKernelDialectUnverified,
        Self::SourceTextStreamStopped,
        Self::SourceBareStreamUnframed,
        Self::SourceUserFieldsNotTransferred,
        Self::SourceNonTransmitGuise,
        Self::KernelTextReadingAssumed,
        Self::MetadataAttributeUnresolved,
        Self::MetadataAttributeTextNonUtf8,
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
        Self::WriterCurveFitted,
        Self::WriterEdgeIntervalFromVertices,
    ];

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
            Self::SurfaceTorusSheetUnresolved => "surface.torus-sheet-unresolved",
            Self::SurfaceTorusSheetAssumed => "surface.torus-sheet-assumed",
            Self::TopologyNotTransferred => "topology.not-transferred",
            Self::TopologyFacesNotEmitted => "topology.faces-not-emitted",
            Self::TopologyFinPcurveIncidenceAssumed => "topology.fin-pcurve-incidence-assumed",
            Self::TopologyFinPcurveRejected => "topology.fin-pcurve-rejected",
            Self::TopologyEdgeIntervalReanchored => "topology.edge-interval-reanchored",
            Self::TopologyEdgeIntervalOffChart => "topology.edge-interval-off-chart",
            Self::TopologyEdgeIntervalDropped => "topology.edge-interval-dropped",
            Self::TopologyEdgeIntervalCurveAbsent => "topology.edge-interval-curve-absent",
            Self::TopologyEdgeIntervalUnresolved => "topology.edge-interval-unresolved",
            Self::TopologyRingEdgeStartConflict => "topology.ring-edge-start-conflict",
            Self::TopologyPcurveIntervalDropped => "topology.pcurve-interval-dropped",
            Self::KernelSchemaBaseUnestablished => "kernel.schema-base-unestablished",
            Self::KernelSchemaFieldsAssumed => "kernel.schema-fields-assumed",
            Self::SourceKernelDialectUnverified => "source.kernel-dialect-unverified",
            Self::SourceTextStreamStopped => "source.text-stream-stopped",
            Self::SourceBareStreamUnframed => "source.bare-stream-unframed",
            Self::SourceUserFieldsNotTransferred => "source.user-fields-not-transferred",
            Self::SourceNonTransmitGuise => "source.non-transmit-guise",
            Self::KernelTextReadingAssumed => "kernel.text-reading-assumed",
            Self::MetadataAttributeUnresolved => "metadata.attribute-unresolved",
            Self::MetadataAttributeTextNonUtf8 => "metadata.attribute-text-non-utf8",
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
            Self::WriterCurveFitted => "writer.curve-fitted",
            Self::WriterEdgeIntervalFromVertices => "writer.edge-interval-from-vertices",
        }
    }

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
            | Self::SurfaceTorusSheetUnresolved
            | Self::SurfaceTorusSheetAssumed
            | Self::TopologyNotTransferred
            | Self::TopologyFinPcurveIncidenceAssumed
            | Self::TopologyFinPcurveRejected
            | Self::TopologyEdgeIntervalReanchored
            | Self::TopologyEdgeIntervalOffChart
            | Self::TopologyEdgeIntervalDropped
            | Self::TopologyEdgeIntervalCurveAbsent
            | Self::TopologyEdgeIntervalUnresolved
            | Self::TopologyRingEdgeStartConflict
            | Self::TopologyPcurveIntervalDropped
            | Self::KernelSchemaBaseUnestablished
            | Self::KernelSchemaFieldsAssumed
            | Self::SourceKernelDialectUnverified
            | Self::SourceTextStreamStopped
            | Self::SourceBareStreamUnframed
            | Self::SourceUserFieldsNotTransferred
            | Self::SourceNonTransmitGuise
            | Self::KernelTextReadingAssumed
            | Self::MetadataAttributeUnresolved
            | Self::MetadataAttributeTextNonUtf8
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
            | Self::WriterCurveFitted
            | Self::WriterEdgeIntervalFromVertices => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::HeaderFormatUndeclared
            | Self::HeaderMetadataNoncanonical
            | Self::MetadataAttributeTextNonUtf8 => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::SourceKernelDialectUnverified
            | Self::KernelSchemaFieldsAssumed
            | Self::KernelTextReadingAssumed => LossTaxonomy::SourceDialectUnverified,
            Self::SurfaceTorusSheetAssumed => LossTaxonomy::DecodeDiagnostic,
            Self::GeometryFramedWithoutCarriers
            | Self::GeometryFamilyNotTransferred
            | Self::GeometryCarrierNotTransferred
            | Self::GeometryCarrierAssumed
            | Self::GeometryPcurveNotTransferred
            | Self::GeometryCompletionBudgetExhausted
            | Self::GeometryPcurveCompletionUnresolved
            | Self::SurfaceTorusSheetUnresolved
            | Self::TopologyNotTransferred
            | Self::TopologyFacesNotEmitted
            | Self::TopologyFinPcurveIncidenceAssumed
            | Self::TopologyFinPcurveRejected
            | Self::TopologyEdgeIntervalReanchored
            | Self::TopologyEdgeIntervalOffChart
            | Self::TopologyEdgeIntervalDropped
            | Self::TopologyEdgeIntervalCurveAbsent
            | Self::TopologyEdgeIntervalUnresolved
            | Self::TopologyRingEdgeStartConflict
            | Self::TopologyPcurveIntervalDropped
            | Self::KernelSchemaBaseUnestablished
            | Self::SourceTextStreamStopped
            | Self::SourceBareStreamUnframed
            | Self::SourceUserFieldsNotTransferred
            | Self::SourceNonTransmitGuise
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
            | Self::WriterCurveFitted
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

    pub(crate) fn kind(self) -> LossKind {
        LossKind::namespaced(NAMESPACE, self.code(), self.shared_taxonomy())
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

pub(crate) fn give_up_note(fact: &XtLoss) -> LossNote {
    xt_loss(fact).unwrap_or_else(|| {
        XtLossCode::TopologyNotTransferred.note(format!("the decode gives up {fact:?}"))
    })
}

pub(crate) fn xt_loss(fact: &XtLoss) -> Option<LossNote> {
    use XtLossCode as Code;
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
        | XtLoss::CarrierSurfaceProfileUnresolved { .. }
        | XtLoss::CarrierReferenceNull { .. }
        | XtLoss::CarrierPolylineNotTransferred { .. } => Code::GeometryCarrierNotTransferred,
        XtLoss::BodyResolutionInvalid { .. } => Code::BodyResolutionInvalid,
        XtLoss::BodyResolutionUnread { .. } => Code::BodyResolutionUnread,
        XtLoss::PrimaryUserFieldsUnread { .. } => Code::SourceUserFieldsNotTransferred,
        XtLoss::PrimaryFamilyUnread { .. } => Code::GeometryFamilyNotTransferred,
        XtLoss::SchemaBaseUnestablished { .. } => Code::KernelSchemaBaseUnestablished,
        XtLoss::SchemaFieldListsAssumed { .. } => Code::KernelSchemaFieldsAssumed,
        XtLoss::CarrierBlendSubtypeAssumed { .. }
        | XtLoss::CarrierSweptScaleAssumed { .. }
        | XtLoss::CarrierSpunFrameAssumed { .. }
        | XtLoss::CarrierMeshReceiveAssumed { .. }
        | XtLoss::CarrierPolylineParameterAssumed { .. }
        | XtLoss::IntersectionSeamArcAssumed { .. }
        | XtLoss::IntersectionChartCountAssumed { .. }
        | XtLoss::IntersectionTerminatorChordAssumed { .. }
        | XtLoss::IntersectionLimitAbsent { .. }
        | XtLoss::IntersectionOffEdgeBoundaryAssumed { .. }
        | XtLoss::IntersectionCacheToleranceRaised { .. }
        | XtLoss::CarrierBlendSectionOrderAssumed { .. }
        | XtLoss::ChartParametersAssumed { .. }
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
        XtLoss::EdgeIntervalCurveAbsent { .. } => Code::TopologyEdgeIntervalCurveAbsent,
        XtLoss::EdgeIntervalUnresolved { .. } => Code::TopologyEdgeIntervalUnresolved,
        XtLoss::RingEdgeStartConflict { .. } => Code::TopologyRingEdgeStartConflict,
        XtLoss::PcurveIntervalDropped { .. } => Code::TopologyPcurveIntervalDropped,
    };
    Some(code.note(fact.to_string()))
}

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

pub(crate) fn project_issue_loss(issue: &XtProjectIssue) -> LossNote {
    let code = match issue {
        XtProjectIssue::FacesNotEmitted { .. } => XtLossCode::TopologyFacesNotEmitted,
        _ => XtLossCode::TopologyNotTransferred,
    };
    code.note(issue.to_string())
}

pub(crate) fn completion_losses(ir: &CadIr, stats: &XtStats) -> Vec<LossNote> {
    issue::completion_losses(ir, stats)
        .map(|loss| match loss {
            XtCompletionLoss::PhasesBounded(message) => {
                XtLossCode::GeometryCompletionBudgetExhausted.note(message)
            }
            XtCompletionLoss::LanesUnresolved(message) => {
                XtLossCode::GeometryPcurveCompletionUnresolved.note(message)
            }
            XtCompletionLoss::IntersectionsRejected(message) => {
                XtLossCode::GeometryCarrierNotTransferred.note(message)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
