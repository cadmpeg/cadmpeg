// SPDX-License-Identifier: Apache-2.0
//! Geometry-report losses for NX decode.

use crate::loss::NxLossCode;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::carrier::pcurves::MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES;
use cadmpeg_parasolid::xt::carrier::support_uv::LaneAttemptLog;
use cadmpeg_parasolid::xt::issue::{
    completion_bound_facts, CompletionBudgetStatus, XtCarrierCensus, XtStreamCensus,
};
use std::fmt::{self, Display};

fn push_report_loss(losses: &mut Vec<LossNote>, code: NxLossCode, message: fmt::Arguments<'_>) {
    losses.push(code.note(message.to_string()));
}

struct JoinedLabels<'a> {
    labels: &'a [&'static str],
    separator: &'static str,
}

impl Display for JoinedLabels<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for label in self.labels {
            if !first {
                formatter.write_str(self.separator)?;
            }
            formatter.write_str(label)?;
            first = false;
        }
        Ok(())
    }
}

// Keep the independent report facts explicit at the decode/report boundary.

pub(super) struct GeometryReportFacts<'inputs> {
    pub(super) counts: &'inputs XtCarrierCensus,
    pub(super) has_topology: bool,
    pub(super) has_unresolved_sub_bodies: bool,
    pub(super) tessellation_count: usize,
    pub(super) completion_budget: CompletionBudgetStatus,
    pub(super) lane_attempts: &'inputs LaneAttemptLog,
    pub(super) adaptive_geometry_exhausted: bool,
    pub(super) dialect_losses: &'inputs [LossNote],
    pub(super) notes: &'inputs [String],
}

/// Reports each model-wide geometric phase that stopped at its local work
/// bound, and the intersection lanes geometric completion left incomplete.
/// A bounded phase skipped its remaining items; decode continued.
fn push_bounded_completion_losses(
    losses: &mut Vec<LossNote>,
    ir: &CadIr,
    completion: (CompletionBudgetStatus, &LaneAttemptLog),
    adaptive_geometry_exhausted: bool,
) {
    let (completion_budget, lane_attempts) = completion;
    let facts = completion_bound_facts(
        ir,
        &completion_budget,
        lane_attempts,
        adaptive_geometry_exhausted,
    );
    if facts.reports_bounded_completion() {
        push_report_loss(
            losses,
            NxLossCode::IntersectionPcurveCompletionBounded,
            format_args!(
                "Model-wide geometric completion stopped at its bounded work budget for {} ({} exact-boundary transfer samples, {} opposite-chart transfer samples, {} support-UV consistency checks, {} support-UV point fits, {} coupled support-UV point fits, {} pcurve geometry evaluations, {} serialized support-UV geometry evaluations, {} support-UV geometry evaluations, {} coupled support-UV geometry evaluations); {} intersection pcurve lane(s) remain incomplete and were not emitted as completed parameterizations.",
                JoinedLabels {
                    labels: &facts.bounded_phases,
                    separator: " and ",
                },
                MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES,
                facts.transfer_limit,
                facts.support_uv_limit,
                facts.support_uv_limit,
                facts.support_uv_limit,
                facts.geometry_limits.pcurve_completion,
                facts.geometry_limits.serialized_support_uv,
                facts.geometry_limits.support_uv_completion,
                facts.geometry_limits.coupled_support_uv,
                facts.budget_stopped_lanes,
            ),
        );
    }
    if facts.reports_unresolved_completion() {
        push_report_loss(
            losses,
            NxLossCode::IntersectionPcurveCompletionUnresolved,
            format_args!(
                "Geometric completion ended without a certified parameterization for {} intersection pcurve lane(s): {}. The lanes were not emitted as completed parameterizations.",
                facts.geometry_unresolved_count(),
                facts.unresolved_causes(),
            ),
        );
    }

    if facts.adaptive_geometry_exhausted {
        push_report_loss(
            losses,
            NxLossCode::GeometryAdaptiveWorkBounded,
            format_args!(
                "Model-wide adaptive geometry certification stopped at its {}-unit work bound; \
             unresolved adaptive geometry certification results were left untyped.",
                facts.geometry_limits.adaptive,
            ),
        );
    }
}

pub(super) fn build_geometry_report(
    streams: &XtStreamCensus,
    geometry_report_facts: &GeometryReportFacts<'_>,
    ir: &CadIr,
) -> DecodeBody {
    let &GeometryReportFacts {
        counts,
        has_topology,
        has_unresolved_sub_bodies,
        tessellation_count,
        completion_budget,
        lane_attempts,
        adaptive_geometry_exhausted,
        dialect_losses,
        notes,
    } = geometry_report_facts;

    let mut losses = Vec::new();

    push_report_loss(
        &mut losses,
        NxLossCode::CarrierAnalyticCensus,
        format_args!(
            "Decoded {} POINT carrier(s) verbatim from Parasolid POINT records (3×f64 big-endian, \
             metres → millimetres), {} surface carrier(s) ({} plane, {} cylinder, {} cone, {} \
             sphere, {} torus, {} B-spline, {} mesh, {} offset, {} blend, {} swept, {} spun), and \
             {} curve carrier(s) ({} line, {} circle, {} ellipse, {} B-spline, {} intersection, {} \
             polyline). \
             Analytic parameters are byte-exact at the document's millimetre scale.",
            counts.points,
            counts.surfaces(),
            counts.planes,
            counts.cylinders,
            counts.cones,
            counts.spheres,
            counts.tori,
            counts.nurbs_surfaces,
            counts.mesh_surfaces,
            counts.offset_surfaces,
            counts.blend_surfaces,
            counts.swept_surfaces,
            counts.spun_surfaces,
            counts.curves(),
            counts.lines,
            counts.circles,
            counts.ellipses,
            counts.nurbs_curves,
            counts.intersection_curves,
            counts.polyline_curves,
        ),
    );

    if tessellation_count != 0 {
        push_report_loss(&mut losses, NxLossCode::CarrierTessellationCensus, format_args!(
            "Decoded {tessellation_count} embedded JT display tessellation(s) with scene-node ownership, model-space coordinates, topological triangle connectivity, and corner normals when bound."
        ));
    }

    if !has_topology {
        push_report_loss(&mut losses, NxLossCode::TopologyGraphNotReconstructed, format_args!(
            "The B-rep topology graph (body→shell→face→loop→fin→edge→vertex) was not \
                      reconstructed because the surviving typed records did not form a complete \
                      connected ownership graph. Graph construction used the primary input bytes. Required unresolved \
                      records prevent their dependent incidence from being emitted; decoded geometry \
                      then remains unattached.",
        ));
    }

    if counts.intersection_rejections.total() > 0 {
        push_report_loss(&mut losses, NxLossCode::IntersectionRecordsOpaque, format_args!(
            "{} surface-intersection record(s) without unambiguous supports and a complete validated CHART_s and \
                 term-endpoint witness remain opaque constructions. Support-UV values govern \
                 optional pcurve attachment and do not invalidate a witnessed 3D carrier. Each \
                 Parasolid stream is preserved verbatim as an unknown passthrough record so the \
                 unresolved source bytes remain available. Rejections: {} missing support, {} missing chart, {} missing \
                 start term, {} missing end term, {} endpoint mismatch.",
            counts.intersection_rejections.total(),
            counts.intersection_rejections.missing_support,
            counts.intersection_rejections.missing_chart,
            counts.intersection_rejections.missing_start_term,
            counts.intersection_rejections.missing_end_term,
            counts.intersection_rejections.endpoint_mismatch,
        ));
    }

    push_bounded_completion_losses(
        &mut losses,
        ir,
        (completion_budget, lane_attempts),
        adaptive_geometry_exhausted,
    );

    if streams.deltas > 0 {
        push_report_loss(&mut losses, NxLossCode::DeltasSelectionUnresolved, format_args!(
            "{} Parasolid Deltas stream(s) retain sequentially owned physical records and the exact suffix at the first unsupported or malformed packet. Aggregate selection is unresolved. Paired partitions retain their own semantic input; Deltas streams contribute no semantic bytes.",
            streams.deltas
        ));
    }

    if has_unresolved_sub_bodies {
        push_report_loss(
            &mut losses,
            NxLossCode::SubBodyCompositionUnresolved,
            format_args!(
                "This part is composed of {} sub-body partition(s); its decoded feature-history \
                 Booleans do not resolve every intermediate body object to a partition image. \
                 Carriers from all sub-bodies are emitted without the unresolved composition that \
                 would remove interior/construction faces.",
                streams.partition
            ),
        );
    }

    for loss in dialect_losses {
        losses.push(loss.clone());
    }
    {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ));
        body.losses = losses;
        body.notes = notes.to_vec();
        body
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::document::CadIr;

    fn unresolved_intersection_ir() -> CadIr {
        use cadmpeg_ir::geometry::intersection_curves::{
            IntcurveSupportContext, IntcurveSupportSide,
        };
        use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
        use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};

        let mut ir = CadIr::empty();
        let carrier = CurveId::mint("test:model:entity#report-intersection-carrier")
            .expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: carrier.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        });
        ir.geometry
            .add_procedural_curve(
                &carrier,
                ProceduralCurve::new(
                    ProceduralCurveId::mint("test:model:entity#report-intersection")
                        .expect("identity grammar"),
                    ProceduralCurveDefinition::Intersection {
                        context: IntcurveSupportContext::without_discontinuities(
                            [None, None].map(|surface| IntcurveSupportSide {
                                surface,
                                pcurve: None,
                            }),
                            [0.0, 1.0],
                        )
                        .expect("support context"),
                        asm: None,
                        cache: None,
                    },
                ),
            )
            .expect("procedural attachment");
        ir
    }

    #[test]
    fn locally_exhausted_geometry_phases_report_bounded_losses() {
        use crate::loss::NxLossCode;
        use cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget;
        use cadmpeg_parasolid::xt::issue::{
            CompletionBudgetStatus, GeometryWorkLimits, PcurveCompletionStatus,
            SupportUvPhaseStatus,
        };

        crate::test_support::with_decode_context(|ctx| {
            let adaptive = GeometryWorkBudget::from_context(ctx, 0);
            let completion = GeometryWorkBudget::from_context(ctx, 0);
            assert!(!adaptive.charge());
            assert!(!completion.charge());
            let completion_budget = CompletionBudgetStatus {
                pcurves: PcurveCompletionStatus {
                    geometry_exhausted: completion.exhausted(),
                    ..PcurveCompletionStatus::default()
                },
                serialized: SupportUvPhaseStatus::default(),
                support_uv_lane_geometry_exhausted: false,
                transfer_limit: 0,
                support_uv_limit: 0,
                geometry_limits: GeometryWorkLimits::default(),
                ..CompletionBudgetStatus::default()
            };
            let adaptive_geometry_exhausted = adaptive.exhausted();
            assert!(completion_budget.pcurves.geometry_exhausted);
            assert!(adaptive_geometry_exhausted);

            let mut losses = Vec::new();
            super::push_bounded_completion_losses(
                &mut losses,
                &unresolved_intersection_ir(),
                (
                    completion_budget,
                    &cadmpeg_parasolid::xt::carrier::support_uv::LaneAttemptLog::new(),
                ),
                adaptive_geometry_exhausted,
            );
            for code in [
                NxLossCode::IntersectionPcurveCompletionBounded,
                NxLossCode::GeometryAdaptiveWorkBounded,
            ] {
                assert!(
                    losses.iter().any(|loss| loss.code == code.kind()),
                    "{} reported",
                    code.code()
                );
            }
            assert!(losses
                .iter()
                .any(|loss| loss.message.contains("pcurve geometry fitting")
                    && loss.message.contains("2 intersection pcurve lane(s)")));
            assert!(ctx.resource_refusal().is_none());
        });
    }
}
