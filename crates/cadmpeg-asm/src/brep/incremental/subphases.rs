// SPDX-License-Identifier: Apache-2.0
//! Subphases 1 through 4c of the pure `cadmpeg-asm` incremental B-rep engine.
//!
//! Every unit function is pure over immutable snapshots and [`ScopeMinter`],
//! reusing exact baseline logic from `brep::{topology,emit,line_pcurves,geometry,attributes}`
//! so incremental execution matches `decode_graph_with_workers(..., Purpose::Unit(bytes), ...)`
//! bit-for-bit.

use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::eval::decode::{pcurve_uv, surface_point};
use cadmpeg_ir::eval::edge_range::{canonical_conic_range, seam_allowance, snap_to_domain};
use cadmpeg_ir::eval::end_order::EndOrder;
use cadmpeg_ir::eval::{nurbs_curve_parameter_domain, EvaluationFailure};
use cadmpeg_ir::geometry::analytic::DegenerateCurve;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveInlineForm, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, CoedgeUseCurve, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops,
    IncreasingParameterInterval, Loop, LoopBoundary, LoopRing, ParameterInterval, PcurveUse, Point,
    Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::{binding_allowance, FinitePoint3, FiniteVector, COINCIDENCE_TOLERANCE};

use super::graph::{chunk_at, double_at, ref_at, sense_at, LiveSlotGraph, PcurveUseSite};
use super::minter::ScopeMinter;
use super::paged::PagedSet;
use super::types::{OrderKey, OrderPass};
use crate::brep::attributes::{
    attribute_chain_color_carrier, attribute_chain_name_with, attribute_value_with,
    decode_transform,
};
use crate::brep::carriers::{CarrierDecodes, StreamCarriers};
use crate::brep::dense::{
    RecordKind, FLAG_HAS_BSPLINE_MARKER, FLAG_HAS_SUBTYPE_OPEN, R_COEDGE, R_EDGE, R_FACE, R_LOOP,
    R_POINT, R_VERTEX,
};
use crate::brep::emit::{
    clamp_to_knot_domain, edge_tolerance, emit_carrier_curve_dense, emit_carrier_surface_dense,
    evaluated_vertex_tolerance, invalid_vertex_tolerance, SurfaceEmission,
};
use crate::brep::geometry::{
    analytic_procedural_surface, coedge_pcurve_interval, coedge_pcurve_ref, collect_carrier,
    decode_curve, decode_surface, pcurve_inline_tail_flags, pcurve_uv_offset,
    procedural_surface_definition_is_exact_carrier, record_reversed,
    reverse_procedural_curve_definition, straight_parameter_scale, tolerant_coedge_extension,
    tolerant_coedge_interval, tolerant_coedge_parameter_start, vertex_point_ref, ExtensionTail,
};
use crate::brep::line_pcurves::{line_of, same_values, EVALUATION_ROUNDING};
use crate::brep::records::BodyNativeKey;
use crate::brep::topology::intcurve_recovery::{
    edge_endpoints_and_tolerance, edge_raw_range, recover_cacheless_intcurve_with, EdgeUseContext,
    RecoveredCurve,
};
use crate::brep::{
    count_kind, ApproximatedProceduralCurveEdge, AsmBrep, Carriers, FastMap, ProceduralCurveSource,
    Stats, UnboundedFace, UndecodedProceduralCurveEdge,
};
use crate::nurbs;
use crate::nurbs::reader::{millimetres, LEN_TO_MM};
use crate::nurbs::toks::SubtypeTable;
use crate::sab::{Record, Token};

// ---------------------------------------------------------------------------
// Subphase 1: Point, Vertex, Surface, RawPcurve
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct PointUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Point>)>,
}

pub(crate) fn compute_point_unit(
    graph: &LiveSlotGraph,
    slot: i64,
    minter: &ScopeMinter,
) -> Result<PointUnitResult, CodecError> {
    if graph.kind(slot) != Some(RecordKind::Point) || !graph.has_reach(slot, R_POINT) {
        return Ok(PointUnitResult { emitted: None });
    }
    let Some(rec) = graph.record(slot) else {
        return Ok(PointUnitResult { emitted: None });
    };
    let carrier = collect_carrier(rec);
    let Some(pos) = carrier.first_position() else {
        return Ok(PointUnitResult { emitted: None });
    };
    let position = FinitePoint3::new(millimetres(pos))
        .ok_or(Point::NON_FINITE_POSITION)
        .map_err(CodecError::malformed)?;
    let point = Arc::new(Point::new(minter.point(slot), position, None));
    Ok(PointUnitResult {
        emitted: Some((OrderKey::new(OrderPass::Points, slot, 0), point)),
    })
}

#[derive(Clone, Debug)]
pub(crate) struct VertexUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Vertex>)>,
}

pub(crate) fn compute_vertex_unit(
    graph: &LiveSlotGraph,
    slot: i64,
    minter: &ScopeMinter,
) -> Result<VertexUnitResult, CodecError> {
    let Some(kind) = graph.kind(slot) else {
        return Ok(VertexUnitResult { emitted: None });
    };
    if !kind.is_vertex() || !graph.has_reach(slot, R_VERTEX) {
        return Ok(VertexUnitResult { emitted: None });
    }
    let Some(rec) = graph.record(slot) else {
        return Ok(VertexUnitResult { emitted: None });
    };
    let Some(pi) = vertex_point_ref(rec) else {
        return Ok(VertexUnitResult { emitted: None });
    };
    if !graph.has_reach(pi, R_POINT) {
        return Ok(VertexUnitResult { emitted: None });
    }
    let flags = graph.flag(slot);
    // Preserve exact baseline finite check on TVertex leading tolerances (`emit.rs:4248-4259`).
    if kind == RecordKind::TVertex && !invalid_vertex_tolerance(rec) {
        if let (Some(Token::Double(first)), Some(Token::Double(second))) =
            (chunk_at(flags, rec, 6), chunk_at(flags, rec, 7))
        {
            if FiniteReal::new(*first).is_none() || FiniteReal::new(*second).is_none() {
                return Err(CodecError::malformed(
                    "vertex leading tolerance must be finite",
                ));
            }
        }
    }
    let vertex = Arc::new(Vertex {
        id: minter.vertex(slot),
        point: minter.point(pi),
        tolerance: evaluated_vertex_tolerance(rec)
            .and_then(|value| PositiveLength::new(value * LEN_TO_MM)),
    });
    Ok(VertexUnitResult {
        emitted: Some((OrderKey::new(OrderPass::Vertices, slot, 0), vertex)),
    })
}

#[derive(Clone, Debug)]
pub(crate) enum UnknownSurfaceFaceStat {
    MeshSentinel,
    Kind(String),
}

#[derive(Clone)]
pub(crate) struct SurfaceUnitResult {
    /// Raw decoded surface geometry for Subphase 2 `intcurve` recovery (before
    /// `emit_carrier_surface_dense` modifies/emits it).
    pub(crate) raw_geometry: Option<SurfaceGeometry>,
    /// Final emitted primary surface geometry (for Subphase 3a `FaceLoops::unspecified_on`
    /// and Subphase 4a `PcurveRestate`).
    pub(crate) primary_surface: Option<Arc<Surface>>,
    pub(crate) inward_normal: bool,
    pub(crate) undecoded_carrier: bool,
    pub(crate) cached_unknown_proc_surface: bool,
    pub(crate) unknown_face_stat: Option<UnknownSurfaceFaceStat>,
    pub(crate) surfaces: Vec<(OrderKey, Arc<Surface>)>,
    pub(crate) curves: Vec<(OrderKey, Arc<Curve>)>,
    pub(crate) procedural_surfaces: Vec<(OrderKey, Arc<(SurfaceId, ProceduralSurface)>)>,
    pub(crate) procedural_curves: Vec<(OrderKey, Arc<(CurveId, ProceduralCurve)>)>,
    pub(crate) stats: Stats,
    pub(crate) trace: DecodeTrace,
}

pub(crate) fn compute_surface_unit(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    slot: i64,
    token_table: &SubtypeTable,
    shared: Option<&StreamCarriers<'_>>,
    minter: &ScopeMinter,
) -> Result<SurfaceUnitResult, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    let result = compute_surface_unit_inner(&local, graph, slot, token_table, shared, minter)?;
    let trace = local.take_trace();
    Ok(SurfaceUnitResult { trace, ..result })
}

fn compute_surface_unit_inner(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    slot: i64,
    token_table: &SubtypeTable,
    shared: Option<&StreamCarriers<'_>>,
    minter: &ScopeMinter,
) -> Result<SurfaceUnitResult, CodecError> {
    let Some(surf_rec) = graph.record(slot) else {
        return Ok(SurfaceUnitResult {
            raw_geometry: None,
            primary_surface: None,
            inward_normal: false,
            undecoded_carrier: false,
            cached_unknown_proc_surface: false,
            unknown_face_stat: None,
            surfaces: Vec::new(),
            curves: Vec::new(),
            procedural_surfaces: Vec::new(),
            procedural_curves: Vec::new(),
            stats: Stats::default(),
            trace: ctx
                .checkpoint()
                .resume(&cadmpeg_core::decode::DecodeArena::new())
                .take_trace(),
        });
    };
    let surf_kind = graph.kind(slot).unwrap_or(RecordKind::Other);
    let surf_flags = graph.flag(slot);
    let decodes = CarrierDecodes {
        table: token_table,
        shared,
    };

    let mut carriers = Carriers::default();
    let mut cached_unknown = FastMap::<i64, Option<f64>>::default();
    let mut stats = Stats::default();
    let mut inward_normal = false;
    let mut undecoded_carrier = false;

    if surf_kind.is_analytic_surface() {
        if let Some((geometry, inward)) = decode_surface(surf_rec) {
            inward_normal = inward;
            carriers
                .surface_geo
                .insert(slot, SurfaceGeometry::Solved(geometry));
        }
    }

    // Exact `first_use` block of `keep_faces_and_carriers_dense` (`topology.rs:191-294`).
    if (surf_flags & FLAG_HAS_SUBTYPE_OPEN) == 0 {
        let _depth = ctx.enter_nested("resolve ASM procedural surface reference")?;
    } else if let Some(procedural) = decodes.procedural_surface(ctx, &surf_rec.tokens) {
        let procedural = procedural?;
        if procedural.has_unprojected_native_fields()
            && !carriers.procedural_surface_defs.contains_key(&slot)
        {
            count_kind(
                &mut stats.other_record_kinds,
                crate::brep::stats::SURFACE_FIELDS_UNPROJECTED,
            );
        }
        carriers.procedural_surface_defs.insert(slot, procedural);
    }

    if let Some(procedural) = carriers.procedural_surface_defs.get(&slot) {
        if let Some(geometry) = analytic_procedural_surface(procedural.definition()) {
            carriers.surface_geo.insert(slot, geometry);
        }
    }

    let exact_cacheless_construction =
        carriers
            .procedural_surface_defs
            .get(&slot)
            .is_some_and(|procedural| {
                procedural.cache_fit_tolerance().is_none()
                    && procedural_surface_definition_is_exact_carrier(procedural.definition())
            });

    if !exact_cacheless_construction
        && !carriers.surface_geo.contains_key(&slot)
        && (surf_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) != 0
    {
        let untyped = surf_kind == RecordKind::Spline
            && !carriers.procedural_surface_defs.contains_key(&slot);
        let cache = if untyped {
            decodes.untyped_surface_cache(ctx, &surf_rec.tokens)
        } else {
            decodes.surface_cache(ctx, &surf_rec.tokens)
        };
        if let Some(ns) = cache {
            let ns = ns?;
            if untyped {
                cached_unknown.insert(slot, ns.cache_fit_tolerance().map(FitTolerance::get));
                count_kind(
                    &mut stats.other_record_kinds,
                    crate::brep::stats::CACHED_SURFACE_UNTYPED,
                );
            }
            carriers.surface_geo.insert(
                slot,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ns)),
            );
            stats.nurbs_surfaces += 1;
        }
    }

    let unqualified = minter.unqualified();
    if !carriers.surface_geo.contains_key(&slot)
        && carriers.procedural_surface_defs.contains_key(&slot)
    {
        let construction_is_exact_carrier = carriers
            .procedural_surface_defs
            .get(&slot)
            .is_some_and(|procedural| {
                procedural_surface_definition_is_exact_carrier(procedural.definition())
            });
        carriers.surface_geo.insert(
            slot,
            if construction_is_exact_carrier {
                SurfaceGeometry::Procedural {
                    construction: unqualified.procedural_surface(slot),
                    cache: None,
                }
            } else {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(unqualified.unknown_record_id(surf_rec)?),
                })
            },
        );
        if !construction_is_exact_carrier {
            undecoded_carrier = true;
        }
    }

    let raw_geometry = carriers.surface_geo.get(&slot).cloned();
    let mut scratch = AsmBrep {
        stats,
        ..AsmBrep::default()
    };
    let mut unknown_face_stat = None;

    if raw_geometry.is_some() {
        let unqualified_surface_id = unqualified.surface(slot);
        let (_, emission) = emit_carrier_surface_dense(
            &mut scratch,
            surf_rec,
            slot,
            unqualified_surface_id,
            &mut carriers,
            &mut cached_unknown,
            minter.format(),
        )?;
        if emission == SurfaceEmission::Undecoded {
            undecoded_carrier = true;
        }
        scratch = minter.qualify_brep(scratch)?;
    } else {
        undecoded_carrier = true;
        scratch.surfaces.push(Surface {
            id: minter.surface(slot),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                record: Some(minter.unknown_record_id(surf_rec)?),
            }),
            source_object: None,
        });
        if surf_kind == RecordKind::MeshSurface && surf_rec.chunks().next().is_none() {
            unknown_face_stat = Some(UnknownSurfaceFaceStat::MeshSentinel);
        } else {
            let native_kind = if surf_kind == RecordKind::Spline {
                nurbs::toks::owned_construction_subtype(&surf_rec.tokens)
            } else {
                None
            };
            unknown_face_stat = Some(UnknownSurfaceFaceStat::Kind(
                native_kind.unwrap_or_else(|| surf_rec.head().to_owned()),
            ));
        }
    }

    let surfaces: Vec<(OrderKey, Arc<Surface>)> = scratch
        .surfaces
        .into_iter()
        .enumerate()
        .map(|(idx, s)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(s),
            )
        })
        .collect();
    let primary_surface = surfaces.first().map(|(_, s)| Arc::clone(s));
    let curves = scratch
        .curves
        .into_iter()
        .enumerate()
        .map(|(idx, c)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(c),
            )
        })
        .collect();
    let procedural_surfaces = scratch
        .procedural_surfaces
        .into_iter()
        .enumerate()
        .map(|(idx, ps)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(ps),
            )
        })
        .collect();
    let procedural_curves = scratch
        .procedural_curves
        .into_iter()
        .enumerate()
        .map(|(idx, pc)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(pc),
            )
        })
        .collect();

    Ok(SurfaceUnitResult {
        raw_geometry,
        primary_surface,
        inward_normal,
        undecoded_carrier,
        cached_unknown_proc_surface: cached_unknown.contains_key(&slot),
        unknown_face_stat,
        surfaces,
        curves,
        procedural_surfaces,
        procedural_curves,
        stats: scratch.stats,
        trace: DecodeTrace::clone(
            &ctx.checkpoint()
                .resume(&cadmpeg_core::decode::DecodeArena::new())
                .take_trace(),
        ),
    })
}

#[derive(Clone, Debug)]
pub(crate) struct RawPcurveUnitResult {
    pub(crate) pcurve_decoded: bool,
    pub(crate) raw_pcurve: Option<(OrderKey, Arc<Pcurve>)>,
    pub(crate) raw_nurbs: Option<PcurveNurbs>,
    /// Per-coedge raw `parameter_range` for successful uses of this pcurve.
    pub(crate) coedge_ranges: FastMap<i64, [f64; 2]>,
    /// Count of failed coedge uses of this pcurve (`stats.undecoded_pcurve_kinds[head]`).
    pub(crate) undecoded_uses: usize,
    pub(crate) head_name: String,
    pub(crate) trace: DecodeTrace,
}

pub(crate) fn compute_raw_pcurve_unit(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    pc_slot: i64,
    token_table: &SubtypeTable,
    shared: Option<&StreamCarriers<'_>>,
    minter: &ScopeMinter,
) -> Result<RawPcurveUnitResult, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    let res = compute_raw_pcurve_unit_inner(&local, graph, pc_slot, token_table, shared, minter)?;
    let trace = local.take_trace();
    Ok(RawPcurveUnitResult { trace, ..res })
}

fn compute_raw_pcurve_unit_inner(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    pc_slot: i64,
    token_table: &SubtypeTable,
    shared: Option<&StreamCarriers<'_>>,
    minter: &ScopeMinter,
) -> Result<RawPcurveUnitResult, CodecError> {
    let empty_trace = ctx
        .checkpoint()
        .resume(&cadmpeg_core::decode::DecodeArena::new())
        .take_trace();
    let Some(sites) = graph.pcurve_use_sites.get(&pc_slot) else {
        return Ok(RawPcurveUnitResult {
            pcurve_decoded: false,
            raw_pcurve: None,
            raw_nurbs: None,
            coedge_ranges: FastMap::default(),
            undecoded_uses: 0,
            head_name: String::new(),
            trace: empty_trace,
        });
    };
    let Some(prec) = graph.record(pc_slot) else {
        return Ok(RawPcurveUnitResult {
            pcurve_decoded: false,
            raw_pcurve: None,
            raw_nurbs: None,
            coedge_ranges: FastMap::default(),
            undecoded_uses: 0,
            head_name: String::new(),
            trace: empty_trace,
        });
    };
    let pc_flags = graph.flag(pc_slot);
    let decodes = CarrierDecodes {
        table: token_table,
        shared,
    };

    let mut last_nurbs: Option<PcurveNurbs> = None;
    let mut coedge_ranges = FastMap::default();
    let mut undecoded_uses = 0_usize;

    for &PcurveUseSite {
        coedge_slot,
        edge_slot,
        surface_slot,
        ..
    } in sites.iter()
    {
        let decoded = match (chunk_at(pc_flags, prec, 3), chunk_at(pc_flags, prec, 4)) {
            (Some(Token::Long(0)), Some(Token::True | Token::False)) => {
                if let Some(span) = nurbs::toks::payload_subtype_toks(prec, 5, "exp_par_cur")
                    .or_else(|| nurbs::toks::payload_subtype_toks(prec, 5, "exppc"))
                {
                    nurbs::pcurve::explicit_pcurve_cache(span).map(|pcurve| Ok((pcurve, true)))
                } else if let Some(span) = nurbs::toks::payload_subtype_toks(prec, 5, "ref") {
                    match span.interior() {
                        [_, Token::Long(index), ..] | [Token::Long(index)] => {
                            nurbs::pcurve::explicit_pcurve_cache_from_subtype_ref(
                                *index,
                                token_table,
                            )
                            .map(|pcurve| Ok((pcurve, true)))
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            }
            (Some(Token::Long(selector)), Some(Token::Ref(reference)))
                if matches!(*selector, 1 | 2 | -1 | -2) =>
            {
                (graph.kind(*reference) == Some(RecordKind::Intcurve))
                    .then(|| graph.record(*reference))
                    .flatten()
                    .and_then(|intcurve| {
                        decodes.pcurve(ctx, &intcurve.tokens, *selector).map(|res| {
                            res.map(|(mut curve, native_chart)| {
                                if (*selector < 0) ^ record_reversed(intcurve) {
                                    curve.reverse_parameterization();
                                }
                                (curve, native_chart)
                            })
                        })
                    })
            }
            _ => None,
        }
        .transpose()?;

        let edge_rec = edge_slot.and_then(|ei| graph.record(ei));
        let ce_sense = graph.record(coedge_slot).map_or(Sense::Forward, |ce| {
            sense_at(graph.flag(coedge_slot), ce, 7)
        });

        let normalized = decoded
            .map(|(mut decoded, native_chart)| -> Result<_, CodecError> {
                let chart = match surface_slot.and_then(|s| graph.record(s)) {
                    Some(surface) => nurbs::support_chart::SupportChart::of_surface_record(
                        surface.head(),
                        &surface.tokens,
                    ),
                    None => Some(nurbs::support_chart::SupportChart::Canonical),
                };
                let Some(chart) = chart else {
                    return Ok(None);
                };
                let offset = pcurve_uv_offset(prec).unwrap_or([0.0, 0.0]);
                if !offset.iter().all(|c| c.is_finite()) {
                    return Err(CodecError::malformed(PcurveMetadata::NON_FINITE_UV_OFFSET));
                }
                let Some(()) = chart.normalize_with_offset(&mut decoded, offset, native_chart)
                else {
                    return Ok(None);
                };
                Ok(coedge_pcurve_interval(
                    &decoded,
                    edge_rec,
                    ce_sense,
                    matches!(chunk_at(pc_flags, prec, 4), Some(Token::True)),
                )
                .map(|interval| (decoded, interval)))
            })
            .transpose()?
            .flatten();

        if let Some((nurbs_pc, interval)) = normalized {
            last_nurbs = Some(nurbs_pc);
            coedge_ranges.insert(coedge_slot, interval);
        } else {
            undecoded_uses += 1;
        }
    }

    let raw_pcurve = if let Some(nurbs_pc) = &last_nurbs {
        let metadata = build_pcurve_metadata(pc_flags, prec)?;
        let pcurve = Arc::new(Pcurve {
            id: minter.pcurve(pc_slot),
            geometry: PcurveGeometry::Nurbs {
                nurbs: nurbs_pc.clone(),
            },
            metadata,
        });
        Some((OrderKey::new(OrderPass::Pcurves, pc_slot, 0), pcurve))
    } else {
        None
    };

    Ok(RawPcurveUnitResult {
        pcurve_decoded: last_nurbs.is_some(),
        raw_pcurve,
        raw_nurbs: last_nurbs,
        coedge_ranges,
        undecoded_uses,
        head_name: prec.head().to_owned(),
        trace: empty_trace,
    })
}

fn build_pcurve_metadata(pc_flags: u8, r: &Record) -> Result<PcurveMetadata, CodecError> {
    let wrapper_reversed = match chunk_at(pc_flags, r, 4) {
        Some(Token::True) if matches!(chunk_at(pc_flags, r, 3), Some(Token::Long(0))) => Some(true),
        Some(Token::False) if matches!(chunk_at(pc_flags, r, 3), Some(Token::Long(0))) => {
            Some(false)
        }
        _ => None,
    };
    let native_tail_flags = pcurve_inline_tail_flags(r);
    let uv_offset = pcurve_uv_offset(r)
        .map(|offset| FiniteVector::new(offset).ok_or(PcurveMetadata::NON_FINITE_UV_OFFSET))
        .transpose()
        .map_err(CodecError::malformed)?;
    let fit_tolerance = match (chunk_at(pc_flags, r, 3), chunk_at(pc_flags, r, 4)) {
        (Some(Token::Long(0)), Some(Token::True | Token::False)) => {
            nurbs::toks::payload_subtype_toks(r, 5, "exp_par_cur")
                .or_else(|| nurbs::toks::payload_subtype_toks(r, 5, "exppc"))
                .and_then(nurbs::pcurve::pcurve_fit_tolerance)
        }
        _ => None,
    }
    .map(|value| FitTolerance::try_new(value).map_err(|_| PcurveMetadata::INVALID_FIT_TOLERANCE))
    .transpose()
    .map_err(CodecError::malformed)?;

    Ok(
        match (
            wrapper_reversed,
            native_tail_flags,
            uv_offset,
            fit_tolerance,
        ) {
            (
                Some(wrapper_reversed),
                Some(native_tail_flags),
                Some(uv_offset),
                Some(fit_tolerance),
            ) => PcurveMetadata::AsmInline {
                form: PcurveInlineForm::new(
                    wrapper_reversed,
                    native_tail_flags,
                    uv_offset,
                    fit_tolerance,
                ),
            },
            (wrapper_reversed, _, uv_offset, fit_tolerance) => {
                let mut form = PcurveGeneralForm::new(wrapper_reversed, None, fit_tolerance);
                form.uv_offset = uv_offset;
                PcurveMetadata::General { form }
            }
        },
    )
}

// ---------------------------------------------------------------------------
// Subphase 2: CurveUnit (6-stage intcurve recovery + sense) & SavedEdgeUnit
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CurveUseSenses {
    None,
    ForwardOnly,
    ReversedOnly,
    Both,
}

impl CurveUseSenses {
    pub(crate) const fn from_flags(has_forward: bool, has_reversed: bool) -> Self {
        match (has_forward, has_reversed) {
            (false, false) => Self::None,
            (true, false) => Self::ForwardOnly,
            (false, true) => Self::ReversedOnly,
            (true, true) => Self::Both,
        }
    }

    pub(crate) const fn has_forward(self) -> bool {
        matches!(self, Self::ForwardOnly | Self::Both)
    }

    pub(crate) const fn has_reversed(self) -> bool {
        matches!(self, Self::ReversedOnly | Self::Both)
    }

    pub(crate) const fn is_both(self) -> bool {
        matches!(self, Self::Both)
    }
}

#[derive(Clone)]
pub(crate) struct CurveUnitResult {
    pub(crate) curve_decoded: bool,
    pub(crate) use_senses: CurveUseSenses,
    /// Sticky `R_UNDECODED_CARRIER`: remains true if face-pool recovery failed
    /// even when a later saved/wire edge recovery succeeds (`T7`).
    pub(crate) sticky_undecoded: bool,
    pub(crate) approximated_residual: Option<f64>,
    pub(crate) curves: Vec<(OrderKey, Arc<Curve>)>,
    pub(crate) surfaces: Vec<(OrderKey, Arc<Surface>)>,
    pub(crate) procedural_surfaces: Vec<(OrderKey, Arc<(SurfaceId, ProceduralSurface)>)>,
    pub(crate) procedural_curves: Vec<(OrderKey, Arc<(CurveId, ProceduralCurve)>)>,
    pub(crate) stats: Stats,
    pub(crate) trace: DecodeTrace,
}

pub(crate) fn compute_curve_unit<'s>(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    cv_slot: i64,
    decodes: (&SubtypeTable, Option<&StreamCarriers<'_>>, &ScopeMinter),
    surface_lookup: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    pcurve_lookup: impl Fn(i64) -> Option<&'s PcurveNurbs>,
) -> Result<CurveUnitResult, CodecError> {
    let (token_table, shared, minter) = decodes;
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    let res = compute_curve_unit_inner(
        &local,
        graph,
        cv_slot,
        token_table,
        shared,
        minter,
        surface_lookup,
        pcurve_lookup,
    )?;
    let trace = local.take_trace();
    Ok(CurveUnitResult { trace, ..res })
}

#[allow(clippy::too_many_arguments)]
fn compute_curve_unit_inner<'s>(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    cv_slot: i64,
    token_table: &SubtypeTable,
    shared: Option<&StreamCarriers<'_>>,
    minter: &ScopeMinter,
    surface_lookup: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    pcurve_lookup: impl Fn(i64) -> Option<&'s PcurveNurbs>,
) -> Result<CurveUnitResult, CodecError> {
    let empty_trace = ctx
        .checkpoint()
        .resume(&cadmpeg_core::decode::DecodeArena::new())
        .take_trace();
    let Some(crec) = graph.record(cv_slot) else {
        return Ok(CurveUnitResult {
            curve_decoded: false,
            use_senses: CurveUseSenses::None,
            sticky_undecoded: false,
            approximated_residual: None,
            curves: Vec::new(),
            surfaces: Vec::new(),
            procedural_surfaces: Vec::new(),
            procedural_curves: Vec::new(),
            stats: Stats::default(),
            trace: empty_trace,
        });
    };

    // Partition reached referencing edges into:
    // (a) face-reached edges ordered by first face-walk encounter,
    // (b) saved free edges ordered by ascending edge_slot,
    // (c) wire-only edges ordered by first wire-shell encounter.
    let mut face_pool: Vec<((i64, u32), i64)> = Vec::new();
    let mut saved_edges: Vec<i64> = Vec::new();
    let mut wire_only: Vec<((i64, u32), i64)> = Vec::new();
    let mut has_reversed_use = false;
    let mut has_forward_use = false;

    if let Some(edges) = graph.curve_edges_rev.get(&cv_slot) {
        for e_slot in edges.iter() {
            if let Some(e_rec) = graph.record(e_slot) {
                match sense_at(graph.flag(e_slot), e_rec, 9) {
                    Sense::Reversed => has_reversed_use = true,
                    Sense::Forward => has_forward_use = true,
                }
            }
            if !graph.has_reach(e_slot, R_EDGE) {
                continue;
            }
            if let Some(uses) = graph.edge_face_uses.get(&e_slot) {
                if let Some(first) = uses.first() {
                    face_pool.push(((first.face_slot, first.walk_ordinal), e_slot));
                    continue;
                }
            }
            if graph.saved_free_edges.contains(&e_slot) {
                saved_edges.push(e_slot);
                continue;
            }
            if let Some(pos) = first_wire_edge_order(graph, e_slot) {
                wire_only.push((pos, e_slot));
            }
        }
    }

    if face_pool.is_empty() && saved_edges.is_empty() && wire_only.is_empty() {
        return Ok(CurveUnitResult {
            curve_decoded: false,
            use_senses: CurveUseSenses::None,
            sticky_undecoded: false,
            approximated_residual: None,
            curves: Vec::new(),
            surfaces: Vec::new(),
            procedural_surfaces: Vec::new(),
            procedural_curves: Vec::new(),
            stats: Stats::default(),
            trace: empty_trace,
        });
    }

    face_pool.sort_unstable();
    saved_edges.sort_unstable();
    wire_only.sort_unstable();

    let kind = graph.kind(cv_slot).unwrap_or(RecordKind::Other);
    let flags = graph.flag(cv_slot);
    let decodes = CarrierDecodes {
        table: token_table,
        shared,
    };

    let mut carriers = Carriers::default();
    let mut stats = Stats::default();
    let mut sticky_undecoded = false;
    let mut approximated_residual: Option<f64> = None;

    let unqualified = minter.unqualified();

    if kind.is_analytic_curve() {
        if let Some(g) = decode_curve(crec) {
            carriers.curve_geo.insert(cv_slot, g);
        }
    }
    if !carriers.curve_geo.contains_key(&cv_slot) {
        // (a) Grouped face-use pool attempt.
        if !face_pool.is_empty()
            && !try_decode_edge_curve(
                ctx,
                crec,
                flags,
                cv_slot,
                decodes,
                &unqualified,
                &mut carriers,
                &mut stats,
            )?
        {
            let mut uses = Vec::with_capacity(face_pool.len());
            for &(_, ei) in &face_pool {
                let Some(edge) = graph.record(ei) else {
                    continue;
                };
                let (start, end, tolerance) =
                    edge_endpoints_and_tolerance(edge, |idx| graph.record(idx));
                let mut adjacent_surfaces = Vec::new();
                let mut coedge_pcurves = Vec::new();
                if let Some(ce_uses) = graph.edge_face_uses.get(&ei) {
                    for u in ce_uses.iter() {
                        if let Some(sr) = u.surface_slot {
                            if !adjacent_surfaces.contains(&sr) {
                                adjacent_surfaces.push(sr);
                            }
                            if let Some(pc_ref) = u.pcurve_slot {
                                if let Some(nurbs_pc) = pcurve_lookup(pc_ref) {
                                    coedge_pcurves.push((sr, nurbs_pc.clone()));
                                }
                            }
                        }
                    }
                }
                uses.push(EdgeUseContext {
                    start,
                    end,
                    raw_range: edge_raw_range(edge),
                    sense: sense_at(graph.flag(ei), edge, 9),
                    tolerance,
                    adjacent_surfaces,
                    coedge_pcurves,
                });
            }
            let embedded = decodes
                .cacheless_curve_supports(ctx, &crec.tokens)
                .transpose()?;
            match recover_cacheless_intcurve_with(
                ctx,
                record_reversed(crec),
                embedded.as_ref(),
                &surface_lookup,
                &uses,
            )? {
                Some(RecoveredCurve::Exact(curve)) => {
                    carriers.curve_geo.insert(
                        cv_slot,
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                    );
                    stats.nurbs_curves += 1;
                }
                Some(RecoveredCurve::Approximated {
                    curve,
                    max_residual,
                }) => {
                    approximated_residual = Some(max_residual);
                    carriers.curve_geo.insert(
                        cv_slot,
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                    );
                    stats.nurbs_curves += 1;
                }
                None => {
                    sticky_undecoded = true;
                    count_kind(&mut stats.procedural_curve_kinds, crec.head());
                }
            }
        }

        // (b) Saved-edge singleton attempts, then (c) Wire-shell singleton attempts.
        for ei in saved_edges
            .into_iter()
            .chain(wire_only.into_iter().map(|(_, e)| e))
        {
            if carriers.curve_geo.contains_key(&cv_slot) {
                break;
            }
            if try_decode_edge_curve(
                ctx,
                crec,
                flags,
                cv_slot,
                decodes,
                &unqualified,
                &mut carriers,
                &mut stats,
            )? {
                break;
            }
            let Some(edge) = graph.record(ei) else {
                continue;
            };
            let (start, end, tolerance) =
                edge_endpoints_and_tolerance(edge, |idx| graph.record(idx));
            let uses = [EdgeUseContext {
                start,
                end,
                raw_range: edge_raw_range(edge),
                sense: sense_at(graph.flag(ei), edge, 9),
                tolerance,
                adjacent_surfaces: Vec::new(),
                coedge_pcurves: Vec::new(),
            }];
            let embedded = decodes
                .cacheless_curve_supports(ctx, &crec.tokens)
                .transpose()?;
            match recover_cacheless_intcurve_with(
                ctx,
                record_reversed(crec),
                embedded.as_ref(),
                &surface_lookup,
                &uses,
            )? {
                Some(RecoveredCurve::Exact(curve)) => {
                    carriers.curve_geo.insert(
                        cv_slot,
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                    );
                    stats.nurbs_curves += 1;
                }
                Some(RecoveredCurve::Approximated {
                    curve,
                    max_residual,
                }) => {
                    approximated_residual = Some(max_residual);
                    carriers.curve_geo.insert(
                        cv_slot,
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                    );
                    stats.nurbs_curves += 1;
                }
                None => {
                    sticky_undecoded = true;
                    count_kind(&mut stats.procedural_curve_kinds, crec.head());
                }
            }
        }
    }

    let use_senses = CurveUseSenses::from_flags(has_forward_use, has_reversed_use);
    let curve_decoded = carriers.curve_geo.contains_key(&cv_slot);
    let mut scratch = AsmBrep {
        stats,
        ..AsmBrep::default()
    };

    if curve_decoded {
        let unqualified_curve_id = unqualified.curve(cv_slot);
        emit_carrier_curve_dense(
            &mut scratch,
            cv_slot,
            unqualified_curve_id,
            &mut carriers,
            use_senses.has_reversed(),
            use_senses.has_forward(),
            minter.format(),
        )?;
        scratch = minter.qualify_brep(scratch)?;
    }

    let curves = scratch
        .curves
        .into_iter()
        .enumerate()
        .map(|(idx, c)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    cv_slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(c),
            )
        })
        .collect();
    let surfaces = scratch
        .surfaces
        .into_iter()
        .enumerate()
        .map(|(idx, s)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    cv_slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(s),
            )
        })
        .collect();
    let procedural_surfaces = scratch
        .procedural_surfaces
        .into_iter()
        .enumerate()
        .map(|(idx, ps)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    cv_slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(ps),
            )
        })
        .collect();
    let procedural_curves = scratch
        .procedural_curves
        .into_iter()
        .enumerate()
        .map(|(idx, pc)| {
            (
                OrderKey::new(
                    OrderPass::Carriers,
                    cv_slot,
                    u32::try_from(idx).unwrap_or(u32::MAX),
                ),
                Arc::new(pc),
            )
        })
        .collect();

    Ok(CurveUnitResult {
        curve_decoded,
        use_senses,
        sticky_undecoded,
        approximated_residual,
        curves,
        surfaces,
        procedural_surfaces,
        procedural_curves,
        stats: scratch.stats,
        trace: empty_trace,
    })
}

#[allow(clippy::too_many_arguments)]
fn try_decode_edge_curve(
    ctx: &DecodeContext<'_>,
    record: &Record,
    flags: u8,
    index: i64,
    decodes: CarrierDecodes<'_>,
    minter: &ScopeMinter,
    carriers: &mut Carriers,
    stats: &mut Stats,
) -> Result<bool, CodecError> {
    let tokens = &record.tokens;
    let reversed = record_reversed(record);
    let geometry = if (flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) == 0 {
        let _procedural = ctx.enter_nested("resolve ASM procedural curve reference")?;
        let _cacheless = ctx.enter_nested("resolve ASM cacheless curve reference")?;
        None
    } else if let Some(decoded) = decodes.procedural_curve(ctx, tokens).transpose()? {
        let parsed_domain = nurbs::proc_curve::nurbs_curve_parameter_domain(&decoded.curve);
        let mut curve = decoded.curve;
        if reversed {
            curve.reverse_parameterization();
        }
        carriers.procedural_curve_defs.insert(
            index,
            ProceduralCurveSource::Cached {
                construction: Box::new(decoded.construction),
                cache_fit_tolerance: decoded.cache_fit_tolerance,
                parsed_domain,
                reversed,
            },
        );
        stats.nurbs_curves += 1;
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)))
    } else if let Some((definition, axis_assumed)) = decodes
        .cacheless_curve(ctx, tokens)
        .transpose()?
        .and_then(|helix| {
            let axis_assumed = helix.stores_zero_axis();
            let mut definition = helix.into_definition().ok()?;
            if reversed {
                reverse_procedural_curve_definition(&mut definition).ok()?;
            }
            Some((definition, axis_assumed))
        })
    {
        stats.helix_axes_assumed += usize::from(axis_assumed);
        carriers.procedural_curve_defs.insert(
            index,
            ProceduralCurveSource::Cacheless(Box::new(definition)),
        );
        Some(CurveGeometry::Procedural {
            construction: minter.procedural_curve(index),
            cache: None,
        })
    } else if let Some(mut curve) = decodes.isoline(ctx, tokens).transpose()? {
        if reversed {
            curve.reverse_parameterization();
        }
        stats.nurbs_curves += 1;
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)))
    } else {
        None
    };
    let Some(geometry) = geometry else {
        return Ok(false);
    };
    carriers.curve_geo.insert(index, geometry);
    Ok(true)
}

fn first_wire_edge_order(graph: &LiveSlotGraph, edge_slot: i64) -> Option<(i64, u32)> {
    graph
        .wire_edge_shells_rev
        .get(&edge_slot)
        .and_then(PagedSet::first)
}

#[derive(Clone, Debug)]
pub(crate) struct SavedEdgeUnitResult {
    pub(crate) body: Option<(OrderKey, Arc<Body>)>,
    pub(crate) region: Option<(OrderKey, Arc<Region>)>,
    pub(crate) shell: Option<(OrderKey, Arc<Shell>)>,
}

pub(crate) fn compute_saved_edge_unit(
    graph: &LiveSlotGraph,
    edge_slot: i64,
    minter: &ScopeMinter,
) -> Result<SavedEdgeUnitResult, CodecError> {
    if !graph.saved_free_edges.contains(&edge_slot) {
        return Ok(SavedEdgeUnitResult {
            body: None,
            region: None,
            shell: None,
        });
    }
    let _record = usize::try_from(edge_slot)
        .map_err(|_| CodecError::malformed("ASM saved edge index is negative"))?;
    let key = OrderKey::new(OrderPass::SavedEdges, edge_slot, 0);
    let body_id = minter.saved_edge_body(edge_slot);
    let region_id = minter.saved_edge_region(edge_slot);
    let shell_id = minter.saved_edge_shell(edge_slot);
    let body = Arc::new(Body {
        id: body_id.clone(),
        kind: BodyKind::Wire,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let region = Arc::new(Region::new(
        region_id.clone(),
        body_id,
        vec![shell_id.clone()],
    ));
    let shell = Arc::new(Shell::with_wire_edge(
        shell_id,
        region_id,
        minter.edge(edge_slot),
    ));
    Ok(SavedEdgeUnitResult {
        body: Some((key, body)),
        region: Some((key, region)),
        shell: Some((key, shell)),
    })
}

// ---------------------------------------------------------------------------
// Subphase 3a: Edge, Coedge, Loop, Face
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct EdgeUnitResult {
    /// Raw pre-point-edge, pre-clamp [`Edge`].
    pub(crate) raw_edge: Option<(OrderKey, Arc<Edge>)>,
    pub(crate) undecoded_edge: Option<(OrderKey, Arc<UndecodedProceduralCurveEdge>)>,
    pub(crate) approximated_edge: Option<(OrderKey, Arc<ApproximatedProceduralCurveEdge>)>,
    pub(crate) dangling_curve_stat: bool,
    pub(crate) tedge_tol_unresolved: bool,
}

pub(crate) fn compute_edge_unit(
    graph: &LiveSlotGraph,
    edge_slot: i64,
    curve_unit: Option<&CurveUnitResult>,
    minter: &ScopeMinter,
) -> Result<EdgeUnitResult, CodecError> {
    let empty = EdgeUnitResult {
        raw_edge: None,
        undecoded_edge: None,
        approximated_edge: None,
        dangling_curve_stat: false,
        tedge_tol_unresolved: false,
    };
    if !graph.kind(edge_slot).is_some_and(RecordKind::is_edge)
        || !graph.has_reach(edge_slot, R_EDGE)
    {
        return Ok(empty);
    }
    let Some(r) = graph.record(edge_slot) else {
        return Ok(empty);
    };
    let flags = graph.flag(edge_slot);
    let curve_ref = ref_at(flags, r, 8);
    let dangling_curve_stat = curve_ref.is_some_and(|cv| graph.record(cv).is_none());

    let (Some(start), Some(end)) = (ref_at(flags, r, 3), ref_at(flags, r, 5)) else {
        return Ok(EdgeUnitResult {
            dangling_curve_stat,
            ..empty
        });
    };
    if !graph.has_reach(start, R_VERTEX) || !graph.has_reach(end, R_VERTEX) {
        return Ok(EdgeUnitResult {
            dangling_curve_stat,
            ..empty
        });
    }

    let curve_decoded = curve_unit.is_some_and(|cu| cu.curve_decoded);
    let curve_slot = curve_ref.filter(|_| curve_decoded);
    let param_range = match (double_at(flags, r, 4), double_at(flags, r, 6)) {
        (Some(a), Some(b)) => {
            let mut range = [a, b];
            if let Some((c_slot, curve_rec)) = curve_slot.and_then(|c| Some((c, graph.record(c)?)))
            {
                let c_kind = graph.kind(c_slot);
                if c_kind == Some(RecordKind::Ellipse) {
                    let seam = seam_allowance(IncreasingParameterInterval::TURN);
                    range = canonical_conic_range(range, seam).unwrap_or(range);
                } else if c_kind == Some(RecordKind::Straight) {
                    let scale = straight_parameter_scale(curve_rec);
                    range = range.map(|p| p * (scale * LEN_TO_MM));
                }
            }
            Some(range)
        }
        _ => None,
    };

    let edge_id = minter.edge(edge_slot);
    let record_index = u32::try_from(r.index)
        .map_err(|_| CodecError::malformed("ASM native record index exceeds the u32 range"))?;
    let order_key = OrderKey::new(OrderPass::Edges, edge_slot, 0);

    let mut undecoded_edge = None;
    let mut approximated_edge = None;
    if let Some(cv) = curve_ref {
        if !curve_decoded && curve_unit.is_some_and(|cu| cu.sticky_undecoded) {
            if let Some(crec) = graph.record(cv) {
                undecoded_edge = Some((
                    order_key,
                    Arc::new(UndecodedProceduralCurveEdge {
                        edge: edge_id.clone(),
                        record_index,
                        kind: crec.head().to_owned(),
                    }),
                ));
            }
        } else if curve_decoded {
            if let Some(max_residual) = curve_unit.and_then(|cu| cu.approximated_residual) {
                approximated_edge = Some((
                    order_key,
                    Arc::new(ApproximatedProceduralCurveEdge {
                        edge: edge_id.clone(),
                        record_index,
                        max_residual,
                    }),
                ));
            }
        }
    }

    let curve_id = curve_slot.map(|c| match sense_at(flags, r, 9) {
        Sense::Reversed => {
            if curve_unit.is_some_and(|cu| cu.use_senses.is_both()) {
                minter.reversed_curve(c)
            } else {
                minter.curve(c)
            }
        }
        Sense::Forward => minter.curve(c),
    });

    let raw_tol = edge_tolerance(r);
    let tolerance = raw_tol.and_then(|value| PositiveLength::new(value * LEN_TO_MM));
    let tedge_tol_unresolved = raw_tol.is_some() && tolerance.is_none();

    let edge = Arc::new(Edge {
        id: edge_id,
        carrier: EdgeCarrier::new(curve_id, param_range).map_err(CodecError::malformed)?,
        ends: Some(EdgeEnds::new(minter.vertex(start), minter.vertex(end))),
        tolerance,
    });

    Ok(EdgeUnitResult {
        raw_edge: Some((order_key, edge)),
        undecoded_edge,
        approximated_edge,
        dangling_curve_stat,
        tedge_tol_unresolved,
    })
}

#[derive(Clone)]
pub(crate) struct CoedgeUnitResult {
    /// Raw pre-restatement [`Coedge`].
    pub(crate) raw_coedge: Option<(OrderKey, Arc<Coedge>)>,
    pub(crate) use_curve: Option<(OrderKey, Arc<Curve>)>,
    pub(crate) pcurve_slot: Option<i64>,
    pub(crate) tolerant_interval: Option<[f64; 2]>,
    pub(crate) stats: Stats,
}

pub(crate) fn compute_coedge_unit(
    graph: &LiveSlotGraph,
    ce_slot: i64,
    pcurve_unit: Option<&RawPcurveUnitResult>,
    token_table: &SubtypeTable,
    save_format_major: Option<u32>,
    minter: &ScopeMinter,
) -> Result<CoedgeUnitResult, CodecError> {
    let empty = CoedgeUnitResult {
        raw_coedge: None,
        use_curve: None,
        pcurve_slot: None,
        tolerant_interval: None,
        stats: Stats::default(),
    };
    let Some(kind) = graph.kind(ce_slot) else {
        return Ok(empty);
    };
    if !kind.is_coedge() || !graph.has_reach(ce_slot, R_COEDGE) {
        return Ok(empty);
    }
    let Some(r) = graph.record(ce_slot) else {
        return Ok(empty);
    };
    let flags = graph.flag(ce_slot);
    let (Some(next), Some(prev), Some(edge), Some(owner)) = (
        ref_at(flags, r, 3),
        ref_at(flags, r, 4),
        ref_at(flags, r, 6),
        ref_at(flags, r, 8),
    ) else {
        return Ok(empty);
    };
    if !graph.has_reach(next, R_COEDGE)
        || !graph.has_reach(prev, R_COEDGE)
        || !graph.has_reach(edge, R_EDGE)
        || !graph.has_reach(owner, R_LOOP)
    {
        return Ok(empty);
    }

    let partner = ref_at(flags, r, 5).filter(|&p| graph.has_reach(p, R_COEDGE));
    let mut stats = Stats::default();
    let tolerant = if kind == RecordKind::TCoedge {
        let parameter_start = tolerant_coedge_parameter_start(r);
        match (
            chunk_at(flags, r, parameter_start),
            chunk_at(flags, r, parameter_start + 1),
        ) {
            (Some(Token::Double(start)), Some(Token::Double(end))) => {
                let parameter_range = FiniteVector::new([*start, *end]).ok_or_else(|| {
                    CodecError::malformed("tolerant coedge parameter interval must be finite")
                })?;
                let extension = match save_format_major {
                    Some(218..=224) => {
                        tolerant_coedge_extension(r, parameter_start + 2, ExtensionTail::RecordEnd)
                    }
                    Some(major) if major > 224 => {
                        tolerant_coedge_extension(r, parameter_start + 2, ExtensionTail::LongZero)
                    }
                    Some(214 | 216..=217) => match chunk_at(flags, r, parameter_start + 2) {
                        Some(Token::Ref(target)) => {
                            Some(crate::brep::records::TolerantCoedgeExtension::Reference {
                                target: (*target >= 0).then_some(*target),
                            })
                        }
                        None => Some(crate::brep::records::TolerantCoedgeExtension::None {}),
                        Some(_) => None,
                    },
                    Some(213 | 215) => {
                        count_kind(
                            &mut stats.other_record_kinds,
                            crate::brep::stats::TCOEDGE_EXTENSION_UNSETTLED,
                        );
                        Some(crate::brep::records::TolerantCoedgeExtension::None {})
                    }
                    Some(_) => Some(crate::brep::records::TolerantCoedgeExtension::None {}),
                    None => None,
                };
                let row = match extension {
                    Some(extension) => (parameter_range, extension),
                    None => {
                        count_kind(
                            &mut stats.other_record_kinds,
                            crate::brep::stats::TCOEDGE_EXTENSION_TAIL_UNREAD,
                        );
                        (
                            parameter_range,
                            crate::brep::records::TolerantCoedgeExtension::None {},
                        )
                    }
                };
                Some(row)
            }
            _ => None,
        }
    } else {
        None
    };

    let order_key = OrderKey::new(OrderPass::Coedges, ce_slot, 0);
    let mut emitted_use_curve = None;
    let use_curve = match tolerant.as_ref() {
        Some((
            range,
            crate::brep::records::TolerantCoedgeExtension::EmbeddedCurve {
                curve_reversed,
                parameter_range,
                ..
            },
        )) => match ParameterInterval::from_finite_endpoints(parameter_range.unwrap_or(*range)) {
            Ok(parameter_range) => {
                match nurbs::core::curve_cache_resolving_refs(&r.tokens, token_table) {
                    Some(mut curve) => {
                        if *curve_reversed {
                            curve.reverse_parameterization();
                        }
                        let parameter_range = clamp_to_knot_domain(parameter_range, &curve);
                        let curve_id = minter.tolerant_coedge_curve(ce_slot);
                        emitted_use_curve = Some((
                            order_key,
                            Arc::new(Curve {
                                parameter_range: None,
                                id: curve_id.clone(),
                                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                                source_object: None,
                            }),
                        ));
                        Some(CoedgeUseCurve {
                            curve: curve_id,
                            parameter_range,
                        })
                    }
                    None => None,
                }
            }
            Err(_) => {
                count_kind(
                    &mut stats.other_record_kinds,
                    crate::brep::stats::INVALID_USE_CURVE_INTERVAL,
                );
                None
            }
        },
        _ => None,
    };

    let coedge_id = minter.coedge(ce_slot);
    let pc_ref = coedge_pcurve_ref(r);
    let decoded_pc = pc_ref.filter(|_| pcurve_unit.is_some_and(|u| u.pcurve_decoded));
    let pcurves = decoded_pc
        .map(|p| -> Result<PcurveUse, CodecError> {
            let parameter_range = pcurve_unit
                .and_then(|u| u.coedge_ranges.get(&ce_slot).copied())
                .map(DirectedParameterRange::new)
                .transpose()
                .map_err(CodecError::malformed)?;
            Ok(PcurveUse {
                pcurve: minter.pcurve(p),
                isoparametric: None,
                parameter_range,
            })
        })
        .transpose()?
        .into_iter()
        .collect::<Vec<_>>();

    let coedge = Arc::new(Coedge {
        id: coedge_id.clone(),
        owner_loop: minter.loop_id(owner),
        edge: minter.edge(edge),
        radial_next: match partner {
            Some(p) => minter.coedge(p),
            None => coedge_id,
        },
        sense: sense_at(flags, r, 7),
        pcurves,
        use_curve,
    });

    let tolerant_interval = (kind == RecordKind::TCoedge)
        .then(|| tolerant_coedge_interval(r))
        .flatten();

    Ok(CoedgeUnitResult {
        raw_coedge: Some((order_key, coedge)),
        use_curve: emitted_use_curve,
        pcurve_slot: decoded_pc,
        tolerant_interval,
        stats,
    })
}

#[derive(Clone, Debug)]
pub(crate) struct LoopUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Loop>)>,
}

pub(crate) fn compute_loop_unit(
    graph: &LiveSlotGraph,
    lp_slot: i64,
    minter: &ScopeMinter,
) -> LoopUnitResult {
    if graph.kind(lp_slot) != Some(RecordKind::Loop) || !graph.has_reach(lp_slot, R_LOOP) {
        return LoopUnitResult { emitted: None };
    }
    let Some(owner) = graph.ref_at_slot(lp_slot, 5) else {
        return LoopUnitResult { emitted: None };
    };
    let coedges: Vec<_> = graph
        .ring_coedges(lp_slot)
        .into_iter()
        .map(|ci| minter.coedge(ci))
        .collect();
    let Ok(ring) = LoopRing::new(coedges, Vec::new()) else {
        return LoopUnitResult { emitted: None };
    };
    let lp = Arc::new(Loop {
        id: minter.loop_id(lp_slot),
        face: minter.face(owner),
        boundary: LoopBoundary::Ring(ring),
    });
    LoopUnitResult {
        emitted: Some((OrderKey::new(OrderPass::Loops, lp_slot, 0), lp)),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FaceUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Face>)>,
    pub(crate) unbounded: Option<(OrderKey, Arc<UnboundedFace>)>,
    pub(crate) name_retained_bytes: u64,
}

pub(crate) fn compute_face_unit(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    face_slot: i64,
    surface_unit: Option<&SurfaceUnitResult>,
    minter: &ScopeMinter,
) -> Result<FaceUnitResult, CodecError> {
    if graph.kind(face_slot) != Some(RecordKind::Face) || !graph.has_reach(face_slot, R_FACE) {
        return Ok(FaceUnitResult {
            emitted: None,
            unbounded: None,
            name_retained_bytes: 0,
        });
    }
    let Some(r) = graph.record(face_slot) else {
        return Ok(FaceUnitResult {
            emitted: None,
            unbounded: None,
            name_retained_bytes: 0,
        });
    };
    let flags = graph.flag(face_slot);
    let (Some(surface), Some(owner)) = (ref_at(flags, r, 7), ref_at(flags, r, 5)) else {
        return Ok(FaceUnitResult {
            emitted: None,
            unbounded: None,
            name_retained_bytes: 0,
        });
    };

    let loops: Vec<LoopId> = graph
        .face_loop_chain(face_slot)
        .into_iter()
        .map(|li| minter.loop_id(li))
        .collect();
    let native_sense = sense_at(flags, r, 8);
    let mut sense = native_sense;
    let carrier_flipped = (graph.kind(surface) == Some(RecordKind::Spline)
        && graph.record(surface).is_some_and(record_reversed))
        ^ surface_unit.is_some_and(|su| su.inward_normal);
    if carrier_flipped {
        sense = sense.reversed();
    }

    let record_index = u32::try_from(r.index)
        .map_err(|_| CodecError::malformed("ASM native record index exceeds the u32 range"))?;
    let surface_id = minter.surface(surface);
    let carrier = if loops.is_empty() {
        surface_unit
            .and_then(|su| su.primary_surface.as_deref())
            .map(|s| &s.geometry)
    } else {
        None
    };
    let (loops, unbounded_kind) = FaceLoops::unspecified_on(loops, carrier);
    let face_id = minter.face(face_slot);
    let order_key = OrderKey::new(OrderPass::FaceRows, face_slot, 0);
    let unbounded = unbounded_kind.map(|surface_kind| {
        (
            order_key,
            Arc::new(UnboundedFace {
                face: face_id.clone(),
                record_index,
                surface_kind,
            }),
        )
    });

    let color =
        attribute_chain_color_carrier(r, |idx| graph.record(idx)).map(|(_, decoded)| decoded.color);
    let (name, name_retained_bytes) = match attribute_chain_name_with(r, |idx| graph.record(idx)) {
        Some(text) => {
            let len = u64_from_index(text.len());
            ctx.retain_bytes(len, "ASM attribute name")?;
            (Some(text.to_owned()), len)
        }
        None => (None, 0),
    };
    let shell_index = graph
        .subshell_ancestor_shells
        .get(&owner)
        .copied()
        .unwrap_or(owner);

    let face = Arc::new(Face {
        id: face_id,
        shell: minter.shell(shell_index),
        surface: surface_id,
        sense,
        loops,
        name,
        color,
        tolerance: None,
    });

    Ok(FaceUnitResult {
        emitted: Some((order_key, face)),
        unbounded,
        name_retained_bytes,
    })
}

// ---------------------------------------------------------------------------
// Subphase 3b: Shell, Region, Body containers
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) enum ShellUnitOutcome {
    Absent,
    RetainedUnknown,
    Emitted {
        order_key: OrderKey,
        shell: Arc<Shell>,
        chain_order_faces: Arc<[FaceId]>,
    },
}

pub(crate) fn compute_shell_unit(
    graph: &LiveSlotGraph,
    shell_slot: i64,
    minter: &ScopeMinter,
) -> ShellUnitOutcome {
    if graph.kind(shell_slot) != Some(RecordKind::Shell) {
        return ShellUnitOutcome::Absent;
    }
    let Some(owner) = graph.ref_at_slot(shell_slot, 7) else {
        return ShellUnitOutcome::RetainedUnknown;
    };
    let faces: Vec<FaceId> = graph
        .shell_faces
        .get(&shell_slot)
        .into_iter()
        .flat_map(|fs| fs.iter().copied())
        .map(|f| minter.face(f))
        .collect();
    let wire_edges: Vec<EdgeId> = graph
        .shell_wires
        .get(&shell_slot)
        .into_iter()
        .flat_map(|w| w.wire_edges.iter().copied())
        .map(|e| minter.edge(e))
        .collect();
    let free_vertices: Vec<VertexId> = graph
        .shell_wires
        .get(&shell_slot)
        .into_iter()
        .flat_map(|w| w.free_vertices.iter().copied())
        .map(|v| minter.vertex(v))
        .collect();
    if faces.is_empty() && wire_edges.is_empty() && free_vertices.is_empty() {
        return ShellUnitOutcome::RetainedUnknown;
    }
    let shell = Arc::new(Shell::with_members(
        minter.shell(shell_slot),
        minter.region(owner),
        wire_edges,
        free_vertices,
    ));
    ShellUnitOutcome::Emitted {
        order_key: OrderKey::new(OrderPass::Shells, shell_slot, 0),
        shell,
        chain_order_faces: Arc::from(faces),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RegionUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Region>)>,
    pub(crate) owner_body: Option<i64>,
}

pub(crate) fn compute_region_unit(
    graph: &LiveSlotGraph,
    region_slot: i64,
    is_shell_emitted: impl Fn(i64) -> bool,
    minter: &ScopeMinter,
) -> RegionUnitResult {
    if graph.kind(region_slot) != Some(RecordKind::RegionOrLump) {
        return RegionUnitResult {
            emitted: None,
            owner_body: None,
        };
    }
    let Some(owner) = graph.ref_at_slot(region_slot, 5) else {
        return RegionUnitResult {
            emitted: None,
            owner_body: None,
        };
    };
    let shells: Vec<ShellId> = graph
        .region_shells
        .get(&region_slot)
        .into_iter()
        .flat_map(|s| s.iter().copied())
        .filter(|&s| is_shell_emitted(s))
        .map(|s| minter.shell(s))
        .collect();
    let region = Arc::new(Region::new(
        minter.region(region_slot),
        minter.body(owner),
        shells,
    ));
    RegionUnitResult {
        emitted: Some((OrderKey::new(OrderPass::Containers, region_slot, 0), region)),
        owner_body: Some(owner),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct BodyUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Body>)>,
    pub(crate) chain_order_regions: Option<Arc<[RegionId]>>,
    /// Un-ordinaled `BodyNativeKey` (`body_ordinal` assigned in Subphase 3b sequential fold).
    pub(crate) native_key: Option<(OrderKey, BodyNativeKey)>,
    pub(crate) name_retained_bytes: u64,
}

pub(crate) fn compute_body_unit(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    body_slot: i64,
    stream: &str,
    minter: &ScopeMinter,
) -> Result<BodyUnitResult, CodecError> {
    if graph.kind(body_slot) != Some(RecordKind::Body) {
        return Ok(BodyUnitResult {
            emitted: None,
            chain_order_regions: None,
            native_key: None,
            name_retained_bytes: 0,
        });
    }
    let Some(r) = graph.record(body_slot) else {
        return Ok(BodyUnitResult {
            emitted: None,
            chain_order_regions: None,
            native_key: None,
            name_retained_bytes: 0,
        });
    };
    let flags = graph.flag(body_slot);
    let order_key = OrderKey::new(OrderPass::Containers, body_slot, 0);
    let body_id = minter.body(body_slot);

    let regions: Vec<RegionId> = graph
        .body_regions
        .get(&body_slot)
        .into_iter()
        .flat_map(|rs| rs.iter().copied())
        .map(|reg| minter.region(reg))
        .collect();

    // Strict `Token::Long` check at chunk 1 (`emit.rs:5048`).
    let native_key = if let Some(Token::Long(key)) = chunk_at(flags, r, 1) {
        let record_index = u32::try_from(r.index)
            .map_err(|_| CodecError::malformed("ASM native record index exceeds the u32 range"))?;
        Some((
            order_key,
            BodyNativeKey {
                source_namespace: minter.native_namespace().clone(),
                body: body_id.clone(),
                record_index,
                body_ordinal: 0,
                source_brep: stream.rsplit('/').next().map(str::to_owned),
                asm_body_key: u64::try_from(*key).ok(),
            },
        ))
    } else {
        None
    };

    let transform = ref_at(flags, r, 5)
        .and_then(|tr| graph.record(tr))
        .and_then(decode_transform);
    let color =
        attribute_chain_color_carrier(r, |idx| graph.record(idx)).map(|(_, decoded)| decoded.color);
    let (name, name_retained_bytes) = match attribute_chain_name_with(r, |idx| graph.record(idx)) {
        Some(text) => {
            let len = u64_from_index(text.len());
            ctx.retain_bytes(len, "ASM attribute name")?;
            (Some(text.to_owned()), len)
        }
        None => (None, 0),
    };

    let body = Arc::new(Body {
        id: body_id,
        kind: BodyKind::Solid,
        transform,
        name,
        color,
        visible: None,
        unstated: None,
    });

    Ok(BodyUnitResult {
        emitted: Some((order_key, body)),
        chain_order_regions: Some(Arc::from(regions)),
        native_key,
        name_retained_bytes,
    })
}

// ---------------------------------------------------------------------------
// Subphase 4a: PcurveRestate (from pre-restatement raw pcurves!)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct PcurveRestateOutput {
    pub(crate) restated_pcurve: Arc<Pcurve>,
    pub(crate) restated_coedges: Vec<(i64, OrderKey, Arc<Coedge>)>,
    pub(crate) trace: DecodeTrace,
}

/// Evaluate restatement for ONE raw pcurve `pc_slot` across all emitted coedges
/// referencing it, strictly from pre-restatement raw pcurves and raw coedges.
/// Matches `line_pcurves::restate_line_pcurves` (`line_pcurves.rs:47-277`) bit-for-bit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_pcurve_restate<'a>(
    ctx: &DecodeContext<'_>,
    pc_slot: i64,
    raw_pcurve: &Arc<Pcurve>,
    referencing_coedges: &[(i64, &CoedgeUnitResult)],
    resabs: Option<f64>,
    loop_lookup: impl Fn(&LoopId) -> Option<&'a Loop>,
    face_lookup: impl Fn(&FaceId) -> Option<&'a Face>,
    surface_lookup: impl Fn(&SurfaceId) -> Option<&'a Surface>,
    edge_lookup: impl Fn(&EdgeId) -> Option<&'a Edge>,
    vertex_lookup: impl Fn(&VertexId) -> Option<&'a Vertex>,
    point_lookup: impl Fn(&PointId) -> Option<&'a Point>,
) -> Result<PcurveRestateOutput, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    let out = compute_pcurve_restate_inner(
        &local,
        pc_slot,
        raw_pcurve,
        referencing_coedges,
        resabs,
        loop_lookup,
        face_lookup,
        surface_lookup,
        edge_lookup,
        vertex_lookup,
        point_lookup,
    )?;
    let trace = local.take_trace();
    Ok(PcurveRestateOutput { trace, ..out })
}

#[allow(clippy::too_many_arguments)]
fn compute_pcurve_restate_inner<'a>(
    ctx: &DecodeContext<'_>,
    _pc_slot: i64,
    raw_pcurve: &Arc<Pcurve>,
    referencing_coedges: &[(i64, &CoedgeUnitResult)],
    resabs: Option<f64>,
    loop_lookup: impl Fn(&LoopId) -> Option<&'a Loop>,
    face_lookup: impl Fn(&FaceId) -> Option<&'a Face>,
    surface_lookup: impl Fn(&SurfaceId) -> Option<&'a Surface>,
    edge_lookup: impl Fn(&EdgeId) -> Option<&'a Edge>,
    vertex_lookup: impl Fn(&VertexId) -> Option<&'a Vertex>,
    point_lookup: impl Fn(&PointId) -> Option<&'a Point>,
) -> Result<PcurveRestateOutput, CodecError> {
    let empty_trace = ctx
        .checkpoint()
        .resume(&cadmpeg_core::decode::DecodeArena::new())
        .take_trace();
    let Some(line) = line_of(raw_pcurve) else {
        return Ok(PcurveRestateOutput {
            restated_pcurve: Arc::clone(raw_pcurve),
            restated_coedges: Vec::new(),
            trace: empty_trace,
        });
    };
    let Some(wrapper_rev) = raw_pcurve.wrapper_reversed() else {
        return Ok(PcurveRestateOutput {
            restated_pcurve: Arc::clone(raw_pcurve),
            restated_coedges: Vec::new(),
            trace: empty_trace,
        });
    };
    let Some(floor) = PositiveLength::new(COINCIDENCE_TOLERANCE) else {
        return Ok(PcurveRestateOutput {
            restated_pcurve: Arc::clone(raw_pcurve),
            restated_coedges: Vec::new(),
            trace: empty_trace,
        });
    };
    let linear = resabs
        .and_then(|value| PositiveLength::new(value * 10.0))
        .filter(|linear| linear.get() > COINCIDENCE_TOLERANCE)
        .unwrap_or(floor);

    // Check `whole_domain`: any emitted coedge referencing this pcurve with `parameter_range.is_none()`.
    let whole_domain = referencing_coedges.iter().any(|(_, cu)| {
        cu.raw_coedge.as_ref().is_some_and(|(_, coedge)| {
            coedge
                .pcurves
                .iter()
                .any(|u| u.pcurve == raw_pcurve.id && u.parameter_range.is_none())
        })
    });

    let sign = if wrapper_rev { -1.0 } else { 1.0 };
    let mut accepted_coedges = Vec::new();
    let mut expanded_span: Option<[f64; 2]> = None;

    for &(ce_slot, cu) in referencing_coedges {
        let Some((ce_key, raw_coedge)) = &cu.raw_coedge else {
            continue;
        };
        let Some(interval) = cu.tolerant_interval else {
            continue;
        };
        let [use_] = raw_coedge.pcurves.as_slice() else {
            continue;
        };
        if use_.pcurve != raw_pcurve.id {
            continue;
        }
        let Some(held_range) = use_.parameter_range else {
            continue;
        };
        let held = held_range.endpoints();
        let [first, last] = interval.map(|v| sign * v);
        let outside = !(line.holds(first) && line.holds(last));
        if first == last || (!outside && same_values([first, last], held)) {
            continue;
        }
        // `whole_domain` vetoes ONLY `outside == true` candidates!
        if outside && whole_domain {
            continue;
        }

        let Some(face) = loop_lookup(&raw_coedge.owner_loop).and_then(|lp| face_lookup(&lp.face))
        else {
            continue;
        };
        let Some(surface) = surface_lookup(&face.surface)
            .filter(|s| s.geometry.procedural_construction().is_none())
        else {
            continue;
        };
        let Some(edge) = edge_lookup(&raw_coedge.edge) else {
            continue;
        };
        let Some(ends) = &edge.ends else {
            continue;
        };
        let [start_v, end_v] = match raw_coedge.sense {
            Sense::Forward => [&ends.start, &ends.end],
            Sense::Reversed => [&ends.end, &ends.start],
        };
        let (Some(start_v), Some(end_v)) = (vertex_lookup(start_v), vertex_lookup(end_v)) else {
            continue;
        };
        let (Some(start_pt), Some(end_pt)) =
            (point_lookup(&start_v.point), point_lookup(&end_v.point))
        else {
            continue;
        };

        let topology = [
            edge.tolerance.map(PositiveLength::get),
            start_v.tolerance.map(PositiveLength::get),
            end_v.tolerance.map(PositiveLength::get),
            face.tolerance.map(PositiveLength::get),
        ];
        let pcurve_fit = raw_pcurve.fit_tolerance().map(FitTolerance::get);
        let surface_fit = match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(s)) => s.cache_fit_tolerance().map(FitTolerance::get),
            _ => None,
        };
        let bound = |lin| {
            binding_allowance(
                lin,
                &[
                    topology[0],
                    topology[1],
                    topology[2],
                    topology[3],
                    pcurve_fit,
                ],
            )
        };
        let fits = pcurve_fit.unwrap_or(0.0) + surface_fit.unwrap_or(0.0);
        let held_base = bound(linear) + fits;
        let stated_base = bound(floor);
        let start = start_pt.position().get();
        let end = end_pt.position().get();

        let image = |parameter: f64| -> Result<Option<Point3>, CodecError> {
            let uv = match pcurve_uv(ctx, &raw_pcurve.geometry, parameter) {
                Ok(uv) => uv.get(),
                Err(EvaluationFailure::ResourceLimit(limit)) => {
                    return Err(CodecError::ResourceLimit(limit))
                }
                Err(_) => return Ok(None),
            };
            match surface_point(ctx, &surface.geometry, uv.u, uv.v) {
                Ok(pt) => Ok(Some(pt.get())),
                Err(EvaluationFailure::ResourceLimit(limit)) => {
                    Err(CodecError::ResourceLimit(limit))
                }
                Err(_) => Ok(None),
            }
        };
        let order =
            |range: [f64; 2], base: f64, rounding: f64| -> Result<Option<EndOrder>, CodecError> {
                let (Some(a), Some(b)) = (image(range[0])?, image(range[1])?) else {
                    return Ok(None);
                };
                let meets = |img: Point3, vertex: Point3| {
                    let magnitude = [img.x, img.y, img.z, vertex.x, vertex.y, vertex.z]
                        .into_iter()
                        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
                    Point3::distance(img, vertex) <= base + rounding * magnitude
                };
                Ok(EndOrder::of(
                    meets(a, start) && meets(b, end),
                    meets(a, end) && meets(b, start),
                ))
            };

        if order(held, held_base, EVALUATION_ROUNDING)?.is_some() {
            continue;
        }
        let range = match order([first, last], stated_base, 0.0)?.and_then(EndOrder::sense) {
            Some(Sense::Forward) => [first, last],
            Some(Sense::Reversed) => [last, first],
            None => continue,
        };
        let directed = DirectedParameterRange::new(range).map_err(CodecError::malformed)?;
        let mut updated_coedge = (**raw_coedge).clone();
        if let Some(u) = updated_coedge.pcurves.first_mut() {
            u.parameter_range = Some(directed);
        }
        accepted_coedges.push((ce_slot, *ce_key, Arc::new(updated_coedge)));

        if outside {
            let span = expanded_span.get_or_insert([line.first, line.last]);
            *span = [
                span[0].min(range[0]).min(range[1]),
                span[1].max(range[0]).max(range[1]),
            ];
        }
    }

    let restated_pcurve = if let Some([low, high]) = expanded_span {
        let mut updated = (**raw_pcurve).clone();
        if let PcurveGeometry::Nurbs { nurbs } = &mut updated.geometry {
            *nurbs = PcurveNurbs::from_lanes(
                1,
                vec![low, low, high, high],
                vec![line.at(low), line.at(high)],
                None,
                false,
            )
            .map_err(CodecError::malformed)?;
        }
        Arc::new(updated)
    } else {
        Arc::clone(raw_pcurve)
    };

    Ok(PcurveRestateOutput {
        restated_pcurve,
        restated_coedges: accepted_coedges,
        trace: empty_trace,
    })
}

// ---------------------------------------------------------------------------
// Subphase 4b: SourceAttribute construction (local AttributeValue::Reference!)
// ---------------------------------------------------------------------------

pub(crate) fn build_source_attribute(
    record: &Record,
    target: AttributeTarget,
    minter: &ScopeMinter,
) -> Result<SourceAttribute, CodecError> {
    let mut values = Vec::with_capacity(record.tokens.len());
    for token in record.chunks() {
        let value = attribute_value_with(token, |raw_val| {
            minter.local_entity_ref(raw_val).as_str().to_owned()
        })
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "attribute record {} ({}) holds a non-finite number",
                record.index, record.name
            ))
        })?;
        values.push(Some(value));
    }
    Ok(SourceAttribute {
        id: minter.attribute(record.index),
        target: target.into(),
        name: record.name.clone(),
        values,
    })
}

// ---------------------------------------------------------------------------
// Subphase 4c: Collapsed edge, Synthetic point-edge carrier, Edge clamping
// ---------------------------------------------------------------------------

/// Complete collapsed-edge predicate matching `collapsed_edges_dense` (`geometry.rs:1001-1028`).
pub(crate) fn is_edge_collapsed(graph: &LiveSlotGraph, edge_slot: i64) -> bool {
    if !graph.kind(edge_slot).is_some_and(RecordKind::is_edge)
        || !graph.has_reach(edge_slot, R_EDGE)
    {
        return false;
    }
    let Some(r) = graph.record(edge_slot) else {
        return false;
    };
    let flags = graph.flag(edge_slot);
    let (Some(start), Some(end)) = (ref_at(flags, r, 3), ref_at(flags, r, 5)) else {
        return false;
    };
    if start != end {
        return false;
    }
    match chunk_at(flags, r, 8) {
        Some(Token::Ref(curve)) if *curve < 0 => true,
        Some(Token::Ref(curve)) => graph.kind(*curve) == Some(RecordKind::DegenerateCurve),
        _ => false,
    }
}

/// Complete synthetic point-edge carrier predicate matching
/// `attach_point_edge_carriers_dense` (`geometry.rs:1066-1138`).
///
/// Requires:
/// - `RecordKind::Edge` ONLY (never `TEdge`),
/// - RAW `record.tokens.get(8)` is `Some(Token::Ref(c))` with `c < 0`
///   (`RAW_TOKEN8_NEG_REF`, ignoring payload-identifier shift!),
/// - logical `ref_at(3)` present and equal to `ref_at(5)`,
/// - emitted `ends.start == ends.end`,
/// - `edge.curve().is_none()`,
/// - resolvable emitted vertex -> emitted point position.
pub(crate) fn compute_point_edge_carrier(
    graph: &LiveSlotGraph,
    edge_slot: i64,
    raw_edge: &Edge,
    vertex_pos: impl Fn(&VertexId) -> Option<FinitePoint3>,
    minter: &ScopeMinter,
) -> Option<(CurveId, Curve)> {
    if graph.kind(edge_slot) != Some(RecordKind::Edge) {
        return None;
    }
    let rec = graph.record(edge_slot)?;
    if !matches!(rec.tokens.get(8), Some(Token::Ref(c)) if *c < 0) {
        return None;
    }
    let flags = graph.flag(edge_slot);
    let start = ref_at(flags, rec, 3)?;
    if Some(start) != ref_at(flags, rec, 5) {
        return None;
    }
    let ends = raw_edge.ends.as_ref().filter(|e| e.start == e.end)?;
    if raw_edge.curve().is_some() {
        return None;
    }
    let position = vertex_pos(&ends.start)?;
    let curve_id = minter.point_edge_curve(edge_slot);
    let curve = Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(DegenerateCurve::new(
            position,
        ))),
        parameter_range: None,
        source_object: None,
    };
    Some((curve_id, curve))
}

const EPS_EDGE_CLAMP: f64 = 1.0e-9;

/// Clamp one edge's parameter range to its NURBS curve domain identically to
/// `clamp_edge_ranges_to_carrier_domains` (`geometry.rs:963-999`).
pub(crate) fn clamp_single_edge_to_curve(
    edge: &Edge,
    curve: Option<&Curve>,
) -> Result<Option<Edge>, CodecError> {
    let Some([orig_start, orig_end]) = edge.param_range().map(FiniteVector::get) else {
        return Ok(None);
    };
    let Some(Curve {
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        ..
    }) = curve
    else {
        return Ok(None);
    };
    let Some(domain) = nurbs_curve_parameter_domain(nurbs) else {
        return Ok(None);
    };
    let [first, last] = domain.endpoints();
    let tolerance = (last * 0.5 - first * 0.5) * (2.0 * EPS_EDGE_CLAMP);
    let start = snap_to_domain(orig_start, domain, [tolerance, 0.0]);
    let end = snap_to_domain(orig_end, domain, [0.0, tolerance]);
    if start == orig_start && end == orig_end {
        return Ok(None);
    }
    let mut updated = edge.clone();
    updated.carrier = EdgeCarrier::new(edge.curve().cloned(), Some([start, end]))
        .map_err(CodecError::malformed)?;
    Ok(Some(updated))
}
