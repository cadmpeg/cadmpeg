// SPDX-License-Identifier: Apache-2.0
//! Walk the reachable topology graph, collect wire and shell chains, and
//! classify edge curve senses.

pub(crate) mod intcurve_recovery;

use super::carrier_order::{surface_chart, CarrierReader, CarrierRecord, UnknownSurfaceFaceStat};
use super::carriers::CarrierDecodes;
use super::dense::{
    DenseEmit, IdCache, ReachableBits, RecordKind, RecordTableView, VisitedMarks,
    FLAG_HAS_BSPLINE_MARKER, FLAG_HAS_SUBTYPE_OPEN, R_COEDGE, R_CURVE, R_CURVE_FORWARD_USE,
    R_CURVE_REVERSED_USE, R_EDGE, R_EMITTED_SHELL, R_FACE, R_INWARD_NORMAL, R_LOOP,
    R_UNDECODED_CARRIER,
};
use super::entity::{self, RecordGraph as _};
use super::records::{MeshSurfaceSentinel, WireMembers, WireSide, WireTopology};
use crate::ids::IdFormat;
use crate::nurbs;
use crate::nurbs::core::SurfaceCacheFit;
use crate::nurbs::support_chart::SupportChart;
use crate::sab::{Record, Token};
use cadmpeg_core::graph::follow;
use cadmpeg_ir::geometry::{
    pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId, VertexId};
use std::ops::ControlFlow;

use intcurve_recovery::EdgeUseContext;

use crate::fast_hash::{FastMap, FastSet};

use super::geometry::{
    coedge_pcurve_ref, decode_curve, decode_surface, sense_at, vertex_point_ref,
};
use super::{count_kind, AsmBrep, Carriers, DecodePurpose, WireShellTopology};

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

#[derive(Clone, Copy)]
pub(super) struct TopologyContext<'a, 'ctx, 'record> {
    pub(super) ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
    #[cfg(test)]
    pub(super) by_index: &'a FastMap<i64, &'record Record>,
    #[cfg(not(test))]
    pub(super) _marker: std::marker::PhantomData<&'record Record>,
    pub(super) token_table: &'a nurbs::toks::SubtypeTable,
    pub(super) shared: Option<&'a super::carriers::StreamCarriers<'a>>,
    pub(super) predecoded: Option<&'a super::predecode::PreDecodedCarriers>,
    pub(super) purpose: DecodePurpose,
    pub(super) format: IdFormat,
}

impl<'a, 'ctx> TopologyContext<'a, 'ctx, '_> {
    fn reader(&self) -> CarrierReader<'a, 'ctx> {
        CarrierReader {
            ctx: self.ctx,
            decodes: CarrierDecodes {
                table: self.token_table,
                shared: self.shared,
            },
            format: self.format,
        }
    }
}

pub(super) fn keep_faces_and_carriers_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
    id_cache: &mut IdCache,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut sentinels: crate::fast_hash::FastSet<_> = out
        .mesh_surface_sentinels
        .iter()
        .filter_map(|s| usize::try_from(s.record_index).ok())
        .collect();
    let TopologyContext {
        ctx,
        predecoded,
        purpose,
        format,
        ..
    } = inputs;
    let reader = inputs.reader();
    let mut decoded = crate::fast_hash::FastSet::default();
    for &pos in &view.faces {
        let r = records[pos].as_ref();
        if r.ref_at(5).is_none() {
            continue;
        }
        let Some(surf_ref) = r.ref_at(7) else {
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
                if let Some(procedural) = reader.decodes.procedural_surface(ctx, &surf_rec.tokens) {
                    let procedural = procedural?;
                    if !carriers.procedural_surface_defs.contains_key(&surf_ref) {
                        out.stats.count_dropped_fields(&procedural);
                    }
                    carriers
                        .procedural_surface_defs
                        .insert(surf_ref, procedural);
                }
            }
            if first_use
                && !carriers.surface_geo.contains_key(&surf_ref)
                && (surf_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) != 0
            {
                let fit = SurfaceCacheFit::OnCache;
                let solved = reader
                    .decodes
                    .surface_cache(ctx, &surf_rec.tokens, fit)
                    .map(cadmpeg_core::error::readable)
                    .transpose()?
                    .flatten();
                if let Some(solved) = solved {
                    carriers.surface_geo.insert(
                        surf_ref,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(solved)),
                    );
                }
            }
            carriers
                .surface_geo
                .entry(surf_ref)
                .or_insert(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: None,
                }));
            reach.mark_surface(surf_pos);
            continue;
        }
        if first_use {
            let surface = CarrierRecord {
                record: surf_rec,
                index: surf_ref,
                kind: surf_kind,
                flags: surf_flags,
            };
            if reader.keep_surface(
                surface,
                predecoded.and_then(|p| p.surfaces.get(&surf_pos)),
                carriers,
                &mut reach.cached_unknown_procedural_surfaces,
                &mut out.stats,
            )? {
                reach.insert(surf_pos, R_UNDECODED_CARRIER);
            }
        }
        if carriers.surface_geo.contains_key(&surf_ref) {
            reach.mark_surface(surf_pos);
        } else {
            reach.mark_unknown_surface(surf_pos);
            reach.insert(surf_pos, R_UNDECODED_CARRIER);
            match UnknownSurfaceFaceStat::of(surf_kind, surf_rec) {
                UnknownSurfaceFaceStat::MeshSentinel => {
                    if !reach.neutral && !reach.unit && sentinels.insert(surf_rec.index) {
                        out.mesh_surface_sentinels.push(MeshSurfaceSentinel {
                            source_namespace:
                                crate::brep::records::identity::NativeRecordNamespace::new(format),
                            surface: SurfaceId::from(id_cache.for_pos(surf_pos, surf_ref)),
                            record_index: entity::native_index(surf_rec)?,
                        });
                    }
                    out.stats.mesh_surface_faces += 1;
                }
                UnknownSurfaceFaceStat::Kind(kind) => {
                    count_kind(&mut out.stats.unknown_surface_kinds, &kind);
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct CoedgeUseRef {
    surface: Option<i64>,
    pcurve: Option<i64>,
}

struct FaceWalkState<'a> {
    view: &'a RecordTableView,
    carriers: &'a mut Carriers,
    reach: &'a mut ReachableBits,
    edge_coedge_uses: &'a mut crate::fast_hash::FastMap<i64, Vec<CoedgeUseRef>>,
    pending_intcurve_edges: &'a mut std::collections::BTreeMap<i64, Vec<i64>>,
}

pub(super) enum FaceLink<'r> {
    Loop(i64, &'r Record),
    Coedge(i64, &'r Record),
    MismatchedCoedge(i64),
}

pub(super) fn walk_face_coedges<'r, E>(
    face_index: i64,
    face: &Record,
    record_of: impl Fn(i64) -> Option<&'r Record>,
    kind_of: impl Fn(i64) -> Option<RecordKind>,
    mut visit: impl FnMut(FaceLink<'r>) -> Result<bool, E>,
) -> Result<(), E> {
    let mut loop_ref = face.ref_at(4);
    while let Some(li) = loop_ref {
        if kind_of(li) != Some(RecordKind::Loop) {
            break;
        }
        let Some(lp) = record_of(li).filter(|lp| lp.ref_at(5) == Some(face_index)) else {
            break;
        };
        if !visit(FaceLink::Loop(li, lp))? {
            break;
        }
        if let Some(first_ce) = lp.ref_at(4) {
            let mut ce_ref = Some(first_ce);
            while let Some(ci) = ce_ref {
                if !kind_of(ci).is_some_and(RecordKind::is_coedge) {
                    break;
                }
                let Some(ce) = record_of(ci) else {
                    break;
                };
                let link = if ce.ref_at(8) == Some(li) {
                    FaceLink::Coedge(ci, ce)
                } else {
                    FaceLink::MismatchedCoedge(ci)
                };
                let stop = matches!(link, FaceLink::MismatchedCoedge(..));
                if !visit(link)? || stop {
                    break;
                }
                ce_ref = ce.ref_at(3);
                if ce_ref == Some(first_ce) {
                    break;
                }
            }
        }
        loop_ref = lp.ref_at(3);
    }
    Ok(())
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
        predecoded,
        purpose,
        ..
    } = inputs;
    let reader = inputs.reader();
    let face = records[face_pos].as_ref();
    let face_index = view.indices[face_pos];
    let mut face_chart: Option<Option<SupportChart>> = None;
    walk_face_coedges(
        face_index,
        face,
        |idx| view.pos_of(idx).map(|p| records[p].as_ref()),
        |idx| view.pos_of(idx).map(|p| view.kinds[p]),
        |entry| match entry {
            FaceLink::Loop(li, _) => Ok(view
                .pos_of(li)
                .is_some_and(|lp_pos| reach.mark_loop(lp_pos))),
            FaceLink::MismatchedCoedge(ci) => {
                if purpose != DecodePurpose::History {
                    if let Some(ce_pos) = view.pos_of(ci) {
                        reach.insert(
                            view.canon_pos(ce_pos),
                            super::dense::R_COEDGE_OWNER_MISMATCH,
                        );
                    }
                }
                Ok(false)
            }
            FaceLink::Coedge(ci, ce) => {
                let Some(ce_pos) = view.pos_of(ci) else {
                    return Ok(false);
                };
                if !reach.mark_coedge(ce_pos) {
                    return Ok(false);
                }
                if let Some(pc) = coedge_pcurve_ref(ce) {
                    if let Some(pc_pos) = view.pos_of(pc) {
                        if purpose == DecodePurpose::History {
                            carriers
                                .pcurve_geo
                                .entry(super::PcurveRecordIndex(pc))
                                .or_insert(PcurveGeometry::Line(
                                    cadmpeg_ir::geometry::pcurve::LinePcurve::U_AXIS,
                                ));
                            reach.mark_pcurve(pc_pos);
                        } else {
                            let prec = records[pc_pos].as_ref();
                            let graph = entity::TableGraph {
                                records,
                                view,
                                reach,
                            };
                            let edge = ce.ref_at(6).and_then(|ei| graph.record(ei));
                            let decoded = reader.pcurve_use(
                                &graph,
                                prec,
                                (edge, sense_at(ce, 7)),
                                || {
                                    *face_chart.get_or_insert_with(|| {
                                        surface_chart(face.ref_at(7).and_then(|s| graph.record(s)))
                                    })
                                },
                                |reference, selector| {
                                    let position = view.pos_of(reference)?;
                                    predecoded?.pcurves.get(&(position, selector))
                                },
                            )?;
                            if let Some((decoded, parameter_range, interval_fallback)) = decoded {
                                out.stats.record_pcurve_interval_fallback(interval_fallback);
                                carriers.pcurve_geo.insert(
                                    super::PcurveRecordIndex(pc),
                                    PcurveGeometry::Nurbs { nurbs: decoded },
                                );
                                carriers
                                    .pcurve_parameter_ranges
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
                if let Some(ei) = ce.ref_at(6) {
                    if let Some(e_pos) = view.pos_of(ei) {
                        if view.kinds[e_pos].is_edge() {
                            let edge = records[e_pos].as_ref();
                            let curve_ref = edge.ref_at(8);
                            let curve_pos = curve_ref.and_then(|cv| view.pos_of(cv));
                            let curve_known =
                                curve_ref.is_some_and(|cv| carriers.curve_geo.contains_key(&cv));
                            if purpose != DecodePurpose::History
                                && !curve_known
                                && curve_pos.is_some_and(|cp| !view.kinds[cp].is_analytic_curve())
                            {
                                edge_coedge_uses.entry(ei).or_default().push(CoedgeUseRef {
                                    surface: face.ref_at(7),
                                    pcurve: coedge_pcurve_ref(ce),
                                });
                            }
                            if reach.mark_edge(e_pos) {
                                mark_edge_ends(records, view, e_pos, reach);
                                match curve_ref {
                                    Some(_) if curve_known => {
                                        if let Some(c_pos) = curve_pos {
                                            reach.mark_curve(c_pos);
                                        }
                                    }
                                    Some(cv) if pending_intcurve_edges.contains_key(&cv) => {
                                        pending_intcurve_edges.entry(cv).or_default().push(ei);
                                    }
                                    Some(cv) => {
                                        if let Some(c_pos) = curve_pos {
                                            let crec = records[c_pos].as_ref();
                                            if keep_edge_curve(
                                                inputs,
                                                view,
                                                (crec, c_pos),
                                                cv,
                                                carriers,
                                                &mut out.stats,
                                            )? {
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
                Ok(true)
            }
        },
    )
}

pub(super) fn walk_reachable_topology_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut edge_coedge_uses: crate::fast_hash::FastMap<i64, Vec<CoedgeUseRef>> =
        crate::fast_hash::FastMap::default();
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

    let mut jobs = Vec::with_capacity(pending_intcurve_edges.len());
    for (cv, edge_indices) in pending_intcurve_edges {
        let Some(c_pos) = view.pos_of(cv) else {
            continue;
        };
        let mut uses = Vec::with_capacity(edge_indices.len());
        for ei in edge_indices {
            let Some(e_pos) = view.pos_of(ei) else {
                continue;
            };
            let edge = records[e_pos].as_ref();
            let mut context =
                EdgeUseContext::of(edge, |idx| view.pos_of(idx).map(|p| records[p].as_ref()));
            for &CoedgeUseRef { surface, pcurve } in edge_coedge_uses.get(&ei).into_iter().flatten()
            {
                let Some(surface) = surface else {
                    continue;
                };
                let pcurve = pcurve
                    .and_then(|pcurve| carriers.pcurve_geo.get(&super::PcurveRecordIndex(pcurve)));
                context.add_surface(
                    surface,
                    match pcurve {
                        Some(PcurveGeometry::Nurbs { nurbs }) => Some(nurbs),
                        _ => None,
                    },
                );
            }
            uses.push(context);
        }
        jobs.push((cv, c_pos, uses));
    }

    if inputs.shared.is_none() && workers > 1 && jobs.len() >= 2 {
        let refs: Vec<&Record> = records.iter().map(AsRef::as_ref).collect();
        let surface_geo = &carriers.surface_geo;
        let procedural_surface_defs = &carriers.procedural_surface_defs;
        let token_table = inputs.token_table;
        let format = inputs.format;
        let forks = inputs
            .ctx
            .fork_each(workers, &jobs, |local, &(_, c_pos, ref uses)| {
                if local.resource_refusal().is_some() {
                    return None;
                }
                let reader = CarrierReader {
                    ctx: local,
                    decodes: CarrierDecodes {
                        table: token_table,
                        shared: None,
                    },
                    format,
                };
                Some(reader.recover_curve_with_blends(
                    refs[c_pos],
                    |surface| surface_geo.get(&surface),
                    |surface| procedural_surface_defs.get(&surface),
                    uses,
                ))
            });
        let mut forks = forks.into_iter();
        let mut serial = false;
        for (cv, c_pos, uses) in jobs {
            let crec = records[c_pos].as_ref();
            let recovered = if !serial {
                match forks.next() {
                    Some(fork) if inputs.ctx.commit_fork(&fork) => fork.value?,
                    _ => {
                        serial = true;
                        inputs.reader().recover_curve_with_blends(
                            crec,
                            |surface| carriers.surface_geo.get(&surface),
                            |surface| carriers.procedural_surface_defs.get(&surface),
                            &uses,
                        )?
                    }
                }
            } else {
                inputs.reader().recover_curve_with_blends(
                    crec,
                    |surface| carriers.surface_geo.get(&surface),
                    |surface| carriers.procedural_surface_defs.get(&surface),
                    &uses,
                )?
            };
            apply_recovered_curve((cv, crec, c_pos), recovered, carriers, out, reach);
        }
    } else {
        for (cv, c_pos, uses) in jobs {
            let crec = records[c_pos].as_ref();
            keep_recovered_curve(inputs, (crec, c_pos), cv, &uses, carriers, out, reach)?;
        }
    }
    Ok(())
}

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
        id_cache,
        ..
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
        let shell_index = view.indices[shell_pos];
        let mut wire_guard = FastSet::default();
        let mut shell_edges = FastSet::default();
        let mut shell_vertices = FastSet::default();
        for root in shell_wire_roots_dense(shell_pos, shell, records, view, subshell_shells, reach)
        {
            let mut wire_ref = Some(root);
            while let Some(wire_index) = wire_ref {
                if !wire_guard.insert(wire_index) {
                    break;
                }
                let Some(w_pos) = view.pos_of(wire_index).filter(|&wp| {
                    view.kinds[wp] == RecordKind::Wire
                        && records[wp].as_ref().ref_at(5).is_some_and(|owner| {
                            resolves_to_shell(owner, shell_index, subshell_shells)
                        })
                }) else {
                    break;
                };
                let wire = records[w_pos].as_ref();
                reach.insert(view.canon_pos(w_pos), super::dense::R_CONSUMED_TOPOLOGY);
                let side = match wire.chunk(7) {
                    Some(Token::True) => Some(WireSide::In),
                    Some(Token::False) => Some(WireSide::Out),
                    _ => None,
                };
                let mut wire_edges = Vec::new();
                let mut wire_edge_set = FastSet::default();
                if let Some(first_coedge) = wire.ref_at(4) {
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
                        if let Some(edge_index) = coedge.ref_at(6) {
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
                                reach.insert(
                                    view.canon_pos(ce_pos),
                                    super::dense::R_CONSUMED_TOPOLOGY,
                                );
                                keep_wire_edge_dense(
                                    inputs, out, records, view, e_pos, carriers, reach,
                                )?;
                            }
                        }
                        coedge_ref = coedge.ref_at(3);
                        if coedge_ref == Some(first_coedge) {
                            break;
                        }
                    }
                }
                let free_vertex = if wire.ref_at(4).is_none() {
                    wire.ref_at(6).filter(|&vertex| {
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
                if let Some(side) = side.filter(|_| !reach.neutral && !reach.unit) {
                    out.wire_topologies.push(WireTopology {
                        source_namespace:
                            crate::brep::records::identity::NativeRecordNamespace::new(format),
                        shell: ShellId::from(
                            id_cache.for_pos(view.canon_pos(shell_pos), shell_index),
                        ),
                        record_index: entity::native_index(wire)?,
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
                wire_ref = wire.ref_at(3);
            }
        }
    }
    Ok(WireShellTopology {
        wire_edges_by_shell,
        free_vertices_by_shell,
        saved_free_edges,
    })
}

fn mark_edge_ends(
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    edge_pos: usize,
    reach: &mut ReachableBits,
) {
    let edge = records[edge_pos].as_ref();
    for slot in [3usize, 5] {
        let Some(vertex_pos) = edge
            .ref_at(slot)
            .and_then(|vertex| view.pos_of(vertex))
            .filter(|&pos| view.kinds[pos].is_vertex())
        else {
            continue;
        };
        reach.mark_vertex(vertex_pos);
        if let Some(point_pos) =
            vertex_point_ref(records[vertex_pos].as_ref()).and_then(|point| view.pos_of(point))
        {
            reach.mark_point(point_pos);
        }
    }
}

fn keep_edge_curve(
    inputs: TopologyContext<'_, '_, '_>,
    view: &RecordTableView,
    (record, pos): (&Record, usize),
    index: i64,
    carriers: &mut Carriers,
    stats: &mut super::Stats,
) -> Result<bool, cadmpeg_core::CodecError> {
    let curve = CarrierRecord {
        record,
        index,
        kind: view.kinds[pos],
        flags: view.flags[pos],
    };
    let pre = inputs.predecoded.and_then(|pre| pre.curves.get(&pos));
    if inputs.reader().keep_curve(curve, pre, carriers, stats)? {
        return Ok(true);
    }
    if inputs.purpose != DecodePurpose::History {
        return Ok(false);
    }
    carriers.curve_geo.insert(
        index,
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    );
    Ok(true)
}

fn apply_recovered_curve(
    (index, record, pos): (i64, &Record, usize),
    recovered: Option<intcurve_recovery::RecoveredCurve>,
    carriers: &mut Carriers,
    out: &mut AsmBrep,
    reach: &mut ReachableBits,
) {
    let Some(recovered) = recovered else {
        count_kind(&mut out.stats.procedural_curve_kinds, record.head());
        reach.insert(pos, R_UNDECODED_CARRIER);
        return;
    };
    recovered.count_in(&mut out.stats);
    if let Some(max_residual) = recovered.max_residual {
        reach
            .approximated_procedural_curves
            .insert(index, max_residual);
    }
    carriers.curve_geo.insert(
        index,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(recovered.curve)),
    );
    carriers.computed_shapes.insert(index);
    reach.mark_curve(pos);
}

fn keep_recovered_curve(
    inputs: TopologyContext<'_, '_, '_>,
    (record, pos): (&Record, usize),
    index: i64,
    uses: &[EdgeUseContext],
    carriers: &mut Carriers,
    out: &mut AsmBrep,
    reach: &mut ReachableBits,
) -> Result<(), cadmpeg_core::CodecError> {
    let recovered = inputs.reader().recover_curve_with_blends(
        record,
        |surface| carriers.surface_geo.get(&surface),
        |surface| carriers.procedural_surface_defs.get(&surface),
        uses,
    )?;
    apply_recovered_curve((index, record, pos), recovered, carriers, out, reach);
    Ok(())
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
    if !view.kinds[edge_pos].is_edge() || !reach.mark_edge(view.canon_pos(edge_pos)) {
        return Ok(());
    }
    mark_edge_ends(records, view, edge_pos, reach);
    let edge = records[edge_pos].as_ref();
    let Some(curve_index) = edge.ref_at(8) else {
        return Ok(());
    };
    let known = carriers.curve_geo.contains_key(&curve_index);
    let Some(c_pos) = view.pos_of(curve_index) else {
        if !known {
            count_kind(&mut out.stats.procedural_curve_kinds, "dangling-reference");
        }
        return Ok(());
    };
    let curve = (records[c_pos].as_ref(), c_pos);
    if known || keep_edge_curve(inputs, view, curve, curve_index, carriers, &mut out.stats)? {
        reach.mark_curve(c_pos);
        return Ok(());
    }
    let uses = [EdgeUseContext::of(edge, |idx| {
        view.pos_of(idx).map(|p| records[p].as_ref())
    })];
    keep_recovered_curve(inputs, curve, curve_index, &uses, carriers, out, reach)
}

pub(super) fn classify_edge_curve_senses_dense(
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &mut ReachableBits,
) {
    for &pos in &view.edges {
        let edge = records[pos].as_ref();
        let Some(curve) = edge.ref_at(8) else {
            continue;
        };
        let Some(c_pos) = view.pos_of(curve) else {
            continue;
        };
        if !reach.has(c_pos, R_CURVE) {
            continue;
        }
        let flag = match sense_at(edge, 9) {
            cadmpeg_ir::topology::Sense::Reversed => R_CURVE_REVERSED_USE,
            cadmpeg_ir::topology::Sense::Forward => R_CURVE_FORWARD_USE,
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
    let Some(first) = loop_rec.ref_at(4) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(4);
    let parent_index = view.indices[loop_pos];
    visited.next_epoch();
    sibling_chain_dense(
        Some(first),
        RecordKind::is_coedge,
        |pos, coedge| reach.has(pos, R_COEDGE) && coedge.ref_at(8) == Some(parent_index),
        records,
        view,
        visited,
        |pos, index| out.push(CoedgeId::from(id_cache.for_pos(pos, index))),
    );
    out
}

pub(super) fn sibling_chain_dense(
    first: Option<i64>,
    kind_ok: impl Fn(RecordKind) -> bool,
    owned: impl Fn(usize, &Record) -> bool,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    visited: &mut VisitedMarks,
    mut member: impl FnMut(usize, i64),
) {
    let mut cur = first;
    while let Some(index) = cur {
        let Some(pos) = view.pos_of(index) else {
            break;
        };
        if !visited.insert(pos) || !kind_ok(view.kinds[pos]) {
            break;
        }
        let record = records[pos].as_ref();
        if !owned(pos, record) {
            break;
        }
        member(pos, index);
        cur = record.ref_at(3);
    }
}

fn owned_id_chain_dense<Id: From<cadmpeg_ir::ids::Identity>>(
    (parent_pos, parent): (usize, &Record),
    (head_at, kind, owner_at): (usize, RecordKind, usize),
    reach: Option<(&ReachableBits, u32)>,
    (records, view): (&[impl AsRef<Record>], &RecordTableView),
    visited: &mut VisitedMarks,
    id_cache: &mut IdCache,
) -> Vec<Id> {
    let first = parent.ref_at(head_at);
    let mut out = Vec::with_capacity(usize::from(first.is_some()));
    let parent_index = view.indices[parent_pos];
    visited.next_epoch();
    sibling_chain_dense(
        first,
        |found| found == kind,
        |_, record| record.ref_at(owner_at) == Some(parent_index),
        records,
        view,
        visited,
        |pos, index| {
            if reach.is_none_or(|(bits, flag)| bits.has(pos, flag)) {
                out.push(Id::from(id_cache.for_pos(pos, index)));
            }
        },
    );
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
    owned_id_chain_dense(
        (face_pos, face_rec),
        (4, RecordKind::Loop, 5),
        Some((reach, R_LOOP)),
        (records, view),
        visited,
        id_cache,
    )
}

fn face_chain_dense(
    first: Option<i64>,
    owned: impl Fn(&Record) -> bool,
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
    sibling_chain_dense(
        first,
        |kind| kind == RecordKind::Face,
        |_, face| owned(face),
        records,
        view,
        visited,
        |pos, index| {
            if reach.has(pos, R_FACE) {
                out.push(FaceId::from(id_cache.for_pos(pos, index)));
            }
        },
    );
}

pub(super) fn subshell_ancestor_shells_dense(
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
) -> FastMap<i64, i64> {
    if view.subshells.is_empty() {
        return FastMap::default();
    }
    let mut known = FastMap::default();
    let shells = view.subshells.iter().filter_map(|&subshell| {
        let shell = follow(subshell, &mut known, |pos| {
            let owner = records[pos].as_ref().ref_at(3);
            let Some((owner, parent)) = owner.and_then(|owner| Some((owner, view.pos_of(owner)?)))
            else {
                return ControlFlow::Break(None);
            };
            match view.kinds[parent] {
                RecordKind::Shell => ControlFlow::Break(Some(owner)),
                RecordKind::Subshell => ControlFlow::Continue(parent),
                _ => ControlFlow::Break(None),
            }
        })?;
        Some((view.indices[subshell], shell))
    });
    shells.collect()
}

/// Walk the subshells of a shell from its first one. `visit` reads one
/// subshell and gives its next sibling and its first child, or `None` for an
/// index that is no subshell of the shell. The walk ends there, and at an index
/// that it reaches again.
pub(super) fn walk_subshells(
    first: Option<i64>,
    mut visit: impl FnMut(i64) -> Option<[Option<i64>; 2]>,
) {
    let mut pending = Vec::from_iter(first);
    let mut seen = FastSet::default();
    while let Some(index) = pending.pop() {
        if !seen.insert(index) {
            return;
        }
        let Some(links) = visit(index) else {
            return;
        };
        pending.extend(links.into_iter().flatten());
    }
}

fn walk_subshells_dense(
    (shell_pos, shell): (usize, &Record),
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    subshell_shells: &FastMap<i64, i64>,
    mut visit: impl FnMut(usize, &Record),
) {
    let shell_index = view.indices[shell_pos];
    walk_subshells(shell.ref_at(4), |index| {
        let pos = view.pos_of(index).filter(|&pos| {
            view.kinds[pos] == RecordKind::Subshell
                && subshell_shells.get(&index) == Some(&shell_index)
        })?;
        let subshell = records[pos].as_ref();
        visit(pos, subshell);
        Some([4, 5].map(|slot| subshell.ref_at(slot)))
    });
}

pub(super) fn shell_faces_dense(
    shell_pos: usize,
    shell: &Record,
    records: &[impl AsRef<Record>],
    subshell_shells: &FastMap<i64, i64>,
    state: &mut DenseEmit<'_>,
) -> Vec<FaceId> {
    let mut out = Vec::new();
    let view = state.view;
    let shell_index = view.indices[shell_pos];
    let in_shell = |owner: i64| resolves_to_shell(owner, shell_index, subshell_shells);
    state.visited.next_epoch();
    face_chain_dense(
        shell.ref_at(5),
        |face| face.ref_at(5) == Some(shell_index),
        records,
        state,
        &mut out,
    );
    let shell = (shell_pos, shell);
    walk_subshells_dense(shell, records, view, subshell_shells, |pos, subshell| {
        state
            .reach
            .insert(view.canon_pos(pos), super::dense::R_CONSUMED_TOPOLOGY);
        face_chain_dense(
            subshell.ref_at(6),
            |face| face.ref_at(5).is_some_and(in_shell),
            records,
            state,
            &mut out,
        );
    });
    out
}

fn resolves_to_shell(owner: i64, shell: i64, subshell_shells: &FastMap<i64, i64>) -> bool {
    owner == shell || subshell_shells.get(&owner) == Some(&shell)
}

fn shell_wire_roots_dense(
    shell_pos: usize,
    shell: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    subshell_shells: &FastMap<i64, i64>,
    reach: &mut ReachableBits,
) -> Vec<i64> {
    let mut out = Vec::from_iter(shell.ref_at(6));
    let shell = (shell_pos, shell);
    walk_subshells_dense(shell, records, view, subshell_shells, |pos, subshell| {
        reach.insert(view.canon_pos(pos), super::dense::R_CONSUMED_TOPOLOGY);
        out.extend(subshell.ref_at(7));
    });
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
    owned_id_chain_dense(
        (region_pos, region_rec),
        (4, RecordKind::Shell, 7),
        Some((reach, R_EMITTED_SHELL)),
        (records, view),
        visited,
        id_cache,
    )
}

pub(super) fn region_chain_dense(
    body_pos: usize,
    body_rec: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    visited: &mut VisitedMarks,
    id_cache: &mut IdCache,
) -> Vec<RegionId> {
    owned_id_chain_dense(
        (body_pos, body_rec),
        (3, RecordKind::RegionOrLump, 5),
        None,
        (records, view),
        visited,
        id_cache,
    )
}

#[cfg(test)]
fn records_by_index<'a>(by_index: &FastMap<i64, &'a Record>) -> Vec<&'a Record> {
    let mut records: Vec<&Record> = by_index.values().copied().collect();
    records.sort_unstable_by_key(|r| r.index);
    records
}

#[cfg(test)]
fn pos_of_record(view: &RecordTableView, record: &Record) -> Option<usize> {
    i64::try_from(record.index)
        .ok()
        .and_then(|index| view.pos_of(index))
}

#[cfg(test)]
fn reach_with(
    view: &RecordTableView,
    indices: impl Iterator<Item = i64>,
    bit: u32,
) -> ReachableBits {
    let mut reach = ReachableBits::new(view, false);
    for index in indices {
        if let Some(pos) = view.pos_of(index) {
            reach.insert(pos, bit);
        }
    }
    reach
}

#[cfg(test)]
pub(super) fn subshell_ancestor_shells(
    records: &[impl AsRef<Record>],
    _by_index: &FastMap<i64, &Record>,
) -> Result<FastMap<i64, i64>, cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    Ok(subshell_ancestor_shells_dense(records, &view))
}

/// Run one dense step on the reached indices of `reach`, and add what the step
/// reaches to it.
#[cfg(test)]
fn on_sparse_reach<T>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    reach: &mut super::Reachable,
    step: impl FnOnce(&RecordTableView, &mut ReachableBits) -> Result<T, cadmpeg_core::CodecError>,
) -> Result<T, cadmpeg_core::CodecError> {
    let view = RecordTableView::new(Some(ctx), records)?;
    let mut bits = ReachableBits::from_reachable(&view, reach);
    let result = step(&view, &mut bits)?;
    bits.sync_to_reachable(&view, reach);
    Ok(result)
}

#[cfg(test)]
pub(super) fn keep_faces_and_carriers(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    carriers: &mut Carriers,
    reach: &mut super::Reachable,
) -> Result<(), cadmpeg_core::CodecError> {
    on_sparse_reach(inputs.ctx, records, reach, |view, bits| {
        let mut id_cache = IdCache::new(inputs.format, view);
        keep_faces_and_carriers_dense(inputs, out, records, view, carriers, bits, &mut id_cache)
    })
}

#[cfg(test)]
pub(super) fn walk_reachable_topology(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    carriers: &mut Carriers,
    reach: &mut super::Reachable,
) -> Result<(), cadmpeg_core::CodecError> {
    let records = records_by_index(inputs.by_index);
    on_sparse_reach(inputs.ctx, &records, reach, |view, bits| {
        walk_reachable_topology_dense(inputs, out, &records, view, carriers, bits, 1)
    })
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
    on_sparse_reach(inputs.ctx, records, reach, |view, bits| {
        let subshells = subshell_ancestor_shells_dense(records, view);
        let mut dense = DenseEmit {
            view,
            reach: bits,
            visited: &mut VisitedMarks::new(view),
            id_cache: &mut IdCache::new(inputs.format, view),
        };
        collect_wire_topology_dense(
            inputs,
            out,
            records,
            saved_entity_limit,
            &subshells,
            carriers,
            &mut dense,
        )
    })
}

#[cfg(test)]
pub(super) fn keep_wire_edge(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    edge_index: i64,
    carriers: &mut Carriers,
    reach: &mut super::Reachable,
) -> Result<(), cadmpeg_core::CodecError> {
    let records = records_by_index(inputs.by_index);
    on_sparse_reach(inputs.ctx, &records, reach, |view, bits| {
        match view.pos_of(edge_index) {
            Some(edge) => keep_wire_edge_dense(inputs, out, &records, view, edge, carriers, bits),
            None => Ok(()),
        }
    })
}

#[cfg(test)]
pub(super) fn shell_faces(
    shell: &Record,
    by_index: &FastMap<i64, &Record>,
    subshell_shells: &FastMap<i64, i64>,
    kept: &FastSet<i64>,
    format: IdFormat,
) -> Vec<FaceId> {
    let records_vec = records_by_index(by_index);
    let Ok(view) = RecordTableView::new(None, &records_vec) else {
        return Vec::new();
    };
    let mut reach = reach_with(&view, kept.iter().copied(), R_FACE);
    let Some(shell_pos) = pos_of_record(&view, shell) else {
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
pub(super) fn shell_chain<S: std::hash::BuildHasher>(
    region_rec: &Record,
    by_index: &FastMap<i64, &Record>,
    emitted_shells: &std::collections::HashSet<i64, S>,
    format: IdFormat,
) -> Vec<ShellId> {
    let records_vec = records_by_index(by_index);
    let Ok(view) = RecordTableView::new(None, &records_vec) else {
        return Vec::new();
    };
    let reach = reach_with(&view, emitted_shells.iter().copied(), R_EMITTED_SHELL);
    let Some(region_pos) = pos_of_record(&view, region_rec) else {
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
    let records_vec = records_by_index(by_index);
    let Ok(view) = RecordTableView::new(None, &records_vec) else {
        return Vec::new();
    };
    let Some(body_pos) = pos_of_record(&view, body_rec) else {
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
