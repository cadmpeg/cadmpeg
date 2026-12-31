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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use super::carrier_order::{needed_surface_cache, stored_curve};
use super::carriers::{CarrierDecodes, Traced};
use super::dense::{RecordKind, RecordTableView, FLAG_HAS_BSPLINE_MARKER, FLAG_HAS_SUBTYPE_OPEN};
use super::geometry::{analytic_procedural_surface, intcurve_side};
use super::Carriers;
use crate::fast_hash::{FastMap, FastSet};
use crate::nurbs;
use crate::nurbs::core::SurfaceCacheFit;
use crate::nurbs::proc_curve::{DecodedProceduralCurve, HelixDefinition};
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::sab::Record;

pub(super) type PreDecoded<T> = Traced<T>;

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
    let denom = workers.max(1);
    let chunk_size = match items.len().checked_sub(1) {
        Some(last) => match last.checked_div(denom).and_then(|q| q.checked_add(1)) {
            Some(size) => size.max(MIN_CHUNK_ITEMS),
            None => MIN_CHUNK_ITEMS,
        },
        None => return,
    };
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
fn recorded<T: Clone>(
    local: &DecodeContext<'_>,
    entry: &mut Option<PreDecoded<T>>,
    decode: impl FnOnce() -> Option<Result<T, CodecError>>,
) -> Option<Result<(), ()>> {
    let Ok((Some(traced), None)) = Traced::record(local, decode) else {
        return Some(Err(()));
    };
    let found = traced.value.is_some();
    *entry = Some(traced);
    found.then_some(Ok(()))
}

fn predecode_surface(
    local: &DecodeContext<'_>,
    records: &[&Record],
    view: &RecordTableView,
    token_table: &nurbs::toks::SubtypeTable,
    surf_pos: usize,
) -> Option<PreDecodedSurface> {
    let decodes = CarrierDecodes {
        table: token_table,
        shared: None,
    };
    let tokens = &records[surf_pos].tokens;
    let mut procedural = None;
    if (view.flags[surf_pos] & FLAG_HAS_SUBTYPE_OPEN) != 0 {
        recorded(local, &mut procedural, || {
            decodes.procedural_surface(local, tokens)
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
            decodes.surface_cache(local, tokens, fit)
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
    let decodes = CarrierDecodes {
        table: token_table,
        shared: None,
    };
    let tokens = &records[c_pos].tokens;
    let mut entry = PreDecodedCurve::default();
    stored_curve(
        || {
            recorded(local, &mut entry.procedural, || {
                decodes.procedural_curve(local, tokens)
            })
        },
        || {
            recorded(local, &mut entry.cacheless, || {
                decodes.cacheless_curve(local, tokens)
            })
        },
        || recorded(local, &mut entry.isoline, || decodes.isoline(local, tokens)),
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
    let (traced, _) = Traced::record(local, || {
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
    })
    .ok()?;
    (!used_construction.get()).then_some(traced).flatten()
}
