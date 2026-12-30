// SPDX-License-Identifier: Apache-2.0
//! The tessellation of one face.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::ids::{CoedgeId, FaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Edge, Face, FaceLoops, LoopBoundary, Sense};

use crate::boundary::{trace, EdgeCache, Sampler, TracedLoop};
use crate::domain::{clockwise_on_open_carrier, regions, reversed, Frame, Node, Region, Ring};
use crate::pcurve::DerivedPcurve;
use crate::plane::{cross, dot, length, scaled, sub, unit, Uv};
use crate::refine::{Limits, Mesh};
use crate::refusal::Refusal;
use crate::surface::Carrier;
use crate::triangulate::{triangulate, Rings};
use crate::Options;
use cadmpeg_core::decode::WorkBudget;

const JUNCTION_RATIO: f64 = 1e-7;
const FACE_WORK: usize = 1 << 28;
const FOLDED_SHARE: f64 = 1e-3;
const DEGENERATE_AREA_RATIO: f64 = 1e-20;
const ISO_LINE_RATIO: f64 = 1e-9;

/// One coedge of a face in the face's parameter plane, in traversal order.
#[derive(Debug, Clone, PartialEq)]
pub struct CoedgeTrace {
    /// The traced coedge.
    pub coedge: CoedgeId,
    /// Parameters on the face's surface. A seam traced twice by one loop
    /// lies a whole period apart in its two uses.
    pub uv: Vec<[f64; 2]>,
    /// The model points of the samples: edge-curve points, or the pole of a
    /// degenerate edge.
    pub points: Vec<Point3>,
    /// The parameters come from the coedge's own pcurve.
    pub from_pcurve: bool,
    /// The pcurve derived to [`crate::Options::pcurve_tolerance`], where the
    /// options state one, the coedge has an edge curve and no pcurve of its
    /// own, and the chords of [`Self::uv`] miss that tolerance.
    pub derived: Option<DerivedPcurve>,
}

/// The triangles of one face.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceMesh {
    /// Vertex positions: edge samples on the boundary, surface points
    /// inside.
    pub positions: Vec<Point3>,
    /// Unit normals, oriented with the face.
    pub normals: Vec<Vector3>,
    /// Counterclockwise about the face's oriented normal.
    pub triangles: Vec<[usize; 3]>,
    /// The coedges of every loop, in loop order.
    pub coedges: Vec<CoedgeTrace>,
    /// The largest distance between a boundary sample and the surface.
    pub deviation: f64,
    /// Refinement stopped before its chord or angle limits were verified.
    pub refinement_exhausted: bool,
    /// At least one vertex had no surface normal and zero accumulated
    /// triangle normal, so a placeholder `+Z` normal was emitted.
    pub fallback_normals: bool,
    /// The stored face sense disagreed with its declared outer loop and was
    /// reversed to triangulate the face.
    pub sense_reversed: bool,
}

fn ring(traced: &TracedLoop<'_>, left: bool) -> Ring {
    let mut nodes = Vec::new();
    let count = traced.coedges.len();
    for (position, coedge) in traced.coedges.iter().enumerate() {
        let next_pos = if let Some(n) = position.checked_add(1) {
            if n < count {
                n
            } else {
                0
            }
        } else {
            0
        };
        let next = traced.coedges[next_pos].uv.first().copied();
        let samples = coedge.uv.len();
        for (at, (uv, point)) in coedge.uv.iter().zip(&coedge.points).enumerate() {
            let last = at.checked_add(1) == Some(samples);
            let jump = last
                && (position.checked_add(1).is_some_and(|n| n < count) || traced.closes_at_pole)
                && next.is_some_and(|next| {
                    let scale = 1.0 + uv[0].abs() + uv[1].abs();
                    (next[0] - uv[0]).abs().max((next[1] - uv[1]).abs()) > JUNCTION_RATIO * scale
                });
            if last && !jump {
                continue;
            }
            nodes.push(Node {
                uv: *uv,
                point: Some(*point),
                open: coedge.degenerate || jump,
            });
        }
    }
    if left {
        return Ring {
            nodes,
            closure: traced.closure,
        };
    }
    Ring {
        nodes: reversed(&nodes),
        closure: [-traced.closure[0], -traced.closure[1]],
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Scope<'t, 'ir> {
    pub(crate) index: &'t ModelIndex<'ir>,
    pub(crate) options: Options,
    pub(crate) admission: EvaluationAdmission<'t, 't>,
    pub(crate) edges: &'t EdgeCache,
}

pub(crate) fn boundary_edges<'ir>(index: &ModelIndex<'ir>, face: &FaceId) -> Vec<&'ir Edge> {
    let Some(face) = index.faces(face.as_str(), StandardIndex) else {
        return Vec::new();
    };
    face.loops
        .boundary()
        .into_iter()
        .flatten()
        .filter_map(|loop_id| index.loops(loop_id.as_str(), StandardIndex))
        .filter_map(|loop_| match &loop_.boundary {
            LoopBoundary::Ring(ring) => Some(ring.coedges()),
            LoopBoundary::Vertex { .. } => None,
        })
        .flatten()
        .filter_map(|coedge| index.coedges(coedge.as_str(), StandardIndex))
        .filter_map(|coedge| index.edges(coedge.edge.as_str(), StandardIndex))
        .collect()
}

pub(crate) fn tessellate(scope: Scope<'_, '_>, face_id: &FaceId) -> Result<FaceMesh, Refusal> {
    tessellate_within(scope, face_id, FACE_WORK)
}

pub(crate) fn tessellate_within(
    scope: Scope<'_, '_>,
    face_id: &FaceId,
    limit: usize,
) -> Result<FaceMesh, Refusal> {
    let index = scope.index;
    let options = scope.options;
    let face = index
        .faces(face_id.as_str(), StandardIndex)
        .ok_or_else(|| Refusal::new(format!("the face {face_id} is not in the model")))?;
    let work = WorkBudget::new(limit);
    let carrier = Carrier::new(index, &work, scope.admission, &face.surface)?;
    let sense = if face.sense == Sense::Reversed {
        -1.0
    } else {
        1.0
    };
    let mut orientation = sense * carrier.normal_sign;
    let sampler = Sampler {
        index,
        work: &work,
        admission: scope.admission,
        chord: options.chord,
        angle: options.angle,
    };
    let mut sense_reversed = false;
    let (traced_loops, regions) =
        match layout(&sampler, scope.edges, &carrier, face, orientation > 0.0) {
            Err(refusal) if refusal.misoriented => {
                let laid = layout(&sampler, scope.edges, &carrier, face, orientation < 0.0)
                    .map_err(|_| refusal)?;
                orientation = -orientation;
                sense_reversed = true;
                laid
            }
            laid => laid?,
        };
    let mut mesh = Mesh {
        uv: Vec::new(),
        points: Vec::new(),
        normals: Vec::new(),
        scales: Vec::new(),
        triangles: Vec::new(),
        anisotropy: [1.0, 1.0],
    };
    let mut planar = carrier.planar();
    let mut structured = false;
    let single = regions.len() == 1;
    let mut fixed = Vec::new();
    let mut facets = Vec::new();
    for region in regions {
        let mut rings_by_index = Vec::new();
        for nodes in std::iter::once(&region.outer).chain(&region.holes) {
            let start = mesh.uv.len();
            for (at, node) in nodes.iter().enumerate() {
                let sample = carrier
                    .vertex_sample(node.uv, node.point)?
                    .ok_or_else(|| Refusal::new("a domain corner has no surface point"))?;
                if planar
                    && carrier
                        .point(node.uv)?
                        .is_none_or(|on| crate::plane::distance(on, sample.point) > options.chord)
                {
                    planar = false;
                }
                mesh.uv.push(node.uv);
                mesh.points.push(sample.point);
                mesh.normals.push(sample.normal);
                mesh.scales.push(sample.scales);
                let next_at = if let Some(n) = at.checked_add(1) {
                    if n < nodes.len() {
                        n
                    } else {
                        0
                    }
                } else {
                    0
                };
                fixed.push((!node.open).then(|| start.checked_add(next_at)).flatten());
            }
            let ring: Vec<_> = (start..mesh.uv.len()).collect();
            rings_by_index.push(ring);
        }
        let outer = rings_by_index.remove(0);
        if single
            && rings_by_index.is_empty()
            && carrier.apex.is_some()
            && carrier.axially_symmetric()
        {
            if let Some(sectors) = cone_fan(&carrier, &mut mesh, options)? {
                facets = sectors;
                fixed.resize(mesh.uv.len(), None);
                structured = true;
                continue;
            }
        }
        if single
            && rings_by_index.is_empty()
            && carrier.is_torus()
            && carrier.pole_circles.is_empty()
        {
            if let Some(strip) = torus_strip(&carrier, &mut mesh, options)? {
                facets = strip;
                fixed.resize(mesh.uv.len(), None);
                structured = true;
                continue;
            }
        }
        let triangles = triangulate(Rings {
            points: &mesh.uv,
            outer,
            holes: rings_by_index,
        })?;
        facets.extend(triangles);
    }
    mesh.triangles = crate::refine::adjacency(facets, &fixed)?;
    let limits = Limits {
        chord: options.chord,
        angle: options.angle,
        max_vertices: options.max_vertices,
    };
    let grid = if structured {
        None
    } else {
        mesh.grid(&carrier, &limits)?
    };
    let unrefined = mesh.stretched().then(|| mesh.clone());
    if !structured {
        mesh.flip()?;
    }
    let mut refinement_exhausted =
        !structured && !planar && mesh.refine(&carrier, &limits, grid.as_ref())?;
    if let Some(original) = unrefined.filter(|_| mesh.folded()) {
        mesh = original;
        mesh.anisotropy = [1.0, 1.0];
        mesh.flip()?;
        refinement_exhausted = mesh.refine(&carrier, &limits, grid.as_ref())?;
    }
    if (work.exhausted() || work.remaining() == 0) && mesh.folded_share() > FOLDED_SHARE {
        return Err(Refusal::new(
            "the face's evaluation work ran out and left its mesh folded",
        ));
    }
    let mut coedges = Vec::new();
    let mut deviation = 0.0_f64;
    for traced in traced_loops {
        for coedge in traced.coedges {
            refinement_exhausted |= coedge.refinement_exhausted;
            let derived = match options.pcurve_tolerance {
                Some(tolerance) if !coedge.from_pcurve && !coedge.degenerate => {
                    crate::pcurve::derive(&sampler, &carrier, &coedge, tolerance)?
                }
                _ => None,
            };
            if !coedge.degenerate {
                for (uv, point) in coedge.uv.iter().zip(&coedge.points) {
                    if carrier
                        .point(*uv)?
                        .is_some_and(|on| crate::plane::distance(on, *point) <= deviation)
                    {
                        continue;
                    }
                    if let Some((gap, _)) = carrier.deviation(*point, *uv)? {
                        deviation = deviation.max(gap);
                    }
                }
            }
            let derived = derived.map(|(derived, off)| {
                deviation = deviation.max(off);
                derived
            });
            coedges.push(CoedgeTrace {
                coedge: coedge.coedge.id.clone(),
                uv: coedge.uv,
                points: coedge.points,
                from_pcurve: coedge.from_pcurve,
                derived,
            });
        }
    }
    Ok(finish(
        &carrier,
        mesh,
        orientation,
        coedges,
        deviation,
        refinement_exhausted,
        sense_reversed,
    ))
}

fn cone_fan(
    carrier: &Carrier<'_, '_>,
    mesh: &mut Mesh,
    options: Options,
) -> Result<Option<Vec<[usize; 3]>>, Refusal> {
    use cadmpeg_ir::compare::floats_agree;
    let Some(apex) = carrier.apex else {
        return Ok(None);
    };
    let n = mesh.uv.len();
    if n < 5 || n > options.max_vertices / 2 {
        return Ok(None);
    }
    let Some(base) = n.checked_sub(2) else {
        return Ok(None);
    };
    let Some(base_prev) = base.checked_sub(1) else {
        return Ok(None);
    };
    let Some(base_next) = base.checked_add(1) else {
        return Ok(None);
    };
    let level = mesh.uv[0][1];
    if !mesh.uv[base..].iter().all(|uv| floats_agree(uv[1], apex))
        || !mesh.uv[..base].iter().all(|uv| floats_agree(uv[1], level))
        || !floats_agree((mesh.uv[base_prev][0] - mesh.uv[0][0]).abs(), TAU)
        || !floats_agree(mesh.uv[base][0], mesh.uv[base_prev][0])
        || !floats_agree(mesh.uv[base_next][0], mesh.uv[0][0])
    {
        return Ok(None);
    }
    let mut sectors = Vec::with_capacity(base_prev);
    for i in 0..base_prev {
        let Some(j) = i.checked_add(1) else {
            return Ok(None);
        };
        let (a, b) = (mesh.uv[i], mesh.uv[j]);
        let (Some(first), Some(second)) = (mesh.normals[i], mesh.normals[j]) else {
            return Ok(None);
        };
        let Some(middle) = carrier.point(crate::plane::midpoint(a, b))? else {
            return Ok(None);
        };
        if (b[0] - a[0]) * (apex - level) <= 0.0
            || (b[0] - a[0]).abs() > std::f64::consts::PI
            || crate::plane::angle(first, second) > options.angle
            || crate::plane::distance(middle, crate::plane::mid3(mesh.points[i], mesh.points[j]))
                > options.chord
        {
            return Ok(None);
        }
        let Some(apex_idx) = base.checked_add(i) else {
            return Ok(None);
        };
        sectors.push([i, j, apex_idx]);
    }
    let tip = mesh.points[base];
    mesh.uv.truncate(base);
    mesh.points.truncate(base);
    mesh.normals.truncate(base);
    mesh.scales.truncate(base);
    for &[i, j, _] in &sectors {
        mesh.uv.push([mesh.uv[i][0].midpoint(mesh.uv[j][0]), apex]);
        mesh.points.push(tip);
        mesh.scales.push([0.0, mesh.scales[i][1]]);
        mesh.normals.push(None);
    }
    Ok(Some(sectors))
}

struct TorusRings {
    split: usize,
    v_lo: f64,
    v_hi: f64,
    lower: Vec<usize>,
    upper: Vec<usize>,
}

fn torus_strip_rings(mesh: &Mesh) -> Option<TorusRings> {
    use cadmpeg_ir::compare::floats_agree;
    let n = mesh.uv.len();
    if n < 6 || mesh.normals.iter().any(Option::is_none) {
        return None;
    }
    let v0 = mesh.uv[0][1];
    let split = mesh.uv.iter().position(|uv| !floats_agree(uv[1], v0))?;
    if split < 3 || n.checked_sub(split).is_none_or(|rest| rest < 3) {
        return None;
    }
    let v1 = mesh.uv[split][1];
    if floats_agree(v0, v1) || !mesh.uv[split..].iter().all(|uv| floats_agree(uv[1], v1)) {
        return None;
    }
    let mut first: Vec<usize> = (0..split).collect();
    let mut second: Vec<usize> = (split..n).collect();
    for ring in [&mut first, &mut second] {
        let (&first_idx, &last_idx) = (ring.first()?, ring.last()?);
        if mesh.uv[last_idx][0] < mesh.uv[first_idx][0] {
            ring.reverse();
        }
        let u_start = mesh.uv[*ring.first()?][0];
        let u_end = mesh.uv[*ring.last()?][0];
        if !floats_agree(u_end - u_start, TAU)
            || ring
                .windows(2)
                .any(|pair| mesh.uv[pair[1]][0] <= mesh.uv[pair[0]][0])
        {
            return None;
        }
    }
    let (v_lo, lower, v_hi, upper) = if v0 < v1 {
        (v0, first, v1, second)
    } else {
        (v1, second, v0, first)
    };
    Some(TorusRings {
        split,
        v_lo,
        v_hi,
        lower,
        upper,
    })
}

fn zipper_band(uv: &[Uv], low: &[usize], high: &[usize], out: &mut Vec<[usize; 3]>) {
    let (mut i, mut k) = (0_usize, 0_usize);
    while i.checked_add(1).is_some_and(|next| next < low.len())
        || k.checked_add(1).is_some_and(|next| next < high.len())
    {
        let next_i = i.checked_add(1);
        let next_k = k.checked_add(1);
        let take_low = if next_i.is_none_or(|ni| ni >= low.len()) {
            false
        } else if next_k.is_none_or(|nk| nk >= high.len()) {
            true
        } else {
            let (Some(ni), Some(nk)) = (next_i, next_k) else {
                break;
            };
            uv[low[ni]][0] <= uv[high[nk]][0]
        };
        if take_low {
            let Some(ni) = next_i else {
                break;
            };
            out.push([low[i], low[ni], high[k]]);
            i = ni;
        } else {
            let Some(nk) = next_k else {
                break;
            };
            out.push([low[i], high[nk], high[k]]);
            k = nk;
        }
    }
}

fn torus_strip(
    carrier: &Carrier<'_, '_>,
    mesh: &mut Mesh,
    options: Options,
) -> Result<Option<Vec<[usize; 3]>>, Refusal> {
    use cadmpeg_core::convert::f64_from_index;
    use cadmpeg_ir::compare::floats_agree;
    let n = mesh.uv.len();
    if n > options.max_vertices || !options.chord.is_finite() || !options.angle.is_finite() {
        return Ok(None);
    }
    let Some(rings) = torus_strip_rings(mesh) else {
        return Ok(None);
    };
    let TorusRings {
        split,
        v_lo,
        v_hi,
        lower,
        upper,
    } = rings;
    let aligned = lower.len() == upper.len()
        && lower
            .iter()
            .zip(&upper)
            .all(|(&lo, &hi)| floats_agree(mesh.uv[lo][0], mesh.uv[hi][0]));
    let span_v = v_hi - v_lo;
    let scale_v = mesh.scales[lower[0]][1];
    let curv_v = carrier
        .curvature(mesh.uv[lower[0]], 1, span_v, scale_v)?
        .abs();
    let length_v = span_v * scale_v;
    let initial_rows = if curv_v > 0.0 && options.chord > 0.0 && options.angle > 0.0 {
        let allowed = (8.0 * options.chord / curv_v)
            .sqrt()
            .min(options.angle / curv_v)
            .min(length_v);
        crate::count::ceil_count(length_v / allowed)
            .unwrap_or(1)
            .max(1)
    } else {
        1
    };
    let max_rows = if aligned {
        initial_rows
            .checked_mul(4)
            .map_or(initial_rows, |cap| cap.max(64))
    } else {
        initial_rows
            .checked_add(8)
            .map_or(initial_rows, |cap| cap.max(16))
    };
    let row_index = |row: usize, rows: usize| -> Option<f64> {
        let denom = f64_from_index(rows)?;
        let num = f64_from_index(row)?;
        Some(v_lo + span_v * (num / denom))
    };
    for rows in initial_rows..=max_rows {
        let trans = if aligned {
            0
        } else {
            (0..rows)
                .max_by(|&a, &b| {
                    let score = |row: usize| {
                        let v_mid = 2_usize
                            .checked_mul(row)
                            .and_then(|r2| r2.checked_add(1))
                            .zip(2_usize.checked_mul(rows))
                            .and_then(|(num, denom)| row_index(num, denom))
                            .unwrap_or(v_lo);
                        carrier.torus_latitude_cos(v_mid).map_or(0.0, f64::abs)
                    };
                    score(a).total_cmp(&score(b))
                })
                .unwrap_or(0)
        };
        let extra_count = if aligned {
            rows.checked_sub(1)
                .and_then(|inner| inner.checked_mul(lower.len()))
        } else {
            trans.checked_mul(lower.len()).and_then(|a| {
                rows.checked_sub(1)?
                    .checked_sub(trans)?
                    .checked_mul(upper.len())?
                    .checked_add(a)
            })
        };
        let Some(extra_count) = extra_count else {
            return Ok(None);
        };
        if n.checked_add(extra_count)
            .is_none_or(|total| total > options.max_vertices)
        {
            return Ok(None);
        }
        let mut extra_uv = Vec::with_capacity(extra_count);
        let mut extra_points = Vec::with_capacity(extra_count);
        let mut extra_normals = Vec::with_capacity(extra_count);
        let mut extra_scales = Vec::with_capacity(extra_count);
        let row_cap = rows
            .checked_add(1)
            .ok_or_else(|| Refusal::new("too many rows"))?;
        let mut row_nodes: Vec<Vec<usize>> = Vec::with_capacity(row_cap);
        row_nodes.push(lower.clone());
        let mut sampled = true;
        for row in 1..rows {
            let Some(v) = row_index(row, rows) else {
                sampled = false;
                break;
            };
            let source = if aligned || row <= trans {
                &lower
            } else {
                &upper
            };
            let mut indices = Vec::with_capacity(source.len());
            for &src in source {
                let uv = [mesh.uv[src][0], v];
                let Some(sample) = carrier.vertex_sample(uv, None)? else {
                    sampled = false;
                    break;
                };
                if sample.normal.is_none() {
                    sampled = false;
                    break;
                }
                let Some(idx) = n.checked_add(extra_uv.len()) else {
                    return Ok(None);
                };
                indices.push(idx);
                extra_uv.push(uv);
                extra_points.push(sample.point);
                extra_normals.push(sample.normal);
                extra_scales.push(sample.scales);
            }
            if !sampled {
                break;
            }
            row_nodes.push(indices);
        }
        if !sampled {
            return Ok(None);
        }
        row_nodes.push(upper.clone());
        let get_uv = |idx: usize| {
            if let Some(off) = idx.checked_sub(n) {
                extra_uv[off]
            } else {
                mesh.uv[idx]
            }
        };
        let get_point = |idx: usize| {
            if let Some(off) = idx.checked_sub(n) {
                extra_points[off]
            } else {
                mesh.points[idx]
            }
        };
        let get_normal = |idx: usize| {
            if let Some(off) = idx.checked_sub(n) {
                extra_normals[off]
            } else {
                mesh.normals[idx]
            }
        };
        let forward_tri = |[a, b, c]: [usize; 3]| -> bool {
            let (pa, pb, pc) = (get_point(a), get_point(b), get_point(c));
            let facing = cross(sub(pb, pa), sub(pc, pa));
            let edge_on = f64::from(f32::EPSILON) * length(facing);
            [a, b, c]
                .into_iter()
                .filter_map(get_normal)
                .all(|normal| dot(facing, normal) >= edge_on)
        };
        let Some(tri_cap) = lower
            .len()
            .checked_add(upper.len())
            .and_then(|ring| rows.checked_mul(ring))
        else {
            return Ok(None);
        };
        let mut tris = Vec::with_capacity(tri_cap);
        let mut all_uv = Vec::new();
        for row in 0..rows {
            let Some(next_row) = row.checked_add(1) else {
                return Ok(None);
            };
            let (low, high) = (&row_nodes[row], &row_nodes[next_row]);
            if low.len() == high.len() && (aligned || row != trans) {
                if let Some(last_i) = low.len().checked_sub(1) {
                    for i in 0..last_i {
                        let Some(next_i) = i.checked_add(1) else {
                            return Ok(None);
                        };
                        let (lo0, lo1, hi1, hi0) = (low[i], low[next_i], high[next_i], high[i]);
                        let first_pair = [[lo0, lo1, hi1], [lo0, hi1, hi0]];
                        let second_pair = [[lo0, lo1, hi0], [lo1, hi1, hi0]];
                        if first_pair.into_iter().all(forward_tri) {
                            tris.extend(first_pair);
                        } else if second_pair.into_iter().all(forward_tri) {
                            tris.extend(second_pair);
                        } else {
                            tris.extend(first_pair);
                        }
                    }
                }
            } else {
                if all_uv.is_empty() {
                    all_uv.extend_from_slice(&mesh.uv);
                    all_uv.extend_from_slice(&extra_uv);
                }
                zipper_band(&all_uv, low, high, &mut tris);
            }
        }
        let mut ok = true;
        for &tri in &tris {
            let [a, b, c] = tri;
            if !forward_tri(tri) {
                ok = false;
                break;
            }
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let on_boundary = p < n && q < n && (p < split) == (q < split);
                if on_boundary {
                    continue;
                }
                let (Some(np), Some(nq)) = (get_normal(p), get_normal(q)) else {
                    ok = false;
                    break;
                };
                if crate::plane::angle(np, nq) > options.angle {
                    ok = false;
                    break;
                }
                let mid_uv = crate::plane::midpoint(get_uv(p), get_uv(q));
                let Some(on) = carrier.point(mid_uv)? else {
                    ok = false;
                    break;
                };
                if crate::plane::distance(on, crate::plane::mid3(get_point(p), get_point(q)))
                    > options.chord
                {
                    ok = false;
                    break;
                }
            }
            if !ok {
                break;
            }
            let centre_uv = [
                (get_uv(a)[0] + get_uv(b)[0] + get_uv(c)[0]) / 3.0,
                (get_uv(a)[1] + get_uv(b)[1] + get_uv(c)[1]) / 3.0,
            ];
            let Some(on) = carrier.point(centre_uv)? else {
                ok = false;
                break;
            };
            let centre_pt = crate::plane::centroid3(get_point(a), get_point(b), get_point(c));
            if crate::plane::distance(on, centre_pt) > options.chord {
                ok = false;
                break;
            }
        }
        if ok {
            mesh.uv.extend(extra_uv);
            mesh.points.extend(extra_points);
            mesh.normals.extend(extra_normals);
            mesh.scales.extend(extra_scales);
            return Ok(Some(tris));
        }
    }
    Ok(None)
}

fn layout<'ir>(
    sampler: &Sampler<'_, 'ir>,
    cache: &EdgeCache,
    carrier: &Carrier<'_, 'ir>,
    face: &'ir Face,
    left: bool,
) -> Result<(Vec<TracedLoop<'ir>>, Vec<Region>), Refusal> {
    let index = sampler.index;
    let mut traced_loops = Vec::new();
    let mut declared_outer = None;
    let mut poles: Vec<(Uv, Option<Point3>)> = Vec::new();
    let boundary = face.loops.boundary().ok_or_else(|| {
        Refusal::new(format!(
            "the face {} does not state its boundary in full, so its extent is not stated",
            face.id
        ))
    })?;
    for loop_id in boundary {
        let loop_ = index
            .loops(loop_id.as_str(), StandardIndex)
            .ok_or_else(|| Refusal::new(format!("the loop {loop_id} is not in the model")))?;
        match &loop_.boundary {
            LoopBoundary::Vertex { vertex, .. } => {
                let vertex = index
                    .vertices(vertex.as_str(), StandardIndex)
                    .and_then(|vertex| index.points(vertex.point.as_str(), StandardIndex));
                if let Some(point) = vertex {
                    let point = point.position().get();
                    if let Some(uv) = carrier.invert(point, None)? {
                        poles.push((uv, Some(point)));
                    }
                }
            }
            LoopBoundary::Ring(ring) => {
                let coedges = ring
                    .coedges()
                    .iter()
                    .map(|id| {
                        index.coedges(id.as_str(), StandardIndex).ok_or_else(|| {
                            Refusal::new(format!("the coedge {id} is not in the model"))
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if matches!(&face.loops, FaceLoops::Classified { outer, .. } if outer == loop_id) {
                    declared_outer = Some(traced_loops.len());
                }
                traced_loops.push(trace(sampler, cache, carrier, &coedges, left)?);
            }
        }
    }
    if let Some(apex) = carrier.apex {
        poles.push(([0.0, apex], carrier.point([0.0, apex])?));
    }
    for &circle in &carrier.pole_circles {
        let point = carrier.point([0.0, circle])?;
        for turn in [-TAU, 0.0, TAU] {
            poles.push(([0.0, circle + turn], point));
        }
    }
    let frame = Frame {
        periods: carrier.periods,
        domain: carrier
            .domain
            .filter(|_| carrier.pole_circles.is_empty() || traced_loops.is_empty()),
        poles,
        narrow: sampler.chord,
    };
    let rings: Vec<Ring> = traced_loops
        .iter()
        .map(|traced| ring(traced, left))
        .collect();
    if let Some(outer) = declared_outer.and_then(|at| rings.get(at)) {
        if clockwise_on_open_carrier(outer, &frame)? {
            return Err(Refusal::misoriented(
                "the declared outer loop runs clockwise around the face",
            ));
        }
    }
    Ok((traced_loops, regions(rings, &frame)?))
}

fn on_iso_line(uv: &[Uv], scales: &[[f64; 2]], corners: [usize; 3]) -> bool {
    let mut spread = [0.0_f64; 2];
    for (axis, width) in spread.iter_mut().enumerate() {
        let metric = corners
            .iter()
            .map(|corner| scales[*corner][axis])
            .sum::<f64>()
            / 3.0;
        let values = corners.map(|corner| uv[corner][axis] * metric);
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        *width = high - low;
    }
    (0..2).any(|axis| {
        let other = usize::from(axis == 0);
        spread[axis] <= ISO_LINE_RATIO * spread[other]
    })
}

fn finish(
    carrier: &Carrier<'_, '_>,
    mesh: Mesh,
    orientation: f64,
    coedges: Vec<CoedgeTrace>,
    deviation: f64,
    refinement_exhausted: bool,
    sense_reversed: bool,
) -> FaceMesh {
    let smallest = DEGENERATE_AREA_RATIO * carrier.size * carrier.size;
    let mut triangles = Vec::new();
    let mut accumulated: Vec<Vector3> = vec![Vector3::new(0.0, 0.0, 0.0); mesh.points.len()];
    for [a, b, c] in mesh.triangles.into_iter().map(crate::refine::Tri::corners) {
        let (pa, pb, pc) = (mesh.points[a], mesh.points[b], mesh.points[c]);
        let normal = cross(sub(pb, pa), sub(pc, pa));
        if length(normal) <= smallest || on_iso_line(&mesh.uv, &mesh.scales, [a, b, c]) {
            continue;
        }
        let triangle = if orientation > 0.0 {
            [a, b, c]
        } else {
            [a, c, b]
        };
        let facing = scaled(normal, orientation);
        for corner in [a, b, c] {
            let sum = accumulated[corner];
            accumulated[corner] =
                Vector3::new(sum.x + facing.x, sum.y + facing.y, sum.z + facing.z);
        }
        triangles.push(triangle);
    }
    let mut fallback_normals = false;
    let normals = mesh
        .normals
        .iter()
        .zip(&accumulated)
        .map(|(surface, sum)| {
            let averaged = unit(*sum);
            let fallback = averaged.unwrap_or(Vector3::new(0.0, 0.0, 1.0));
            match *surface {
                Some(normal) => {
                    let oriented = scaled(normal, orientation);
                    if dot(oriented, fallback) < 0.0 && length(*sum) > 0.0 {
                        scaled(oriented, -1.0)
                    } else {
                        oriented
                    }
                }
                None => {
                    if averaged.is_none() {
                        fallback_normals = true;
                    }
                    fallback
                }
            }
        })
        .collect();
    FaceMesh {
        positions: mesh.points,
        normals,
        triangles,
        coedges,
        deviation,
        refinement_exhausted,
        fallback_normals,
        sense_reversed,
    }
}

#[cfg(test)]
mod tests;
