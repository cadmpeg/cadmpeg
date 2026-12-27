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

use super::carrier_order::{needed_surface_cache, stored_curve};
use super::dense::{RecordKind, RecordTableView, FLAG_HAS_BSPLINE_MARKER, FLAG_HAS_SUBTYPE_OPEN};
use super::geometry::{analytic_procedural_surface, intcurve_side};
use super::Carriers;
use crate::fast_hash::{FastMap, FastSet};
use crate::nurbs;
use crate::nurbs::core::SurfaceCacheFit;
use crate::nurbs::proc_curve::{DecodedProceduralCurve, HelixDefinition};
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::sab::Record;

pub(super) struct PreDecoded<T> {
    pub(super) value: Option<T>,
    pub(super) trace: DecodeTrace,
}

impl<T: Clone> PreDecoded<T> {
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

pub(super) struct PreDecodedSurface {
    pub(super) procedural: Option<PreDecoded<DecodedProceduralSurface>>,
    pub(super) cache: Option<PreDecoded<NurbsSurface>>,
    pub(super) fit: SurfaceCacheFit,
}

#[derive(Default)]
pub(super) struct PreDecodedCurve {
    pub(super) procedural: Option<PreDecoded<DecodedProceduralCurve>>,
    pub(super) cacheless: Option<PreDecoded<HelixDefinition>>,
    pub(super) isoline: Option<PreDecoded<NurbsCurve>>,
}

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
        if r.ref_at(5).is_none() {
            continue;
        }
        let Some(surf_ref) = r.ref_at(7) else {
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
        let Some(cv) = edge.ref_at(8) else {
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
        let Some((reference, selector)) = intcurve_side(prec) else {
            continue;
        };
        if let Some(ip) = view.pos_of(reference) {
            if view.kinds[ip] == RecordKind::Intcurve && seen_pcurves.insert((ip, selector)) {
                pcurve_keys.push((ip, selector));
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

/// Run `decode` and keep its value and trace in `entry`. `None` states that the
/// record has no such value, and an error stops the predecode of the record.
fn recorded<T>(
    local: &DecodeContext<'_>,
    entry: &mut Option<PreDecoded<T>>,
    decode: impl FnOnce() -> Option<Result<T, CodecError>>,
) -> Option<Result<(), ()>> {
    let (decoded, trace) = local.record_trace(decode);
    if local.resource_refusal().is_some() {
        return Some(Err(()));
    }
    let Ok(value) = decoded.transpose() else {
        return Some(Err(()));
    };
    let found = value.is_some();
    *entry = Some(PreDecoded { value, trace });
    found.then_some(Ok(()))
}

fn predecode_surface(
    local: &DecodeContext<'_>,
    records: &[&Record],
    view: &RecordTableView,
    token_table: &nurbs::toks::SubtypeTable,
    surf_pos: usize,
) -> Option<PreDecodedSurface> {
    let tokens = &records[surf_pos].tokens;
    let mut procedural = None;
    if (view.flags[surf_pos] & FLAG_HAS_SUBTYPE_OPEN) != 0 {
        recorded(local, &mut procedural, || {
            nurbs::proc_surface::procedural_surface_resolving_refs(local, tokens, token_table)
        })
        .transpose()
        .ok()?;
    }
    let construction = procedural.as_ref().and_then(|entry| entry.value.as_ref());
    let known = construction.is_some_and(|construction| {
        analytic_procedural_surface(construction.definition()).is_some()
    });
    let needed = needed_surface_cache(view.kinds[surf_pos], known, construction);
    let mut cache = None;
    if let Some(fit) = needed {
        recorded(local, &mut cache, || {
            nurbs::core::surface_cache_resolving_refs(local, tokens, token_table, fit)
        })
        .transpose()
        .ok()?;
    }
    Some(PreDecodedSurface {
        procedural,
        cache,
        fit: needed.unwrap_or(SurfaceCacheFit::OnConstruction),
    })
}

fn predecode_curve(
    local: &DecodeContext<'_>,
    records: &[&Record],
    token_table: &nurbs::toks::SubtypeTable,
    c_pos: usize,
) -> Option<PreDecodedCurve> {
    let tokens = &records[c_pos].tokens;
    let mut entry = PreDecodedCurve::default();
    stored_curve(
        || {
            recorded(local, &mut entry.procedural, || {
                nurbs::proc_curve::procedural_curve_resolving_refs(local, tokens, token_table)
            })
        },
        || {
            recorded(local, &mut entry.cacheless, || {
                nurbs::proc_curve::cacheless_procedural_curve_resolving_refs(
                    local,
                    tokens,
                    token_table,
                )
            })
        },
        || {
            recorded(local, &mut entry.isoline, || {
                nurbs::proc_curve::par_int_cur_isoline(local, tokens, Some(token_table))
            })
        },
    )
    .ok()?;
    Some(entry)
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
    let value = res.transpose().ok()?;
    Some(PreDecoded { value, trace })
}
