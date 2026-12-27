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
use cadmpeg_ir::eval::decode::{pcurve_uv, surface_point};
use cadmpeg_ir::eval::end_order::EndOrder;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    Curve, ProceduralCurve, ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::{binding_allowance, COINCIDENCE_TOLERANCE};

use super::graph::{LiveSlotGraph, PcurveUseSite};
use super::minter::ScopeMinter;
use super::paged::SmallRevSet;
use super::types::{OrderKey, OrderPass};
use crate::brep::attributes::{
    attribute_chain_color_carrier, attribute_chain_name_with, decode_transform,
};
use crate::brep::carrier_order::{
    surface_chart, CarrierReader, CarrierRecord, Recovery, UnknownSurfaceFaceStat,
};
use crate::brep::carriers::{CarrierDecodes, StreamCarriers};
use crate::brep::dense::{RecordKind, R_COEDGE, R_EDGE, R_FACE, R_LOOP, R_POINT, R_VERTEX};
use crate::brep::emit::{
    emit_carrier_curve_dense, emit_carrier_surface_dense, CoedgeDecodeInputs, SurfaceEmission,
};
use crate::brep::entity;
use crate::brep::geometry::{
    coedge_pcurve_ref, decode_curve, decode_surface, pcurve_metadata, sense_at, vertex_point_ref,
};
use crate::brep::line_pcurves::{line_of, same_values, EVALUATION_ROUNDING};
use crate::brep::records::BodyNativeKey;
use crate::brep::topology::intcurve_recovery::EdgeUseContext;
use crate::brep::{
    ApproximatedProceduralCurveEdge, AsmBrep, Carriers, Stats, UnboundedFace,
    UndecodedProceduralCurveEdge,
};
use crate::fast_hash::FastMap;
use crate::nurbs::toks::SubtypeTable;
use crate::sab::Token;
use crate::units::tolerance_length;

// ---------------------------------------------------------------------------
// Subphase 1: Point, Vertex, Surface, RawPcurve
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct PointUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Point>)>,
}

pub(super) fn compute_point_unit(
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
    let Some(position) = entity::point_position(rec)? else {
        return Ok(PointUnitResult { emitted: None });
    };
    let point = Arc::new(Point::new(minter.point(slot), position, None));
    Ok(PointUnitResult {
        emitted: Some((OrderKey::new(OrderPass::Points, slot, 0), point)),
    })
}

#[derive(Clone, Debug)]
pub(crate) struct VertexUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Vertex>)>,
}

pub(super) fn compute_vertex_unit(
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
    entity::vertex_leading_tolerances(kind, rec)?;
    let vertex = Arc::new(Vertex {
        tolerance: entity::evaluated_vertex_tolerance(rec).and_then(tolerance_length),
        ..Vertex::new(minter.vertex(slot), minter.point(pi))
    });
    Ok(VertexUnitResult {
        emitted: Some((OrderKey::new(OrderPass::Vertices, slot, 0), vertex)),
    })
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

pub(super) fn compute_surface_unit(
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
    let reader = CarrierReader {
        ctx,
        decodes: CarrierDecodes {
            table: token_table,
            shared,
        },
        format: minter.format(),
    };

    let mut carriers = Carriers::default();
    let mut cached_unknown = FastMap::<i64, Option<f64>>::default();
    let mut stats = Stats::default();
    let mut inward_normal = false;

    if surf_kind.is_analytic_surface() {
        if let Some((geometry, inward)) = decode_surface(surf_rec) {
            inward_normal = inward;
            carriers
                .surface_geo
                .insert(slot, SurfaceGeometry::Solved(geometry));
        }
    }

    let surface = CarrierRecord {
        record: surf_rec,
        index: slot,
        kind: surf_kind,
        flags: graph.flag(slot),
    };
    let mut undecoded_carrier = reader.keep_surface(
        surface,
        None,
        &mut carriers,
        &mut cached_unknown,
        &mut stats,
    )?;

    let raw_geometry = carriers.surface_geo.get(&slot).cloned();
    let mut scratch = AsmBrep {
        stats,
        ..AsmBrep::default()
    };
    let mut unknown_face_stat = None;

    if raw_geometry.is_some() {
        let unqualified_surface_id = minter.unqualified().surface(slot);
        let (_, emission) = emit_carrier_surface_dense(
            &mut scratch,
            surf_rec,
            slot,
            unqualified_surface_id,
            &mut carriers,
            &mut cached_unknown,
            super::super::emit::SurfaceEmitContext {
                format: minter.format(),
                token_table,
            },
        )?;
        if emission == SurfaceEmission::Undecoded {
            undecoded_carrier = true;
        }
        scratch = minter.qualify_brep(ctx, scratch)?;
    } else {
        undecoded_carrier = true;
        scratch.surfaces.push(Surface::new(
            minter.surface(slot),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                record: Some(minter.unknown_record_id(surf_rec)?),
            }),
        ));
        unknown_face_stat = Some(UnknownSurfaceFaceStat::of(surf_kind, surf_rec));
    }

    let surfaces = in_carrier_order(slot, scratch.surfaces)?;
    let primary_surface = surfaces.first().map(|(_, s)| Arc::clone(s));
    let curves = in_carrier_order(slot, scratch.curves)?;
    let procedural_surfaces = in_carrier_order(slot, scratch.procedural_surfaces)?;
    let procedural_curves = in_carrier_order(slot, scratch.procedural_curves)?;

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

pub(super) fn compute_raw_pcurve_unit(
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
    let Some(sites) = graph.pcurve_use_sites.get(pc_slot) else {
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
    let reader = CarrierReader {
        ctx,
        decodes: CarrierDecodes {
            table: token_table,
            shared,
        },
        format: minter.format(),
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
        let edge_rec = edge_slot.and_then(|ei| graph.record(ei));
        let ce_sense = graph
            .record(coedge_slot)
            .map_or(Sense::Forward, |ce| sense_at(ce, 7));
        let normalized = reader.pcurve_use(
            graph,
            prec,
            (edge_rec, ce_sense),
            || surface_chart(surface_slot.and_then(|s| graph.record(s))),
            |_, _| None,
        )?;
        if let Some((nurbs_pc, interval)) = normalized {
            last_nurbs = Some(nurbs_pc);
            coedge_ranges.insert(coedge_slot, interval);
        } else {
            undecoded_uses += 1;
        }
    }

    let raw_pcurve = if let Some(nurbs_pc) = &last_nurbs {
        let pcurve = Arc::new(Pcurve {
            id: minter.pcurve(pc_slot),
            geometry: PcurveGeometry::Nurbs {
                nurbs: nurbs_pc.clone(),
            },
            metadata: pcurve_metadata(prec)?,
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

pub(super) fn compute_curve_unit<'s>(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    cv_slot: i64,
    decodes: (&SubtypeTable, Option<&StreamCarriers<'_>>, &ScopeMinter),
    surface_lookup: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    pcurve_lookup: impl Fn(i64) -> Option<&'s PcurveNurbs>,
) -> Result<CurveUnitResult, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    let res = compute_curve_unit_inner(
        &local,
        graph,
        cv_slot,
        decodes,
        surface_lookup,
        pcurve_lookup,
    )?;
    let trace = local.take_trace();
    Ok(CurveUnitResult { trace, ..res })
}

fn compute_curve_unit_inner<'s>(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    cv_slot: i64,
    decodes: (&SubtypeTable, Option<&StreamCarriers<'_>>, &ScopeMinter),
    surface_lookup: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
    pcurve_lookup: impl Fn(i64) -> Option<&'s PcurveNurbs>,
) -> Result<CurveUnitResult, CodecError> {
    let (token_table, shared, minter) = decodes;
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
    let mut face_pool: Vec<((i64, usize), i64)> = Vec::new();
    let mut saved_edges: Vec<i64> = Vec::new();
    let mut wire_only: Vec<((i64, usize), i64)> = Vec::new();
    let mut has_reversed_use = false;
    let mut has_forward_use = false;

    if let Some(edges) = graph.curve_edges_rev.get(cv_slot) {
        for e_slot in edges.iter() {
            if let Some(e_rec) = graph.record(e_slot) {
                match sense_at(e_rec, 9) {
                    Sense::Reversed => has_reversed_use = true,
                    Sense::Forward => has_forward_use = true,
                }
            }
            if !graph.has_reach(e_slot, R_EDGE) {
                continue;
            }
            if let Some(uses) = graph.edge_face_uses.get(e_slot) {
                if let Some(first) = uses.first() {
                    face_pool.push(((first.face_slot, first.walk_ordinal), e_slot));
                    continue;
                }
            }
            if graph.saved_free_edges.contains(e_slot) {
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

    let curve = CarrierRecord {
        record: crec,
        index: cv_slot,
        kind: graph.kind(cv_slot).unwrap_or(RecordKind::Other),
        flags: graph.flag(cv_slot),
    };
    let reader = CarrierReader {
        ctx,
        decodes: CarrierDecodes {
            table: token_table,
            shared,
        },
        format: minter.format(),
    };

    let mut carriers = Carriers::default();
    let mut stats = Stats::default();
    let mut sticky_undecoded = false;
    let mut approximated_residual: Option<f64> = None;

    if curve.kind.is_analytic_curve() {
        if let Some(g) = decode_curve(crec) {
            carriers.curve_geo.insert(cv_slot, g);
        }
    }
    let mut recover = |uses: &[EdgeUseContext], carriers: &mut Carriers, stats: &mut Stats| {
        let recovery = reader.keep_recovered_curve(
            (cv_slot, crec),
            &surface_lookup,
            uses,
            &mut carriers.curve_geo,
            stats,
        )?;
        match recovery {
            Recovery::Unread => sticky_undecoded = true,
            Recovery::Approximated(max_residual) => approximated_residual = Some(max_residual),
            Recovery::Exact => {}
        }
        Ok::<_, CodecError>(())
    };
    if !carriers.curve_geo.contains_key(&cv_slot) {
        // (a) Grouped face-use pool attempt.
        if !face_pool.is_empty() && !reader.keep_curve(curve, None, &mut carriers, &mut stats)? {
            let mut uses = Vec::with_capacity(face_pool.len());
            for &(_, ei) in &face_pool {
                let Some(edge) = graph.record(ei) else {
                    continue;
                };
                let mut context = EdgeUseContext::of(edge, |idx| graph.record(idx));
                for u in graph
                    .edge_face_uses
                    .get(ei)
                    .into_iter()
                    .flat_map(|uses| uses.iter())
                {
                    if let Some(surface) = u.surface_slot {
                        context.add_surface(surface, u.pcurve_slot.and_then(&pcurve_lookup));
                    }
                }
                uses.push(context);
            }
            recover(&uses, &mut carriers, &mut stats)?;
        }

        // (b) Saved-edge singleton attempts, then (c) Wire-shell singleton attempts.
        for ei in saved_edges
            .into_iter()
            .chain(wire_only.into_iter().map(|(_, e)| e))
        {
            if carriers.curve_geo.contains_key(&cv_slot)
                || reader.keep_curve(curve, None, &mut carriers, &mut stats)?
            {
                break;
            }
            let Some(edge) = graph.record(ei) else {
                continue;
            };
            let uses = [EdgeUseContext::of(edge, |idx| graph.record(idx))];
            recover(&uses, &mut carriers, &mut stats)?;
        }
    }

    let use_senses = CurveUseSenses::from_flags(has_forward_use, has_reversed_use);
    let curve_decoded = carriers.curve_geo.contains_key(&cv_slot);
    let mut scratch = AsmBrep {
        stats,
        ..AsmBrep::default()
    };

    if curve_decoded {
        let unqualified_curve_id = minter.unqualified().curve(cv_slot);
        emit_carrier_curve_dense(
            &mut scratch,
            cv_slot,
            unqualified_curve_id,
            &mut carriers,
            use_senses.has_reversed(),
            use_senses.has_forward(),
            minter.format(),
        )?;
        scratch = minter.qualify_brep(ctx, scratch)?;
    }

    let curves = in_carrier_order(cv_slot, scratch.curves)?;
    let surfaces = in_carrier_order(cv_slot, scratch.surfaces)?;
    let procedural_surfaces = in_carrier_order(cv_slot, scratch.procedural_surfaces)?;
    let procedural_curves = in_carrier_order(cv_slot, scratch.procedural_curves)?;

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

fn in_carrier_order<T>(slot: i64, items: Vec<T>) -> Result<Vec<(OrderKey, Arc<T>)>, CodecError> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let sub_ordinal = u32::try_from(index).map_err(|_| {
                CodecError::malformed("ASM carrier emission ordinal exceeds the u32 range")
            })?;
            let key = OrderKey::new(OrderPass::Carriers, slot, sub_ordinal);
            Ok((key, Arc::new(item)))
        })
        .collect()
}

fn first_wire_edge_order(graph: &LiveSlotGraph, edge_slot: i64) -> Option<(i64, usize)> {
    graph
        .wire_edge_shells_rev
        .get(edge_slot)
        .and_then(SmallRevSet::first)
}

#[derive(Clone, Debug)]
pub(crate) struct SavedEdgeUnitResult {
    pub(crate) body: Option<(OrderKey, Arc<Body>)>,
    pub(crate) region: Option<(OrderKey, Arc<Region>)>,
    pub(crate) shell: Option<(OrderKey, Arc<Shell>)>,
}

pub(super) fn compute_saved_edge_unit(
    graph: &LiveSlotGraph,
    edge_slot: i64,
    minter: &ScopeMinter,
) -> Result<SavedEdgeUnitResult, CodecError> {
    if !graph.saved_free_edges.contains(edge_slot) {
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
    let body = Arc::new(Body::new(body_id.clone(), BodyKind::Wire));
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

pub(super) fn compute_edge_unit(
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
    let curve_ref = r.ref_at(8);
    let dangling_curve_stat = curve_ref.is_some_and(|cv| graph.record(cv).is_none());

    let (Some(start), Some(end)) = (r.ref_at(3), r.ref_at(5)) else {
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
    let curve_record = curve_slot.and_then(|c| Some((graph.kind(c)?, graph.record(c)?)));
    let param_range = entity::edge_chart_range(r, curve_record);

    let edge_id = minter.edge(edge_slot);
    let record_index = entity::native_index(r)?;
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

    let curve_id = curve_slot.map(|c| {
        let both_uses = || curve_unit.is_some_and(|cu| cu.use_senses.is_both());
        if entity::takes_reversed_copy(r, both_uses) {
            minter.reversed_curve(c)
        } else {
            minter.curve(c)
        }
    });

    let edge = Arc::new(Edge {
        ends: Some(EdgeEnds::new(minter.vertex(start), minter.vertex(end))),
        tolerance: entity::edge_tolerance(r).and_then(tolerance_length),
        ..Edge::new(
            edge_id,
            EdgeCarrier::new(curve_id, param_range).map_err(CodecError::malformed)?,
        )
    });

    Ok(EdgeUnitResult {
        raw_edge: Some((order_key, edge)),
        undecoded_edge,
        approximated_edge,
        dangling_curve_stat,
        tedge_tol_unresolved: entity::invalid_edge_tolerance(r),
    })
}

#[derive(Clone)]
pub(crate) struct CoedgeUnitResult {
    /// Raw pre-restatement [`Coedge`].
    pub(crate) raw_coedge: Option<(OrderKey, Arc<Coedge>)>,
    pub(crate) owner_loop_slot: Option<i64>,
    pub(crate) edge_slot: Option<i64>,
    pub(crate) use_curve: Option<(OrderKey, Arc<Curve>)>,
    pub(crate) pcurve_slot: Option<i64>,
    pub(crate) tolerant_interval: Option<[f64; 2]>,
    pub(crate) stats: Stats,
}

pub(super) fn compute_coedge_unit(
    inputs: CoedgeDecodeInputs<'_>,
    graph: &LiveSlotGraph,
    ce_slot: i64,
    pcurve_unit: Option<&RawPcurveUnitResult>,
    minter: &ScopeMinter,
) -> Result<CoedgeUnitResult, CodecError> {
    let empty = CoedgeUnitResult {
        raw_coedge: None,
        owner_loop_slot: None,
        edge_slot: None,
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
    let (Some(next), Some(prev), Some(edge), Some(owner)) =
        (r.ref_at(3), r.ref_at(4), r.ref_at(6), r.ref_at(8))
    else {
        return Ok(empty);
    };
    if !graph.has_reach(next, R_COEDGE)
        || !graph.has_reach(prev, R_COEDGE)
        || !graph.has_reach(edge, R_EDGE)
        || !graph.has_reach(owner, R_LOOP)
    {
        return Ok(empty);
    }

    let partner = r.ref_at(5).filter(|&p| graph.has_reach(p, R_COEDGE));
    let mut stats = Stats::default();
    let tolerant = entity::TolerantUse::read(inputs, graph, kind, r, &mut stats)?;

    let order_key = OrderKey::new(OrderPass::Coedges, ce_slot, 0);
    let (emitted_use_curve, use_curve) = tolerant
        .as_ref()
        .and_then(|tolerant| {
            tolerant.embedded_curve(r, inputs.token_table, &mut stats, || {
                minter.tolerant_coedge_curve(ce_slot)
            })
        })
        .map(|(curve, used)| ((order_key, Arc::new(curve)), used))
        .unzip();

    let coedge_id = minter.coedge(ce_slot);
    let pc_ref = coedge_pcurve_ref(r);
    let decoded_pc = pc_ref.filter(|_| pcurve_unit.is_some_and(|u| u.pcurve_decoded));
    let pcurves = decoded_pc
        .map(|p| {
            let range = pcurve_unit.and_then(|u| u.coedge_ranges.get(&ce_slot).copied());
            entity::pcurve_use(minter.pcurve(p), range)
        })
        .transpose()?
        .into_iter()
        .collect::<Vec<_>>();

    let coedge = Arc::new(Coedge {
        pcurves,
        use_curve,
        ..Coedge::new(
            coedge_id.clone(),
            minter.loop_id(owner),
            minter.edge(edge),
            match partner {
                Some(p) => minter.coedge(p),
                None => coedge_id,
            },
            sense_at(r, 7),
        )
    });

    Ok(CoedgeUnitResult {
        raw_coedge: Some((order_key, coedge)),
        owner_loop_slot: Some(owner),
        edge_slot: Some(edge),
        use_curve: emitted_use_curve,
        pcurve_slot: decoded_pc,
        tolerant_interval: tolerant.map(|tolerant| tolerant.parameter_range.get()),
        stats,
    })
}

#[derive(Clone, Debug)]
pub(crate) struct LoopUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Loop>)>,
    pub(crate) face_slot: Option<i64>,
}

pub(super) fn compute_loop_unit(
    graph: &LiveSlotGraph,
    lp_slot: i64,
    minter: &ScopeMinter,
) -> LoopUnitResult {
    if graph.kind(lp_slot) != Some(RecordKind::Loop) || !graph.has_reach(lp_slot, R_LOOP) {
        return LoopUnitResult {
            emitted: None,
            face_slot: None,
        };
    }
    let Some(owner) = graph.ref_at_slot(lp_slot, 5) else {
        return LoopUnitResult {
            emitted: None,
            face_slot: None,
        };
    };
    let coedges: Vec<_> = graph
        .ring_coedges(lp_slot)
        .into_iter()
        .map(|ci| minter.coedge(ci))
        .collect();
    let Ok(ring) = LoopRing::new(coedges, Vec::new()) else {
        return LoopUnitResult {
            emitted: None,
            face_slot: None,
        };
    };
    let lp = Arc::new(Loop {
        id: minter.loop_id(lp_slot),
        face: minter.face(owner),
        boundary: LoopBoundary::Ring(ring),
    });
    LoopUnitResult {
        emitted: Some((OrderKey::new(OrderPass::Loops, lp_slot, 0), lp)),
        face_slot: Some(owner),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FaceUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Face>)>,
    pub(crate) shell_slot: Option<i64>,
    pub(crate) unbounded: Option<(OrderKey, Arc<UnboundedFace>)>,
    pub(crate) name_retained_bytes: u64,
}

pub(super) fn compute_face_unit(
    ctx: &DecodeContext<'_>,
    graph: &LiveSlotGraph,
    face_slot: i64,
    surface_unit: Option<&SurfaceUnitResult>,
    minter: &ScopeMinter,
) -> Result<FaceUnitResult, CodecError> {
    if graph.kind(face_slot) != Some(RecordKind::Face) || !graph.has_reach(face_slot, R_FACE) {
        return Ok(FaceUnitResult {
            emitted: None,
            shell_slot: None,
            unbounded: None,
            name_retained_bytes: 0,
        });
    }
    let Some(r) = graph.record(face_slot) else {
        return Ok(FaceUnitResult {
            emitted: None,
            shell_slot: None,
            unbounded: None,
            name_retained_bytes: 0,
        });
    };
    let (Some(surface), Some(owner)) = (r.ref_at(7), r.ref_at(5)) else {
        return Ok(FaceUnitResult {
            emitted: None,
            shell_slot: None,
            unbounded: None,
            name_retained_bytes: 0,
        });
    };

    let loops: Vec<LoopId> = graph
        .face_loop_chain(face_slot)
        .into_iter()
        .map(|li| minter.loop_id(li))
        .collect();
    let sense = entity::FaceSense::read(
        r,
        graph.kind(surface).zip(graph.record(surface)),
        surface_unit.is_some_and(|su| su.inward_normal),
    );

    let record_index = entity::native_index(r)?;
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
        .get(owner)
        .copied()
        .unwrap_or(owner);

    let face = Arc::new(Face {
        name,
        color,
        ..Face::new(
            face_id,
            minter.shell(shell_index),
            surface_id,
            sense.on_carrier(),
            loops,
        )
    });

    Ok(FaceUnitResult {
        emitted: Some((order_key, face)),
        shell_slot: Some(shell_index),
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
        region_slot: i64,
        chain_order_faces: Arc<[FaceId]>,
    },
}

pub(super) fn compute_shell_unit(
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
        .get(shell_slot)
        .into_iter()
        .flat_map(|fs| fs.iter().copied())
        .map(|f| minter.face(f))
        .collect();
    let wire_edges: Vec<EdgeId> = graph
        .shell_wires
        .get(shell_slot)
        .into_iter()
        .flat_map(|w| w.wire_edges.iter().copied())
        .map(|e| minter.edge(e))
        .collect();
    let free_vertices: Vec<VertexId> = graph
        .shell_wires
        .get(shell_slot)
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
        region_slot: owner,
        chain_order_faces: Arc::from(faces),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RegionUnitResult {
    pub(crate) emitted: Option<(OrderKey, Arc<Region>)>,
    pub(crate) owner_body: Option<i64>,
}

pub(super) fn compute_region_unit(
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
        .get(region_slot)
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

pub(super) fn compute_body_unit(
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
    let order_key = OrderKey::new(OrderPass::Containers, body_slot, 0);
    let body_id = minter.body(body_slot);

    let regions: Vec<RegionId> = graph
        .body_regions
        .get(body_slot)
        .into_iter()
        .flat_map(|rs| rs.iter().copied())
        .map(|reg| minter.region(reg))
        .collect();

    // Strict `Token::Long` check at chunk 1 (`emit.rs:5048`).
    let native_key = if let Some(Token::Long(key)) = r.chunk(1) {
        let record_index = entity::native_index(r)?;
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

    let transform = r
        .ref_at(5)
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
        transform,
        name,
        color,
        ..Body::new(body_id, BodyKind::Solid)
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

pub(super) trait PcurveRestateLookup {
    fn loop_by_id(&self, id: &LoopId) -> Option<&Loop>;
    fn face_by_id(&self, id: &FaceId) -> Option<&Face>;
    fn surface_by_id(&self, id: &SurfaceId) -> Option<&Surface>;
    fn edge_by_id(&self, id: &EdgeId) -> Option<&Edge>;
    fn vertex_by_id(&self, id: &VertexId) -> Option<&Vertex>;
    fn point_by_id(&self, id: &PointId) -> Option<&Point>;
}

/// Evaluate restatement for ONE raw pcurve across all emitted coedges
/// referencing it, strictly from pre-restatement raw pcurves and raw coedges.
/// Matches `line_pcurves::restate_line_pcurves` (`line_pcurves.rs:47-277`) bit-for-bit.
pub(super) fn compute_pcurve_restate(
    ctx: &DecodeContext<'_>,
    raw_pcurve: &Arc<Pcurve>,
    referencing_coedges: &[(i64, &CoedgeUnitResult)],
    resabs: Option<PositiveLength>,
    lookups: &impl PcurveRestateLookup,
) -> Result<PcurveRestateOutput, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    let out =
        compute_pcurve_restate_inner(&local, raw_pcurve, referencing_coedges, resabs, lookups)?;
    let trace = local.take_trace();
    Ok(PcurveRestateOutput { trace, ..out })
}

fn compute_pcurve_restate_inner(
    ctx: &DecodeContext<'_>,
    raw_pcurve: &Arc<Pcurve>,
    referencing_coedges: &[(i64, &CoedgeUnitResult)],
    resabs: Option<PositiveLength>,
    lookups: &impl PcurveRestateLookup,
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

        let Some(face) = lookups
            .loop_by_id(&raw_coedge.owner_loop)
            .and_then(|lp| lookups.face_by_id(&lp.face))
        else {
            continue;
        };
        let Some(surface) = lookups
            .surface_by_id(&face.surface)
            .filter(|s| s.geometry.procedural_construction().is_none())
        else {
            continue;
        };
        let Some(edge) = lookups.edge_by_id(&raw_coedge.edge) else {
            continue;
        };
        let Some(ends) = &edge.ends else {
            continue;
        };
        let [start_v, end_v] = match raw_coedge.sense {
            Sense::Forward => [&ends.start, &ends.end],
            Sense::Reversed => [&ends.end, &ends.start],
        };
        let (Some(start_v), Some(end_v)) =
            (lookups.vertex_by_id(start_v), lookups.vertex_by_id(end_v))
        else {
            continue;
        };
        let (Some(start_pt), Some(end_pt)) = (
            lookups.point_by_id(&start_v.point),
            lookups.point_by_id(&end_v.point),
        ) else {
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
// Subphase 4c: Collapsed edge, Synthetic point-edge carrier, Edge clamping
// ---------------------------------------------------------------------------

pub(super) fn is_edge_collapsed(graph: &LiveSlotGraph, edge_slot: i64) -> bool {
    graph.kind(edge_slot).is_some_and(RecordKind::is_edge)
        && graph.has_reach(edge_slot, R_EDGE)
        && graph
            .record(edge_slot)
            .is_some_and(|edge| entity::is_collapsed(edge, |curve| graph.kind(curve)))
}
