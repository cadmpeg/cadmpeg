// SPDX-License-Identifier: Apache-2.0
//! The SLDPRT loss wording of the shared XT driver's facts.

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::attribute::AttributeUnresolved;
use cadmpeg_parasolid::xt::driver::XtStats;
use cadmpeg_parasolid::xt::issue::{
    exhausted_phases, intersection_rejection_message, XtLoss, XtProjectIssue,
};
use cadmpeg_parasolid::xt::topology::FaceLoopFailure;

use crate::loss::SldprtLossCode;

/// Maps one shared decode fact to the SLDPRT loss vocabulary.
pub(super) fn xt_loss(fact: &XtLoss) -> Option<LossNote> {
    use SldprtLossCode as Code;
    if !fact.states_loss() {
        return None;
    }
    let code = match fact {
        XtLoss::PrimaryEdgeUnresolved { .. }
        | XtLoss::PrimaryNodeUnresolved { .. }
        | XtLoss::PrimaryFramingStopped { .. }
        | XtLoss::WireTopologyNotTransferred { .. }
        | XtLoss::CoedgeCurveUnresolved { .. }
        | XtLoss::CoedgeCurveOwnerAbsent { .. }
        | XtLoss::CoedgeCurveIntervalDegenerate { .. }
        | XtLoss::TopologyRecordUnresolved { .. } => Code::TopologyNotTransferred,
        XtLoss::PrimaryFamilyUnread { .. } => Code::GeometryFamilyNotTransferred,
        XtLoss::SchemaBaseUnestablished { .. } => Code::KernelSchemaBaseUnestablished,
        XtLoss::SchemaFieldListsAssumed { .. } => Code::KernelSchemaFieldsAssumed,
        XtLoss::CarrierBlendSubtypeAssumed { .. }
        | XtLoss::CarrierSpunFrameAssumed { .. }
        | XtLoss::CarrierMeshReceiveAssumed { .. }
        | XtLoss::CarrierPolylineParameterAssumed { .. }
        | XtLoss::IntersectionTerminatorChordAssumed { .. }
        | XtLoss::ChartTrimBounded { .. }
        | XtLoss::PcurveDomainExtended { .. }
        | XtLoss::CarrierBlendSectionOrderAssumed { .. }
        | XtLoss::IntersectionOffEdgeBoundaryAssumed { .. }
        | XtLoss::IntersectionSeamArcAssumed { .. }
        | XtLoss::IntersectionChartCountAssumed { .. } => Code::GeometryCarrierAssumed,
        XtLoss::CarrierPolylineNotTransferred { .. }
        | XtLoss::IntersectionRecordUnresolved { .. }
        | XtLoss::IntersectionIdentityDuplicated { .. } => Code::GeometryCarrierNotTransferred,
        XtLoss::CarrierMeshNotTransferred { .. } => Code::GeometryMeshBodyNotTransferred,
        XtLoss::SurfaceCurveParametersUnconverted { .. }
        | XtLoss::SurfaceCurveUnserialized { .. } => Code::GeometryPcurveNotTransferred,
        XtLoss::IntersectionLimitAbsent { .. } => Code::GeometryIntersectionTerminatorAbsent,
        XtLoss::IntersectionCacheToleranceUnverified { .. } => {
            Code::GeometryCompletionBudgetExhausted
        }
        XtLoss::EdgeIntervalReanchored { .. } => Code::TopologyEdgeIntervalReanchored,
        XtLoss::EdgeIntervalOffChart { .. } => Code::TopologyEdgeIntervalOffChart,
        XtLoss::EdgeIntervalDropped { .. } => Code::TopologyEdgeIntervalDropped,
        XtLoss::FinPcurveIncidenceAssumed { .. } => Code::TopologyFinPcurveIncidenceAssumed,
        XtLoss::FinPcurveRejected { count, .. } => {
            return Some(Code::GeometryPcurveNotTransferred.note(format!(
                "{count} FIN pcurve(s) whose ends miss the vertices of their curved edge are \
                 not attached to their coedges"
            )));
        }
        XtLoss::TopologyShellWithheld { .. } => Code::TopologyOwnershipWithheld,
        XtLoss::BodyResolutionInvalid { .. } => Code::BodyResolutionInvalid,
        XtLoss::BodyResolutionUnread { .. } => Code::BodyResolutionUnread,
    };
    Some(code.note(fact.to_string()))
}

/// Maps one shared projection decision to the SLDPRT loss vocabulary.
pub(super) fn project_issue_loss(issue: &XtProjectIssue) -> LossNote {
    let code = match issue {
        XtProjectIssue::FaceLoopUnresolved {
            failure: FaceLoopFailure::LoopChainCut { .. },
            ..
        } => SldprtLossCode::TopologyLoopChainCut,
        XtProjectIssue::LoopRingUnresolved { .. }
        | XtProjectIssue::FaceLoopUnresolved { .. }
        | XtProjectIssue::FaceBoundaryUnstated { .. } => SldprtLossCode::TopologyNotTransferred,
        XtProjectIssue::FinForwardLinkUnpaired { .. } => {
            SldprtLossCode::TopologyFinLinkUnpairedAssumed
        }
        XtProjectIssue::FaceSenseUnstated { .. } => SldprtLossCode::TopologyFaceSenseInvalid,
        XtProjectIssue::BodyWithheld { .. } => SldprtLossCode::TopologyOwnershipWithheld,
        XtProjectIssue::FacesNotEmitted { .. } => SldprtLossCode::TopologyFacesNotEmitted,
        XtProjectIssue::BodyFieldsUnprojected { .. }
        | XtProjectIssue::BodyChildPartsAssumed { .. } => SldprtLossCode::TopologyNotTransferred,
    };
    code.note(issue.to_string())
}

/// The loss for the bounded geometry phases that stopped at their limits.
pub(super) fn budget_loss(stats: &XtStats) -> Option<LossNote> {
    let stopped = exhausted_phases(&stats.completion, stats.adaptive_geometry_exhausted);
    (!stopped.is_empty()).then(|| {
        SldprtLossCode::GeometryCompletionBudgetExhausted.note(format!(
            "{} stopped at the work limit before every carrier completed",
            stopped.join(", ")
        ))
    })
}

/// The loss message of one unresolved attribute fact.
pub(super) fn attribute_fact_message(fact: &AttributeUnresolved) -> String {
    match fact {
        AttributeUnresolved::DefinitionRefused { offset } => format!(
            "type-80 attribute declaration at stream byte {offset} resolves no class; its \
             attributes are not transferred"
        ),
        AttributeUnresolved::InstanceRefused { offset, .. } => format!(
            "type-81 attribute record at stream byte {offset} resolves no instance; its \
             attribute row is not transferred"
        ),
        AttributeUnresolved::ClassUnresolved {
            instance_offset,
            definition_xmt,
        } => format!(
            "type-81 attribute record at stream byte {instance_offset} names definition XMT \
             {definition_xmt}, which no unique type-80 declaration states; the attribute row \
             is not transferred"
        ),
        AttributeUnresolved::ValueUnresolved {
            instance_offset,
            field_ordinal,
            reference,
        } => format!(
            "type-81 attribute record at stream byte {instance_offset} field {field_ordinal} \
             names value reference {reference}, which no unique declared-family value record \
             states; the field is not transferred"
        ),
        AttributeUnresolved::FieldNamesUnresolved {
            definition_offset,
            field_names_xmt,
        } => format!(
            "type-80 attribute declaration at stream byte {definition_offset} field-name list \
             {field_names_xmt} does not resolve; its declared field names are not transferred"
        ),
        AttributeUnresolved::ListUnresolved { offset, list_xmt } => format!(
            "topology attribute list {list_xmt} at stream byte {offset} reaches a type-81 \
             record that did not decode or has no resolved class; the list's attributes are \
             not all transferred"
        ),
        AttributeUnresolved::OwnerFlagExtentUnresolved { offset } => format!(
            "type-80 attribute declaration at stream byte {offset} states no owner-flag extent \
             that its instances support; the declaration keeps the extended layout"
        ),
    }
}

/// The loss for intersection constructions the shared driver refused.
pub(super) fn intersection_rejection_loss(stats: &XtStats) -> Option<LossNote> {
    intersection_rejection_message(stats.counts.intersection_rejections)
        .map(|message| SldprtLossCode::GeometryCarrierNotTransferred.note(message))
}

#[cfg(test)]
mod tests;
