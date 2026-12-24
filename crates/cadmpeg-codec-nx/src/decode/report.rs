// SPDX-License-Identifier: Apache-2.0
//! Geometry-report losses for NX decode.

use crate::loss::NxLossCode;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::carrier::pcurves::MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES;
use cadmpeg_parasolid::xt::driver::XtStats;
use cadmpeg_parasolid::xt::issue::completion_bound_facts;
use std::collections::BTreeMap;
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
    pub(super) stats: &'inputs XtStats,
    pub(super) has_topology: bool,
    pub(super) has_unresolved_sub_bodies: bool,
    /// The Deltas streams that do not resolve in full, with the reason.
    pub(super) unresolved_deltas: &'inputs BTreeMap<usize, String>,
    pub(super) tessellation_count: usize,
    pub(super) dialect_losses: &'inputs [LossNote],
    pub(super) notes: &'inputs [String],
}

/// Reports each model-wide geometric phase that stopped at its local work
/// bound, and the intersection lanes geometric completion left incomplete.
/// A bounded phase skipped its remaining items; decode continued.
fn push_bounded_completion_losses(losses: &mut Vec<LossNote>, ir: &CadIr, stats: &XtStats) {
    let facts = completion_bound_facts(ir, stats);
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
    if let Some(message) = facts.unresolved_message() {
        losses.push(NxLossCode::IntersectionPcurveCompletionUnresolved.note(message));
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
    geometry_report_facts: &GeometryReportFacts<'_>,
    ir: &CadIr,
) -> DecodeBody {
    let &GeometryReportFacts {
        stats,
        has_topology,
        has_unresolved_sub_bodies,
        unresolved_deltas,
        tessellation_count,
        dialect_losses,
        notes,
    } = geometry_report_facts;
    let XtStats {
        counts, streams, ..
    } = stats;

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

    push_bounded_completion_losses(&mut losses, ir, stats);

    if !unresolved_deltas.is_empty() {
        let reasons = unresolved_deltas
            .iter()
            .map(|(ordinal, reason)| format!("s{ordinal}: {reason}"))
            .collect::<Vec<_>>();
        push_report_loss(&mut losses, NxLossCode::DeltasSelectionUnresolved, format_args!(
            "{} of {} Parasolid Deltas stream(s) do not resolve in full. Their records and unread bytes stay native, and each partition keeps its own image: {}",
            unresolved_deltas.len(),
            streams.deltas,
            reasons.join("; ")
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
    #[test]
    fn locally_exhausted_geometry_phases_report_bounded_losses() {
        use crate::loss::NxLossCode;
        use cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget;
        use cadmpeg_parasolid::xt::carrier::support_uv::LaneAttemptStop;
        use cadmpeg_parasolid::xt::driver::XtStats;
        use cadmpeg_parasolid::xt::issue::{CompletionBudgetStatus, PcurveCompletionStatus};

        crate::test_support::with_decode_context(|ctx| {
            let adaptive = GeometryWorkBudget::from_context(ctx, 0);
            let completion = GeometryWorkBudget::from_context(ctx, 0);
            assert!(!adaptive.charge());
            assert!(!completion.charge());
            let ir = cadmpeg_test_support::intersection::unbound_support(false, false);
            let stats = XtStats {
                completion: CompletionBudgetStatus {
                    pcurves: PcurveCompletionStatus {
                        geometry_exhausted: completion.exhausted(),
                        ..PcurveCompletionStatus::default()
                    },
                    ..CompletionBudgetStatus::default()
                },
                adaptive_geometry_exhausted: adaptive.exhausted(),
                lane_attempts: [0, 1]
                    .map(|side| {
                        (
                            (ir.geometry.procedural_curves[0].id.clone(), side),
                            LaneAttemptStop::Unreached,
                        )
                    })
                    .into(),
                ..XtStats::default()
            };
            assert!(stats.completion.pcurves.geometry_exhausted);
            assert!(stats.adaptive_geometry_exhausted);

            let mut losses = Vec::new();
            super::push_bounded_completion_losses(&mut losses, &ir, &stats);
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
            assert!(losses.iter().any(|loss| loss
                .message
                .contains("fits of parameter curves to intersection charts")
                && loss.message.contains("2 intersection pcurve lane(s)")));
            assert!(ctx.resource_refusal().is_none());
        });
    }

    /// A part whose Deltas streams all resolve charges no Deltas loss, and
    /// the loss of another part names each unresolved stream and its reason.
    #[test]
    fn only_unresolved_deltas_streams_are_charged() {
        use super::{build_geometry_report, GeometryReportFacts};
        use crate::loss::NxLossCode;
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_parasolid::xt::driver::XtStats;
        use std::collections::BTreeMap;

        let mut stats = XtStats::default();
        stats.streams.deltas = 2;
        let charged = |unresolved: &BTreeMap<usize, String>| {
            build_geometry_report(
                &GeometryReportFacts {
                    stats: &stats,
                    has_topology: true,
                    has_unresolved_sub_bodies: false,
                    unresolved_deltas: unresolved,
                    tessellation_count: 0,
                    dialect_losses: &[],
                    notes: &[],
                },
                &CadIr::empty(),
            )
            .losses
            .into_iter()
            .filter(|loss| loss.code == NxLossCode::DeltasSelectionUnresolved.kind())
            .map(|loss| loss.message)
            .collect::<Vec<_>>()
        };
        assert!(charged(&BTreeMap::new()).is_empty());
        let unresolved = BTreeMap::from([(3, "no partition pairs with the stream".to_owned())]);
        let [message] = &charged(&unresolved)[..] else {
            panic!("one loss");
        };
        assert!(message.starts_with("1 of 2 Parasolid Deltas stream(s)"));
        assert!(message.ends_with("s3: no partition pairs with the stream"));
    }
}
