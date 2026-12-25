// SPDX-License-Identifier: Apache-2.0
//! Deterministic inner-parallel pre-decoding of NURBS carriers for large
//! standalone ASM graphs.
//!
//! Each worker records the exact [`DecodeTrace`] of every carrier decode
//! without mutating shared caches or committing fork traces. The serial
//! topology walk replays each trace via [`DecodeContext::accept_trace`] in
//! canonical traversal order and falls back to the serial decode whenever a
//! trace is refused, preserving identical outputs, charges, and refusal sites
//! across thread counts.

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use super::dense::{RecordKind, RecordTableView, FLAG_HAS_BSPLINE_MARKER, FLAG_HAS_SUBTYPE_OPEN};
use super::geometry::{
    analytic_procedural_surface, procedural_surface_definition_is_exact_carrier,
};
use super::{Carriers, FastMap, FastSet};
use crate::nurbs;
use crate::nurbs::proc_curve::{DecodedProceduralCurve, HelixDefinition};
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::sab::{Record, Token};

/// One pre-decoded carrier outcome with the exact trace of its decode.
pub(super) struct PreDecoded<T> {
    pub(super) value: Option<T>,
    pub(super) trace: DecodeTrace,
}

impl<T: Clone> PreDecoded<T> {
    /// The value of `pre` where `ctx` accepts the resource operations of its
    /// decode, else what `decode` gives.
    pub(super) fn or_decode(
        pre: Option<&Self>,
        ctx: &DecodeContext<'_>,
        decode: impl FnOnce() -> Option<Result<T, CodecError>>,
    ) -> Option<Result<T, CodecError>> {
        match pre {
            Some(pre) if ctx.accept_trace(&pre.trace) => pre.value.clone().map(Ok),
            _ => decode(),
        }
    }
}

/// Pre-decoded surface carrier data for a single `spline` record position.
pub(super) struct PreDecodedSurface {
    pub(super) procedural: Option<PreDecoded<DecodedProceduralSurface>>,
    pub(super) cache: Option<PreDecoded<NurbsSurface>>,
    pub(super) untyped: bool,
}

/// Pre-decoded 3D curve carrier data for a single curve record position.
pub(super) struct PreDecodedCurve {
    pub(super) procedural: Option<PreDecoded<DecodedProceduralCurve>>,
    pub(super) cacheless: Option<PreDecoded<HelixDefinition>>,
    pub(super) isoline: Option<PreDecoded<NurbsCurve>>,
}

/// Pre-decoded carriers keyed by record position (and pcurve selector).
pub(super) struct PreDecodedCarriers {
    pub(super) surfaces: FastMap<usize, PreDecodedSurface>,
    pub(super) curves: FastMap<usize, PreDecodedCurve>,
    pub(super) pcurves: FastMap<(usize, i64), PreDecoded<(PcurveNurbs, bool)>>,
}

enum Job {
    Surfaces(Vec<usize>),
    Curves(Vec<usize>),
    Pcurves(Vec<(usize, i64)>),
}

type PcurveKey = (usize, i64);
type PcurveEntry = (PcurveKey, PreDecoded<(PcurveNurbs, bool)>);

enum JobResult {
    Surfaces(Vec<(usize, PreDecodedSurface)>),
    Curves(Vec<(usize, PreDecodedCurve)>),
    Pcurves(Vec<PcurveEntry>),
}

const MIN_CHUNK_ITEMS: usize = 16;

fn push_chunks<T: Copy>(
    items: Vec<T>,
    workers: usize,
    out: &mut Vec<Job>,
    wrap: fn(Vec<T>) -> Job,
) {
    if items.is_empty() {
        return;
    }
    let chunk_size = items.len().div_ceil(workers).max(MIN_CHUNK_ITEMS);
    let mut iter = items.into_iter();
    loop {
        let chunk: Vec<T> = iter.by_ref().take(chunk_size).collect();
        if chunk.is_empty() {
            break;
        }
        out.push(wrap(chunk));
    }
}

pub(super) fn predecode_carriers(
    ctx: &DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    view: &RecordTableView,
    token_table: &nurbs::toks::SubtypeTable,
    carriers: &Carriers,
    workers: usize,
) -> PreDecodedCarriers {
    let mut seen_surfaces = FastSet::default();
    let mut surf_positions = Vec::new();
    for &pos in &view.faces {
        let r = records[pos].as_ref();
        if view.ref_at(pos, r, 5).is_none() {
            continue;
        }
        let Some(surf_ref) = view.ref_at(pos, r, 7) else {
            continue;
        };
        let Some(surf_pos) = view.pos_of(surf_ref) else {
            continue;
        };
        if carriers.surface_geo.contains_key(&surf_ref) {
            continue;
        }
        if (view.flags[surf_pos] & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) == 0 {
            continue;
        }
        if seen_surfaces.insert(surf_pos) {
            surf_positions.push(surf_pos);
        }
    }

    let mut seen_curves = FastSet::default();
    let mut curve_positions = Vec::new();
    for &e_pos in &view.edges {
        let edge = records[e_pos].as_ref();
        let Some(cv) = view.ref_at(e_pos, edge, 8) else {
            continue;
        };
        let Some(c_pos) = view.pos_of(cv) else {
            continue;
        };
        if carriers.curve_geo.contains_key(&cv) {
            continue;
        }
        if (view.flags[c_pos] & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) == 0 {
            continue;
        }
        if seen_curves.insert(c_pos) {
            curve_positions.push(c_pos);
        }
    }

    let mut seen_pcurves = FastSet::default();
    let mut pcurve_keys = Vec::new();
    for (pc_pos, &kind) in view.kinds.iter().enumerate() {
        if kind != RecordKind::Pcurve {
            continue;
        }
        let prec = records[pc_pos].as_ref();
        if let (Some(Token::Long(selector)), Some(Token::Ref(reference))) =
            (view.chunk(pc_pos, prec, 3), view.chunk(pc_pos, prec, 4))
        {
            if matches!(*selector, 1 | 2 | -1 | -2) {
                if let Some(ip) = view.pos_of(*reference) {
                    if view.kinds[ip] == RecordKind::Intcurve
                        && seen_pcurves.insert((ip, *selector))
                    {
                        pcurve_keys.push((ip, *selector));
                    }
                }
            }
        }
    }

    let mut jobs = Vec::new();
    push_chunks(surf_positions, workers, &mut jobs, Job::Surfaces);
    push_chunks(curve_positions, workers, &mut jobs, Job::Curves);
    push_chunks(pcurve_keys, workers, &mut jobs, Job::Pcurves);

    if jobs.is_empty() {
        return PreDecodedCarriers {
            surfaces: FastMap::default(),
            curves: FastMap::default(),
            pcurves: FastMap::default(),
        };
    }

    let refs: Vec<&Record> = records.iter().map(AsRef::as_ref).collect();
    let forks = ctx.fork_each(workers, &jobs, |local, job| {
        if local.resource_refusal().is_some() {
            return None;
        }
        let result = match job {
            Job::Surfaces(positions) => JobResult::Surfaces(
                positions
                    .iter()
                    .filter_map(|&surf_pos| {
                        predecode_surface(local, &refs, view, token_table, surf_pos)
                            .map(|entry| (surf_pos, entry))
                    })
                    .collect(),
            ),
            Job::Curves(positions) => JobResult::Curves(
                positions
                    .iter()
                    .filter_map(|&c_pos| {
                        predecode_curve(local, &refs, token_table, c_pos)
                            .map(|entry| (c_pos, entry))
                    })
                    .collect(),
            ),
            Job::Pcurves(keys) => JobResult::Pcurves(
                keys.iter()
                    .filter_map(|&(ip, selector)| {
                        predecode_pcurve(local, &refs, token_table, ip, selector)
                            .map(|entry| ((ip, selector), entry))
                    })
                    .collect(),
            ),
        };
        Some(result)
    });

    let mut surfaces = FastMap::default();
    let mut curves = FastMap::default();
    let mut pcurves = FastMap::default();
    for fork in forks {
        match fork.value {
            JobResult::Surfaces(items) => surfaces.extend(items),
            JobResult::Curves(items) => curves.extend(items),
            JobResult::Pcurves(items) => pcurves.extend(items),
        }
    }
    PreDecodedCarriers {
        surfaces,
        curves,
        pcurves,
    }
}

fn predecode_surface(
    local: &DecodeContext<'_>,
    records: &[&Record],
    view: &RecordTableView,
    token_table: &nurbs::toks::SubtypeTable,
    surf_pos: usize,
) -> Option<PreDecodedSurface> {
    let surf_rec = records[surf_pos];
    let surf_kind = view.kinds[surf_pos];
    let surf_flags = view.flags[surf_pos];

    let mut has_surface_geo = false;
    let mut exact_cacheless = false;
    let mut has_procedural = false;
    let procedural = if (surf_flags & FLAG_HAS_SUBTYPE_OPEN) != 0 {
        let (res, trace) = local.record_trace(|| {
            nurbs::proc_surface::procedural_surface_resolving_refs(
                local,
                &surf_rec.tokens,
                token_table,
            )
        });
        if local.resource_refusal().is_some() {
            return None;
        }
        match res {
            Some(Ok(proc)) => {
                has_procedural = true;
                has_surface_geo = analytic_procedural_surface(proc.definition()).is_some();
                exact_cacheless = proc.cache_fit_tolerance().is_none()
                    && procedural_surface_definition_is_exact_carrier(proc.definition());
                Some(PreDecoded {
                    value: Some(proc),
                    trace,
                })
            }
            Some(Err(_)) => return None,
            None => Some(PreDecoded { value: None, trace }),
        }
    } else {
        None
    };

    let untyped = surf_kind == RecordKind::Spline && !has_procedural;
    let cache = if !exact_cacheless && !has_surface_geo {
        let (res, trace) = local.record_trace(|| {
            if untyped {
                nurbs::core::untyped_surface_cache_resolving_refs(
                    local,
                    &surf_rec.tokens,
                    token_table,
                )
            } else {
                nurbs::core::surface_cache_resolving_refs(local, &surf_rec.tokens, token_table)
            }
        });
        if local.resource_refusal().is_some() {
            return None;
        }
        match res {
            Some(Ok(ns)) => Some(PreDecoded {
                value: Some(ns),
                trace,
            }),
            Some(Err(_)) => None,
            None => Some(PreDecoded { value: None, trace }),
        }
    } else {
        None
    };

    Some(PreDecodedSurface {
        procedural,
        cache,
        untyped,
    })
}

fn predecode_curve(
    local: &DecodeContext<'_>,
    records: &[&Record],
    token_table: &nurbs::toks::SubtypeTable,
    c_pos: usize,
) -> Option<PreDecodedCurve> {
    let crec = records[c_pos];
    let (proc_res, proc_trace) = local.record_trace(|| {
        nurbs::proc_curve::procedural_curve_resolving_refs(local, &crec.tokens, token_table)
    });
    if local.resource_refusal().is_some() {
        return None;
    }
    let procedural = match proc_res {
        Some(Ok(decoded)) => {
            return Some(PreDecodedCurve {
                procedural: Some(PreDecoded {
                    value: Some(decoded),
                    trace: proc_trace,
                }),
                cacheless: None,
                isoline: None,
            });
        }
        Some(Err(_)) => return None,
        None => Some(PreDecoded {
            value: None,
            trace: proc_trace,
        }),
    };

    let (cl_res, cl_trace) = local.record_trace(|| {
        nurbs::proc_curve::cacheless_procedural_curve_resolving_refs(
            local,
            &crec.tokens,
            token_table,
        )
    });
    if local.resource_refusal().is_some() {
        return None;
    }
    let cacheless = match cl_res {
        Some(Ok(def)) => {
            return Some(PreDecodedCurve {
                procedural,
                cacheless: Some(PreDecoded {
                    value: Some(def),
                    trace: cl_trace,
                }),
                isoline: None,
            });
        }
        Some(Err(_)) => return None,
        None => Some(PreDecoded {
            value: None,
            trace: cl_trace,
        }),
    };

    let (iso_res, iso_trace) = local.record_trace(|| {
        nurbs::proc_curve::par_int_cur_isoline(local, &crec.tokens, Some(token_table))
    });
    if local.resource_refusal().is_some() {
        return None;
    }
    let isoline = match iso_res {
        Some(Ok(curve)) => Some(PreDecoded {
            value: Some(curve),
            trace: iso_trace,
        }),
        Some(Err(_)) => None,
        None => Some(PreDecoded {
            value: None,
            trace: iso_trace,
        }),
    };

    Some(PreDecodedCurve {
        procedural,
        cacheless,
        isoline,
    })
}

fn predecode_pcurve(
    local: &DecodeContext<'_>,
    records: &[&Record],
    token_table: &nurbs::toks::SubtypeTable,
    ip: usize,
    selector: i64,
) -> Option<PreDecoded<(PcurveNurbs, bool)>> {
    let intcurve = records[ip];
    let used_construction = std::cell::Cell::new(false);
    let (res, trace) = local.record_trace(|| {
        nurbs::proc_curve::pcurve_for_selector_with_construction(
            local,
            &intcurve.tokens,
            selector,
            token_table,
            &|| {
                used_construction.set(true);
                None
            },
        )
    });
    if used_construction.get() || local.resource_refusal().is_some() {
        return None;
    }
    match res {
        Some(Ok(val)) => Some(PreDecoded {
            value: Some(val),
            trace,
        }),
        Some(Err(_)) => None,
        None => Some(PreDecoded { value: None, trace }),
    }
}
