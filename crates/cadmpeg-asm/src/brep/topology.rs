// SPDX-License-Identifier: Apache-2.0
//! Walk the reachable topology graph, collect wire and shell chains, and
//! classify edge curve senses.

mod intcurve_recovery;

use super::dense::{
    DenseEmit, IdCache, ReachableBits, RecordKind, RecordTableView, VisitedMarks,
    FLAG_HAS_BSPLINE_MARKER, FLAG_HAS_SUBTYPE_OPEN, R_COEDGE, R_CURVE, R_CURVE_FORWARD_USE,
    R_CURVE_REVERSED_USE, R_EDGE, R_EMITTED_SHELL, R_FACE, R_INWARD_NORMAL, R_LOOP,
    R_UNDECODED_CARRIER,
};
use super::records::{MeshSurfaceSentinel, WireMembers, WireSide, WireTopology};
use crate::ids::{brep_id, IdFormat};
use crate::nurbs;
use crate::sab::{Record, Token};
use cadmpeg_ir::geometry::{
    pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, EdgeId, FaceId, LoopId, ProceduralCurveId, ProceduralSurfaceId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::topology::Sense;
use intcurve_recovery::{
    edge_endpoints_and_tolerance, edge_raw_range, recover_cacheless_intcurve, EdgeUseContext,
    RecoveredCurve,
};

use super::{FastMap, FastSet};

use super::attributes::unknown_record_id;
use super::geometry::{
    analytic_procedural_surface, coedge_pcurve_ref, decode_curve, decode_surface,
    pcurve_ranges_on_domain, procedural_surface_definition_is_exact_carrier, record_reversed,
    reverse_procedural_curve_definition, sense_at, vertex_point_ref,
};
use super::{count_kind, AsmBrep, Carriers, DecodePurpose, WireShellTopology};

/// Pass 1: classify carriers and decode analytic geometry over pre-scanned
/// carrier buckets, marking inward-normal surfaces directly in `reach`.
pub(super) fn decode_analytic_carriers_dense(
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &mut ReachableBits,
) -> Carriers {
    let mut surface_geo: FastMap<i64, SurfaceGeometry> = FastMap::default();
    let mut curve_geo: FastMap<i64, CurveGeometry> = FastMap::default();
    for &pos in &view.analytic_carriers {
        let r = records[pos].as_ref();
        let kind = view.kinds[pos];
        if kind.is_analytic_surface() {
            if let Some((geometry, inward)) = decode_surface(r) {
                if inward {
                    reach.insert(view.canon_pos(pos), R_INWARD_NORMAL);
                }
                surface_geo.insert(view.indices[pos], SurfaceGeometry::Solved(geometry));
            }
        } else if kind.is_analytic_curve() {
            if let Some(g) = decode_curve(r) {
                curve_geo.insert(view.indices[pos], g);
            }
        }
    }
    Carriers {
        surface_geo,
        curve_geo,
        ..Carriers::default()
    }
}

#[cfg(test)]
pub(super) fn decode_analytic_carriers(
    records: &[impl AsRef<Record>],
) -> Result<(Carriers, FastSet<i64>), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    let mut reach = ReachableBits::new(&view, false);
    let carriers = decode_analytic_carriers_dense(records, &view, &mut reach);
    let mut inward = FastSet::default();
    for &pos in &view.analytic_carriers {
        if reach.has(view.canon_pos(pos), R_INWARD_NORMAL) {
            inward.insert(view.indices[pos]);
        }
    }
    Ok((carriers, inward))
}

/// Inputs shared by the topology passes of one ASM decode.
#[derive(Clone, Copy)]
pub(super) struct TopologyContext<'a, 'ctx, 'record> {
    pub(super) ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
    #[cfg(test)]
    pub(super) by_index: &'a FastMap<i64, &'record Record>,
    #[cfg(not(test))]
    pub(super) _marker: std::marker::PhantomData<&'record Record>,
    pub(super) token_table: &'a nurbs::toks::SubtypeTable,
    /// The decoded carriers of the stream that the decode shares.
    pub(super) shared: Option<&'a super::carriers::StreamCarriers<'a>>,
    pub(super) predecoded: Option<&'a super::predecode::PreDecodedCarriers>,
    pub(super) purpose: DecodePurpose,
    pub(super) format: IdFormat,
}

/// Pass 2 (faces): keep every face whose surface reference resolves, decoding
/// or classifying its carrier and recording surface reachability.
pub(super) fn keep_faces_and_carriers_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
    id_cache: &mut IdCache,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut sentinels: super::FastSet<_> = out
        .mesh_surface_sentinels
        .iter()
        .filter_map(|s| usize::try_from(s.record_index).ok())
        .collect();
    let TopologyContext {
        ctx,
        token_table,
        shared,
        predecoded,
        purpose,
        format,
        ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared,
    };
    let Carriers {
        surface_geo,
        procedural_surface_defs,
        ..
    } = &mut *carriers;
    let mut decoded = super::FastSet::default();
    for &pos in &view.faces {
        let r = records[pos].as_ref();
        out.mark(super::units::Pass::Faces, r.index);
        if view.ref_at(pos, r, 5).is_none() {
            continue;
        }
        let Some(surf_ref) = view.ref_at(pos, r, 7) else {
            count_kind(&mut out.stats.missing_face_surface_kinds, "null-reference");
            continue;
        };
        let Some(surf_pos) = view.pos_of(surf_ref) else {
            count_kind(
                &mut out.stats.missing_face_surface_kinds,
                "dangling-reference",
            );
            continue;
        };
        let surf_rec = records[surf_pos].as_ref();
        let surf_kind = view.kinds[surf_pos];
        let surf_flags = view.flags[surf_pos];
        let first_use = decoded.insert(surf_ref);
        reach.mark_face(view.canon_pos(pos));
        if purpose == DecodePurpose::History {
            let native_kind = (surf_kind == RecordKind::Spline
                && (surf_flags & FLAG_HAS_SUBTYPE_OPEN) != 0)
                .then(|| nurbs::toks::owned_construction_subtype(&surf_rec.tokens))
                .flatten();
            if first_use
                && native_kind
                    .as_deref()
                    .is_some_and(|kind| kind.contains("blend"))
            {
                if let Some(procedural) = decodes.procedural_surface(ctx, &surf_rec.tokens) {
                    let procedural = procedural?;
                    if procedural.has_unprojected_native_fields()
                        && !procedural_surface_defs.contains_key(&surf_ref)
                    {
                        count_kind(
                            &mut out.stats.other_record_kinds,
                            "procedural-surface-fields-unprojected",
                        );
                    }
                    procedural_surface_defs.insert(surf_ref, procedural);
                }
            }
            surface_geo
                .entry(surf_ref)
                .or_insert(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: None,
                }));
            reach.mark_surface(surf_pos);
            continue;
        }
        if first_use {
            if (surf_flags & FLAG_HAS_SUBTYPE_OPEN) == 0 {
                {
                    let _depth = ctx.enter_nested("resolve ASM procedural surface reference")?;
                }
            } else if let Some(procedural) = predecoded
                .and_then(|p| p.surfaces.get(&surf_pos))
                .and_then(|entry| entry.procedural.as_ref())
                .and_then(|pre| {
                    ctx.accept_trace(&pre.trace)
                        .then(|| pre.value.clone().map(Ok))
                })
                .unwrap_or_else(|| decodes.procedural_surface(ctx, &surf_rec.tokens))
            {
                let procedural = procedural?;
                if procedural.has_unprojected_native_fields()
                    && !procedural_surface_defs.contains_key(&surf_ref)
                {
                    count_kind(
                        &mut out.stats.other_record_kinds,
                        "procedural-surface-fields-unprojected",
                    );
                }
                procedural_surface_defs.insert(surf_ref, procedural);
            }
            if let Some(procedural) = procedural_surface_defs.get(&surf_ref) {
                if let Some(geometry) = analytic_procedural_surface(procedural.definition()) {
                    surface_geo.insert(surf_ref, geometry);
                }
            }
            let exact_cacheless_construction =
                procedural_surface_defs
                    .get(&surf_ref)
                    .is_some_and(|procedural| {
                        procedural.cache_fit_tolerance().is_none()
                            && procedural_surface_definition_is_exact_carrier(
                                procedural.definition(),
                            )
                    });
            if !exact_cacheless_construction
                && !surface_geo.contains_key(&surf_ref)
                && (surf_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) != 0
            {
                let untyped = surf_kind == RecordKind::Spline
                    && !procedural_surface_defs.contains_key(&surf_ref);
                let cache = predecoded
                    .and_then(|p| p.surfaces.get(&surf_pos))
                    .filter(|entry| entry.untyped == untyped)
                    .and_then(|entry| entry.cache.as_ref())
                    .and_then(|pre| {
                        ctx.accept_trace(&pre.trace)
                            .then(|| pre.value.clone().map(Ok))
                    })
                    .unwrap_or_else(|| {
                        if untyped {
                            decodes.untyped_surface_cache(ctx, &surf_rec.tokens)
                        } else {
                            decodes.surface_cache(ctx, &surf_rec.tokens)
                        }
                    });
                if let Some(ns) = cache {
                    let ns = ns?;
                    if untyped {
                        reach.cached_unknown_procedural_surfaces.insert(
                            surf_ref,
                            ns.cache_fit_tolerance()
                                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                        );
                        count_kind(
                            &mut out.stats.other_record_kinds,
                            "cached-procedural-surface-untyped",
                        );
                    }
                    surface_geo.insert(
                        surf_ref,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ns)),
                    );
                    out.stats.nurbs_surfaces += 1;
                }
            }
            if !surface_geo.contains_key(&surf_ref)
                && procedural_surface_defs.contains_key(&surf_ref)
            {
                let construction_is_exact_carrier = procedural_surface_defs
                    .get(&surf_ref)
                    .is_some_and(|procedural| {
                        procedural_surface_definition_is_exact_carrier(procedural.definition())
                    });
                surface_geo.insert(
                    surf_ref,
                    if construction_is_exact_carrier {
                        SurfaceGeometry::Procedural {
                            construction: brep_id!(
                                format,
                                ProceduralSurfaceId,
                                "procedural_surface",
                                surf_ref
                            ),
                            cache: None,
                        }
                    } else {
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                            record: Some(unknown_record_id(surf_rec, format)?),
                        })
                    },
                );
                if !construction_is_exact_carrier {
                    reach.insert(surf_pos, R_UNDECODED_CARRIER);
                }
            }
        }
        if surface_geo.contains_key(&surf_ref) {
            reach.mark_surface(surf_pos);
        } else {
            reach.mark_unknown_surface(surf_pos);
            reach.insert(surf_pos, R_UNDECODED_CARRIER);
            if surf_kind == RecordKind::MeshSurface && surf_rec.chunks().next().is_none() {
                if !reach.neutral && out.order.is_none() && sentinels.insert(surf_rec.index) {
                    out.mesh_surface_sentinels.push(MeshSurfaceSentinel {
                        source_namespace:
                            crate::brep::records::identity::NativeRecordNamespace::new(format),
                        surface: SurfaceId::from(id_cache.for_pos(surf_pos, surf_ref)),
                        record_index: u32::try_from(surf_rec.index).map_err(|_| {
                            cadmpeg_core::CodecError::malformed(
                                "ASM native record index exceeds the u32 range",
                            )
                        })?,
                    });
                }
                out.stats.mesh_surface_faces += 1;
            } else {
                let native_kind = if surf_kind == RecordKind::Spline {
                    nurbs::toks::owned_construction_subtype(&surf_rec.tokens)
                } else {
                    None
                };
                count_kind(
                    &mut out.stats.unknown_surface_kinds,
                    native_kind.as_deref().unwrap_or_else(|| surf_rec.head()),
                );
            }
        }
    }
    Ok(())
}

/// Coedge surface/pcurve references gathered while walking loops so cacheless
/// procedural `intcurve` recovery can see all adjacent faces.
#[derive(Clone, Copy)]
struct CoedgeUseRef {
    surface: Option<i64>,
    pcurve: Option<i64>,
}

struct FaceWalkState<'a> {
    view: &'a RecordTableView,
    carriers: &'a mut Carriers,
    reach: &'a mut ReachableBits,
    edge_coedge_uses: &'a mut super::FastMap<i64, Vec<CoedgeUseRef>>,
    pending_intcurve_edges: &'a mut std::collections::BTreeMap<i64, Vec<i64>>,
}

fn walk_single_face(
    inputs: TopologyContext<'_, '_, '_>,
    face_pos: usize,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    state: FaceWalkState<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let FaceWalkState {
        view,
        carriers,
        reach,
        edge_coedge_uses,
        pending_intcurve_edges,
    } = state;
    let TopologyContext {
        ctx,
        token_table,
        shared,
        predecoded,
        purpose,
        format,
        ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared,
    };
    let Carriers {
        curve_geo,
        procedural_curve_defs,
        pcurve_geo,
        pcurve_parameter_ranges,
        ..
    } = carriers;
    let face = records[face_pos].as_ref();
    let mut face_chart: Option<Option<nurbs::support_chart::SupportChart>> = None;
    let mut loop_ref = view.ref_at(face_pos, face, 4);
    while let Some(li) = loop_ref {
        let Some(lp_pos) = view.pos_of(li) else {
            break;
        };
        if view.kinds[lp_pos] != RecordKind::Loop {
            break;
        }
        let lp = records[lp_pos].as_ref();
        if !reach.mark_loop(lp_pos) {
            break;
        }
        if let Some(first_ce) = view.ref_at(lp_pos, lp, 4) {
            let mut ce_ref = Some(first_ce);
            while let Some(ci) = ce_ref {
                let Some(ce_pos) = view.pos_of(ci) else {
                    break;
                };
                if !view.kinds[ce_pos].is_coedge() || !reach.mark_coedge(ce_pos) {
                    break;
                }
                let ce = records[ce_pos].as_ref();
                if let Some(pc) = coedge_pcurve_ref(ce) {
                    if let Some(pc_pos) = view.pos_of(pc) {
                        if purpose == DecodePurpose::History {
                            pcurve_geo.entry(super::PcurveRecordIndex(pc)).or_insert(
                                PcurveGeometry::Line(
                                    cadmpeg_ir::geometry::pcurve::LinePcurve::U_AXIS,
                                ),
                            );
                            reach.mark_pcurve(pc_pos);
                        } else {
                            let prec = records[pc_pos].as_ref();
                            let decoded = match (view.chunk(pc_pos, prec, 3), view.chunk(pc_pos, prec, 4)) {
                                (Some(Token::Long(0)), Some(Token::True | Token::False)) => {
                                    if let Some(span) =
                                        nurbs::toks::payload_subtype_toks(prec, 5, "exp_par_cur")
                                            .or_else(|| {
                                                nurbs::toks::payload_subtype_toks(prec, 5, "exppc")
                                            })
                                    {
                                        nurbs::pcurve::explicit_pcurve_cache(span)
                                            .map(|pcurve| Ok((pcurve, true)))
                                    } else if let Some(span) =
                                        nurbs::toks::payload_subtype_toks(prec, 5, "ref")
                                    {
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
                                    view.pos_of(*reference)
                                        .filter(|&ip| view.kinds[ip] == RecordKind::Intcurve)
                                        .and_then(|ip| {
                                            let intcurve = records[ip].as_ref();
                                            let pre_pc = predecoded
                                                .and_then(|p| p.pcurves.get(&(ip, *selector)))
                                                .and_then(|pre| {
                                                    ctx.accept_trace(&pre.trace)
                                                        .then(|| pre.value.clone().map(Ok))
                                                });
                                            pre_pc
                                                .unwrap_or_else(|| {
                                                    decodes.pcurve(ctx, &intcurve.tokens, *selector)
                                                })
                                                .map(|result| {
                                                    result.map(|(mut curve, native_chart)| {
                                                        if (*selector < 0) ^ record_reversed(intcurve) {
                                                            curve.reverse_parameterization();
                                                        }
                                                        (curve, native_chart)
                                                    })
                                                },
                                            )
                                        })
                                }
                                _ => None,
                            }
                            .transpose()?;
                            let edge = view
                                .ref_at(ce_pos, ce, 6)
                                .and_then(|ei| view.pos_of(ei))
                                .map(|ep| records[ep].as_ref());
                            let decoded = decoded
                                .map(|(mut decoded, native_chart)| -> Result<_, cadmpeg_core::CodecError> {
                                    let Some(chart) = *face_chart.get_or_insert_with(|| {
                                        match view
                                            .ref_at(face_pos, face, 7)
                                            .and_then(|s| view.pos_of(s))
                                        {
                                            Some(sp) => {
                                                let surface = records[sp].as_ref();
                                                nurbs::support_chart::SupportChart::of_surface_record(
                                                    surface.head(),
                                                    &surface.tokens,
                                                )
                                            }
                                            None => {
                                                Some(nurbs::support_chart::SupportChart::Canonical)
                                            }
                                        }
                                    }) else {
                                        return Ok(None);
                                    };
                                    let offset =
                                        super::geometry::pcurve_uv_offset(prec).unwrap_or([0.0, 0.0]);
                                    if !offset.iter().all(|component| component.is_finite()) {
                                        return Err(cadmpeg_core::CodecError::malformed(
                                            cadmpeg_ir::geometry::pcurve::PcurveMetadata::NON_FINITE_UV_OFFSET,
                                        ));
                                    }
                                    let Some(()) =
                                        chart.normalize_with_offset(&mut decoded, offset, native_chart)
                                    else {
                                        return Ok(None);
                                    };
                                    Ok(pcurve_ranges_on_domain(&decoded, edge)
                                        .and_then(|ranges| ranges.into_iter().next())
                                        .map(|range| (decoded, range)))
                                })
                                .transpose()?
                                .flatten();
                            if let Some((decoded, parameter_range)) = decoded {
                                pcurve_geo.insert(
                                    super::PcurveRecordIndex(pc),
                                    PcurveGeometry::Nurbs { nurbs: decoded },
                                );
                                pcurve_parameter_ranges
                                    .insert(super::CoedgeRecordIndex(ci), parameter_range);
                                reach.mark_pcurve(pc_pos);
                            } else {
                                count_kind(&mut out.stats.undecoded_pcurve_kinds, prec.head());
                            }
                        }
                    } else {
                        count_kind(&mut out.stats.undecoded_pcurve_kinds, "dangling-reference");
                    }
                }
                if let Some(ei) = view.ref_at(ce_pos, ce, 6) {
                    if let Some(e_pos) = view.pos_of(ei) {
                        if view.kinds[e_pos].is_edge() {
                            let edge = records[e_pos].as_ref();
                            let curve_ref = view.ref_at(e_pos, edge, 8);
                            if purpose != DecodePurpose::History
                                && !curve_ref.is_some_and(|cv| curve_geo.contains_key(&cv))
                            {
                                edge_coedge_uses.entry(ei).or_default().push(CoedgeUseRef {
                                    surface: view.ref_at(face_pos, face, 7),
                                    pcurve: coedge_pcurve_ref(ce),
                                });
                            }
                            if reach.mark_edge(e_pos) {
                                for slot in [3usize, 5] {
                                    if let Some(vi) = view.ref_at(e_pos, edge, slot) {
                                        if let Some(v_pos) = view.pos_of(vi) {
                                            if view.kinds[v_pos].is_vertex() {
                                                reach.mark_vertex(v_pos);
                                                if let Some(pi) =
                                                    vertex_point_ref(records[v_pos].as_ref())
                                                {
                                                    if let Some(p_pos) = view.pos_of(pi) {
                                                        reach.mark_point(p_pos);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                match curve_ref {
                                    Some(cv) if curve_geo.contains_key(&cv) => {
                                        if let Some(c_pos) = view.pos_of(cv) {
                                            reach.mark_curve(c_pos);
                                        }
                                    }
                                    Some(cv) if pending_intcurve_edges.contains_key(&cv) => {
                                        pending_intcurve_edges.entry(cv).or_default().push(ei);
                                    }
                                    Some(cv) => {
                                        if let Some(c_pos) = view.pos_of(cv) {
                                            let crec = records[c_pos].as_ref();
                                            let c_flags = view.flags[c_pos];
                                            if (c_flags
                                                & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER))
                                                == 0
                                            {
                                                {
                                                    let _d1 = ctx.enter_nested(
                                                        "resolve ASM procedural curve reference",
                                                    )?;
                                                    let _d2 = ctx.enter_nested(
                                                        "resolve ASM cacheless curve reference",
                                                    )?;
                                                }
                                                if purpose == DecodePurpose::History {
                                                    curve_geo.insert(
                                                        cv,
                                                        CurveGeometry::Solved(
                                                            SolvedCurveGeometry::Unknown {
                                                                record: None,
                                                            },
                                                        ),
                                                    );
                                                    reach.mark_curve(c_pos);
                                                } else {
                                                    pending_intcurve_edges
                                                        .entry(cv)
                                                        .or_default()
                                                        .push(ei);
                                                }
                                            } else if let Some(decoded) = predecoded
                                                .and_then(|p| p.curves.get(&c_pos))
                                                .and_then(|entry| entry.procedural.as_ref())
                                                .and_then(|pre| {
                                                    ctx.accept_trace(&pre.trace)
                                                        .then(|| pre.value.clone().map(Ok))
                                                })
                                                .unwrap_or_else(|| {
                                                    decodes.procedural_curve(ctx, &crec.tokens)
                                                })
                                                .transpose()?
                                            {
                                                let parsed_domain =
                                                    nurbs::proc_curve::nurbs_curve_parameter_domain(
                                                        &decoded.curve,
                                                    );
                                                let mut curve = decoded.curve;
                                                let reversed = record_reversed(crec);
                                                if reversed {
                                                    curve.reverse_parameterization();
                                                }
                                                curve_geo.insert(
                                                    cv,
                                                    CurveGeometry::Solved(
                                                        SolvedCurveGeometry::Nurbs(curve),
                                                    ),
                                                );
                                                procedural_curve_defs.insert(
                                                    cv,
                                                    super::ProceduralCurveSource::Cached {
                                                        construction: Box::new(
                                                            decoded.construction,
                                                        ),
                                                        cache_fit_tolerance: decoded
                                                            .cache_fit_tolerance,
                                                        parsed_domain,
                                                        reversed,
                                                    },
                                                );
                                                out.stats.nurbs_curves += 1;
                                                reach.mark_curve(c_pos);
                                            } else if let Some(definition) = predecoded
                                                .and_then(|p| p.curves.get(&c_pos))
                                                .and_then(|entry| entry.cacheless.as_ref())
                                                .and_then(|pre| {
                                                    ctx.accept_trace(&pre.trace)
                                                        .then(|| pre.value.clone().map(Ok))
                                                })
                                                .unwrap_or_else(|| {
                                                    decodes.cacheless_curve(ctx, &crec.tokens)
                                                })
                                                .transpose()?
                                                .and_then(|definition| {
                                                    let axis_assumed =
                                                        definition.stores_zero_axis();
                                                    let mut definition =
                                                        definition.into_definition().ok()?;
                                                    if record_reversed(crec) {
                                                        reverse_procedural_curve_definition(
                                                            &mut definition,
                                                        )
                                                        .ok()?;
                                                    }
                                                    out.stats.helix_axes_assumed +=
                                                        usize::from(axis_assumed);
                                                    Some(definition)
                                                })
                                            {
                                                curve_geo.insert(
                                                    cv,
                                                    CurveGeometry::Procedural {
                                                        construction: brep_id!(
                                                            format,
                                                            ProceduralCurveId,
                                                            "procedural_curve",
                                                            cv
                                                        ),
                                                        cache: None,
                                                    },
                                                );
                                                procedural_curve_defs.insert(
                                                    cv,
                                                    super::ProceduralCurveSource::Cacheless(
                                                        Box::new(definition),
                                                    ),
                                                );
                                                reach.mark_curve(c_pos);
                                            } else if let Some(mut curve) = predecoded
                                                .and_then(|p| p.curves.get(&c_pos))
                                                .and_then(|entry| entry.isoline.as_ref())
                                                .and_then(|pre| {
                                                    ctx.accept_trace(&pre.trace)
                                                        .then(|| pre.value.clone().map(Ok))
                                                })
                                                .unwrap_or_else(|| {
                                                    decodes.isoline(ctx, &crec.tokens)
                                                })
                                                .transpose()?
                                            {
                                                if record_reversed(crec) {
                                                    curve.reverse_parameterization();
                                                }
                                                curve_geo.insert(
                                                    cv,
                                                    CurveGeometry::Solved(
                                                        SolvedCurveGeometry::Nurbs(curve),
                                                    ),
                                                );
                                                out.stats.nurbs_curves += 1;
                                                reach.mark_curve(c_pos);
                                            } else if purpose == DecodePurpose::History {
                                                curve_geo.insert(
                                                    cv,
                                                    CurveGeometry::Solved(
                                                        SolvedCurveGeometry::Unknown {
                                                            record: None,
                                                        },
                                                    ),
                                                );
                                                reach.mark_curve(c_pos);
                                            } else {
                                                pending_intcurve_edges
                                                    .entry(cv)
                                                    .or_default()
                                                    .push(ei);
                                            }
                                        } else {
                                            count_kind(
                                                &mut out.stats.procedural_curve_kinds,
                                                "dangling-reference",
                                            );
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                ce_ref = view.ref_at(ce_pos, ce, 3);
                if ce_ref == Some(first_ce) {
                    break;
                }
            }
        }
        loop_ref = view.ref_at(lp_pos, lp, 3);
    }
    Ok(())
}

/// Pass 2 (topology): walk each kept face's loops and coedge rings, pulling in
/// the supporting edge/vertex/point graph and decoding curve and pcurve carriers.
pub(super) fn walk_reachable_topology_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
) -> Result<(), cadmpeg_core::CodecError> {
    let TopologyContext {
        ctx,
        token_table,
        shared,
        ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared,
    };
    let mut edge_coedge_uses: super::FastMap<i64, Vec<CoedgeUseRef>> = super::FastMap::default();
    let mut pending_intcurve_edges: std::collections::BTreeMap<i64, Vec<i64>> =
        std::collections::BTreeMap::new();

    if view.is_sorted_by_index {
        for &face_pos in &view.faces {
            if reach.has(face_pos, R_FACE) {
                walk_single_face(
                    inputs,
                    face_pos,
                    out,
                    records,
                    FaceWalkState {
                        view,
                        carriers,
                        reach,
                        edge_coedge_uses: &mut edge_coedge_uses,
                        pending_intcurve_edges: &mut pending_intcurve_edges,
                    },
                )?;
            }
        }
    } else {
        let mut kept = view
            .faces
            .iter()
            .copied()
            .filter(|&pos| reach.has(view.canon_pos(pos), R_FACE))
            .map(|pos| (view.indices[pos], pos))
            .collect::<Vec<_>>();
        kept.sort_unstable_by_key(|(idx, _)| *idx);
        kept.dedup_by_key(|(idx, _)| *idx);
        for (_, face_pos) in kept {
            walk_single_face(
                inputs,
                face_pos,
                out,
                records,
                FaceWalkState {
                    view,
                    carriers,
                    reach,
                    edge_coedge_uses: &mut edge_coedge_uses,
                    pending_intcurve_edges: &mut pending_intcurve_edges,
                },
            )?;
        }
    }

    if pending_intcurve_edges.is_empty() {
        return Ok(());
    }
    let Carriers {
        surface_geo,
        curve_geo,
        pcurve_geo,
        ..
    } = &mut *carriers;
    for (cv, edge_indices) in pending_intcurve_edges {
        let Some(c_pos) = view.pos_of(cv) else {
            continue;
        };
        let crec = records[c_pos].as_ref();
        let mut uses = Vec::with_capacity(edge_indices.len());
        for ei in edge_indices {
            let Some(e_pos) = view.pos_of(ei) else {
                continue;
            };
            let edge = records[e_pos].as_ref();
            let (start, end, tolerance) = edge_endpoints_and_tolerance(edge, |idx| {
                view.pos_of(idx).map(|p| records[p].as_ref())
            });
            let mut adjacent_surfaces = Vec::new();
            let mut coedge_pcurves = Vec::new();
            if let Some(ce_uses) = edge_coedge_uses.get(&ei) {
                for &CoedgeUseRef { surface, pcurve } in ce_uses {
                    if let Some(sr) = surface {
                        if !adjacent_surfaces.contains(&sr) {
                            adjacent_surfaces.push(sr);
                        }
                        if let Some(pc_ref) = pcurve {
                            if let Some(PcurveGeometry::Nurbs { nurbs }) =
                                pcurve_geo.get(&super::PcurveRecordIndex(pc_ref))
                            {
                                coedge_pcurves.push((sr, nurbs.clone()));
                            }
                        }
                    }
                }
            }
            uses.push(EdgeUseContext {
                start,
                end,
                raw_range: edge_raw_range(edge),
                sense: sense_at(edge, 9),
                tolerance,
                adjacent_surfaces,
                coedge_pcurves,
            });
        }
        let embedded = decodes
            .cacheless_curve_supports(ctx, &crec.tokens)
            .transpose()?;
        if let Some(recovered) = recover_cacheless_intcurve(
            ctx,
            record_reversed(crec),
            embedded.as_ref(),
            surface_geo,
            &uses,
        )? {
            let curve = match recovered {
                RecoveredCurve::Exact(curve) => curve,
                RecoveredCurve::Approximated {
                    curve,
                    max_residual,
                } => {
                    reach
                        .approximated_procedural_curves
                        .insert(cv, max_residual);
                    curve
                }
            };
            curve_geo.insert(cv, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)));
            out.stats.nurbs_curves += 1;
            reach.mark_curve(c_pos);
        } else {
            reach.insert(c_pos, R_UNDECODED_CARRIER);
            count_kind(&mut out.stats.procedural_curve_kinds, crec.head());
        }
    }
    Ok(())
}

/// Pass 2 (wires): collect shell wire edges and free vertices, decoding wire
/// curve carriers and emitting wire topologies.
pub(super) fn collect_wire_topology_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    saved_entity_limit: Option<i64>,
    subshell_shells: &FastMap<i64, i64>,
    carriers: &mut Carriers,
    state: &mut DenseEmit<'_>,
) -> Result<WireShellTopology, cadmpeg_core::CodecError> {
    let DenseEmit {
        view,
        reach,
        visited,
        id_cache,
    } = state;
    let format = inputs.format;
    let mut wire_edges_by_shell = FastMap::<i64, Vec<i64>>::default();
    let mut free_vertices_by_shell = FastMap::<i64, Vec<i64>>::default();
    let mut saved_free_edges = Vec::new();
    if let Some(limit) = saved_entity_limit {
        for &e_pos in &view.edges {
            let edge_index = view.indices[e_pos];
            if !(1..limit).contains(&edge_index) {
                continue;
            }
            let e_canon = view.canon_pos(e_pos);
            let already_owned = reach.has(e_canon, R_EDGE);
            keep_wire_edge_dense(inputs, out, records, view, e_pos, carriers, reach)?;
            if !already_owned && reach.has(e_canon, R_EDGE) {
                saved_free_edges.push(edge_index);
            }
        }
    }
    let mut walked_coedges = FastSet::default();
    for &shell_pos in &view.shells {
        let shell = records[shell_pos].as_ref();
        out.mark(super::units::Pass::WireShells, shell.index);
        let shell_index = view.indices[shell_pos];
        let mut wire_guard = FastSet::default();
        let mut shell_edges = FastSet::default();
        let mut shell_vertices = FastSet::default();
        for root in
            shell_wire_roots_dense(shell_pos, shell, records, view, subshell_shells, visited)
        {
            let mut wire_ref = Some(root);
            while let Some(wire_index) = wire_ref {
                if !wire_guard.insert(wire_index) {
                    break;
                }
                let Some(w_pos) = view.pos_of(wire_index).filter(|&wp| {
                    view.kinds[wp] == RecordKind::Wire
                        && view
                            .ref_at(wp, records[wp].as_ref(), 5)
                            .is_some_and(|owner| {
                                resolves_to_shell(owner, shell_index, subshell_shells)
                            })
                }) else {
                    break;
                };
                let wire = records[w_pos].as_ref();
                let side = match view.chunk(w_pos, wire, 7) {
                    Some(Token::True) => Some(WireSide::In),
                    Some(Token::False) => Some(WireSide::Out),
                    _ => None,
                };
                let mut wire_edges = Vec::new();
                let mut wire_edge_set = FastSet::default();
                if let Some(first_coedge) = view.ref_at(w_pos, wire, 4) {
                    let mut coedge_ref = Some(first_coedge);
                    while let Some(coedge_index) = coedge_ref {
                        if !walked_coedges.insert(coedge_index) {
                            break;
                        }
                        let Some(ce_pos) = view
                            .pos_of(coedge_index)
                            .filter(|&cp| view.kinds[cp].is_coedge())
                        else {
                            break;
                        };
                        let coedge = records[ce_pos].as_ref();
                        if let Some(edge_index) = view.ref_at(ce_pos, coedge, 6) {
                            if wire_edge_set.insert(edge_index) {
                                wire_edges.push(edge_index);
                            }
                            if shell_edges.insert(edge_index) {
                                wire_edges_by_shell
                                    .entry(shell_index)
                                    .or_default()
                                    .push(edge_index);
                            }
                            if let Some(e_pos) = view
                                .pos_of(edge_index)
                                .filter(|&ep| view.kinds[ep].is_edge())
                            {
                                keep_wire_edge_dense(
                                    inputs, out, records, view, e_pos, carriers, reach,
                                )?;
                            }
                        }
                        coedge_ref = view.ref_at(ce_pos, coedge, 3);
                        if coedge_ref == Some(first_coedge) {
                            break;
                        }
                    }
                }
                let free_vertex = if view.ref_at(w_pos, wire, 4).is_none() {
                    view.ref_at(w_pos, wire, 6).filter(|&vertex| {
                        view.pos_of(vertex)
                            .is_some_and(|vp| view.kinds[vp].is_vertex())
                    })
                } else {
                    None
                };
                if let Some(vertex) = free_vertex {
                    if let Some(v_pos) = view.pos_of(vertex) {
                        reach.mark_vertex(v_pos);
                        if shell_vertices.insert(vertex) {
                            free_vertices_by_shell
                                .entry(shell_index)
                                .or_default()
                                .push(vertex);
                        }
                        if let Some(point) = vertex_point_ref(records[v_pos].as_ref()) {
                            if let Some(p_pos) = view.pos_of(point) {
                                reach.mark_point(p_pos);
                            }
                        }
                    }
                }
                if let Some(side) = side.filter(|_| !reach.neutral && out.order.is_none()) {
                    out.wire_topologies.push(WireTopology {
                        source_namespace:
                            crate::brep::records::identity::NativeRecordNamespace::new(format),
                        shell: ShellId::from(
                            id_cache.for_pos(view.canon_pos(shell_pos), shell_index),
                        ),
                        record_index: u32::try_from(wire.index).map_err(|_| {
                            cadmpeg_core::CodecError::malformed(
                                "ASM native record index exceeds the u32 range",
                            )
                        })?,
                        members: match free_vertex {
                            Some(vertex) => WireMembers::Vertex(VertexId::from(
                                id_cache.for_index(&view.lookup, vertex),
                            )),
                            None => WireMembers::Edges(
                                wire_edges
                                    .into_iter()
                                    .map(|edge| {
                                        EdgeId::from(id_cache.for_index(&view.lookup, edge))
                                    })
                                    .collect::<Vec<_>>(),
                            ),
                        },
                        side,
                    });
                }
                wire_ref = view.ref_at(w_pos, wire, 3);
            }
        }
    }
    Ok(WireShellTopology {
        wire_edges_by_shell,
        free_vertices_by_shell,
        saved_free_edges,
    })
}

fn keep_wire_edge_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    edge_pos: usize,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
) -> Result<(), cadmpeg_core::CodecError> {
    let TopologyContext {
        ctx,
        token_table,
        shared,
        purpose,
        format,
        ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared,
    };
    let Carriers {
        surface_geo,
        curve_geo,
        procedural_curve_defs,
        ..
    } = carriers;
    if !view.kinds[edge_pos].is_edge() {
        return Ok(());
    }
    let e_canon = view.canon_pos(edge_pos);
    if !reach.mark_edge(e_canon) {
        return Ok(());
    }
    let edge = records[edge_pos].as_ref();
    for slot in [3usize, 5] {
        if let Some(vertex_index) = view.ref_at(edge_pos, edge, slot) {
            if let Some(v_pos) = view
                .pos_of(vertex_index)
                .filter(|&vp| view.kinds[vp].is_vertex())
            {
                reach.mark_vertex(v_pos);
                if let Some(point_index) = vertex_point_ref(records[v_pos].as_ref()) {
                    if let Some(p_pos) = view.pos_of(point_index) {
                        reach.mark_point(p_pos);
                    }
                }
            }
        }
    }
    let Some(curve_index) = view.ref_at(edge_pos, edge, 8) else {
        return Ok(());
    };
    if !curve_geo.contains_key(&curve_index) {
        let Some(c_pos) = view.pos_of(curve_index) else {
            count_kind(&mut out.stats.procedural_curve_kinds, "dangling-reference");
            return Ok(());
        };
        let curve_record = records[c_pos].as_ref();
        let c_flags = view.flags[c_pos];
        if (c_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) == 0 {
            {
                let _d1 = ctx.enter_nested("resolve ASM procedural curve reference")?;
                let _d2 = ctx.enter_nested("resolve ASM cacheless curve reference")?;
            }
            if purpose == DecodePurpose::History {
                curve_geo.insert(
                    curve_index,
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                );
                reach.mark_curve(c_pos);
                return Ok(());
            }
        } else if let Some(decoded) = decodes
            .procedural_curve(ctx, &curve_record.tokens)
            .transpose()?
        {
            let parsed_domain = nurbs::proc_curve::nurbs_curve_parameter_domain(&decoded.curve);
            let mut curve = decoded.curve;
            let reversed = record_reversed(curve_record);
            if reversed {
                curve.reverse_parameterization();
            }
            curve_geo.insert(
                curve_index,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            );
            procedural_curve_defs.insert(
                curve_index,
                super::ProceduralCurveSource::Cached {
                    construction: Box::new(decoded.construction),
                    cache_fit_tolerance: decoded.cache_fit_tolerance,
                    parsed_domain,
                    reversed,
                },
            );
            reach.mark_curve(c_pos);
            out.stats.nurbs_curves += 1;
            return Ok(());
        } else if let Some(definition) = decodes
            .cacheless_curve(ctx, &curve_record.tokens)
            .transpose()?
            .and_then(|definition| {
                let axis_assumed = definition.stores_zero_axis();
                let mut definition = definition.into_definition().ok()?;
                if record_reversed(curve_record) {
                    reverse_procedural_curve_definition(&mut definition).ok()?;
                }
                out.stats.helix_axes_assumed += usize::from(axis_assumed);
                Some(definition)
            })
        {
            curve_geo.insert(
                curve_index,
                CurveGeometry::Procedural {
                    construction: brep_id!(
                        format,
                        ProceduralCurveId,
                        "procedural_curve",
                        curve_index
                    ),
                    cache: None,
                },
            );
            procedural_curve_defs.insert(
                curve_index,
                super::ProceduralCurveSource::Cacheless(Box::new(definition)),
            );
            reach.mark_curve(c_pos);
            return Ok(());
        } else if let Some(mut curve) = decodes.isoline(ctx, &curve_record.tokens).transpose()? {
            if record_reversed(curve_record) {
                curve.reverse_parameterization();
            }
            curve_geo.insert(
                curve_index,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            );
            out.stats.nurbs_curves += 1;
            reach.mark_curve(c_pos);
            return Ok(());
        } else if purpose == DecodePurpose::History {
            curve_geo.insert(
                curve_index,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            );
            reach.mark_curve(c_pos);
            return Ok(());
        }
        let (start, end, tolerance) =
            edge_endpoints_and_tolerance(edge, |idx| view.pos_of(idx).map(|p| records[p].as_ref()));
        let uses = [EdgeUseContext {
            start,
            end,
            raw_range: edge_raw_range(edge),
            sense: sense_at(edge, 9),
            tolerance,
            adjacent_surfaces: Vec::new(),
            coedge_pcurves: Vec::new(),
        }];
        let embedded = decodes
            .cacheless_curve_supports(ctx, &curve_record.tokens)
            .transpose()?;
        if let Some(recovered) = recover_cacheless_intcurve(
            ctx,
            record_reversed(curve_record),
            embedded.as_ref(),
            surface_geo,
            &uses,
        )? {
            let curve = match recovered {
                RecoveredCurve::Exact(curve) => curve,
                RecoveredCurve::Approximated {
                    curve,
                    max_residual,
                } => {
                    reach
                        .approximated_procedural_curves
                        .insert(curve_index, max_residual);
                    curve
                }
            };
            curve_geo.insert(
                curve_index,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            );
            out.stats.nurbs_curves += 1;
            reach.mark_curve(c_pos);
        } else {
            reach.insert(c_pos, R_UNDECODED_CARRIER);
            count_kind(&mut out.stats.procedural_curve_kinds, curve_record.head());
        }
    } else if let Some(c_pos) = view.pos_of(curve_index) {
        reach.mark_curve(c_pos);
    }
    Ok(())
}

/// Partition the edge uses of kept curves by sense directly inside `reach`.
pub(super) fn classify_edge_curve_senses_dense(
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &mut ReachableBits,
) {
    for &pos in &view.edges {
        let edge = records[pos].as_ref();
        let Some(curve) = view.ref_at(pos, edge, 8) else {
            continue;
        };
        let Some(c_pos) = view.pos_of(curve) else {
            continue;
        };
        if !reach.has(c_pos, R_CURVE) {
            continue;
        }
        let flag = match view.sense_at(pos, edge, 9) {
            Sense::Reversed => R_CURVE_REVERSED_USE,
            Sense::Forward => R_CURVE_FORWARD_USE,
        };
        reach.insert(c_pos, flag);
    }
}

pub(super) fn ring_coedges_dense(
    loop_pos: usize,
    loop_rec: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &ReachableBits,
    visited: &mut VisitedMarks,
    id_cache: &mut IdCache,
) -> Vec<CoedgeId> {
    let mut out = Vec::new();
    let Some(first) = view.ref_at(loop_pos, loop_rec, 4) else {
        return out;
    };
    let parent_index = view.indices[loop_pos];
    visited.next_epoch();
    let mut cur = Some(first);
    while let Some(ci) = cur {
        let Some(ce_pos) = view.pos_of(ci) else {
            break;
        };
        if !visited.insert(ce_pos)
            || !reach.has(ce_pos, R_COEDGE)
            || !view.kinds[ce_pos].is_coedge()
        {
            break;
        }
        let ce = records[ce_pos].as_ref();
        if view.ref_at(ce_pos, ce, 8) != Some(parent_index) {
            break;
        }
        out.push(CoedgeId::from(id_cache.for_pos(ce_pos, ci)));
        cur = view.ref_at(ce_pos, ce, 3);
        if cur == Some(first) {
            break;
        }
    }
    out
}

pub(super) fn loop_chain_dense(
    face_pos: usize,
    face_rec: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &ReachableBits,
    visited: &mut VisitedMarks,
    id_cache: &mut IdCache,
) -> Vec<LoopId> {
    let mut out = Vec::new();
    let mut cur = view.ref_at(face_pos, face_rec, 4);
    let parent_index = view.indices[face_pos];
    visited.next_epoch();
    while let Some(li) = cur {
        let Some(lp_pos) = view.pos_of(li) else {
            break;
        };
        if !visited.insert(lp_pos) || view.kinds[lp_pos] != RecordKind::Loop {
            break;
        }
        let lp = records[lp_pos].as_ref();
        if view.ref_at(lp_pos, lp, 5) != Some(parent_index) {
            break;
        }
        if reach.has(lp_pos, R_LOOP) {
            out.push(LoopId::from(id_cache.for_pos(lp_pos, li)));
        }
        cur = view.ref_at(lp_pos, lp, 3);
    }
    out
}

fn face_chain_dense(
    first: Option<i64>,
    owned: impl Fn(usize, &Record) -> bool,
    records: &[impl AsRef<Record>],
    state: &mut DenseEmit<'_>,
    out: &mut Vec<FaceId>,
) {
    let DenseEmit {
        view,
        reach,
        visited,
        id_cache,
    } = state;
    let mut cur = first;
    while let Some(fi) = cur {
        let Some(f_pos) = view.pos_of(fi) else {
            break;
        };
        if !visited.insert(f_pos) || view.kinds[f_pos] != RecordKind::Face {
            break;
        }
        let f = records[f_pos].as_ref();
        if !owned(f_pos, f) {
            break;
        }
        if reach.has(f_pos, R_FACE) {
            out.push(FaceId::from(id_cache.for_pos(f_pos, fi)));
        }
        cur = view.ref_at(f_pos, f, 3);
    }
}

pub(super) fn subshell_ancestor_shells_dense(
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
) -> FastMap<i64, i64> {
    if view.subshells.is_empty() {
        return FastMap::default();
    }
    let mut out = FastMap::default();
    let mut resolved: FastMap<i64, Option<i64>> = FastMap::default();
    for &pos in &view.subshells {
        let index = view.indices[pos];
        let mut path = vec![index];
        let mut on_path = FastSet::from_iter([index]);
        let mut current_pos = pos;
        let shell = loop {
            let Some(owner) = view.ref_at(current_pos, records[current_pos].as_ref(), 3) else {
                break None;
            };
            if let Some(known) = resolved.get(&owner) {
                break *known;
            }
            let Some(parent_pos) = view.pos_of(owner) else {
                break None;
            };
            match view.kinds[parent_pos] {
                RecordKind::Shell => break Some(owner),
                RecordKind::Subshell => {
                    if !on_path.insert(owner) {
                        break None;
                    }
                    path.push(owner);
                    current_pos = parent_pos;
                }
                _ => break None,
            }
        };
        resolved.extend(path.into_iter().map(|subshell| (subshell, shell)));
        if let Some(shell) = shell {
            out.insert(index, shell);
        }
    }
    out
}

pub(super) fn shell_faces_dense(
    shell_pos: usize,
    shell: &Record,
    records: &[impl AsRef<Record>],
    subshell_shells: &FastMap<i64, i64>,
    state: &mut DenseEmit<'_>,
) -> Vec<FaceId> {
    let mut out = Vec::new();
    let shell_index = state.view.indices[shell_pos];
    let in_shell = |owner: i64| resolves_to_shell(owner, shell_index, subshell_shells);
    state.visited.next_epoch();
    face_chain_dense(
        state.view.ref_at(shell_pos, shell, 5),
        |f_pos, face| state.view.ref_at(f_pos, face, 5) == Some(shell_index),
        records,
        state,
        &mut out,
    );
    let mut pending = state
        .view
        .ref_at(shell_pos, shell, 4)
        .into_iter()
        .collect::<Vec<_>>();
    if pending.is_empty() {
        return out;
    }
    let mut guard = FastSet::default();
    while let Some(index) = pending.pop() {
        if !guard.insert(index) {
            break;
        }
        let Some(sub_pos) = state
            .view
            .pos_of(index)
            .filter(|&sp| state.view.kinds[sp] == RecordKind::Subshell && in_shell(index))
        else {
            break;
        };
        let record = records[sub_pos].as_ref();
        face_chain_dense(
            state.view.ref_at(sub_pos, record, 6),
            |f_pos, face| state.view.ref_at(f_pos, face, 5).is_some_and(in_shell),
            records,
            state,
            &mut out,
        );
        if let Some(next) = state.view.ref_at(sub_pos, record, 4) {
            pending.push(next);
        }
        if let Some(child) = state.view.ref_at(sub_pos, record, 5) {
            pending.push(child);
        }
    }
    out
}

/// Whether `owner` is `shell` or a subshell whose ancestor is `shell`.
fn resolves_to_shell(owner: i64, shell: i64, subshell_shells: &FastMap<i64, i64>) -> bool {
    owner == shell || subshell_shells.get(&owner) == Some(&shell)
}

fn shell_wire_roots_dense(
    shell_pos: usize,
    shell: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    subshell_shells: &FastMap<i64, i64>,
    visited: &mut VisitedMarks,
) -> Vec<i64> {
    let mut out = view
        .ref_at(shell_pos, shell, 6)
        .into_iter()
        .collect::<Vec<_>>();
    let shell_index = view.indices[shell_pos];
    let mut pending = view
        .ref_at(shell_pos, shell, 4)
        .into_iter()
        .collect::<Vec<_>>();
    if pending.is_empty() {
        return out;
    }
    visited.next_epoch();
    while let Some(index) = pending.pop() {
        let Some(sub_pos) = view.pos_of(index).filter(|&sp| {
            view.kinds[sp] == RecordKind::Subshell
                && subshell_shells.get(&index) == Some(&shell_index)
        }) else {
            break;
        };
        if !visited.insert(sub_pos) {
            break;
        }
        let record = records[sub_pos].as_ref();
        if let Some(wire) = view.ref_at(sub_pos, record, 7) {
            out.push(wire);
        }
        if let Some(next) = view.ref_at(sub_pos, record, 4) {
            pending.push(next);
        }
        if let Some(child) = view.ref_at(sub_pos, record, 5) {
            pending.push(child);
        }
    }
    out
}

pub(super) fn shell_chain_dense(
    region_pos: usize,
    region_rec: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &ReachableBits,
    visited: &mut VisitedMarks,
    id_cache: &mut IdCache,
) -> Vec<ShellId> {
    let mut out = Vec::new();
    let mut cur = view.ref_at(region_pos, region_rec, 4);
    let parent_index = view.indices[region_pos];
    visited.next_epoch();
    while let Some(si) = cur {
        let Some(s_pos) = view.pos_of(si) else {
            break;
        };
        if !visited.insert(s_pos) || view.kinds[s_pos] != RecordKind::Shell {
            break;
        }
        let s = records[s_pos].as_ref();
        if view.ref_at(s_pos, s, 7) != Some(parent_index) {
            break;
        }
        if reach.has(s_pos, R_EMITTED_SHELL) {
            out.push(ShellId::from(id_cache.for_pos(s_pos, si)));
        }
        cur = view.ref_at(s_pos, s, 3);
    }
    out
}

pub(super) fn region_chain_dense(
    body_pos: usize,
    body_rec: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    visited: &mut VisitedMarks,
    id_cache: &mut IdCache,
) -> Vec<RegionId> {
    let mut out = Vec::new();
    let mut cur = view.ref_at(body_pos, body_rec, 3);
    let parent_index = view.indices[body_pos];
    visited.next_epoch();
    while let Some(li) = cur {
        let Some(l_pos) = view.pos_of(li) else {
            break;
        };
        if !visited.insert(l_pos) || view.kinds[l_pos] != RecordKind::RegionOrLump {
            break;
        }
        let l = records[l_pos].as_ref();
        if view.ref_at(l_pos, l, 5) != Some(parent_index) {
            break;
        }
        out.push(RegionId::from(id_cache.for_pos(l_pos, li)));
        cur = view.ref_at(l_pos, l, 3);
    }
    out
}

#[cfg(test)]
pub(super) fn subshell_ancestor_shells(
    records: &[impl AsRef<Record>],
    _by_index: &FastMap<i64, &Record>,
) -> Result<FastMap<i64, i64>, cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    Ok(subshell_ancestor_shells_dense(records, &view))
}

#[cfg(test)]
pub(super) fn keep_faces_and_carriers(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    carriers: &mut Carriers,
    reach: &mut super::Reachable,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(Some(inputs.ctx), records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    let mut id_cache = IdCache::new(inputs.format, &view);
    keep_faces_and_carriers_dense(
        inputs,
        out,
        records,
        &view,
        carriers,
        &mut reach_bits,
        &mut id_cache,
    )?;
    reach_bits.sync_to_reachable(&view, reach);
    Ok(())
}

#[cfg(test)]
pub(super) fn walk_reachable_topology(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    carriers: &mut Carriers,
    reach: &mut super::Reachable,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut records_vec: Vec<&Record> = inputs.by_index.values().copied().collect();
    records_vec.sort_unstable_by_key(|r| r.index);
    let view = RecordTableView::new(Some(inputs.ctx), &records_vec)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    walk_reachable_topology_dense(inputs, out, &records_vec, &view, carriers, &mut reach_bits)?;
    reach_bits.sync_to_reachable(&view, reach);
    Ok(())
}

#[cfg(test)]
pub(super) fn collect_wire_topology(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    saved_entity_limit: Option<i64>,
    carriers: &mut Carriers,
    reach: &mut super::Reachable,
) -> Result<WireShellTopology, cadmpeg_core::CodecError> {
    let view = RecordTableView::new(Some(inputs.ctx), records)?;
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(inputs.format, &view);
    let subshells = subshell_ancestor_shells_dense(records, &view);
    let wire = {
        let mut dense = DenseEmit {
            view: &view,
            reach: &mut reach_bits,
            visited: &mut visited,
            id_cache: &mut id_cache,
        };
        collect_wire_topology_dense(
            inputs,
            out,
            records,
            saved_entity_limit,
            &subshells,
            carriers,
            &mut dense,
        )?
    };
    reach_bits.sync_to_reachable(&view, reach);
    Ok(wire)
}

#[cfg(test)]
pub(super) fn keep_wire_edge(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    edge_index: i64,
    carriers: &mut Carriers,
    reach: &mut super::Reachable,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut records_vec: Vec<&Record> = inputs.by_index.values().copied().collect();
    records_vec.sort_unstable_by_key(|r| r.index);
    let view = RecordTableView::new(Some(inputs.ctx), &records_vec)?;
    let Some(edge_pos) = view.pos_of(edge_index) else {
        return Ok(());
    };
    let mut reach_bits = ReachableBits::from_reachable(&view, reach);
    keep_wire_edge_dense(
        inputs,
        out,
        &records_vec,
        &view,
        edge_pos,
        carriers,
        &mut reach_bits,
    )?;
    reach_bits.sync_to_reachable(&view, reach);
    Ok(())
}

#[cfg(test)]
pub(super) fn shell_faces(
    shell: &Record,
    by_index: &FastMap<i64, &Record>,
    subshell_shells: &FastMap<i64, i64>,
    kept: &FastSet<i64>,
    format: IdFormat,
) -> Vec<FaceId> {
    let mut records_vec: Vec<&Record> = by_index.values().copied().collect();
    records_vec.sort_unstable_by_key(|r| r.index);
    let Ok(view) = RecordTableView::new(None, &records_vec) else {
        return Vec::new();
    };
    let mut reach = ReachableBits::new(&view, false);
    for &idx in kept {
        if let Some(p) = view.pos_of(idx) {
            reach.insert(p, R_FACE);
        }
    }
    let Some(shell_pos) = i64::try_from(shell.index).ok().and_then(|i| view.pos_of(i)) else {
        return Vec::new();
    };
    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(format, &view);
    let mut dense = DenseEmit {
        view: &view,
        reach: &mut reach,
        visited: &mut visited,
        id_cache: &mut id_cache,
    };
    shell_faces_dense(shell_pos, shell, &records_vec, subshell_shells, &mut dense)
}

#[cfg(test)]
pub(super) fn shell_wire_roots(
    shell: &Record,
    by_index: &FastMap<i64, &Record>,
    subshell_shells: &FastMap<i64, i64>,
) -> Vec<i64> {
    let mut records_vec: Vec<&Record> = by_index.values().copied().collect();
    records_vec.sort_unstable_by_key(|r| r.index);
    let Ok(view) = RecordTableView::new(None, &records_vec) else {
        return Vec::new();
    };
    let Some(shell_pos) = i64::try_from(shell.index).ok().and_then(|i| view.pos_of(i)) else {
        return Vec::new();
    };
    let mut visited = VisitedMarks::new(&view);
    shell_wire_roots_dense(
        shell_pos,
        shell,
        &records_vec,
        &view,
        subshell_shells,
        &mut visited,
    )
}

#[cfg(test)]
pub(super) fn shell_chain<S: std::hash::BuildHasher>(
    region_rec: &Record,
    by_index: &FastMap<i64, &Record>,
    emitted_shells: &std::collections::HashSet<i64, S>,
    format: IdFormat,
) -> Vec<ShellId> {
    let mut records_vec: Vec<&Record> = by_index.values().copied().collect();
    records_vec.sort_unstable_by_key(|r| r.index);
    let Ok(view) = RecordTableView::new(None, &records_vec) else {
        return Vec::new();
    };
    let mut reach = ReachableBits::new(&view, false);
    for &idx in emitted_shells {
        if let Some(p) = view.pos_of(idx) {
            reach.insert(p, R_EMITTED_SHELL);
        }
    }
    let Some(region_pos) = i64::try_from(region_rec.index)
        .ok()
        .and_then(|i| view.pos_of(i))
    else {
        return Vec::new();
    };
    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(format, &view);
    shell_chain_dense(
        region_pos,
        region_rec,
        &records_vec,
        &view,
        &reach,
        &mut visited,
        &mut id_cache,
    )
}

#[cfg(test)]
pub(super) fn region_chain(
    body_rec: &Record,
    by_index: &FastMap<i64, &Record>,
    format: IdFormat,
) -> Vec<RegionId> {
    let mut records_vec: Vec<&Record> = by_index.values().copied().collect();
    records_vec.sort_unstable_by_key(|r| r.index);
    let Ok(view) = RecordTableView::new(None, &records_vec) else {
        return Vec::new();
    };
    let Some(body_pos) = i64::try_from(body_rec.index)
        .ok()
        .and_then(|i| view.pos_of(i))
    else {
        return Vec::new();
    };
    let mut visited = VisitedMarks::new(&view);
    let mut id_cache = IdCache::new(format, &view);
    region_chain_dense(
        body_pos,
        body_rec,
        &records_vec,
        &view,
        &mut visited,
        &mut id_cache,
    )
}

#[cfg(test)]
mod tests;
