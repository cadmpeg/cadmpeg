// SPDX-License-Identifier: Apache-2.0
//! The SLDPRT loss wording of the shared XT driver's facts.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::driver::XtStats;
use cadmpeg_parasolid::xt::issue::{self, XtCompletionLoss, XtLoss, XtProjectIssue};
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
        | XtLoss::CarrierSweptScaleAssumed { .. }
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
        | XtLoss::SurfaceCurveUnserialized { .. }
        | XtLoss::FinPcurveRejected { .. } => Code::GeometryPcurveNotTransferred,
        XtLoss::IntersectionLimitAbsent { .. } => Code::GeometryIntersectionTerminatorAbsent,
        XtLoss::IntersectionCacheToleranceUnverified { .. } => {
            Code::GeometryCompletionBudgetExhausted
        }
        XtLoss::EdgeIntervalReanchored { .. } => Code::TopologyEdgeIntervalReanchored,
        XtLoss::EdgeIntervalOffChart { .. } => Code::TopologyEdgeIntervalOffChart,
        XtLoss::EdgeIntervalDropped { .. } => Code::TopologyEdgeIntervalDropped,
        XtLoss::FinPcurveIncidenceAssumed { .. } => Code::TopologyFinPcurveIncidenceAssumed,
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

/// The losses of what geometric completion leaves undone.
pub(super) fn completion_losses(ir: &CadIr, stats: &XtStats) -> Vec<LossNote> {
    use SldprtLossCode as Code;
    issue::completion_losses(ir, stats)
        .map(|loss| match loss {
            XtCompletionLoss::PhasesBounded(message) => {
                Code::GeometryCompletionBudgetExhausted.note(message)
            }
            XtCompletionLoss::LanesUnresolved(message) => {
                Code::GeometryPcurveNotTransferred.note(message)
            }
            XtCompletionLoss::IntersectionsRejected(message) => {
                Code::GeometryCarrierNotTransferred.note(message)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
