// SPDX-License-Identifier: Apache-2.0
//! Geometry-report losses for NX decode.

use super::pcurves::MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES;
use super::support_uv::MAX_SUPPORT_UV_LANE_GEOMETRY_WORK;
use super::{Counts, Scan};
use crate::loss::NxLossCode;
use crate::parasolid::StreamKind;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use std::fmt::{self, Display};

fn push_report_loss(losses: &mut Vec<LossNote>, code: NxLossCode, message: fmt::Arguments<'_>) {
    losses.push(code.note(message.to_string()));
}

struct JoinedLabels<'a> {
    labels: &'a [Option<&'static str>],
    separator: &'static str,
}

impl Display for JoinedLabels<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for label in self.labels.iter().flatten() {
            if !first {
                formatter.write_str(self.separator)?;
            }
            formatter.write_str(label)?;
            first = false;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PcurveCompletionStatus {
    pub(super) exact_boundary_exhausted: bool,
    pub(super) transfer_exhausted: bool,
    pub(super) geometry_exhausted: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SupportUvPhaseStatus {
    pub(super) samples_exhausted: bool,
    pub(super) geometry_exhausted: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CompletionBudgetStatus {
    pub(super) pcurves: PcurveCompletionStatus,
    pub(super) serialized: SupportUvPhaseStatus,
    pub(super) support_uv_lane_geometry_exhausted: bool,
    pub(super) transfer_limit: usize,
    pub(super) support_uv_limit: usize,
    pub(super) geometry_limits: GeometryWorkLimits,
}

/// Limits of the model-wide geometry budgets, scaled to the selected records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct GeometryWorkLimits {
    pub(super) adaptive: usize,
    pub(super) pcurve_completion: usize,
    pub(super) serialized_support_uv: usize,
}

// Keep the independent report facts explicit at the decode/report boundary.

pub(super) struct GeometryReportFacts<'inputs> {
    pub(super) counts: &'inputs Counts,
    pub(super) has_topology: bool,
    pub(super) has_unresolved_sub_bodies: bool,
    pub(super) tessellation_count: usize,
    pub(super) completion_budget: CompletionBudgetStatus,
    pub(super) adaptive_geometry_exhausted: bool,
    pub(super) dialect_losses: &'inputs [LossNote],
    pub(super) notes: &'inputs [String],
}

/// Reports each model-wide geometric phase that stopped at its local work
/// bound. The phase skipped its remaining items; decode continued.
fn push_bounded_completion_losses(
    losses: &mut Vec<LossNote>,
    ir: &CadIr,
    completion_budget: CompletionBudgetStatus,
    adaptive_geometry_exhausted: bool,
) {
    let unresolved_intersection_lanes = ir
        .geometry
        .procedural_curves
        .iter()
        .filter_map(|procedural| {
            let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
                context,
                ..
            } = procedural.definition()
            else {
                return None;
            };
            Some(
                context
                    .sides()
                    .iter()
                    .filter(|side| side.pcurve.is_none())
                    .count(),
            )
        })
        .sum::<usize>();
    if unresolved_intersection_lanes > 0
        && (completion_budget.pcurves.exact_boundary_exhausted
            || completion_budget.pcurves.transfer_exhausted
            || completion_budget.serialized.samples_exhausted
            || completion_budget.pcurves.geometry_exhausted
            || completion_budget.serialized.geometry_exhausted
            || completion_budget.support_uv_lane_geometry_exhausted)
    {
        let bounded_phases = [
            completion_budget
                .pcurves
                .exact_boundary_exhausted
                .then_some("exact-boundary transfer"),
            completion_budget
                .pcurves
                .transfer_exhausted
                .then_some("opposite-chart transfer"),
            completion_budget
                .serialized
                .samples_exhausted
                .then_some("support-UV consistency checks"),
            completion_budget
                .pcurves
                .geometry_exhausted
                .then_some("pcurve geometry fitting"),
            completion_budget
                .serialized
                .geometry_exhausted
                .then_some("serialized support-UV geometry fitting"),
            completion_budget
                .support_uv_lane_geometry_exhausted
                .then_some("support-UV lane geometry slices"),
        ];
        push_report_loss(losses, NxLossCode::IntersectionPcurveCompletionBounded, format_args!(
            "Geometric completion stopped at its bounded work budget for {} ({} exact-boundary transfer samples, {} opposite-chart transfer samples, {} support-UV consistency checks, {} pcurve geometry evaluations, {} serialized support-UV geometry evaluations, at most {} geometry evaluations per support-UV lane attempt); {} intersection pcurve lane(s) remain incomplete and were not emitted as completed parameterizations.",
            JoinedLabels { labels: &bounded_phases, separator: " and " },
            MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES,
            completion_budget.transfer_limit,
            completion_budget.support_uv_limit,
            completion_budget.geometry_limits.pcurve_completion,
            completion_budget.geometry_limits.serialized_support_uv,
            MAX_SUPPORT_UV_LANE_GEOMETRY_WORK,
            unresolved_intersection_lanes,
        ));
    }

    if adaptive_geometry_exhausted {
        push_report_loss(
            losses,
            NxLossCode::GeometryAdaptiveWorkBounded,
            format_args!(
                "Model-wide adaptive geometry certification stopped at its {}-unit work bound; \
             unresolved adaptive geometry certification results were left untyped.",
                completion_budget.geometry_limits.adaptive,
            ),
        );
    }
}

pub(super) fn build_geometry_report(
    scan: &Scan,
    geometry_report_facts: &GeometryReportFacts<'_>,
    ir: &CadIr,
    model: &crate::native::model::NativeModel,
) -> DecodeBody {
    let &GeometryReportFacts {
        counts,
        has_topology,
        has_unresolved_sub_bodies,
        tessellation_count,
        completion_budget,
        adaptive_geometry_exhausted,
        dialect_losses,
        notes,
    } = geometry_report_facts;

    let has_untransferred_attribute_fields = model.has_untransferred_parasolid_attribute_fields();
    let unresolved_attribute_lists = model.unresolved_parasolid_topology_attribute_lists();
    let mut losses = Vec::new();

    push_report_loss(
        &mut losses,
        NxLossCode::CarrierAnalyticCensus,
        format_args!(
            "Decoded {} POINT carrier(s) verbatim from Parasolid POINT records (3×f64 big-endian, \
             metres → millimetres), {} analytic surface carrier(s) ({} plane, {} cylinder, {} \
             cone, {} sphere, {} torus), and {} analytic curve carrier(s) ({} line, {} circle, {} \
             ellipse). All parameters are byte-exact at the document's millimetre scale.",
            counts.points,
            counts.surfaces(),
            counts.planes,
            counts.cylinders,
            counts.cones,
            counts.spheres,
            counts.tori,
            counts.curves(),
            counts.lines,
            counts.circles,
            counts.ellipses,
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
        completion_budget,
        adaptive_geometry_exhausted,
    );

    if scan.count(StreamKind::Deltas) > 0 {
        push_report_loss(&mut losses, NxLossCode::DeltasSelectionUnresolved, format_args!(
            "{} Parasolid Deltas stream(s) retain sequentially owned physical records and the exact suffix at the first unsupported or malformed packet. Aggregate selection is unresolved. Paired partitions retain their own semantic input; Deltas streams contribute no semantic bytes.",
            scan.count(StreamKind::Deltas)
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
                scan.count(StreamKind::Partition)
            ),
        );
    }

    if has_untransferred_attribute_fields {
        push_report_loss(
            &mut losses,
            NxLossCode::AttributeValueUnresolved,
            format_args!(
                "A referenced Parasolid attribute value was not transferred because its \
                      complete value relation did not resolve.",
            ),
        );
    }

    if unresolved_attribute_lists > 0 {
        push_report_loss(
            &mut losses,
            NxLossCode::AttributeListUnresolved,
            format_args!(
                "{unresolved_attribute_lists} Parasolid topology attribute list(s) reach a \
                 type-81 record that did not decode or a type-81 record without a resolved \
                 type-80 definition; their attributes were not transferred."
            ),
        );
    }

    for loss in dialect_losses {
        losses.push(loss.clone());
    }
    DecodeBody {
        transfer: cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ),
        coverage: cadmpeg_ir::report::decode::Coverage::default(),
        losses,
        notes: notes.to_vec(),
        transfer_ledger: cadmpeg_ir::report::decode::TransferLedger::default(),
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
            native_ref: None,
        });
        ir.geometry
            .add_procedural_curve(
                &carrier,
                ProceduralCurve::new(
                    ProceduralCurveId::mint("test:model:entity#report-intersection")
                        .expect("identity grammar"),
                    ProceduralCurveDefinition::Intersection {
                        context: IntcurveSupportContext::try_new(
                            [None, None].map(|surface| IntcurveSupportSide {
                                surface,
                                pcurve: None,
                            }),
                            [0.0, 1.0],
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .expect("support context"),
                        discontinuity_flag: false,
                        cache: None,
                    },
                ),
            )
            .expect("procedural attachment");
        ir
    }

    #[test]
    fn locally_exhausted_geometry_phases_report_bounded_losses() {
        use super::{CompletionBudgetStatus, PcurveCompletionStatus, SupportUvPhaseStatus};
        use crate::decode::geometry_work::GeometryWorkBudget;
        use crate::loss::NxLossCode;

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
                geometry_limits: super::GeometryWorkLimits::default(),
            };
            let adaptive_geometry_exhausted = adaptive.exhausted();
            assert!(completion_budget.pcurves.geometry_exhausted);
            assert!(adaptive_geometry_exhausted);

            let mut losses = Vec::new();
            super::push_bounded_completion_losses(
                &mut losses,
                &unresolved_intersection_ir(),
                completion_budget,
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
