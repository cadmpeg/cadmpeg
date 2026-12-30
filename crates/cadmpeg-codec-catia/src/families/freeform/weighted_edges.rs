// SPDX-License-Identifier: Apache-2.0
//! Standard edge curves selected by consolidated allocation identities.

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationStorage;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::end_order::sense_at_vertices;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, SurfaceParameterAxis};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::ProceduralCurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::topology::{PcurveUse, Sense};
use cadmpeg_ir::AnnotationBuilder;

use super::owner_pcurves::endpoint_matches;
use super::ConsolidatedCarrierChart;
use crate::admission::FamilyEntityAdmission;
use crate::families::b2::records::{b2_edge_nodes_from_records, B2EdgeNode};
use crate::families::chart_curve::{ChartShape, LineRecord};
use crate::families::consolidated::a5_chart::{chart_side_payload, ChartAxis};
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::consolidated::edge_identity::{endpoint_address, source_tag};
use crate::families::consolidated::owner_closure::OwnerClosureIndex;
use crate::families::consolidated::parameter_representation::{
    b18_support, class25_representations,
};
use crate::families::consolidated::plane_record::plane_record;
use crate::families::consolidated::records::class25;
use crate::families::spline_record::ChartSpline;
use crate::nurbs::{set_support_range, support_context};
use crate::wire::bytes::{allocation_reference, AllocationReference, AllocationReferenceEncoding};
use crate::wire::compact_unsigned::CompactUnsigned;
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord, SourceExtent};

const PLANE_OFFSET_TOLERANCE: f64 = 2.0e-3;
const PARAMETER_TOLERANCE: f64 = 1.0e-9;
const PLANE_NORMAL_TOLERANCE: f64 = 8.0 / 8_388_608.0;
const REVOLUTION_PCURVE_FIT_TOLERANCE: f64 = 1.0e-6;

struct FacePcurve {
    coedge: usize,
    geometry: PcurveGeometry,
    range: ParameterInterval,
    source_pos: usize,
    source_family: &'static str,
    isoparametric: Option<bool>,
    terminal_inferred: bool,
    fit_tolerance: Option<FitTolerance>,
}

fn source_family(record: &ConsolidatedRecord) -> &'static str {
    match (record.family(), record.class()) {
        (ConsolidatedFamily::A, 0x20) => "consolidated_a20",
        (ConsolidatedFamily::B, 0x20) => "consolidated_b20",
        (ConsolidatedFamily::A, 0x21) => "consolidated_a21",
        (ConsolidatedFamily::B, 0x21) => "consolidated_b21",
        _ => "consolidated_b18",
    }
}

struct Plan {
    edge: usize,
    curve: usize,
    procedure: usize,
    face_pcurves: Vec<FacePcurve>,
    curve_cache: SolvedCurveGeometry,
    curve_range: ParameterInterval,
    curve_fit_tolerance: Option<FitTolerance>,
    plane_pcurve: Option<FacePcurve>,
    plane_projection_gap: Option<f64>,
}

#[derive(Default)]
pub(in crate::families) struct AttachResult {
    pub(in crate::families) edges: usize,
    pub(in crate::families) pcurves: usize,
}

type LiftedCandidate<'a> = (&'a ConsolidatedRecord, Option<[f64; 2]>, Option<u64>);

fn collect_uncompressed_candidates<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    owners: &OwnerClosureIndex,
    node_index: usize,
    map_record: Option<(&ConsolidatedRecord, usize)>,
) -> Vec<LiftedCandidate<'a>> {
    let mut map_ranges: HashMap<usize, [f64; 2]> = HashMap::new();
    let mut map_direct: Vec<LiftedCandidate<'a>> = Vec::new();
    if let Some((record, map_index)) = map_record {
        for (rep, opt_range) in
            uncompressed_map_candidates(data, sources, journal, record, map_index)
        {
            if let (Some(rep_idx), Some(r)) = (
                journal.index(rep.source_index(), rep.source_range().start),
                opt_range,
            ) {
                map_ranges.insert(rep_idx, r);
            }
            map_direct.push((rep, opt_range, None));
        }
    }
    let mut candidates: Vec<LiftedCandidate<'a>> = owners
        .all_edge_occurrences(node_index)
        .iter()
        .filter_map(|occ| {
            let rep = journal.record(occ.representation_index)?;
            let opt_range = map_ranges.get(&occ.representation_index).copied();
            Some((rep, opt_range, Some(occ.face_tag)))
        })
        .collect();
    candidates.extend(map_direct);
    candidates
}

fn lifted_endpoint_allowance(
    linear: cadmpeg_ir::scalar::PositiveLength,
    edge_tolerance: Option<f64>,
    vertex_tolerance: Option<f64>,
) -> f64 {
    cadmpeg_ir::units::binding_allowance(linear, &[edge_tolerance, vertex_tolerance])
}

/// The ranges of the target and the source curve of `map`.
fn map_ranges(map: &class25::Class25ParameterMap) -> [Option<[f64; 2]>; 2] {
    [Some(map.target_range), map.source.range()].map(|range| Some(range?.endpoints()))
}

struct CompactEdgeEndpoints {
    start_vertex: AllocationReference,
    end_vertex: AllocationReference,
}

fn uncompressed_map_candidates<'a>(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'a>,
    map_record: &ConsolidatedRecord,
    map_index: usize,
) -> Vec<(&'a ConsolidatedRecord, Option<[f64; 2]>)> {
    let mut out = Vec::new();
    let Some(payload) = map_record.payload_bytes(data, sources) else {
        return out;
    };
    let Some(count) = payload.first().and_then(|byte| byte.checked_sub(0x80)) else {
        return out;
    };
    let mut at = 1usize;
    let mut refs = Vec::new();
    for _ in 0..usize::from(count).min(2) {
        let Some(rep_ref) = allocation_reference(&payload, &mut at) else {
            break;
        };
        refs.push(rep_ref);
    }
    let ranges = class25::parse(&payload).map_or([None; 2], |map| map_ranges(&map));
    for (slot, rep_ref) in refs.into_iter().enumerate() {
        if let Some(rep) = journal.resolve_reference(map_index, rep_ref) {
            out.push((rep, ranges.get(slot).copied().flatten()));
        }
    }
    out
}

fn parse_four_ref_edge_node(payload: &[u8]) -> Option<CompactEdgeEndpoints> {
    let mut at = 0;
    let start_vertex = allocation_reference(payload, &mut at)?;
    let end_vertex = allocation_reference(payload, &mut at)?;
    let _start_param = allocation_reference(payload, &mut at)?;
    let _end_param = allocation_reference(payload, &mut at)?;
    let terminal_at = at;
    let terminal = allocation_reference(payload, &mut at)?;
    let terminal_ok = at == payload.len()
        && at == terminal_at + 1
        && matches!(
            (terminal.encoding, terminal.value),
            (
                AllocationReferenceEncoding::BackwardDistance,
                0 | 8 | 9 | 10
            ) | (AllocationReferenceEncoding::Selector2, 0 | 4 | 6 | 8 | 10)
        );
    terminal_ok.then_some(CompactEdgeEndpoints {
        start_vertex,
        end_vertex,
    })
}

struct RepresentationCandidate {
    pcurve: PcurveGeometry,
    range: [f64; 2],
    support: Option<AllocationReference>,
    terminal_inferred: bool,
}

fn decode_representation_candidates(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    opt_range: Option<[f64; 2]>,
    jets: &HashMap<usize, crate::wire::records::ConsolidatedPcurve>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Vec<RepresentationCandidate> {
    let mut out = Vec::new();
    match (record.family(), record.class()) {
        (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x20) => {
            if let Some(jet) = jets.get(&record.byte_offset()) {
                if let Some(pcurve) = super::consolidated_jet_pcurve(
                    jet,
                    &ConsolidatedCarrierChart::Identity,
                    refusal,
                ) {
                    let support_ref = record.payload_bytes(data, sources).and_then(|payload| {
                        let mut at = 0;
                        allocation_reference(&payload, &mut at)
                    });
                    out.push(RepresentationCandidate {
                        pcurve,
                        range: opt_range.unwrap_or_else(|| jet.range.endpoints()),
                        support: support_ref,
                        terminal_inferred: false,
                    });
                }
            } else if let Some((support_ref, pcurve, range)) =
                super::standard_carriers::decode_u32_jet_pcurve_in_sources(
                    data, sources, record, refusal,
                )
            {
                out.push(RepresentationCandidate {
                    pcurve,
                    range: opt_range.unwrap_or(range),
                    support: Some(support_ref),
                    terminal_inferred: false,
                });
            }
        }
        (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x21) => {
            if let Some(spline) = record
                .payload_bytes(data, sources)
                .and_then(|payload| ChartSpline::read(&payload))
            {
                if spline.inferred_degree.is_some() {
                    refusal.push_nurbs_interiors_inferred(
                        record.byte_offset(),
                        [spline.inferred_degree, None],
                    );
                }
                out.push(RepresentationCandidate {
                    pcurve: PcurveGeometry::Nurbs {
                        nurbs: spline.nurbs,
                    },
                    range: opt_range.unwrap_or(spline.range),
                    support: Some(spline.support),
                    terminal_inferred: spline.terminal_inferred,
                });
            }
        }
        (ConsolidatedFamily::B, 0x18) => {
            let Some(payload) = record.payload_bytes(data, sources) else {
                return out;
            };
            let mut at = 0;
            let Some(support_ref) = allocation_reference(&payload, &mut at) else {
                return out;
            };
            let Some(line) = payload.get(at..).and_then(LineRecord::read) else {
                return out;
            };
            let line = line.line();
            let range = opt_range.unwrap_or(line.parameter_range);
            for reading in line.readings() {
                let (curve, range) = reading.increasing(range);
                let ChartShape::Line { origin, direction } = curve.shape else {
                    continue;
                };
                if let Ok(line) = LinePcurve::try_new(
                    Point2::new(origin[0], origin[1]),
                    Point2::new(direction[0], direction[1]),
                ) {
                    out.push(RepresentationCandidate {
                        pcurve: PcurveGeometry::Line(line),
                        range,
                        support: Some(support_ref),
                        terminal_inferred: false,
                    });
                }
            }
        }
        _ => {}
    }
    out
}

struct LiftedPlanContext<'a, 'r> {
    ctx: &'a DecodeContext<'a>,
    ir: &'a CadIr,
    data: &'a [u8],
    sources: &'a [Vec<SourceExtent>],
    journal: &'a AllocationJournal<'a>,
    carriers: &'a super::standard_carriers::StatedCarriers<'a>,
    jets: &'a HashMap<usize, crate::wire::records::ConsolidatedPcurve>,
    b2_revolutions: &'a HashMap<usize, (SolvedSurfaceGeometry, RationalArc)>,
    face_revolution_charts: &'a HashMap<cadmpeg_ir::ids::SurfaceId, (usize, RationalArc)>,
    topology: &'a TopologyRecords<'r>,
    edge_coedges: &'a HashMap<cadmpeg_ir::ids::EdgeId, Vec<usize>>,
    vertex_indices: &'a HashMap<cadmpeg_ir::ids::VertexId, usize>,
}

#[derive(Clone, Copy)]
struct LiftedEdgeTarget {
    edge_index: usize,
    curve_index: usize,
    procedure_index: usize,
    start_pos: cadmpeg_ir::math::Point3,
    end_pos: cadmpeg_ir::math::Point3,
}

fn resolve_support_surface_and_chart<'a>(
    env: &'a LiftedPlanContext<'a, '_>,
    rep_index: usize,
    support_ref: Option<AllocationReference>,
    face_surface: Option<(&'a cadmpeg_ir::ids::SurfaceId, &'a SolvedSurfaceGeometry)>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<
    Option<(
        std::borrow::Cow<'a, SolvedSurfaceGeometry>,
        ConsolidatedCarrierChart,
        bool,
    )>,
    CodecError,
> {
    if let Some(sref) = support_ref {
        if let Some(raw_support) = env.journal.resolve_reference(rep_index, sref) {
            let support_rec = env
                .journal
                .index(raw_support.source_index(), raw_support.source_range().start)
                .and_then(|start_index| {
                    super::standard_carriers::unwrap_surface_alias_record(
                        env.data,
                        env.sources,
                        env.journal,
                        start_index,
                        raw_support,
                        0,
                        Some(refusal),
                    )
                })
                .map_or(raw_support, |(_, resolved, _)| resolved);
            match (support_rec.family(), support_rec.class()) {
                (ConsolidatedFamily::B, 0x2d) => {
                    let pos = support_rec.byte_offset();
                    if let Some((id, solved @ SolvedSurfaceGeometry::Nurbs(_))) = face_surface {
                        if let Some((_, chart)) = env
                            .face_revolution_charts
                            .get(id)
                            .filter(|(revolution, _)| *revolution == pos)
                        {
                            return Ok(Some((
                                std::borrow::Cow::Borrowed(solved),
                                ConsolidatedCarrierChart::Revolution(*chart),
                                true,
                            )));
                        }
                    }
                    if let Some((surface, chart)) = env.b2_revolutions.get(&pos) {
                        return Ok(Some((
                            std::borrow::Cow::Borrowed(surface),
                            ConsolidatedCarrierChart::Revolution(*chart),
                            false,
                        )));
                    }
                }
                _ => {
                    if let Some((surface, chart)) = env.carriers.resolve(support_rec, refusal)? {
                        let on_spline = matches!(surface, SolvedSurfaceGeometry::Nurbs(_));
                        let attach = !on_spline
                            || matches!(face_surface, Some((_, SolvedSurfaceGeometry::Nurbs(_))));
                        return Ok(Some((std::borrow::Cow::Owned(surface), chart, attach)));
                    }
                }
            }
        }
    }
    if let Some((face_surface_id, solved @ SolvedSurfaceGeometry::Nurbs(_))) = face_surface {
        let chart = env
            .face_revolution_charts
            .get(face_surface_id)
            .map_or(ConsolidatedCarrierChart::Identity, |(_, chart)| {
                ConsolidatedCarrierChart::Revolution(*chart)
            });
        return Ok(Some((std::borrow::Cow::Borrowed(solved), chart, true)));
    }
    Ok(None)
}

fn reparameterize_revolution_pcurve(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    turn: RationalArc,
    range: [f64; 2],
) -> Result<Option<PcurveGeometry>, CodecError> {
    if let PcurveGeometry::Line(line) = pcurve {
        let origin = line.origin().get();
        let direction = *line.direction().as_raw();
        if direction.v == 0.0 {
            let mapped_v = turn.parameter_from_even(origin.v);
            if mapped_v.is_finite() {
                if let Ok(mapped) = LinePcurve::try_new(Point2::new(origin.u, mapped_v), direction)
                {
                    return Ok(Some(PcurveGeometry::Line(mapped)));
                }
            }
        }
    }
    let fit = super::rolling_ball_patch::fit_refusable_edge(
        range,
        super::rolling_ball_patch::pcurve_seed_knots(pcurve),
        |t| {
            let uv = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                ctx, pcurve, t,
            ))?;
            Ok::<_, ResourceLimit>(uv.and_then(|uv| {
                let mapped_v = turn.parameter_from_even(uv.get().v);
                mapped_v.is_finite().then_some([uv.get().u, mapped_v, 0.0])
            }))
        },
        REVOLUTION_PCURVE_FIT_TOLERANCE,
    )?;
    let Some(fit) = fit else {
        return Ok(None);
    };
    let poles = fit
        .control_points()
        .iter()
        .map(|point| {
            let p = point.get();
            Point2::new(p.x, p.y)
        })
        .collect();
    let weights: Option<Vec<f64>> = fit.weights().map(|w| w.iter().map(|v| v.get()).collect());
    let Ok(nurbs) =
        PcurveNurbs::from_lanes(fit.degree(), fit.knots().clone(), poles, weights, false)
    else {
        return Ok(None);
    };
    Ok(Some(PcurveGeometry::Nurbs { nurbs }))
}

fn unique_matching_coedge(matching: &[usize]) -> Option<usize> {
    match matching {
        &[single] => Some(single),
        _ => None,
    }
}

#[inline(never)]
fn build_general_lifted_plan(
    env: &LiftedPlanContext<'_, '_>,
    target: LiftedEdgeTarget,
    candidates: &[LiftedCandidate<'_>],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<Plan>, CodecError> {
    let LiftedPlanContext {
        ctx,
        ir,
        data,
        journal,
        jets,
        topology,
        edge_coedges,
        vertex_indices,
        ..
    } = env;
    let LiftedEdgeTarget {
        edge_index,
        curve_index,
        procedure_index,
        start_pos,
        end_pos,
    } = target;
    let edge = &ir.geometry.edges[edge_index];
    let Some(ends) = &edge.ends else {
        return Ok(None);
    };
    let Some(&start_idx) = vertex_indices.get(&ends.start) else {
        return Ok(None);
    };
    let Some(&end_idx) = vertex_indices.get(&ends.end) else {
        return Ok(None);
    };
    let edge_tolerance = edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get);
    let base_tols = [start_idx, end_idx].map(|index| {
        lifted_endpoint_allowance(
            ir.tolerances.linear,
            edge_tolerance,
            ir.geometry.vertices[index]
                .tolerance
                .map(cadmpeg_ir::scalar::PositiveLength::get),
        )
    });

    let mut chosen: Option<Plan> = None;
    let sides = edge_coedges.get(&edge.id).map_or(&[][..], Vec::as_slice);
    let solved_surface = |coedge: usize| {
        let surface = topology.coedge_surface(&ir.geometry.coedges[coedge])?;
        match &surface.geometry {
            SurfaceGeometry::Solved(solved)
                if !matches!(solved, SolvedSurfaceGeometry::Unknown { .. }) =>
            {
                Some((&surface.id, solved))
            }
            _ => None,
        }
    };

    // An edge without face tags states no side. The face that has the frame of
    // the surface of the record is then the side.
    let on_face =
        |pcurve: &PcurveGeometry, carrier: &SolvedSurfaceGeometry, side: Option<usize>| {
            let mut fits = side
                .as_ref()
                .map_or(sides, std::slice::from_ref)
                .iter()
                .filter_map(|&side| {
                    let (_, face) = solved_surface(side)?;
                    let image = super::rechart_solved_surface_pcurve(pcurve, carrier, face);
                    Some((image.ok()??, side))
                });
            fits.next().filter(|_| fits.next().is_none())
        };

    for &(rep, opt_range, opt_face_tag) in candidates {
        let Some(rep_index) = journal.index(rep.source_index(), rep.source_range().start) else {
            continue;
        };
        let coedge_index = opt_face_tag.and_then(|face_tag| {
            let matching: Vec<usize> = sides
                .iter()
                .copied()
                .filter(|&ci| {
                    let c = &ir.geometry.coedges[ci];
                    topology.coedge_surface(c).is_some_and(|s| {
                        source_tag(s.source_object.as_ref(), "carrier") == Some(face_tag)
                    })
                })
                .collect();
            unique_matching_coedge(&matching)
        });
        if let Some(plan) = &chosen {
            let lacks_a_pcurve = |side: &usize| {
                ir.geometry.coedges[*side].pcurves.is_empty()
                    && plan
                        .face_pcurves
                        .iter()
                        .all(|pcurve| pcurve.coedge != *side)
            };
            if !coedge_index
                .as_ref()
                .map_or(sides, std::slice::from_ref)
                .iter()
                .any(lacks_a_pcurve)
            {
                continue;
            }
        }
        let face_surface = coedge_index.and_then(solved_surface);

        for RepresentationCandidate {
            pcurve: pcurve_raw,
            range,
            support: support_ref,
            terminal_inferred,
        } in decode_representation_candidates(data, env.sources, rep, opt_range, jets, refusal)
        {
            if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
                continue;
            }
            let Some((eval_surface, chart, mut attach_nurbs_pcurve)) =
                resolve_support_surface_and_chart(
                    env,
                    rep_index,
                    support_ref,
                    face_surface,
                    refusal,
                )?
            else {
                continue;
            };
            if let Some(conic) = super::standard_carriers::exact_analytic_conic_isoline(
                &pcurve_raw,
                &eval_surface,
                &chart,
                range,
            ) {
                let Some((forward_geom, forward_range, forward_pcurve)) =
                    conic.into_curve_and_pcurve(false)
                else {
                    continue;
                };
                let mut lifted_endpoints = Vec::with_capacity(2);
                for parameter in forward_range {
                    let point = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::curve_point(
                                *ctx,
                                &CurveGeometry::Solved(forward_geom.clone()),
                                parameter,
                            ),
                        )?,
                    )?;
                    if let Some(point) = point {
                        lifted_endpoints.push(point.get());
                    }
                }
                let [first, last] = lifted_endpoints[..] else {
                    continue;
                };
                let ends = [start_pos, end_pos];
                let Some(sense) = sense_at_vertices([first, last], ends, |image, end| {
                    endpoint_matches(image, ends[end], base_tols[end])
                }) else {
                    continue;
                };
                let (geom_out, raw_range, pcurve_out) = if sense == Sense::Reversed {
                    let Some(conic_rev) = super::standard_carriers::exact_analytic_conic_isoline(
                        &pcurve_raw,
                        &eval_surface,
                        &chart,
                        range,
                    ) else {
                        continue;
                    };
                    let Some(reversed) = conic_rev.into_curve_and_pcurve(true) else {
                        continue;
                    };
                    reversed
                } else {
                    (forward_geom, forward_range, forward_pcurve)
                };
                let Ok(curve_range) = ParameterInterval::new(raw_range) else {
                    continue;
                };
                let attachable_pcurve = on_face(&pcurve_out, &eval_surface, coedge_index)
                    .filter(|&(_, side)| ir.geometry.coedges[side].pcurves.is_empty())
                    .map(|(geometry, coedge)| FacePcurve {
                        coedge,
                        isoparametric: pcurve_isoparametric(&geometry),
                        geometry,
                        range: curve_range,
                        source_pos: rep.byte_offset(),
                        source_family: source_family(rep),
                        terminal_inferred,
                        fit_tolerance: None,
                    });
                match &mut chosen {
                    None => {
                        chosen = Some(Plan {
                            edge: edge_index,
                            curve: curve_index,
                            procedure: procedure_index,
                            face_pcurves: attachable_pcurve.into_iter().collect(),
                            curve_cache: geom_out,
                            curve_range,
                            curve_fit_tolerance: None,
                            plane_pcurve: None,
                            plane_projection_gap: None,
                        });
                        break;
                    }
                    Some(plan) => {
                        if let Some(entry) = attachable_pcurve {
                            if !plan
                                .face_pcurves
                                .iter()
                                .any(|pcurve| pcurve.coedge == entry.coedge)
                            {
                                plan.face_pcurves.push(entry);
                            }
                        }
                        break;
                    }
                }
            }
            let Some((mut lifted, fit_tolerance)) = super::standard_carriers::lift_pcurve_to_3d(
                ctx,
                &pcurve_raw,
                &eval_surface,
                &chart,
                range,
                refusal,
            )?
            else {
                continue;
            };
            let mut lifted_endpoints = Vec::with_capacity(2);
            for parameter in range {
                let point =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::nurbs_curve_point_at(*ctx, &lifted, parameter),
                    )?)?;
                if let Some(point) = point {
                    lifted_endpoints.push(point.get());
                }
            }
            let [first, last] = lifted_endpoints[..] else {
                continue;
            };
            let ends = [start_pos, end_pos];
            let Some(sense) = sense_at_vertices([first, last], ends, |image, end| {
                endpoint_matches(image, ends[end], base_tols[end])
            }) else {
                continue;
            };
            let mut pcurve_out = pcurve_raw;
            if sense == Sense::Reversed {
                let Ok(rev_curve) = crate::nurbs::reverse_nurbs_curve(&lifted, range) else {
                    continue;
                };
                lifted = rev_curve;
                if attach_nurbs_pcurve {
                    if let Some(rev_pc) = crate::nurbs::reverse_pcurve_geometry(
                        &pcurve_out,
                        range,
                        refusal,
                        "lifted consolidated pcurve",
                    ) {
                        pcurve_out = rev_pc;
                    } else {
                        attach_nurbs_pcurve = false;
                    }
                }
            }
            let geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted.clone()));
            let Some(canonical) = crate::nurbs::canonical_model_curve_range(
                &geom,
                range,
                refusal,
                "lifted consolidated curve",
            ) else {
                continue;
            };
            let Ok(curve_range) = ParameterInterval::new(canonical) else {
                continue;
            };
            let mut matched_ends = 0;
            for ((parameter, stored), allowance) in [
                (curve_range.endpoints()[0], start_pos),
                (curve_range.endpoints()[1], end_pos),
            ]
            .into_iter()
            .zip(base_tols)
            {
                let point =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::nurbs_curve_point_at(*ctx, &lifted, parameter),
                    )?)?;
                let Some(point) = point else { break };
                if !endpoint_matches(point.get(), stored, allowance) {
                    break;
                }
                matched_ends += 1;
            }
            if matched_ends != 2 {
                continue;
            }
            let mut attached = None;
            if attach_nurbs_pcurve {
                attached = match &chart {
                    ConsolidatedCarrierChart::Revolution(turn) => reparameterize_revolution_pcurve(
                        ctx,
                        &pcurve_out,
                        *turn,
                        curve_range.endpoints(),
                    )?
                    .zip(coedge_index),
                    ConsolidatedCarrierChart::Scaled(map) => super::affine_pcurve_image(
                        &pcurve_out,
                        |uv| map.point(uv),
                        |step| map.derivative(step),
                    )
                    .ok()
                    .flatten()
                    .and_then(|image| on_face(&image, &eval_surface, coedge_index)),
                    _ if matches!(*eval_surface, SolvedSurfaceGeometry::Plane(_)) => {
                        on_face(&pcurve_out, &eval_surface, coedge_index)
                    }
                    _ => coedge_index.map(|side| (pcurve_out, side)),
                };
            }
            let lifted_fit_tolerance =
                fit_tolerance.and_then(|tol| FitTolerance::try_new(tol).ok());
            let attachable_pcurve = attached
                .filter(|&(_, side)| ir.geometry.coedges[side].pcurves.is_empty())
                .map(|(geometry, coedge)| FacePcurve {
                    coedge,
                    isoparametric: pcurve_isoparametric(&geometry),
                    geometry,
                    range: curve_range,
                    source_pos: rep.byte_offset(),
                    source_family: source_family(rep),
                    terminal_inferred,
                    fit_tolerance: lifted_fit_tolerance,
                });
            match &mut chosen {
                None => {
                    chosen = Some(Plan {
                        edge: edge_index,
                        curve: curve_index,
                        procedure: procedure_index,
                        face_pcurves: attachable_pcurve.into_iter().collect(),
                        curve_cache: SolvedCurveGeometry::Nurbs(lifted),
                        curve_range,
                        curve_fit_tolerance: lifted_fit_tolerance,
                        plane_pcurve: None,
                        plane_projection_gap: None,
                    });
                    break;
                }
                Some(plan) => {
                    if let Some(entry) = attachable_pcurve {
                        if !plan
                            .face_pcurves
                            .iter()
                            .any(|pcurve| pcurve.coedge == entry.coedge)
                        {
                            plan.face_pcurves.push(entry);
                        }
                    }
                    break;
                }
            }
        }
    }
    Ok(chosen)
}

fn line_curve(
    ctx: &DecodeContext<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
    data: &[u8],
    record: &ConsolidatedRecord,
    geometry: &SurfaceGeometry,
    parameter_range: [f64; 2],
    endpoint_constraints: [(cadmpeg_ir::math::Point3, f64); 2],
) -> Result<Option<(NurbsCurve, PcurveGeometry, ParameterInterval)>, CodecError> {
    let [(start, start_tolerance), (end, end_tolerance)] = endpoint_constraints;
    let endpoints = [start, end];
    let endpoint_tolerances = [start_tolerance, end_tolerance];
    let Some(payload) = record.payload().and_then(|range| data.get(range)) else {
        return Ok(None);
    };
    let mut at = 0;
    let Some(operand) = CompactUnsigned::read(payload, &mut at) else {
        return Ok(None);
    };
    let Some(side) = chart_side_payload(payload, record.byte_offset(), operand.value()) else {
        return Ok(None);
    };
    let mut chosen: Option<([f64; 2], bool)> = None;
    for line in side.line.readings() {
        let uv = parameter_range.map(|t| line.point(t));
        let mut lifted = Vec::new();
        for [u, v] in uv {
            let p = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, geometry, u, v),
            )?)?;
            let Some(p) = p else { break };
            lifted.push(p.get());
        }
        let [first, last] = lifted[..] else {
            continue;
        };
        let Some(sense) = sense_at_vertices([first, last], endpoints, |image, end| {
            endpoint_matches(image, endpoints[end], endpoint_tolerances[end])
        }) else {
            continue;
        };
        let varying = match side.axis {
            ChartAxis::U => [uv[0][1], uv[1][1]],
            ChartAxis::V => [uv[0][0], uv[1][0]],
        };
        let interval = [varying[0].min(varying[1]), varying[0].max(varying[1])];
        let start_parameter = match sense {
            Sense::Forward => varying[0],
            Sense::Reversed => varying[1],
        };
        let reversed = start_parameter > interval[0];
        if let Some((previous, previous_reversed)) = chosen {
            if (previous[0] - interval[0]).abs() > PARAMETER_TOLERANCE
                || (previous[1] - interval[1]).abs() > PARAMETER_TOLERANCE
                || previous_reversed != reversed
            {
                return Ok(None);
            }
        } else {
            chosen = Some((interval, reversed));
        }
    }
    let Some((interval, reversed)) = chosen else {
        return Ok(None);
    };
    let axis = match side.axis {
        ChartAxis::U => SurfaceParameterAxis::U,
        ChartAxis::V => SurfaceParameterAxis::V,
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = geometry else {
        return Ok(None);
    };
    let Some(mut cache) = cadmpeg_ir::eval::nurbs_surface_isocurve(ctx, surface, axis, side.fixed)?
    else {
        return Ok(None);
    };
    let (origin, direction) = match side.axis {
        ChartAxis::U => (Point2::new(side.fixed, 0.0), Point2::new(0.0, 1.0)),
        ChartAxis::V => (Point2::new(0.0, side.fixed), Point2::new(1.0, 0.0)),
    };
    let Ok(line) = LinePcurve::try_new(origin, direction) else {
        return Ok(None);
    };
    let mut line = PcurveGeometry::Line(line);
    if reversed {
        let Ok(reversed_cache) = crate::nurbs::reverse_nurbs_curve(&cache, interval) else {
            return Ok(None);
        };
        cache = reversed_cache;
        let PcurveGeometry::Line(original) = &line else {
            return Ok(None);
        };
        let origin = original.origin().as_raw();
        let direction = original.direction().as_raw();
        let sum = interval[0] + interval[1];
        let Ok(reversed_line) = LinePcurve::try_new(
            Point2::new(origin.u + sum * direction.u, origin.v + sum * direction.v),
            Point2::new(-direction.u, -direction.v),
        ) else {
            return Ok(None);
        };
        line = PcurveGeometry::Line(reversed_line);
    }
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cache.clone()));
    let Some(interval) = crate::nurbs::canonical_model_curve_range(
        &geometry,
        interval,
        refusal,
        "weighted surface curve",
    ) else {
        return Ok(None);
    };
    let Ok(range) = ParameterInterval::new(interval) else {
        return Ok(None);
    };
    Ok(Some((cache, line, range)))
}

pub(in crate::families) struct WeightedEdgesSource<'a> {
    pub(in crate::families) data: &'a [u8],
    pub(in crate::families) sources: &'a [Vec<SourceExtent>],
    pub(in crate::families) records: &'a [ConsolidatedRecord],
    pub(in crate::families) journal: &'a AllocationJournal<'a>,
    pub(in crate::families) face_carriers: &'a super::standard_carriers::Unique5fCarriers<'a>,
    pub(in crate::families) owners: &'a OwnerClosureIndex,
    pub(in crate::families) carrier_tables: &'a super::standard_carriers::FileCarrierTables,
    pub(in crate::families) edge_tables: &'a FileEdgeTables,
}

#[derive(Default)]
pub(super) struct EdgeNodes {
    pub(super) full: HashMap<u64, Option<(usize, B2EdgeNode)>>,
    four_ref: HashMap<u64, Option<(usize, CompactEdgeEndpoints)>>,
}

impl EdgeNodes {
    fn read(data: &[u8], records: &[ConsolidatedRecord], journal: &AllocationJournal<'_>) -> Self {
        let mut nodes = Self::default();
        for (index, record) in records.iter().enumerate() {
            if record.family() != ConsolidatedFamily::B || record.class() != 0x5e {
                continue;
            }
            let Some(tag) = journal.absolute_address(index) else {
                continue;
            };
            if let Some(node) =
                b2_edge_nodes_from_records(data, std::slice::from_ref(record)).next()
            {
                cadmpeg_core::decode::insert_unique(&mut nodes.full, tag, (index, node));
            } else if let Some(endpoints) = record
                .payload()
                .and_then(|range| data.get(range))
                .and_then(parse_four_ref_edge_node)
            {
                cadmpeg_core::decode::insert_unique(&mut nodes.four_ref, tag, (index, endpoints));
            }
        }
        nodes
    }
}

#[derive(Default)]
pub(in crate::families) struct FileEdgeTables {
    nodes: std::cell::OnceCell<EdgeNodes>,
    jets: std::cell::OnceCell<HashMap<usize, crate::wire::records::ConsolidatedPcurve>>,
}

impl FileEdgeTables {
    pub(super) fn nodes(
        &self,
        data: &[u8],
        records: &[ConsolidatedRecord],
        journal: &AllocationJournal<'_>,
    ) -> &EdgeNodes {
        self.nodes
            .get_or_init(|| EdgeNodes::read(data, records, journal))
    }
}

/// The definition of a curve that has no solved form, if its records can still
/// state one: no pcurve of the definition is bound on a face of the edge.
fn open_procedure(
    ir: &CadIr,
    curve: &Curve,
    coedges: &[usize],
    procedures: &HashMap<ProceduralCurveId, usize>,
) -> Option<usize> {
    let CurveGeometry::Procedural {
        construction,
        cache: None | Some(SolvedCurveGeometry::Unknown { .. }),
    } = &curve.geometry
    else {
        return None;
    };
    let procedure = *procedures.get(construction)?;
    let context = support_context(ir.geometry.procedural_curves[procedure].definition())?;
    let bound = context.sides().iter().any(|side| side.pcurve.is_some())
        && coedges
            .iter()
            .any(|&coedge| !ir.geometry.coedges[coedge].pcurves.is_empty());
    let breaks = context
        .discontinuities()
        .is_some_and(|lanes| lanes.iter().any(|lane| !lane.is_empty()));
    (!bound && !breaks).then_some(procedure)
}

pub(in crate::families) fn attach_with_journal(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    source: &WeightedEdgesSource<'_>,
    freeform_surfaces: &[crate::families::a5a8::records::FreeformSurface],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<AttachResult, CodecError> {
    let WeightedEdgesSource {
        data,
        sources,
        records,
        journal,
        face_carriers,
        owners,
        carrier_tables,
        edge_tables,
    } = *source;
    let EdgeNodes {
        full: nodes,
        four_ref: four_ref_nodes,
    } = edge_tables.nodes(data, records, journal);
    if nodes.is_empty() && four_ref_nodes.is_empty() {
        return Ok(AttachResult::default());
    }
    let jets = edge_tables
        .jets
        .get_or_init(|| super::standard_carriers::pcurves_by_pos(data, records));
    let a5_by_pos: HashMap<_, _> = freeform_surfaces
        .iter()
        .map(|surface| (surface.pos, &surface.geometry))
        .collect();
    let revolution_map = super::standard_carriers::resolve_b2_revolutions(
        admission.context(),
        ir,
        super::standard_carriers::JournalCarrierSource {
            data,
            sources,
            records,
            journal,
            face_carriers,
            a5_carriers: freeform_surfaces,
            tables: carrier_tables,
        },
        refusal,
    )?;
    let curve_indices: HashMap<_, _> = ir
        .geometry
        .curves
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), i))
        .collect();
    let procedure_indices: HashMap<_, _> = ir
        .geometry
        .procedural_curves
        .iter()
        .enumerate()
        .map(|(index, procedure)| (procedure.id.clone(), index))
        .collect();
    let topology = TopologyRecords::new(&ir.geometry);
    let vertices: HashMap<_, _> = ir
        .geometry
        .vertices
        .iter()
        .filter_map(|v| Some((v.id.clone(), topology.points(v.point.as_str())?)))
        .collect();
    let vertex_indices: HashMap<_, _> = ir
        .geometry
        .vertices
        .iter()
        .enumerate()
        .map(|(i, vertex)| (vertex.id.clone(), i))
        .collect();
    let mut edge_coedges: HashMap<_, Vec<usize>> = HashMap::new();
    for (index, coedge) in ir.geometry.coedges.iter().enumerate() {
        edge_coedges
            .entry(coedge.edge.clone())
            .or_default()
            .push(index);
    }
    let mut plans = Vec::new();
    let carriers =
        carrier_tables
            .get(data, records)
            .stated(admission.context(), data, sources, &a5_by_pos);
    let plan_ctx = LiftedPlanContext {
        ctx: admission.context(),
        ir,
        data,
        sources,
        journal,
        carriers: &carriers,
        jets,
        b2_revolutions: &revolution_map.by_pos,
        face_revolution_charts: &revolution_map.by_face_surface,
        topology: &topology,
        edge_coedges: &edge_coedges,
        vertex_indices: &vertex_indices,
    };
    for (edge_index, edge) in ir.geometry.edges.iter().enumerate() {
        let Some(curve_index) = edge.curve().and_then(|id| curve_indices.get(id)).copied() else {
            continue;
        };
        let curve = &ir.geometry.curves[curve_index];
        let coedges = edge_coedges.get(&edge.id).map_or(&[][..], Vec::as_slice);
        let Some(procedure_index) = open_procedure(ir, curve, coedges, &procedure_indices) else {
            continue;
        };
        let Some(tag) = source_tag(curve.source_object.as_ref(), "edge-support") else {
            continue;
        };
        let Some(start) = edge.start().and_then(|vertex| vertices.get(vertex)) else {
            continue;
        };
        let Some(end) = edge.end().and_then(|vertex| vertices.get(vertex)) else {
            continue;
        };
        let Some(start_tag) = source_tag(start.source_object.as_ref(), "vertex") else {
            continue;
        };
        let Some(end_tag) = source_tag(end.source_object.as_ref(), "vertex") else {
            continue;
        };
        let target = LiftedEdgeTarget {
            edge_index,
            curve_index,
            procedure_index,
            start_pos: start.position().get(),
            end_pos: end.position().get(),
        };
        let Some(Some((node_index, node))) = nodes.get(&tag) else {
            if let Some(Some((node_index, compact))) = four_ref_nodes.get(&tag) {
                let (Some(a), Some(b)) = (
                    endpoint_address(
                        journal,
                        *node_index,
                        compact.start_vertex.value,
                        compact.start_vertex.encoding,
                    ),
                    endpoint_address(
                        journal,
                        *node_index,
                        compact.end_vertex.value,
                        compact.end_vertex.encoding,
                    ),
                ) else {
                    continue;
                };
                if !((a == start_tag && b == end_tag) || (a == end_tag && b == start_tag)) {
                    continue;
                }
                let next_map = journal
                    .record(node_index + 1)
                    .filter(|r| {
                        matches!(
                            (r.family(), r.class()),
                            (ConsolidatedFamily::A | ConsolidatedFamily::B, 0x23 | 0x25)
                        )
                    })
                    .map(|next_rec| (next_rec, node_index + 1));
                let candidates = collect_uncompressed_candidates(
                    data,
                    sources,
                    journal,
                    owners,
                    *node_index,
                    next_map,
                );
                if let Some(plan) =
                    build_general_lifted_plan(&plan_ctx, target, &candidates, refusal)?
                {
                    plans.push(plan);
                }
            }
            continue;
        };
        let Some(a) = endpoint_address(
            journal,
            *node_index,
            node.start_vertex_ref,
            node.reference_encodings[1],
        ) else {
            continue;
        };
        let Some(b) = endpoint_address(
            journal,
            *node_index,
            node.end_vertex_ref,
            node.reference_encodings[2],
        ) else {
            continue;
        };
        if !((a == start_tag && b == end_tag) || (a == end_tag && b == start_tag)) {
            continue;
        }
        let curve = AllocationReference {
            value: node.curve_ref,
            encoding: node.reference_encodings[0],
        };
        let Some(map_record) = journal
            .resolve_reference(*node_index, curve)
            .filter(|record| class25::is_class25_record(record))
        else {
            continue;
        };
        let Some(map_index) =
            journal.index(map_record.source_index(), map_record.source_range().start)
        else {
            continue;
        };
        let map_payload = map_record.payload_bytes_charged(
            admission.context(),
            data,
            sources,
            "catia_weighted_map_payload",
        )?;
        let parsed_map = map_payload
            .as_deref()
            .filter(|_| map_record.class() == 0x25)
            .and_then(class25::parse);
        let Some(map) = parsed_map else {
            let candidates = collect_uncompressed_candidates(
                data,
                sources,
                journal,
                owners,
                *node_index,
                Some((map_record, map_index)),
            );
            if !candidates.is_empty() {
                if let Some(plan) =
                    build_general_lifted_plan(&plan_ctx, target, &candidates, refusal)?
                {
                    plans.push(plan);
                }
            }
            continue;
        };
        let reps = class25_representations(journal, map_index, &map);
        let ranges = map_ranges(&map);
        let occurrences = (|| {
            let [Some(first), Some(second)] = [reps.target, reps.source] else {
                return None;
            };
            let mut representation_indices = Vec::new();
            let mut carrier_indices = Vec::new();
            for representation in [first, second] {
                let index = journal.index(
                    representation.source_index(),
                    representation.source_range().start,
                )?;
                let payload = representation.payload().and_then(|range| data.get(range))?;
                let mut at = 0;
                let operand = CompactUnsigned::read(payload, &mut at)?;
                let carrier = journal.resolve_weighted_distance(index, operand.value())?;
                let carrier_index =
                    journal.index(carrier.source_index(), carrier.source_range().start)?;
                representation_indices.push(index);
                carrier_indices.push(carrier_index);
            }
            let representation_indices = <[usize; 2]>::try_from(representation_indices).ok()?;
            let carrier_indices = <[usize; 2]>::try_from(carrier_indices).ok()?;
            let face_tags: Vec<_> = edge_coedges
                .get(&edge.id)
                .into_iter()
                .flatten()
                .filter_map(|index| {
                    let coedge = &ir.geometry.coedges[*index];
                    let surface = topology.coedge_surface(coedge)?;
                    source_tag(surface.source_object.as_ref(), "carrier")
                })
                .collect();
            let face_tags = <[u64; 2]>::try_from(face_tags).ok()?;
            owners.bind(
                *node_index,
                representation_indices,
                carrier_indices,
                face_tags,
            )
        })();
        let mut plan: Option<Plan> = None;
        if let Some(occurrences) = occurrences {
            for ((representation, range), occurrence) in [reps.target, reps.source]
                .into_iter()
                .zip(ranges)
                .zip(occurrences)
            {
                let (Some(line), Some(range)) = (representation, range) else {
                    continue;
                };
                if line.family() != ConsolidatedFamily::B || line.class() != 0x18 {
                    continue;
                }
                let Some(line_index) =
                    journal.index(line.source_index(), line.source_range().start)
                else {
                    continue;
                };
                let Some(carrier) = b18_support(data, journal, line_index) else {
                    continue;
                };
                if carrier.family() != ConsolidatedFamily::A || carrier.class() != 0x34 {
                    continue;
                }
                let Some(surface) = a5_by_pos.get(&carrier.byte_offset()) else {
                    continue;
                };
                let face_coedges: Vec<_> = edge_coedges
                    .get(&edge.id)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|i| {
                        let c = &ir.geometry.coedges[*i];
                        topology.coedge_surface(c).is_some_and(|s| {
                            source_tag(s.source_object.as_ref(), "carrier")
                                == Some(occurrence.face_tag)
                                && matches!(
                                    &s.geometry,
                                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                                        face_surface
                                    )) if face_surface == *surface
                                )
                        })
                    })
                    .collect();
                if face_coedges.len() != 1 {
                    continue;
                }
                let add_face_pcurve = ir.geometry.coedges[face_coedges[0]].pcurves.is_empty();
                let Some(ends) = &edge.ends else {
                    continue;
                };
                let Some(&start_index) = vertex_indices.get(&ends.start) else {
                    continue;
                };
                let Some(&end_index) = vertex_indices.get(&ends.end) else {
                    continue;
                };
                let endpoint_tolerances = [start_index, end_index].map(|index| {
                    ir.geometry.vertices[index]
                        .tolerance
                        .map_or(ir.tolerances.linear.get(), |t| {
                            t.get().max(ir.tolerances.linear.get())
                        })
                });
                let Some(face_surface) =
                    topology.coedge_surface(&ir.geometry.coedges[face_coedges[0]])
                else {
                    continue;
                };
                let Some((cache, line_geometry, interval)) = line_curve(
                    admission.context(),
                    refusal,
                    data,
                    line,
                    &face_surface.geometry,
                    range,
                    [
                        (start.position().get(), endpoint_tolerances[0]),
                        (end.position().get(), endpoint_tolerances[1]),
                    ],
                )?
                else {
                    continue;
                };
                if let Some(existing) = &mut plan {
                    if add_face_pcurve
                        && !existing
                            .face_pcurves
                            .iter()
                            .any(|pcurve| pcurve.coedge == face_coedges[0])
                    {
                        existing.face_pcurves.push(FacePcurve {
                            coedge: face_coedges[0],
                            isoparametric: pcurve_isoparametric(&line_geometry),
                            geometry: line_geometry,
                            range: interval,
                            source_pos: line.byte_offset(),
                            source_family: "consolidated_b18",
                            terminal_inferred: false,
                            fit_tolerance: None,
                        });
                    }
                    continue;
                }
                let mut curve_cache = cache;
                let mut curve_range = interval;
                let mut plane_pcurve: Option<FacePcurve> = None;
                let mut plane_projection_gap = None;
                for ((other, other_range), other_occurrence) in [reps.target, reps.source]
                    .into_iter()
                    .zip(ranges)
                    .zip(occurrences)
                {
                    let (Some(other), Some(other_range)) = (other, other_range) else {
                        continue;
                    };
                    if other.family() != ConsolidatedFamily::B || other.class() != 0x20 {
                        continue;
                    }
                    let Some(jet) = jets.get(&other.byte_offset()) else {
                        continue;
                    };
                    let Some(other_index) =
                        journal.index(other.source_index(), other.source_range().start)
                    else {
                        continue;
                    };
                    let Some(support) =
                        journal.resolve_weighted_distance(other_index, jet.support_id)
                    else {
                        continue;
                    };
                    if support.family() != ConsolidatedFamily::B || support.class() != 0x27 {
                        continue;
                    }
                    let Some((plane, _)) = support
                        .payload_bytes_charged(
                            admission.context(),
                            data,
                            sources,
                            "catia_weighted_support_payload",
                        )?
                        .and_then(|payload| plane_record(&payload))
                    else {
                        continue;
                    };
                    let plane_coedges: Vec<_> = edge_coedges
                        .get(&edge.id)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|i| {
                            let c = &ir.geometry.coedges[*i];
                            let Some(face_surface) = topology.coedge_surface(c) else {
                                return false;
                            };
                            if source_tag(face_surface.source_object.as_ref(), "carrier")
                                != Some(other_occurrence.face_tag)
                            {
                                return false;
                            }
                            matches!(
                                face_surface.geometry,
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                            )
                        })
                        .collect();
                    if plane_coedges.len() != 1 {
                        continue;
                    }
                    let Some(native_pcurve) = super::consolidated_jet_pcurve(
                        jet,
                        &ConsolidatedCarrierChart::Identity,
                        refusal,
                    ) else {
                        continue;
                    };
                    let Some(lifted) =
                        super::weighted_plane::lift_plane_pcurve(&native_pcurve, &plane, refusal)
                    else {
                        continue;
                    };
                    let Ok(source_range) = ParameterInterval::new(other_range) else {
                        continue;
                    };
                    let mut lifted_endpoints = Vec::new();
                    for parameter in other_range {
                        let point = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                                    admission.context(),
                                    &lifted,
                                    parameter,
                                ),
                            )?,
                        )?;
                        if let Some(point) = point {
                            lifted_endpoints.push(point.get());
                        }
                    }
                    let [first, last] = lifted_endpoints[..] else {
                        continue;
                    };
                    let ends = [start.position().get(), end.position().get()];
                    let Some(sense) = sense_at_vertices([first, last], ends, |image, end| {
                        endpoint_matches(image, ends[end], endpoint_tolerances[end])
                    }) else {
                        continue;
                    };
                    let coedge = &ir.geometry.coedges[plane_coedges[0]];
                    let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(face_plane))) =
                        topology.coedge_surface(coedge).map(|s| &s.geometry)
                    else {
                        continue;
                    };
                    let source_u = *plane.frame().reference().as_raw();
                    let source_v = plane.frame().axis().as_raw().cross(source_u);
                    let face_u = *face_plane.frame().reference().as_raw();
                    let face_v = face_plane.frame().axis().as_raw().cross(face_u);
                    let offset = plane.origin().get().vector_from(face_plane.origin().get());
                    let face_axis = *face_plane.frame().axis().as_raw();
                    let source_axis = *plane.frame().axis().as_raw();
                    let compatible = source_axis.cross(face_axis).norm() <= PLANE_NORMAL_TOLERANCE
                        && source_axis.dot(offset).abs() <= PLANE_OFFSET_TOLERANCE;
                    let chart = ConsolidatedCarrierChart::Rigid {
                        linear: [
                            [source_u.dot(face_u), source_v.dot(face_u)],
                            [source_u.dot(face_v), source_v.dot(face_v)],
                        ],
                        offset: [offset.dot(face_u), offset.dot(face_v)],
                    };
                    let mut pcurve = compatible
                        .then(|| super::consolidated_jet_pcurve(jet, &chart, refusal))
                        .flatten();
                    let mut lifted = lifted;
                    if sense == Sense::Reversed {
                        let Ok(reversed) = crate::nurbs::reverse_nurbs_curve(&lifted, other_range)
                        else {
                            continue;
                        };
                        lifted = reversed;
                        pcurve = pcurve.and_then(|pcurve| {
                            crate::nurbs::reverse_pcurve_geometry(
                                &pcurve,
                                other_range,
                                refusal,
                                "weighted plane pcurve",
                            )
                        });
                    }
                    let geometry =
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted.clone()));
                    let Some(canonical) = crate::nurbs::canonical_model_curve_range(
                        &geometry,
                        source_range.endpoints(),
                        refusal,
                        "weighted plane curve",
                    ) else {
                        continue;
                    };
                    let Ok(source_range) = ParameterInterval::new(canonical) else {
                        continue;
                    };
                    if compatible {
                        if ir.geometry.coedges[plane_coedges[0]].pcurves.is_empty() {
                            plane_pcurve = pcurve
                                .map(|geometry| FacePcurve {
                                    coedge: plane_coedges[0],
                                    geometry,
                                    range: source_range,
                                    source_pos: other.byte_offset(),
                                    source_family: source_family(other),
                                    isoparametric: None,
                                    terminal_inferred: false,
                                    fit_tolerance: match &map.accuracy {
                                        class25::Class25Accuracy::Fitted {
                                            fit_tolerance, ..
                                        } => FitTolerance::try_new(fit_tolerance.get()).ok(),
                                        class25::Class25Accuracy::Elided { .. } => None,
                                    },
                                })
                                .or_else(|| {
                                    let (geometry, bound) = super::weighted_plane::project_curve(
                                        &curve_cache,
                                        face_plane,
                                        refusal,
                                    )?;
                                    plane_projection_gap = Some(bound.get());
                                    Some(FacePcurve {
                                        coedge: plane_coedges[0],
                                        geometry,
                                        range: curve_range,
                                        source_pos: line.byte_offset(),
                                        source_family: "consolidated_b18",
                                        isoparametric: None,
                                        terminal_inferred: false,
                                        fit_tolerance: Some(bound),
                                    })
                                });
                        }
                        break;
                    }
                    curve_cache = lifted;
                    curve_range = source_range;
                    if ir.geometry.coedges[plane_coedges[0]].pcurves.is_empty() {
                        if let Some((geometry, bound)) =
                            super::weighted_plane::project_curve(&curve_cache, face_plane, refusal)
                        {
                            plane_projection_gap = Some(bound.get());
                            plane_pcurve = Some(FacePcurve {
                                coedge: plane_coedges[0],
                                geometry,
                                range: curve_range,
                                source_pos: other.byte_offset(),
                                source_family: source_family(other),
                                isoparametric: None,
                                terminal_inferred: false,
                                fit_tolerance: Some(bound),
                            });
                        }
                    }
                    break;
                }
                let mut matched_ends = 0;
                for (parameter, vertex_id, stored) in [
                    (
                        curve_range.endpoints()[0],
                        &ends.start,
                        start.position().get(),
                    ),
                    (curve_range.endpoints()[1], &ends.end, end.position().get()),
                ] {
                    let point = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                                admission.context(),
                                &curve_cache,
                                parameter,
                            ),
                        )?,
                    )?;
                    let Some(point) = point else { break };
                    let point = point.get();
                    let Some(&vertex_index) = vertex_indices.get(vertex_id) else {
                        break;
                    };
                    let existing = ir.geometry.vertices[vertex_index]
                        .tolerance
                        .map_or(ir.tolerances.linear.get(), |t| {
                            t.get().max(ir.tolerances.linear.get())
                        });
                    if !endpoint_matches(point, stored, existing) {
                        break;
                    }
                    matched_ends += 1;
                }
                if matched_ends != 2 {
                    continue;
                }
                plan = Some(Plan {
                    edge: edge_index,
                    curve: curve_index,
                    procedure: procedure_index,
                    face_pcurves: if add_face_pcurve {
                        vec![FacePcurve {
                            coedge: face_coedges[0],
                            isoparametric: pcurve_isoparametric(&line_geometry),
                            geometry: line_geometry,
                            range: interval,
                            source_pos: line.byte_offset(),
                            source_family: "consolidated_b18",
                            terminal_inferred: false,
                            fit_tolerance: None,
                        }]
                    } else {
                        Vec::new()
                    },
                    curve_cache: SolvedCurveGeometry::Nurbs(curve_cache),
                    curve_range,
                    curve_fit_tolerance: None,
                    plane_pcurve,
                    plane_projection_gap,
                });
            }
        }
        if plan.is_none() {
            let candidates: Vec<_> = [reps.target, reps.source]
                .into_iter()
                .zip(ranges)
                .enumerate()
                .filter_map(|(slot, (rep, range))| {
                    let face_tag = occurrences.map(|occ| occ[slot].face_tag);
                    Some((rep?, range, face_tag))
                })
                .collect();
            plan = build_general_lifted_plan(&plan_ctx, target, &candidates, refusal)?;
        }
        if let Some(plan) = plan {
            plans.push(plan);
        }
    }
    emit_plans(ir, annotations, plans, refusal, admission)
}

fn emit_plans(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    plans: Vec<Plan>,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut crate::admission::FamilyEntityAdmission<'_, '_>,
) -> Result<AttachResult, CodecError> {
    let count = plans.len();
    let pcurve_count = plans
        .iter()
        .map(|plan| plan.face_pcurves.len() + usize::from(plan.plane_pcurve.is_some()))
        .sum();
    for plan in plans {
        let curve = &mut ir.geometry.curves[plan.curve];
        let CurveGeometry::Procedural { cache, .. } = &mut curve.geometry else {
            continue;
        };
        *cache = Some(plan.curve_cache);
        annotations.derived(&curve.id, "geometry")?;
        ir.geometry.edges[plan.edge].set_param_range(Some(plan.curve_range));
        annotations.derived(&ir.geometry.edges[plan.edge].id, "carrier")?;
        let procedure = &mut ir.geometry.procedural_curves[plan.procedure];
        set_support_range(procedure, plan.curve_range);
        if let Some(tolerance) = plan.curve_fit_tolerance {
            procedure
                .require_cache_fit_tolerance(tolerance)
                .map_err(|error| CodecError::malformed(format!("fit tolerance: {error}")))?;
        }
        annotations.derived(&procedure.id, "definition")?;
        for pcurve in &plan.face_pcurves {
            if pcurve.terminal_inferred {
                refusal.push_pcurve_terminal_reading(pcurve.source_pos, 2);
            }
        }
        let face_pcurves = plan
            .face_pcurves
            .into_iter()
            .map(|pcurve| (pcurve, "weighted_surface_curve", None));
        let plane_pcurves = plan.plane_pcurve.into_iter().map(|pcurve| {
            let role = if plan.plane_projection_gap.is_some() {
                "projected_plane_curve"
            } else {
                "weighted_plane_curve"
            };
            (pcurve, role, plan.plane_projection_gap)
        });
        for (pcurve, role, projection_gap) in face_pcurves.chain(plane_pcurves) {
            let id = crate::resource::compose_index_id(
                &cadmpeg_ir::identity_namespace!("catia", "consolidated", "weighted-pcurve"),
                ir.geometry.pcurves.len(),
                cadmpeg_ir::ids::PcurveId::mint,
            )?;
            annotations.annotate(
                &id,
                format_args!("catia:{}", pcurve.source_family),
                cadmpeg_core::decode::u64_from_index(pcurve.source_pos),
                role,
                cadmpeg_ir::Exactness::Derived,
            )?;
            if let Some(gap) = projection_gap {
                refusal.push_plane_pcurve_projected(pcurve.source_pos, gap);
            } else if role == "weighted_plane_curve" {
                if let Some(tolerance) = pcurve.fit_tolerance {
                    refusal.push_parameter_map_pcurve_accuracy(pcurve.source_pos, tolerance.get());
                }
            }
            admission.charge()?;
            ir.geometry.pcurves.push(Pcurve {
                id: id.clone(),
                geometry: pcurve.geometry,
                metadata: PcurveMetadata::general(
                    None,
                    cadmpeg_ir::scalar::FiniteVector::new(pcurve.range.endpoints()),
                    pcurve.fit_tolerance,
                ),
            });
            let coedge = &mut ir.geometry.coedges[pcurve.coedge];
            let against = coedge.sense == Sense::Reversed;
            coedge.pcurves.push(PcurveUse {
                isoparametric: pcurve.isoparametric,
                ..PcurveUse::over(id, pcurve.range.endpoints(), against)
                    .map_err(CodecError::malformed)?
            });
            annotations.derived(&coedge.id, "pcurves")?;
        }
    }
    Ok(AttachResult {
        edges: count,
        pcurves: pcurve_count,
    })
}

fn pcurve_isoparametric(geometry: &PcurveGeometry) -> Option<bool> {
    const ISOPARAMETRIC_UV_TOLERANCE: f64 = 1.0e-12;
    match geometry {
        PcurveGeometry::Line(line) => {
            let dir = line.direction().as_raw();
            let du = dir.u.abs();
            let dv = dir.v.abs();
            Some(
                (du <= ISOPARAMETRIC_UV_TOLERANCE && dv > ISOPARAMETRIC_UV_TOLERANCE)
                    || (dv <= ISOPARAMETRIC_UV_TOLERANCE && du > ISOPARAMETRIC_UV_TOLERANCE),
            )
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let mut min_u = f64::INFINITY;
            let mut max_u = f64::NEG_INFINITY;
            let mut min_v = f64::INFINITY;
            let mut max_v = f64::NEG_INFINITY;
            for pt in nurbs.control_points() {
                let p = pt.get();
                min_u = min_u.min(p.u);
                max_u = max_u.max(p.u);
                min_v = min_v.min(p.v);
                max_v = max_v.max(p.v);
            }
            if !min_u.is_finite() || !max_u.is_finite() || !min_v.is_finite() || !max_v.is_finite()
            {
                return None;
            }
            let du = max_u - min_u;
            let dv = max_v - min_v;
            Some(
                (du <= ISOPARAMETRIC_UV_TOLERANCE && dv > ISOPARAMETRIC_UV_TOLERANCE)
                    || (dv <= ISOPARAMETRIC_UV_TOLERANCE && du > ISOPARAMETRIC_UV_TOLERANCE),
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId, ShellId,
        SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::scalar::ParameterInterval;
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
        PcurveUse, Point, Sense, Vertex,
    };

    use crate::families::b2::records::b2_cylinders_from_records;
    use crate::families::consolidated::allocation::AllocationJournal;
    use crate::test_support::test_b2::{b2_cylinder_record, b2_frame};
    use crate::wire::records::{consolidated_records, ConsolidatedRecord};

    use super::endpoint_matches;

    #[test]
    fn endpoint_match_uses_the_stored_binary32_cell_or_declared_tolerance() {
        let stored = Point3::new(1_000_000.0, 0.0, 0.0);
        let rounded = Point3::new(1_000_000.02, 0.0, 0.0);
        let outside = Point3::new(1_000_000.08, 0.0, 0.0);
        assert!(endpoint_matches(rounded, stored, 1.0e-6));
        assert!(!endpoint_matches(outside, stored, 1.0e-6));
        assert!(endpoint_matches(outside, stored, 0.1));
        let half_cell_plus_eps = 1_000_000.0_f32.next_up();
        let edge_of_cell = f64::from(1_000_000.0_f32).midpoint(f64::from(half_cell_plus_eps));
        assert!(
            endpoint_matches(Point3::new(edge_of_cell + 5.0e-7, 0.0, 0.0), stored, 1.0e-6),
            "point within tolerance of the binary32 cell edge must match"
        );
    }

    /// A face on `surface_id` with one coedge of an edge without a solved curve.
    fn push_one_edge(ir: &mut CadIr, surface_id: &SurfaceId, [start, end]: [Point3; 2]) {
        let face_id = FaceId::mint("catia:test:rev-face#0").expect("fid");
        let loop_id = LoopId::mint("catia:test:rev-loop#0").expect("lid");
        let p0_id = PointId::mint("catia:test:p0#0").expect("p0");
        let p1_id = PointId::mint("catia:test:p1#0").expect("p1");
        let v0_id = VertexId::mint("catia:test:v0#0").expect("v0");
        let v1_id = VertexId::mint("catia:test:v1#0").expect("v1");
        let proc_id = ProceduralCurveId::mint("catia:test:proc#0").expect("proc");
        let curve_id = CurveId::mint("catia:test:curve#0").expect("cid");
        let edge_id = EdgeId::mint("catia:test:edge#0").expect("eid");
        let coedge_id = CoedgeId::mint("catia:test:coedge#0").expect("ceid");

        ir.geometry.points.push(Point::new(
            p0_id.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(start).expect("finite p0"),
            None,
        ));
        ir.geometry.points.push(Point::new(
            p1_id.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(end).expect("finite p1"),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));
        ir.geometry.vertices.push(Vertex::new(v1_id.clone(), p1_id));
        ir.geometry.faces.push(Face::new(
            face_id.clone(),
            ShellId::mint("catia:test:shell#0").expect("shid"),
            surface_id.clone(),
            Sense::Forward,
            FaceLoops::Unspecified {
                loops: vec![loop_id.clone()],
            },
        ));
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id,
            boundary: LoopBoundary::Ring(LoopRing::single(coedge_id.clone())),
        });
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            proc_id.clone(),
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::without_discontinuities(
                    std::array::from_fn(|_| IntcurveSupportSide {
                        surface: Some(surface_id.clone()),
                        ..IntcurveSupportSide::new()
                    }),
                    [0.0, 1.0],
                )
                .expect("intcurve ctx"),
                asm: None,
                cache: None,
            },
        ));
        ir.geometry.curves.push(Curve::new(
            curve_id,
            CurveGeometry::Procedural {
                construction: proc_id,
                cache: None,
            },
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(v0_id.clone(), v1_id.clone())),
            ..Edge::new(
                edge_id.clone(),
                EdgeCarrier::unbounded(Some(ir.geometry.curves[0].id.clone())),
            )
        });
        ir.geometry.coedges.push(Coedge::new(
            coedge_id.clone(),
            loop_id,
            edge_id.clone(),
            coedge_id,
            Sense::Forward,
        ));
    }

    fn plan_of_one_edge(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        ir: &CadIr,
        stream: &[u8],
        journal: &AllocationJournal<'_>,
        rev_map: &super::super::standard_carriers::B2RevolutionMap,
        (record, range, face_tag): (&ConsolidatedRecord, [f64; 2], Option<u64>),
        [start, end]: [Point3; 2],
    ) -> Option<super::Plan> {
        let a5_by_pos = HashMap::new();
        let tables = super::super::standard_carriers::CarrierTables::build(stream, &[]);
        let carriers = tables.stated(ctx, stream, &[], &a5_by_pos);
        let jets = HashMap::new();
        let edge_coedges = HashMap::from([(ir.geometry.edges[0].id.clone(), vec![0])]);
        let vertex_indices = ir
            .geometry
            .vertices
            .iter()
            .enumerate()
            .map(|(index, vertex)| (vertex.id.clone(), index))
            .collect();

        let topology = super::TopologyRecords::new(&ir.geometry);
        let env = super::LiftedPlanContext {
            ctx,
            ir,
            data: stream,
            sources: &[],
            journal,
            carriers: &carriers,
            jets: &jets,
            b2_revolutions: &rev_map.by_pos,
            face_revolution_charts: &rev_map.by_face_surface,
            topology: &topology,
            edge_coedges: &edge_coedges,
            vertex_indices: &vertex_indices,
        };
        super::build_general_lifted_plan(
            &env,
            super::LiftedEdgeTarget {
                edge_index: 0,
                curve_index: 0,
                procedure_index: 0,
                start_pos: start,
                end_pos: end,
            },
            &[(record, Some(range), face_tag)],
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("no resource error")
    }

    #[test]
    fn an_edge_stays_open_until_a_stored_pcurve_is_on_one_of_its_faces() {
        let mut ir = CadIr::empty();
        let surface = SurfaceId::mint("catia:test:face#0").expect("sid");
        push_one_edge(
            &mut ir,
            &surface,
            [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        );
        let line = || {
            PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("line"),
            )
        };
        let off_face = SurfaceId::mint("catia:test:off-face#0").expect("sid");
        let mut sides: [IntcurveSupportSide; 2] =
            std::array::from_fn(|_| IntcurveSupportSide::new());
        sides[0] = IntcurveSupportSide {
            surface: Some(off_face),
            pcurve: Some(line().into()),
            ..IntcurveSupportSide::new()
        };
        ir.geometry.procedural_curves[0].replace_definition(
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context: IntcurveSupportContext::without_discontinuities(sides, [2.0, 3.0])
                        .expect("context"),
                    tail: None,
                },
                fit_tolerance: None,
            },
        );
        let procedures = HashMap::from([(ir.geometry.procedural_curves[0].id.clone(), 0)]);
        let open =
            |ir: &CadIr| super::open_procedure(ir, &ir.geometry.curves[0], &[0], &procedures);
        assert_eq!(open(&ir), Some(0));

        let range = ParameterInterval::new([0.0, 4.0]).expect("range");
        crate::nurbs::set_support_range(&mut ir.geometry.procedural_curves[0], range);
        let context = crate::nurbs::support_context(ir.geometry.procedural_curves[0].definition())
            .expect("context");
        assert_eq!(context.parameter_range(), range);
        let kept = context.sides()[0].pcurve.as_ref().expect("stored pcurve");
        assert_eq!(
            kept.parameter_range.map(DirectedParameterRange::endpoints),
            Some([2.0, 3.0])
        );

        ir.geometry.coedges[0].pcurves.push(
            PcurveUse::over(
                PcurveId::mint("catia:test:pcurve#0").expect("pid"),
                [2.0, 3.0],
                false,
            )
            .expect("use"),
        );
        assert_eq!(open(&ir), None);
    }

    #[test]
    fn build_general_lifted_plan_preserves_revolution_angular_chart_and_reparameterizes_pcurve() {
        let mut prof_pl = vec![0x05, 0x09, 0x0c];
        for k in [0.0_f64, 5.0] {
            prof_pl.extend_from_slice(&k.to_le_bytes());
        }
        prof_pl.push(0x01);
        for p in [[10.0_f64, 0.0, 0.0], [10.0, 0.0, 5.0]] {
            for c in p {
                prof_pl.extend_from_slice(&c.to_le_bytes());
            }
        }
        prof_pl.extend_from_slice(&[0x05, 0x05]);
        for v in [0.0_f64, 5.0, 1.0, 0.0] {
            prof_pl.extend_from_slice(&v.to_le_bytes());
        }
        prof_pl.extend_from_slice(&[0x00, 0x07]);

        let mut rev_pl = vec![0x05];
        for val in [
            0.0_f64,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
            0.0,
            5.0,
        ] {
            rev_pl.extend_from_slice(&val.to_le_bytes());
        }
        rev_pl.extend_from_slice(&[0x05, 0x05]);
        for val in [1.0_f64, 1.0, 1.0, 0.0] {
            rev_pl.extend_from_slice(&val.to_le_bytes());
        }
        rev_pl.push(0x01);
        rev_pl.extend_from_slice(&std::f64::consts::FRAC_PI_4.to_le_bytes());

        let mut pc_pl = vec![0x05, 0x1e];
        pc_pl.extend_from_slice(&1.0_f64.to_le_bytes());
        pc_pl.extend_from_slice(&[0x05, 0x09, 0x0c]);
        for k in [0.0_f64, 1.0] {
            pc_pl.extend_from_slice(&k.to_le_bytes());
        }
        for uv in [[2.5_f64, 0.0], [2.5, std::f64::consts::FRAC_PI_2]] {
            for val in uv {
                pc_pl.extend_from_slice(&val.to_le_bytes());
            }
        }

        let e5_pl = [0x03, 0x03, 0x03, 0x03, 0x03, 0x21];
        let f5_pl = vec![0x83, 0x0d, 0x03, 0x07, 0x05];
        let o62_0_pl = vec![0x85, 0x0d, 0x09, 0x0d, 0x09, 0x11, 0x01];
        let o62_1_pl = vec![0x85, 0x11, 0x0d, 0x11, 0x0d, 0x15, 0x01];

        let stream = [
            b2_frame(0x16, 0x05, &prof_pl),
            b2_frame(0x2d, 0x05, &rev_pl),
            b2_frame(0x21, 0x05, &pc_pl),
            b2_frame(0x5e, 0x05, &e5_pl),
            b2_frame(0x5f, 0x05, &f5_pl),
            b2_frame(0x62, 0x05, &o62_0_pl),
            b2_frame(0x62, 0x05, &o62_1_pl),
        ]
        .concat();
        let records = consolidated_records(&stream);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
                .expect("context");
        let journal = AllocationJournal::with_sources(&stream, &[], &records);

        let mut ir = CadIr::empty();
        let surface_id = SurfaceId::mint("catia:test:rev-surf#0").expect("sid");
        ir.geometry.surfaces.push(Surface {
            source_object: Some(
                crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 5)).expect("key"),
            ),
            ..Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            )
        });
        let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let face_carriers =
            super::super::standard_carriers::unique_5f_carriers(&stream, &[], &records, &journal);
        let bound = super::super::standard_carriers::bind_journal_standard_surfaces(
            &ctx,
            &mut ir,
            &mut annotations,
            super::super::standard_carriers::JournalCarrierSource {
                data: &stream,
                sources: &[],
                records: &records,
                journal: &journal,
                face_carriers: &face_carriers,
                a5_carriers: &[],
                tables: &super::super::standard_carriers::FileCarrierTables::default(),
            },
            &mut refusal,
        )
        .expect("bind");
        assert_eq!(bound, 1);

        let start_pt = Point3::new(10.0, 0.0, 2.5);
        let end_pt = Point3::new(0.0, 10.0, 2.5);
        push_one_edge(&mut ir, &surface_id, [start_pt, end_pt]);

        let rev_map = super::super::standard_carriers::resolve_b2_revolutions(
            &ctx,
            &ir,
            super::super::standard_carriers::JournalCarrierSource {
                data: &stream,
                sources: &[],
                records: &records,
                journal: &journal,
                face_carriers: &face_carriers,
                a5_carriers: &[],
                tables: &super::super::standard_carriers::FileCarrierTables::default(),
            },
            &mut refusal,
        )
        .expect("rev map");
        assert_eq!(rev_map.by_pos.len(), 1);
        assert!(rev_map.by_face_surface.contains_key(&surface_id));

        let plan = plan_of_one_edge(
            &ctx,
            &ir,
            &stream,
            &journal,
            &rev_map,
            (&records[2], [0.0, 1.0], Some(5)),
            [start_pt, end_pt],
        )
        .expect("lifted revolution plan");

        let angle = std::f64::consts::FRAC_PI_8;
        let expected = Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 2.5);
        let lifted_pt = eval::decode::curve_point(
            EvaluationAdmission::Standard,
            &CurveGeometry::Solved(plan.curve_cache),
            0.25,
        )
        .expect("lifted pt")
        .get();
        assert!(lifted_pt.distance(expected) < 1.0e-4);

        assert_eq!(plan.face_pcurves.len(), 1);
        assert_eq!(plan.face_pcurves[0].source_family, "consolidated_b21");
        let attached_pcurve = &plan.face_pcurves[0].geometry;
        let uv = eval::decode::pcurve_uv(EvaluationAdmission::Standard, attached_pcurve, 0.25)
            .expect("uv")
            .get();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ref rev_surf)) =
            ir.geometry.surfaces[0].geometry
        else {
            panic!("expected NURBS face surface");
        };
        let surf_pt =
            eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, rev_surf, uv.u, uv.v)
                .expect("surface pt")
                .get();
        assert!(
            surf_pt.distance(expected) < 1.0e-4,
            "attached revolution pcurve did not reparameterize to NURBS chart: dist={}",
            surf_pt.distance(expected)
        );
    }

    /// The plan of an edge from (0, -1) to (5 pi, 2) in the stored parameters of
    /// `carrier`, on a face with the surface `face`.
    fn stored_pcurve_plan(
        carrier: Vec<u8>,
        face: SolvedSurfaceGeometry,
        face_tag: Option<u64>,
        ends: [Point3; 2],
    ) -> super::Plan {
        let mut pcurve = vec![0x05, 0x1e];
        pcurve.extend_from_slice(&1.0_f64.to_le_bytes());
        pcurve.extend_from_slice(&[0x05, 0x09, 0x0c]);
        for value in [0.0, 1.0, 0.0, -1.0, 5.0 * std::f64::consts::PI, 2.0] {
            pcurve.extend_from_slice(&f64::to_le_bytes(value));
        }
        let stream = [carrier, b2_frame(0x21, 0x05, &pcurve)].concat();
        let records = consolidated_records(&stream);
        let journal = AllocationJournal::with_sources(&stream, &[], &records);
        let mut ir = CadIr::empty();
        let surface_id = SurfaceId::mint("catia:test:carrier#0").expect("sid");
        ir.geometry.surfaces.push(Surface {
            source_object: Some(
                crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 5)).expect("key"),
            ),
            ..Surface::new(surface_id.clone(), SurfaceGeometry::Solved(face))
        });
        push_one_edge(&mut ir, &surface_id, ends);
        crate::test_support::with_service_context(|ctx| {
            plan_of_one_edge(
                ctx,
                &ir,
                &stream,
                &journal,
                &super::super::standard_carriers::B2RevolutionMap::default(),
                (&records[1], [0.0, 1.0], face_tag),
                ends,
            )
        })
        .expect("lifted plan")
    }

    /// The plan of a helical edge on a stored cylinder whose face has the
    /// cylinder `face`.
    fn helix_plan(
        face: impl FnOnce(SolvedSurfaceGeometry) -> SolvedSurfaceGeometry,
        face_tag: Option<u64>,
    ) -> super::Plan {
        let radius = 10.0;
        let turn = std::f64::consts::TAU * radius;
        let cylinder = b2_cylinder_record(
            [0.0; 3],
            0x19,
            &[1.0, 0.0, 1.0, radius, 0.0, turn, -4.0, 5.0],
            &[0x07],
        );
        let exact = b2_cylinders_from_records(&cylinder, &consolidated_records(&cylinder))
            .next()
            .expect("one cylinder record")
            .carrier
            .surface;
        let ends = [Point3::new(-1.0, 10.0, 0.0), Point3::new(2.0, 0.0, 10.0)];
        let face = face(SolvedSurfaceGeometry::Cylinder(exact));
        stored_pcurve_plan(cylinder, face, face_tag, ends)
    }

    #[test]
    fn a_stored_pcurve_goes_to_the_face_that_has_the_plane_of_its_record() {
        let mut payload = [1.0_f64, 2.0, 3.0].map(f64::to_le_bytes).concat();
        payload.push(0xee);
        payload.extend([1.0_f64, 1.0].map(f64::to_le_bytes).concat());
        let span = 5.0 * std::f64::consts::PI;
        let ends = [
            Point3::new(1.0, 1.0, 3.0),
            Point3::new(1.0 + span, 4.0, 3.0),
        ];
        let plane = |origin: Point3, reference: Vector3| {
            let up = Vector3::new(0.0, 0.0, 1.0);
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(origin, up, reference).expect("plane"),
            )
        };
        let along_x = Vector3::new(1.0, 0.0, 0.0);
        for (origin, start) in [
            (Point3::new(1.0, 2.0, 3.0), [0.0, -1.0]),
            (Point3::new(-1.0, 0.0, 3.0), [2.0, 1.0]),
        ] {
            let carrier = b2_frame(0x27, 0x05, &payload);
            let plan = stored_pcurve_plan(carrier, plane(origin, along_x), Some(5), ends);
            let [pcurve] = &plan.face_pcurves[..] else {
                panic!("one pcurve, not {}", plan.face_pcurves.len());
            };
            for (parameter, step) in [(0.0, [0.0, 0.0]), (1.0, [span, 3.0])] {
                let uv = eval::decode::pcurve_uv(
                    EvaluationAdmission::Standard,
                    &pcurve.geometry,
                    parameter,
                )
                .expect("uv")
                .get();
                assert!((uv.u - start[0] - step[0]).abs() < 1.0e-12);
                assert!((uv.v - start[1] - step[1]).abs() < 1.0e-12);
            }
        }
        let turned = plane(Point3::new(1.0, 2.0, 3.0), Vector3::new(0.0, 1.0, 0.0));
        let carrier = b2_frame(0x27, 0x05, &payload);
        assert!(stored_pcurve_plan(carrier, turned, Some(5), ends)
            .face_pcurves
            .is_empty());
    }

    #[test]
    fn a_stored_pcurve_goes_to_the_face_that_has_the_cylinder_of_its_record() {
        for face_tag in [Some(5), None] {
            let plan = helix_plan(|exact| exact, face_tag);
            let [pcurve] = &plan.face_pcurves[..] else {
                panic!("one pcurve, not {}", plan.face_pcurves.len());
            };
            for (parameter, expected) in [
                (0.0, [0.0, -1.0]),
                (0.5, [std::f64::consts::FRAC_PI_4, 0.5]),
                (1.0, [std::f64::consts::FRAC_PI_2, 2.0]),
            ] {
                let uv = eval::decode::pcurve_uv(
                    EvaluationAdmission::Standard,
                    &pcurve.geometry,
                    parameter,
                )
                .expect("uv")
                .get();
                assert!((uv.u - expected[0]).abs() < 1.0e-12);
                assert!((uv.v - expected[1]).abs() < 1.0e-12);
            }
        }
    }

    #[test]
    fn a_stored_pcurve_does_not_go_to_a_face_with_another_reference_direction() {
        let plan = helix_plan(
            |exact| {
                let SolvedSurfaceGeometry::Cylinder(exact) = exact else {
                    panic!("a cylinder record states a cylinder");
                };
                SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(
                        exact.origin().get(),
                        *exact.frame().axis().as_raw(),
                        exact.frame().reference().as_raw().scale(-1.0),
                        exact.radius().get(),
                    )
                    .expect("the same cylinder"),
                )
            },
            None,
        );
        assert!(plan.face_pcurves.is_empty());
    }

    #[test]
    fn weighted_surface_fit_tolerance_and_projected_plane_family_are_recorded() {
        use super::{emit_plans, FacePcurve, Plan};
        use cadmpeg_ir::geometry::analytic::LineCurve;
        use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
        use cadmpeg_ir::geometry::SolvedCurveGeometry;
        use cadmpeg_ir::math::Vector3;
        use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier};
        use cadmpeg_ir::AnnotationBuilder;

        let make_ir = || {
            let mut ir = CadIr::empty();
            let curve_id = cadmpeg_ir::ids::CurveId::mint("catia:test:curve#0").expect("id");
            let proc_id =
                cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:proc#0").expect("id");
            let edge_id = cadmpeg_ir::ids::EdgeId::mint("catia:test:edge#0").expect("id");
            let loop_id = cadmpeg_ir::ids::LoopId::mint("catia:test:loop#0").expect("id");
            let coedge_id = cadmpeg_ir::ids::CoedgeId::mint("catia:test:coedge#0").expect("id");
            let context = IntcurveSupportContext::without_discontinuities(
                [IntcurveSupportSide::new(), IntcurveSupportSide::new()],
                [0.0, 1.0],
            )
            .expect("context");
            ir.geometry.curves.push(Curve::new(
                curve_id.clone(),
                CurveGeometry::Procedural {
                    construction: proc_id.clone(),
                    cache: None,
                },
            ));
            ir.geometry.procedural_curves.push(ProceduralCurve::new(
                proc_id,
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context,
                        tail: None,
                    },
                    fit_tolerance: None,
                },
            ));
            ir.geometry
                .edges
                .push(Edge::new(edge_id.clone(), EdgeCarrier::Curve(curve_id)));
            ir.geometry.coedges.push(Coedge::new(
                coedge_id.clone(),
                loop_id,
                edge_id,
                coedge_id,
                Sense::Forward,
            ));
            ir
        };
        let line = SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                .expect("line"),
        );
        let pcurve = |source_family, source_pos, fit_tolerance| FacePcurve {
            coedge: 0,
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("uv line"),
            ),
            range: ParameterInterval::new([0.0, 1.0]).expect("interval"),
            source_pos,
            source_family,
            isoparametric: Some(true),
            terminal_inferred: false,
            fit_tolerance: FitTolerance::try_new(fit_tolerance).ok(),
        };
        let mut ir = make_ir();
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let plans = vec![Plan {
            edge: 0,
            curve: 0,
            procedure: 0,
            face_pcurves: vec![pcurve("consolidated_b20", 100, 1.0e-5)],
            curve_cache: line,
            curve_range: ParameterInterval::new([0.0, 1.0]).expect("interval"),
            curve_fit_tolerance: FitTolerance::try_new(1.0e-5).ok(),
            plane_pcurve: Some(pcurve("consolidated_b20", 200, 2.0e-5)),
            plane_projection_gap: Some(2.0e-5),
        }];
        crate::test_support::with_service_context(|ctx| {
            let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
            emit_plans(
                &mut ir,
                &mut annotations,
                plans,
                &mut refusal,
                &mut admission,
            )
        })
        .expect("emit plans");
        assert_eq!(ir.geometry.pcurves.len(), 2);
        assert_eq!(
            ir.geometry.pcurves[0]
                .metadata
                .fit_tolerance()
                .map(FitTolerance::get),
            Some(1.0e-5)
        );
        let notes = refusal.take_notes();
        assert!(!notes.iter().any(|n| {
            n.code == crate::loss::CatiaLossCode::GeometryParameterMapAccuracyInferred.kind()
        }));
        assert!(notes.iter().any(|n| {
            n.code == crate::loss::CatiaLossCode::GeometryPlanePcurveProjected.kind()
                && n.message.contains("offset 200")
        }));
        assert_eq!(
            annotations.annotations().exactness()[ir.geometry.pcurves[1].id.as_str()].entity(),
            cadmpeg_ir::Exactness::Derived
        );
        let prov = annotations
            .annotations()
            .provenance
            .get(ir.geometry.pcurves[1].id.as_str())
            .expect("projected plane provenance");
        assert_eq!(prov.stream(), "catia:consolidated_b20");
        // Unprojected class-25 plane pcurve still emits GeometryParameterMapAccuracyInferred.
        let mut ir = make_ir();
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let plans = vec![Plan {
            edge: 0,
            curve: 0,
            procedure: 0,
            face_pcurves: Vec::new(),
            curve_cache: SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                    .expect("line"),
            ),
            curve_range: ParameterInterval::new([0.0, 1.0]).expect("interval"),
            curve_fit_tolerance: FitTolerance::try_new(2.5e-5).ok(),
            plane_pcurve: Some(pcurve("consolidated_b20", 300, 3.0e-5)),
            plane_projection_gap: None,
        }];
        crate::test_support::with_service_context(|ctx| {
            let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
            emit_plans(
                &mut ir,
                &mut annotations,
                plans,
                &mut refusal,
                &mut admission,
            )
        })
        .expect("emit plane plan");
        assert_eq!(
            ir.geometry.procedural_curves[0]
                .cache_fit_tolerance()
                .map(FitTolerance::get),
            Some(2.5e-5)
        );
        assert!(refusal.take_notes().iter().any(|n| {
            n.code == crate::loss::CatiaLossCode::GeometryParameterMapAccuracyInferred.kind()
                && n.message.contains("offset 300")
        }));
    }
}
