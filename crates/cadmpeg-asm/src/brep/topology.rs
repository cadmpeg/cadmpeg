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
    pub(super) purpose: DecodePurpose,
    pub(super) format: IdFormat,
}

/// Pass 2 (faces): keep every face whose surface reference resolves, decoding
/// or classifying its carrier and recording surface reachability.
#[cfg(test)]
pub(super) fn keep_faces_and_carriers_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
    id_cache: &mut IdCache,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut state = DenseWalkState {
        view,
        carriers,
        reach,
    };
    keep_faces_and_carriers_dense_with_workers(inputs, out, records, &mut state, id_cache, 1)
}

const SURF_UNPROJECTED_FIELDS: u8 = 1 << 0;
const SURF_NURBS: u8 = 1 << 1;
const SURF_UNTYPED_SPLINE: u8 = 1 << 2;
const SURF_UNDECODED: u8 = 1 << 3;

struct SurfaceDecodeOutcome {
    surf_pos: usize,
    surf_ref: i64,
    procedural: Option<crate::nurbs::proc_surface::DecodedProceduralSurface>,
    geometry: Option<SurfaceGeometry>,
    untyped_fit_tol: Option<f64>,
    flags: u8,
}

fn decode_surface_carrier(
    inputs: TopologyContext<'_, '_, '_>,
    use_shared: bool,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    surf_pos: usize,
    surf_ref: i64,
    already_has_geo: bool,
) -> Result<SurfaceDecodeOutcome, cadmpeg_core::CodecError> {
    let TopologyContext {
        ctx,
        token_table,
        shared,
        format,
        ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared: if use_shared { shared } else { None },
    };
    let surf_rec = records[surf_pos].as_ref();
    let surf_kind = view.kinds[surf_pos];
    let surf_flags = view.flags[surf_pos];
    let mut procedural = None;
    let mut geometry = None;
    let mut untyped_fit_tol = None;
    let mut flags = 0_u8;

    if (surf_flags & FLAG_HAS_SUBTYPE_OPEN) == 0 {
        let _depth = ctx.enter_nested("resolve ASM procedural surface reference")?;
    } else if let Some(decoded) = decodes.procedural_surface(ctx, &surf_rec.tokens) {
        let decoded = decoded?;
        if decoded.has_unprojected_native_fields() {
            flags |= SURF_UNPROJECTED_FIELDS;
        }
        procedural = Some(decoded);
    }
    if let Some(decoded) = &procedural {
        if let Some(analytic) = analytic_procedural_surface(decoded.definition()) {
            geometry = Some(analytic);
        }
    }
    let exact_cacheless_construction = procedural.as_ref().is_some_and(|decoded| {
        decoded.cache_fit_tolerance().is_none()
            && procedural_surface_definition_is_exact_carrier(decoded.definition())
    });
    if !exact_cacheless_construction
        && !already_has_geo
        && geometry.is_none()
        && (surf_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) != 0
    {
        let untyped = surf_kind == RecordKind::Spline && procedural.is_none();
        let cache = if untyped {
            decodes.untyped_surface_cache(ctx, &surf_rec.tokens)
        } else {
            decodes.surface_cache(ctx, &surf_rec.tokens)
        };
        if let Some(ns) = cache {
            geometry = Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ns?)));
            if untyped {
                flags |= SURF_UNTYPED_SPLINE;
                untyped_fit_tol = nurbs::core::surface_cache_fit_tolerance_resolving_refs(
                    &surf_rec.tokens,
                    token_table,
                );
            }
            flags |= SURF_NURBS;
        }
    }
    if !already_has_geo && geometry.is_none() {
        if let Some(decoded) = &procedural {
            let construction_is_exact_carrier =
                procedural_surface_definition_is_exact_carrier(decoded.definition());
            geometry = Some(if construction_is_exact_carrier {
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
            });
            if !construction_is_exact_carrier {
                flags |= SURF_UNDECODED;
            }
        }
    }

    Ok(SurfaceDecodeOutcome {
        surf_pos,
        surf_ref,
        procedural,
        geometry,
        untyped_fit_tol,
        flags,
    })
}

fn apply_surface_outcome(
    outcome: SurfaceDecodeOutcome,
    out: &mut AsmBrep,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
) {
    let SurfaceDecodeOutcome {
        surf_pos,
        surf_ref,
        procedural,
        geometry,
        untyped_fit_tol,
        flags,
    } = outcome;
    if let Some(procedural) = procedural {
        if (flags & SURF_UNPROJECTED_FIELDS) != 0
            && !carriers.procedural_surface_defs.contains_key(&surf_ref)
        {
            count_kind(
                &mut out.stats.other_record_kinds,
                "procedural-surface-fields-unprojected",
            );
        }
        carriers
            .procedural_surface_defs
            .insert(surf_ref, procedural);
    }
    if let Some(geometry) = geometry {
        carriers.surface_geo.insert(surf_ref, geometry);
    }
    if (flags & SURF_UNTYPED_SPLINE) != 0 {
        reach
            .cached_unknown_procedural_surfaces
            .insert(surf_ref, untyped_fit_tol);
        count_kind(
            &mut out.stats.other_record_kinds,
            "cached-procedural-surface-untyped",
        );
    }
    if (flags & SURF_NURBS) != 0 {
        out.stats.nurbs_surfaces += 1;
    }
    if (flags & SURF_UNDECODED) != 0 {
        reach.insert(surf_pos, R_UNDECODED_CARRIER);
    }
}

fn finish_face_surface(
    (surf_pos, surf_ref): (usize, i64),
    out: &mut AsmBrep,
    records: &[impl AsRef<Record>],
    state: &mut DenseWalkState<'_>,
    id_cache: &mut IdCache,
    format: IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let DenseWalkState {
        view,
        carriers,
        reach,
    } = state;
    let surf_rec = records[surf_pos].as_ref();
    let surf_kind = view.kinds[surf_pos];
    if carriers.surface_geo.contains_key(&surf_ref) {
        reach.mark_surface(surf_pos);
    } else {
        reach.mark_unknown_surface(surf_pos);
        reach.insert(surf_pos, R_UNDECODED_CARRIER);
        if surf_kind == RecordKind::MeshSurface && surf_rec.chunks().next().is_none() {
            if !reach.neutral
                && !out.mesh_surface_sentinels.iter().any(|sentinel| {
                    usize::try_from(sentinel.record_index).ok() == Some(surf_rec.index)
                })
            {
                out.mesh_surface_sentinels.push(MeshSurfaceSentinel {
                    source_namespace: crate::brep::records::identity::NativeRecordNamespace::new(
                        format,
                    ),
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
    Ok(())
}

pub(super) struct DenseWalkState<'a> {
    pub(super) view: &'a RecordTableView,
    pub(super) carriers: &'a mut Carriers,
    pub(super) reach: &'a mut ReachableBits,
}

/// Pass 2 (faces): keep every face whose surface reference resolves, decoding
/// or classifying its carrier and recording surface reachability, parallelizing
/// spline/procedural surface carrier decodes when `workers > 1`.
pub(super) fn keep_faces_and_carriers_dense_with_workers(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    state: &mut DenseWalkState<'_>,
    id_cache: &mut IdCache,
    workers: usize,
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

    if workers > 1
        && purpose != DecodePurpose::History
        && cadmpeg_core::parallelism::available_helpers() >= 1
    {
        let mut face_entries: Vec<(usize, i64)> = Vec::with_capacity(state.view.faces.len());
        let mut seen = vec![false; state.view.indices.len()];
        let mut unique_surfs: Vec<(usize, i64, bool)> = Vec::new();
        for &pos in &state.view.faces {
            let r = records[pos].as_ref();
            out.mark(super::units::Pass::Faces, r.index);
            if state.view.ref_at(pos, r, 5).is_none() {
                continue;
            }
            let Some(surf_ref) = state.view.ref_at(pos, r, 7) else {
                count_kind(&mut out.stats.missing_face_surface_kinds, "null-reference");
                continue;
            };
            let Some(surf_pos) = state.view.pos_of(surf_ref) else {
                count_kind(
                    &mut out.stats.missing_face_surface_kinds,
                    "dangling-reference",
                );
                continue;
            };
            state.reach.mark_face(state.view.canon_pos(pos));
            face_entries.push((surf_pos, surf_ref));
            let surf_flags = state.view.flags[surf_pos];
            if (surf_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) != 0
                && !seen[surf_pos]
            {
                seen[surf_pos] = true;
                let has_geo = state.carriers.surface_geo.contains_key(&surf_ref);
                unique_surfs.push((surf_pos, surf_ref, has_geo));
            }
        }
        if unique_surfs.len() >= 64 {
            let chunks = unique_surfs
                .chunks(unique_surfs.len().div_ceil(workers))
                .collect::<Vec<_>>();
            let mut decoded_outcomes: Vec<Option<SurfaceDecodeOutcome>> = Vec::new();
            decoded_outcomes.resize_with(unique_surfs.len(), || None);
            let mut slot = 0_usize;
            for fork in ctx.fork_each(workers, &chunks, |local, chunk| {
                let local_inputs = TopologyContext {
                    ctx: local,
                    shared: None,
                    ..inputs
                };
                let mut out_chunk = Vec::with_capacity(chunk.len());
                for &(surf_pos, surf_ref, has_geo) in *chunk {
                    let outcome = decode_surface_carrier(
                        local_inputs,
                        false,
                        records,
                        state.view,
                        surf_pos,
                        surf_ref,
                        has_geo,
                    )
                    .ok()?;
                    out_chunk.push(outcome);
                }
                Some(out_chunk)
            }) {
                if !ctx.commit_fork(&fork) {
                    break;
                }
                for outcome in fork.value {
                    decoded_outcomes[slot] = Some(outcome);
                    slot += 1;
                }
            }
            let mut outcome_by_pos: FastMap<usize, SurfaceDecodeOutcome> = FastMap::default();
            for (idx, opt) in decoded_outcomes.into_iter().enumerate() {
                if let Some(outcome) = opt {
                    outcome_by_pos.insert(unique_surfs[idx].0, outcome);
                }
            }
            let mut applied = vec![false; state.view.indices.len()];
            for (surf_pos, surf_ref) in face_entries {
                let surf_flags = state.view.flags[surf_pos];
                if (surf_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) == 0 {
                    let outcome = decode_surface_carrier(
                        inputs,
                        true,
                        records,
                        state.view,
                        surf_pos,
                        surf_ref,
                        state.carriers.surface_geo.contains_key(&surf_ref),
                    )?;
                    apply_surface_outcome(outcome, out, state.carriers, state.reach);
                } else if !applied[surf_pos] {
                    applied[surf_pos] = true;
                    if let Some(outcome) = outcome_by_pos.remove(&surf_pos) {
                        apply_surface_outcome(outcome, out, state.carriers, state.reach);
                    } else {
                        let outcome = decode_surface_carrier(
                            inputs,
                            true,
                            records,
                            state.view,
                            surf_pos,
                            surf_ref,
                            state.carriers.surface_geo.contains_key(&surf_ref),
                        )?;
                        apply_surface_outcome(outcome, out, state.carriers, state.reach);
                    }
                } else if (surf_flags & FLAG_HAS_SUBTYPE_OPEN) == 0 {
                    let _depth = ctx.enter_nested("resolve ASM procedural surface reference")?;
                } else {
                    let surf_rec = records[surf_pos].as_ref();
                    if let Some(procedural) = decodes.procedural_surface(ctx, &surf_rec.tokens) {
                        let procedural = procedural?;
                        state
                            .carriers
                            .procedural_surface_defs
                            .insert(surf_ref, procedural);
                    }
                }
                finish_face_surface((surf_pos, surf_ref), out, records, state, id_cache, format)?;
            }
            return Ok(());
        }
        for (surf_pos, surf_ref) in face_entries {
            let outcome = decode_surface_carrier(
                inputs,
                true,
                records,
                state.view,
                surf_pos,
                surf_ref,
                state.carriers.surface_geo.contains_key(&surf_ref),
            )?;
            apply_surface_outcome(outcome, out, state.carriers, state.reach);
            finish_face_surface((surf_pos, surf_ref), out, records, state, id_cache, format)?;
        }
        return Ok(());
    }

    for &pos in &state.view.faces {
        let r = records[pos].as_ref();
        out.mark(super::units::Pass::Faces, r.index);
        if state.view.ref_at(pos, r, 5).is_none() {
            continue;
        }
        let Some(surf_ref) = state.view.ref_at(pos, r, 7) else {
            count_kind(&mut out.stats.missing_face_surface_kinds, "null-reference");
            continue;
        };
        let Some(surf_pos) = state.view.pos_of(surf_ref) else {
            count_kind(
                &mut out.stats.missing_face_surface_kinds,
                "dangling-reference",
            );
            continue;
        };
        let surf_rec = records[surf_pos].as_ref();
        let surf_kind = state.view.kinds[surf_pos];
        let surf_flags = state.view.flags[surf_pos];
        state.reach.mark_face(state.view.canon_pos(pos));
        if purpose == DecodePurpose::History {
            let native_kind = (surf_kind == RecordKind::Spline
                && (surf_flags & FLAG_HAS_SUBTYPE_OPEN) != 0)
                .then(|| nurbs::toks::owned_construction_subtype(&surf_rec.tokens))
                .flatten();
            if native_kind
                .as_deref()
                .is_some_and(|kind| kind.contains("blend"))
            {
                if let Some(procedural) = decodes.procedural_surface(ctx, &surf_rec.tokens) {
                    let procedural = procedural?;
                    if procedural.has_unprojected_native_fields()
                        && !state
                            .carriers
                            .procedural_surface_defs
                            .contains_key(&surf_ref)
                    {
                        count_kind(
                            &mut out.stats.other_record_kinds,
                            "procedural-surface-fields-unprojected",
                        );
                    }
                    state
                        .carriers
                        .procedural_surface_defs
                        .insert(surf_ref, procedural);
                }
            }
            state
                .carriers
                .surface_geo
                .entry(surf_ref)
                .or_insert(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: None,
                }));
            state.reach.mark_surface(surf_pos);
            continue;
        }
        let outcome = decode_surface_carrier(
            inputs,
            true,
            records,
            state.view,
            surf_pos,
            surf_ref,
            state.carriers.surface_geo.contains_key(&surf_ref),
        )?;
        apply_surface_outcome(outcome, out, state.carriers, state.reach);
        finish_face_surface((surf_pos, surf_ref), out, records, state, id_cache, format)?;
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
                                            decodes.pcurve(ctx, &intcurve.tokens, *selector).map(
                                                |result| {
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
                                            } else if let Some(decoded) = decodes
                                                .procedural_curve(ctx, &crec.tokens)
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
                                            } else if let Some(definition) = decodes
                                                .cacheless_curve(ctx, &crec.tokens)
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
                                            } else if let Some(mut curve) =
                                                decodes.isoline(ctx, &crec.tokens).transpose()?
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

enum PcurveOutcome {
    Decoded {
        pc: i64,
        ci: i64,
        pc_pos: usize,
        geometry: PcurveGeometry,
        parameter_range: [f64; 2],
    },
    Undecoded(&'static str),
    UndecodedOwned(String),
}

struct EdgeTouch {
    e_pos: usize,
    ei: i64,
    curve_ref: Option<i64>,
    vertices: [Option<usize>; 2],
    points: [Option<usize>; 2],
}

#[derive(Default)]
struct FaceWalkChunk {
    loops: Vec<usize>,
    coedges: Vec<usize>,
    pcurves: Vec<PcurveOutcome>,
    edge_uses: Vec<(i64, CoedgeUseRef)>,
    edge_touches: Vec<EdgeTouch>,
}

enum CurveDecodeOutcome {
    Procedural {
        c_pos: usize,
        cv: i64,
        curve: CurveGeometry,
        source: super::ProceduralCurveSource,
    },
    Cacheless {
        c_pos: usize,
        cv: i64,
        curve: CurveGeometry,
        source: super::ProceduralCurveSource,
        helix_axis_assumed: bool,
    },
    Isoline {
        c_pos: usize,
        cv: i64,
        curve: CurveGeometry,
    },
    PendingIntcurve {
        cv: i64,
        ei: i64,
    },
}

fn decode_edge_curve_carrier(
    inputs: TopologyContext<'_, '_, '_>,
    use_shared: bool,
    crec: &Record,
    c_pos: usize,
    cv: i64,
    ei: i64,
) -> Result<CurveDecodeOutcome, cadmpeg_core::CodecError> {
    let TopologyContext {
        ctx,
        token_table,
        shared,
        format,
        ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared: if use_shared { shared } else { None },
    };
    if let Some(decoded) = decodes.procedural_curve(ctx, &crec.tokens).transpose()? {
        let parsed_domain = nurbs::proc_curve::nurbs_curve_parameter_domain(&decoded.curve);
        let mut curve = decoded.curve;
        let reversed = record_reversed(crec);
        if reversed {
            curve.reverse_parameterization();
        }
        return Ok(CurveDecodeOutcome::Procedural {
            c_pos,
            cv,
            curve: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            source: super::ProceduralCurveSource::Cached {
                construction: Box::new(decoded.construction),
                cache_fit_tolerance: decoded.cache_fit_tolerance,
                parsed_domain,
                reversed,
            },
        });
    }
    if let Some((definition, helix_axis_assumed)) = decodes
        .cacheless_curve(ctx, &crec.tokens)
        .transpose()?
        .and_then(|definition| {
            let axis_assumed = definition.stores_zero_axis();
            let mut definition = definition.into_definition().ok()?;
            if record_reversed(crec) {
                reverse_procedural_curve_definition(&mut definition).ok()?;
            }
            Some((definition, axis_assumed))
        })
    {
        return Ok(CurveDecodeOutcome::Cacheless {
            c_pos,
            cv,
            curve: CurveGeometry::Procedural {
                construction: brep_id!(format, ProceduralCurveId, "procedural_curve", cv),
                cache: None,
            },
            source: super::ProceduralCurveSource::Cacheless(Box::new(definition)),
            helix_axis_assumed,
        });
    }
    if let Some(mut curve) = decodes.isoline(ctx, &crec.tokens).transpose()? {
        if record_reversed(crec) {
            curve.reverse_parameterization();
        }
        return Ok(CurveDecodeOutcome::Isoline {
            c_pos,
            cv,
            curve: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        });
    }
    Ok(CurveDecodeOutcome::PendingIntcurve { cv, ei })
}

fn apply_curve_outcome(
    outcome: CurveDecodeOutcome,
    out: &mut AsmBrep,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
    pending_intcurve_edges: &mut std::collections::BTreeMap<i64, Vec<i64>>,
) {
    match outcome {
        CurveDecodeOutcome::Procedural {
            c_pos,
            cv,
            curve,
            source,
        } => {
            carriers.curve_geo.insert(cv, curve);
            carriers.procedural_curve_defs.insert(cv, source);
            out.stats.nurbs_curves += 1;
            reach.mark_curve(c_pos);
        }
        CurveDecodeOutcome::Cacheless {
            c_pos,
            cv,
            curve,
            source,
            helix_axis_assumed,
        } => {
            carriers.curve_geo.insert(cv, curve);
            carriers.procedural_curve_defs.insert(cv, source);
            out.stats.helix_axes_assumed += usize::from(helix_axis_assumed);
            reach.mark_curve(c_pos);
        }
        CurveDecodeOutcome::Isoline { c_pos, cv, curve } => {
            carriers.curve_geo.insert(cv, curve);
            out.stats.nurbs_curves += 1;
            reach.mark_curve(c_pos);
        }
        CurveDecodeOutcome::PendingIntcurve { cv, ei } => {
            pending_intcurve_edges.entry(cv).or_default().push(ei);
        }
    }
}

struct FaceChunkState<'a> {
    view: &'a RecordTableView,
    initial_curves: &'a FastMap<i64, CurveGeometry>,
    local_loops: FastSet<usize>,
    local_coedges: FastSet<usize>,
    chunk: FaceWalkChunk,
}

fn walk_face_readonly(
    inputs: TopologyContext<'_, '_, '_>,
    face_pos: usize,
    records: &[impl AsRef<Record>],
    state: &mut FaceChunkState<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let FaceChunkState {
        view,
        initial_curves,
        local_loops,
        local_coedges,
        chunk,
    } = state;
    let TopologyContext {
        ctx, token_table, ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared: None,
    };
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
        if !local_loops.insert(lp_pos) {
            break;
        }
        chunk.loops.push(lp_pos);
        let lp = records[lp_pos].as_ref();
        if let Some(first_ce) = view.ref_at(lp_pos, lp, 4) {
            let mut ce_ref = Some(first_ce);
            while let Some(ci) = ce_ref {
                let Some(ce_pos) = view.pos_of(ci) else {
                    break;
                };
                if !view.kinds[ce_pos].is_coedge() || !local_coedges.insert(ce_pos) {
                    break;
                }
                chunk.coedges.push(ce_pos);
                let ce = records[ce_pos].as_ref();
                if let Some(pc) = coedge_pcurve_ref(ce) {
                    if let Some(pc_pos) = view.pos_of(pc) {
                        let prec = records[pc_pos].as_ref();
                        let decoded =
                            match (view.chunk(pc_pos, prec, 3), view.chunk(pc_pos, prec, 4)) {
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
                                            decodes.pcurve(ctx, &intcurve.tokens, *selector).map(
                                                |result| {
                                                    result.map(|(mut curve, native_chart)| {
                                                        if (*selector < 0)
                                                            ^ record_reversed(intcurve)
                                                        {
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
                            chunk.pcurves.push(PcurveOutcome::Decoded {
                                pc,
                                ci,
                                pc_pos,
                                geometry: PcurveGeometry::Nurbs { nurbs: decoded },
                                parameter_range,
                            });
                        } else {
                            chunk
                                .pcurves
                                .push(PcurveOutcome::UndecodedOwned(prec.head().to_owned()));
                        }
                    } else {
                        chunk
                            .pcurves
                            .push(PcurveOutcome::Undecoded("dangling-reference"));
                    }
                }
                if let Some(ei) = view.ref_at(ce_pos, ce, 6) {
                    if let Some(e_pos) = view.pos_of(ei) {
                        if view.kinds[e_pos].is_edge() {
                            let edge = records[e_pos].as_ref();
                            let curve_ref = view.ref_at(e_pos, edge, 8);
                            if !curve_ref.is_some_and(|cv| initial_curves.contains_key(&cv)) {
                                chunk.edge_uses.push((
                                    ei,
                                    CoedgeUseRef {
                                        surface: view.ref_at(face_pos, face, 7),
                                        pcurve: coedge_pcurve_ref(ce),
                                    },
                                ));
                            }
                            let mut vertices = [None, None];
                            let mut points = [None, None];
                            for (slot_idx, slot) in [3usize, 5].into_iter().enumerate() {
                                if let Some(vi) = view.ref_at(e_pos, edge, slot) {
                                    if let Some(v_pos) = view.pos_of(vi) {
                                        if view.kinds[v_pos].is_vertex() {
                                            vertices[slot_idx] = Some(v_pos);
                                            if let Some(pi) =
                                                vertex_point_ref(records[v_pos].as_ref())
                                            {
                                                if let Some(p_pos) = view.pos_of(pi) {
                                                    points[slot_idx] = Some(p_pos);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            chunk.edge_touches.push(EdgeTouch {
                                e_pos,
                                ei,
                                curve_ref,
                                vertices,
                                points,
                            });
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
#[cfg(test)]
pub(super) fn walk_reachable_topology_dense(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    view: &RecordTableView,
    carriers: &mut Carriers,
    reach: &mut ReachableBits,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut state = DenseWalkState {
        view,
        carriers,
        reach,
    };
    walk_reachable_topology_dense_with_workers(inputs, out, records, &mut state, 1)
}

/// Pass 2 (topology) with intra-unit parallel face walk and unique curve decode
/// when `workers > 1`.
pub(super) fn walk_reachable_topology_dense_with_workers(
    inputs: TopologyContext<'_, '_, '_>,
    out: &mut AsmBrep,
    records: &[impl AsRef<Record> + Sync],
    state: &mut DenseWalkState<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let DenseWalkState {
        view,
        carriers,
        reach,
    } = state;
    let TopologyContext {
        ctx,
        token_table,
        shared,
        purpose,
        ..
    } = inputs;
    let decodes = super::carriers::CarrierDecodes {
        table: token_table,
        shared,
    };
    let mut edge_coedge_uses: super::FastMap<i64, Vec<CoedgeUseRef>> = super::FastMap::default();
    let mut pending_intcurve_edges: std::collections::BTreeMap<i64, Vec<i64>> =
        std::collections::BTreeMap::new();

    let kept_faces: Vec<usize> = if view.is_sorted_by_index {
        view.faces
            .iter()
            .copied()
            .filter(|&pos| reach.has(pos, R_FACE))
            .collect()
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
        kept.into_iter().map(|(_, pos)| pos).collect()
    };

    if workers > 1
        && purpose != DecodePurpose::History
        && cadmpeg_core::parallelism::available_helpers() >= 1
        && kept_faces.len() >= 128
    {
        let chunks = kept_faces
            .chunks(kept_faces.len().div_ceil(workers))
            .collect::<Vec<_>>();
        let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
            let local_inputs = TopologyContext {
                ctx: local,
                shared: None,
                ..inputs
            };
            let mut state = FaceChunkState {
                view,
                initial_curves: &carriers.curve_geo,
                local_loops: FastSet::default(),
                local_coedges: FastSet::default(),
                chunk: FaceWalkChunk::default(),
            };
            for &face_pos in *chunk {
                walk_face_readonly(local_inputs, face_pos, records, &mut state).ok()?;
            }
            Some(state.chunk)
        });
        let mut forks_iter = forks.into_iter();
        let mut fallback = false;
        let mut curve_tasks: Vec<(usize, i64, i64)> = Vec::new();
        let mut scheduled_curves: FastSet<i64> = FastSet::default();
        let mut extra_curve_edges: Vec<(i64, i64)> = Vec::new();

        for chunk in &chunks {
            if fallback {
                for &face_pos in *chunk {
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
                continue;
            }
            let Some(fork) = forks_iter.next() else {
                fallback = true;
                for &face_pos in *chunk {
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
                continue;
            };
            let collision = fork.value.loops.iter().any(|&lp| reach.has(lp, R_LOOP))
                || fork.value.coedges.iter().any(|&ce| reach.has(ce, R_COEDGE));
            if collision || !ctx.commit_fork(&fork) {
                fallback = true;
                for &face_pos in *chunk {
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
                continue;
            }
            let data = fork.value;
            for lp_pos in data.loops {
                reach.mark_loop(lp_pos);
            }
            for ce_pos in data.coedges {
                reach.mark_coedge(ce_pos);
            }
            for pcurve in data.pcurves {
                match pcurve {
                    PcurveOutcome::Decoded {
                        pc,
                        ci,
                        pc_pos,
                        geometry,
                        parameter_range,
                    } => {
                        carriers
                            .pcurve_geo
                            .insert(super::PcurveRecordIndex(pc), geometry);
                        carriers
                            .pcurve_parameter_ranges
                            .insert(super::CoedgeRecordIndex(ci), parameter_range);
                        reach.mark_pcurve(pc_pos);
                    }
                    PcurveOutcome::Undecoded(kind) => {
                        count_kind(&mut out.stats.undecoded_pcurve_kinds, kind);
                    }
                    PcurveOutcome::UndecodedOwned(kind) => {
                        count_kind(&mut out.stats.undecoded_pcurve_kinds, &kind);
                    }
                }
            }
            for (ei, use_ref) in data.edge_uses {
                edge_coedge_uses.entry(ei).or_default().push(use_ref);
            }
            for touch in data.edge_touches {
                if !reach.mark_edge(touch.e_pos) {
                    continue;
                }
                for v_pos in touch.vertices.into_iter().flatten() {
                    reach.mark_vertex(v_pos);
                }
                for p_pos in touch.points.into_iter().flatten() {
                    reach.mark_point(p_pos);
                }
                let Some(cv) = touch.curve_ref else {
                    continue;
                };
                if carriers.curve_geo.contains_key(&cv) {
                    if let Some(c_pos) = view.pos_of(cv) {
                        reach.mark_curve(c_pos);
                    }
                } else if pending_intcurve_edges.contains_key(&cv) {
                    pending_intcurve_edges.entry(cv).or_default().push(touch.ei);
                } else if scheduled_curves.contains(&cv) {
                    extra_curve_edges.push((cv, touch.ei));
                } else if let Some(c_pos) = view.pos_of(cv) {
                    let c_flags = view.flags[c_pos];
                    if (c_flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) == 0 {
                        {
                            let _d1 = ctx.enter_nested("resolve ASM procedural curve reference")?;
                            let _d2 = ctx.enter_nested("resolve ASM cacheless curve reference")?;
                        }
                        pending_intcurve_edges.entry(cv).or_default().push(touch.ei);
                    } else {
                        scheduled_curves.insert(cv);
                        curve_tasks.push((c_pos, cv, touch.ei));
                    }
                } else {
                    count_kind(&mut out.stats.procedural_curve_kinds, "dangling-reference");
                }
            }
        }

        if !curve_tasks.is_empty() {
            if curve_tasks.len() >= 64 {
                let c_chunks = curve_tasks
                    .chunks(curve_tasks.len().div_ceil(workers))
                    .collect::<Vec<_>>();
                let mut decoded_curves: Vec<Option<CurveDecodeOutcome>> = Vec::new();
                decoded_curves.resize_with(curve_tasks.len(), || None);
                let mut slot = 0_usize;
                for fork in ctx.fork_each(workers, &c_chunks, |local, chunk| {
                    let local_inputs = TopologyContext {
                        ctx: local,
                        shared: None,
                        ..inputs
                    };
                    let mut out_chunk = Vec::with_capacity(chunk.len());
                    for &(c_pos, cv, ei) in *chunk {
                        let crec = records[c_pos].as_ref();
                        out_chunk.push(
                            decode_edge_curve_carrier(local_inputs, false, crec, c_pos, cv, ei)
                                .ok()?,
                        );
                    }
                    Some(out_chunk)
                }) {
                    if !ctx.commit_fork(&fork) {
                        break;
                    }
                    for outcome in fork.value {
                        decoded_curves[slot] = Some(outcome);
                        slot += 1;
                    }
                }
                for (idx, opt) in decoded_curves.into_iter().enumerate() {
                    let outcome = match opt {
                        Some(outcome) => outcome,
                        None => {
                            let (c_pos, cv, ei) = curve_tasks[idx];
                            decode_edge_curve_carrier(
                                inputs,
                                true,
                                records[c_pos].as_ref(),
                                c_pos,
                                cv,
                                ei,
                            )?
                        }
                    };
                    apply_curve_outcome(outcome, out, carriers, reach, &mut pending_intcurve_edges);
                }
            } else {
                for (c_pos, cv, ei) in curve_tasks {
                    let outcome = decode_edge_curve_carrier(
                        inputs,
                        true,
                        records[c_pos].as_ref(),
                        c_pos,
                        cv,
                        ei,
                    )?;
                    apply_curve_outcome(outcome, out, carriers, reach, &mut pending_intcurve_edges);
                }
            }
            for (cv, ei) in extra_curve_edges {
                if pending_intcurve_edges.contains_key(&cv) {
                    pending_intcurve_edges.entry(cv).or_default().push(ei);
                }
            }
        }
    } else {
        for face_pos in kept_faces {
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
    } = &mut **carriers;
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
                if let Some(side) = side.filter(|_| !reach.neutral) {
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

pub(super) fn ring_coedges_dense_ro(
    loop_pos: usize,
    loop_rec: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &ReachableBits,
    id_cache: &IdCache,
) -> Vec<CoedgeId> {
    let mut out = Vec::new();
    let Some(first) = view.ref_at(loop_pos, loop_rec, 4) else {
        return out;
    };
    let parent_index = view.indices[loop_pos];
    let mut seen = FastSet::default();
    let mut cur = Some(first);
    while let Some(ci) = cur {
        let Some(ce_pos) = view.pos_of(ci) else {
            break;
        };
        if !seen.insert(ce_pos) || !reach.has(ce_pos, R_COEDGE) || !view.kinds[ce_pos].is_coedge() {
            break;
        }
        let ce = records[ce_pos].as_ref();
        if view.ref_at(ce_pos, ce, 8) != Some(parent_index) {
            break;
        }
        out.push(CoedgeId::from(id_cache.for_pos_ro(ce_pos, ci)));
        cur = view.ref_at(ce_pos, ce, 3);
        if cur == Some(first) {
            break;
        }
    }
    out
}

pub(super) fn loop_chain_dense_ro(
    face_pos: usize,
    face_rec: &Record,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    reach: &ReachableBits,
    id_cache: &IdCache,
) -> Vec<LoopId> {
    let mut out = Vec::new();
    let mut cur = view.ref_at(face_pos, face_rec, 4);
    let parent_index = view.indices[face_pos];
    let mut seen = FastSet::default();
    while let Some(li) = cur {
        let Some(lp_pos) = view.pos_of(li) else {
            break;
        };
        if !seen.insert(lp_pos) || view.kinds[lp_pos] != RecordKind::Loop {
            break;
        }
        let lp = records[lp_pos].as_ref();
        if view.ref_at(lp_pos, lp, 5) != Some(parent_index) {
            break;
        }
        if reach.has(lp_pos, R_LOOP) {
            out.push(LoopId::from(id_cache.for_pos_ro(lp_pos, li)));
        }
        cur = view.ref_at(lp_pos, lp, 3);
    }
    out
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
    records: &[impl AsRef<Record> + Sync],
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
