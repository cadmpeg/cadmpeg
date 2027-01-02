// SPDX-License-Identifier: Apache-2.0
//! Exact closed planar convex `cadmpeg-ir` B-rep lowering for BRL-CAD v5
//! `ID_ARB8` (including ARB7/ARB6/ARB5/ARB4) and `ID_ARBN`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_ir::tessellation::fan_indices;
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, EdgeId};
use cadmpeg_ir::topology::{Color, Loop, LoopBoundary, LoopRing, Sense};
use cadmpeg_ir::CadIr;

use crate::csg::{ParsedArb8, ParsedArbn};
use crate::csg_geom::{
    frame_from_axis, pt3, v_add, v_cross, v_dist, v_dot, v_len, v_neg, v_norm, v_scale, v_sub,
    vec3, BrepBuilder, MIN_GEOM_EPS,
};

/// Maximum clip planes allowed in `ID_ARBN` half-space intersection.
// resource-cap: MAX_ARBN_INTERSECT_PLANES = 2
const MAX_ARBN_INTERSECT_PLANES: usize = 256;

/// Relative tolerance for merging coincident `ID_ARB8` vertices.
const ARB_MERGE_REL_TOL: f64 = 1.0e-6;

/// Relative tolerance for planar face validation and warped-quad splitting.
const PLANARITY_REL_TOL: f64 = 1.0e-4;

/// Normal-alignment tolerance when deduplicating convex-hull planes.
const COPLANAR_NORMAL_DOT_EPS: f64 = 1.0e-7;

/// Scale multiplier for the initial synthetic `ID_ARBN` bounding cube.
const ARBN_BOUND_SCALE: f64 = 1.0e5;

/// Relative half-space clipping tolerance for `ID_ARBN` polygon cuts.
const ARBN_CLIP_REL_EPS: f64 = 1.0e-7;

/// Relative tolerance for merging vertices across surviving `ID_ARBN` faces.
const ARBN_MERGE_REL_TOL: f64 = 1.0e-5;

// ---------------------------------------------------------------------------
// Planar convex solid builder (shared by ID_ARB8 and ID_ARBN)
// ---------------------------------------------------------------------------

struct PlanarFaceInput {
    ring: Vec<usize>,
    normal: [f64; 3],
}

fn signed_polyhedron_volume(verts: &[[f64; 3]], faces: &[PlanarFaceInput]) -> f64 {
    let mut sum = 0.0_f64;
    for face in faces {
        if face.ring.len() < 3 {
            continue;
        }
        for [a, b, c] in fan_indices(face.ring.iter().copied()) {
            let (Some(&p0), Some(&p1), Some(&p2)) = (verts.get(a), verts.get(b), verts.get(c))
            else {
                continue;
            };
            sum += v_dot(p0, v_cross(p1, p2));
        }
    }
    sum / 6.0
}

fn emit_planar_convex_solid(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    verts: &[[f64; 3]],
    mut faces: Vec<PlanarFaceInput>,
    ir: &mut CadIr,
) -> Result<Option<BodyId>, CodecError> {
    if faces.len() < 4 || verts.len() < 4 {
        return Ok(None);
    }

    // Orient consistently outward using signed volume.
    let vol = signed_polyhedron_volume(verts, &faces);
    if !vol.is_finite() || vol.abs() <= MIN_GEOM_EPS {
        return Ok(None);
    }
    if vol < 0.0 {
        for f in &mut faces {
            f.ring.reverse();
            f.normal = v_neg(f.normal);
        }
    }

    // Validate 2-manifold closedness: every undirected edge must appear once
    // forward (u < v) and once reversed (u > v).
    let mut edge_dir_counts: BTreeMap<(usize, usize), (usize, usize)> = BTreeMap::new();
    for f in &faces {
        if f.ring.len() < 3 {
            return Ok(None);
        }
        let n = f.ring.len();
        for i in 0..n {
            let u = f.ring[i];
            let next_i = i.checked_add(1).map_or(0, |k| if k == n { 0 } else { k });
            let v = f.ring[next_i];
            if u == v || u >= verts.len() || v >= verts.len() {
                return Ok(None);
            }
            let (key, is_fwd) = if u < v {
                ((u, v), true)
            } else {
                ((v, u), false)
            };
            let entry = edge_dir_counts.entry(key).or_insert((0, 0));
            if is_fwd {
                entry.0 = entry.0.checked_add(1).unwrap_or(entry.0);
            } else {
                entry.1 = entry.1.checked_add(1).unwrap_or(entry.1);
            }
        }
    }
    if edge_dir_counts.is_empty() || edge_dir_counts.values().any(|&c| c != (1, 1)) {
        return Ok(None);
    }

    // Validate planarity of every face.
    let scale = verts
        .iter()
        .flat_map(|p| p.iter())
        .fold(1.0_f64, |acc, &c| acc.max(c.abs()));
    let plane_tol = PLANARITY_REL_TOL * scale;
    for f in &faces {
        let Some(&p0) = verts.get(f.ring[0]) else {
            return Ok(None);
        };
        let Some(unit_n) = v_norm(f.normal) else {
            return Ok(None);
        };
        for &vi in &f.ring {
            let Some(&pi) = verts.get(vi) else {
                return Ok(None);
            };
            if v_dot(unit_n, v_sub(pi, p0)).abs() > plane_tol {
                return Ok(None);
            }
        }
    }

    // Build exact CADIR B-rep.
    let mut b = BrepBuilder::new(obj_idx);
    let mut vert_ids = Vec::new();
    if vert_ids.try_reserve_exact(verts.len()).is_err() {
        return Ok(None);
    }
    for &p in verts {
        let Some(vid) = b.add_vertex(p) else {
            return Ok(None);
        };
        vert_ids.push(vid);
    }

    let mut edge_ids: BTreeMap<(usize, usize), EdgeId> = BTreeMap::new();
    for &(u, v) in edge_dir_counts.keys() {
        let (Some(&pu), Some(&pv)) = (verts.get(u), verts.get(v)) else {
            return Ok(None);
        };
        let delta = v_sub(pv, pu);
        let len = v_len(delta);
        let Some(dir) = v_norm(delta) else {
            return Ok(None);
        };
        let Ok(line) = LineCurve::try_new(pt3(pu), vec3(dir)) else {
            return Ok(None);
        };
        let Some(eid) = b.add_edge_bounded(
            SolvedCurveGeometry::Line(line),
            [0.0, len],
            vert_ids[u].clone(),
            vert_ids[v].clone(),
        ) else {
            return Ok(None);
        };
        edge_ids.insert((u, v), eid);
    }

    let mut edge_coedges: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for f in &faces {
        let Some(&p0) = verts.get(f.ring[0]) else {
            return Ok(None);
        };
        let Some((normal, u_axis, _)) = frame_from_axis(f.normal) else {
            return Ok(None);
        };
        let Ok(plane) = PlaneSurface::try_new(pt3(p0), vec3(normal), vec3(u_axis)) else {
            return Ok(None);
        };
        let surf_id = b.add_surface(SolvedSurfaceGeometry::Plane(plane));
        let face_id = b.alloc_face_id();
        let loop_id = b.alloc_loop_id();

        let n = f.ring.len();
        let mut loop_coedges = Vec::new();
        if loop_coedges.try_reserve_exact(n).is_err() {
            return Ok(None);
        }
        for i in 0..n {
            let u = f.ring[i];
            let next_i = i.checked_add(1).map_or(0, |k| if k == n { 0 } else { k });
            let v = f.ring[next_i];
            let (key, sense) = if u < v {
                ((u, v), Sense::Forward)
            } else {
                ((v, u), Sense::Reversed)
            };
            let Some(eid) = edge_ids.get(&key).cloned() else {
                return Ok(None);
            };
            let (Some(&pu), Some(&pv)) = (verts.get(u), verts.get(v)) else {
                return Ok(None);
            };
            let delta = v_sub(pv, pu);
            let len = v_len(delta);
            let Some(dir3) = v_norm(delta) else {
                return Ok(None);
            };
            let (uv_start, _) = plane.project(pt3(pu));
            let uv_dir = plane.project_direction(vec3(dir3));
            let Some(pcurve) = b.add_pcurve_line(
                surf_id.clone(),
                [uv_start.u, uv_start.v],
                [uv_dir.u, uv_dir.v],
                [0.0, len],
            ) else {
                return Ok(None);
            };
            let (ce_idx, ce_id) = b.add_coedge(loop_id.clone(), eid, sense, pcurve);
            edge_coedges.entry(key).or_default().push(ce_idx);
            loop_coedges.push(ce_id);
        }

        let Ok(ring) = LoopRing::new(loop_coedges, Vec::new()) else {
            return Ok(None);
        };
        b.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        b.add_face(face_id, surf_id, loop_id, Vec::new());
    }

    for pair in edge_coedges.values() {
        if pair.len() != 2 {
            return Ok(None);
        }
        b.pair_coedges(pair[0], pair[1]);
    }

    b.finish(ctx, name, color, ir).map(Some)
}

// ---------------------------------------------------------------------------
// ID_ARB8 (covers ARB8, ARB7, ARB6, ARB5, ARB4)
// ---------------------------------------------------------------------------

fn deduplicate_vertices(raw: &[[f64; 3]], tol: f64) -> (Vec<[f64; 3]>, Vec<usize>) {
    let mut grid = cadmpeg_ir::math::point_grid::PointGrid::<[f64; 3], 3>::new(tol);
    let remap = raw.iter().map(|&p| grid.weld(p)).collect();
    (grid.into_points(), remap)
}

fn collapse_ring(raw: &[usize]) -> Vec<usize> {
    let mut out = Vec::new();
    if out.try_reserve_exact(raw.len()).is_err() {
        return out;
    }
    for &idx in raw {
        if out.last().copied() != Some(idx) {
            out.push(idx);
        }
    }
    while out.len() >= 2 && out.first() == out.last() {
        out.pop();
    }
    out
}

fn face_normal_newell(verts: &[[f64; 3]], ring: &[usize]) -> Option<[f64; 3]> {
    let mut n = [0.0_f64; 3];
    let len = ring.len();
    for i in 0..len {
        let next_i = i.checked_add(1).map_or(0, |k| if k == len { 0 } else { k });
        let (Some(&a), Some(&b)) = (verts.get(ring[i]), verts.get(ring[next_i])) else {
            return None;
        };
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    v_norm(n)
}

pub(crate) fn lower_arb8(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    arb: &ParsedArb8,
    ir: &mut CadIr,
) -> Result<Option<BodyId>, CodecError> {
    // Standard BRL-CAD ARB8 face rings (0-based indices).
    const ARB8_FACES: [[usize; 4]; 6] = [
        [0, 1, 2, 3],
        [4, 7, 6, 5],
        [0, 4, 5, 1],
        [2, 6, 7, 3],
        [1, 5, 6, 2],
        [0, 3, 7, 4],
    ];

    let scale = arb
        .vertices
        .iter()
        .flat_map(|p| p.iter())
        .fold(1.0_f64, |acc, &c| acc.max(c.abs()));
    let tol = ARB_MERGE_REL_TOL * scale;
    let (verts, remap) = deduplicate_vertices(&arb.vertices, tol);
    if verts.len() < 4 {
        return Ok(None);
    }

    let plane_tol = PLANARITY_REL_TOL * scale;
    let mut faces = Vec::new();
    for raw_face in &ARB8_FACES {
        let mapped = [
            remap[raw_face[0]],
            remap[raw_face[1]],
            remap[raw_face[2]],
            remap[raw_face[3]],
        ];
        let ring = collapse_ring(&mapped);
        if ring.len() < 3 {
            continue;
        }
        // Check planarity; split warped quads into 2 triangles.
        let Some(normal) = face_normal_newell(&verts, &ring) else {
            continue;
        };
        let p0 = verts[ring[0]];
        let is_planar = ring
            .iter()
            .all(|&vi| v_dot(normal, v_sub(verts[vi], p0)).abs() <= plane_tol);
        if is_planar || ring.len() == 3 {
            faces.push(PlanarFaceInput { ring, normal });
        } else if ring.len() == 4 {
            let mut halves = fan_indices(ring.iter().copied()).map(Vec::from);
            if let (Some(t0), Some(t1)) = (halves.next(), halves.next()) {
                if let (Some(n0), Some(n1)) = (
                    face_normal_newell(&verts, &t0),
                    face_normal_newell(&verts, &t1),
                ) {
                    faces.push(PlanarFaceInput {
                        ring: t0,
                        normal: n0,
                    });
                    faces.push(PlanarFaceInput {
                        ring: t1,
                        normal: n1,
                    });
                }
            }
        }
    }

    if let Some(body_id) = emit_planar_convex_solid(ctx, obj_idx, name, color, &verts, faces, ir)? {
        return Ok(Some(body_id));
    }

    // Fallback for non-standard collapsed vertex orderings: compute exact
    // convex hull facets directly from the unique vertices (at most 8 points).
    let hull_faces = convex_hull_facets(&verts, tol);
    emit_planar_convex_solid(ctx, obj_idx, name, color, &verts, hull_faces, ir)
}

/// Computes outward-oriented convex polygon facets for a small set of 3D
/// vertices (used as a fallback for non-canonical collapsed `ID_ARB8` forms).
fn convex_hull_facets(verts: &[[f64; 3]], tol: f64) -> Vec<PlanarFaceInput> {
    let n = verts.len();
    if n < 4 {
        return Vec::new();
    }
    let centroid = v_scale(
        verts.iter().copied().fold([0.0; 3], v_add),
        1.0 / f64::from(u32::try_from(n).unwrap_or(1)),
    );
    let mut seen_planes: Vec<([f64; 3], f64)> = Vec::new();
    let mut out = Vec::new();

    for i in 0..n {
        let Some(j_start) = i.checked_add(1) else {
            break;
        };
        for j in j_start..n {
            let Some(k_start) = j.checked_add(1) else {
                break;
            };
            for k in k_start..n {
                let e1 = v_sub(verts[j], verts[i]);
                let e2 = v_sub(verts[k], verts[i]);
                let Some(mut normal) = v_norm(v_cross(e1, e2)) else {
                    continue;
                };
                if v_dot(normal, v_sub(verts[i], centroid)) < 0.0 {
                    normal = v_neg(normal);
                }
                let d = v_dot(normal, verts[i]);
                if !verts.iter().all(|&p| v_dot(normal, p) <= d + tol) {
                    continue;
                }
                let dup = seen_planes.iter().any(|&(sn, sd)| {
                    v_dot(sn, normal) > 1.0 - COPLANAR_NORMAL_DOT_EPS && (sd - d).abs() <= tol
                });
                if dup {
                    continue;
                }
                seen_planes.push((normal, d));
                let mut on_plane: Vec<usize> = (0..n)
                    .filter(|&vi| (v_dot(normal, verts[vi]) - d).abs() <= tol)
                    .collect();
                if on_plane.len() < 3 {
                    continue;
                }
                order_coplanar_ccw(verts, &mut on_plane, normal);
                out.push(PlanarFaceInput {
                    ring: on_plane,
                    normal,
                });
            }
        }
    }
    out
}

fn order_coplanar_ccw(verts: &[[f64; 3]], indices: &mut [usize], normal: [f64; 3]) {
    let Some((_, u_axis, v_axis)) = frame_from_axis(normal) else {
        return;
    };
    let count = indices.len();
    if count < 3 {
        return;
    }
    let center = v_scale(
        indices
            .iter()
            .fold([0.0; 3], |acc, &i| v_add(acc, verts[i])),
        1.0 / f64::from(u32::try_from(count).unwrap_or(1)),
    );
    indices.sort_by(|&a, &b| {
        let da = v_sub(verts[a], center);
        let db = v_sub(verts[b], center);
        let ang_a = v_dot(da, v_axis).atan2(v_dot(da, u_axis));
        let ang_b = v_dot(db, v_axis).atan2(v_dot(db, u_axis));
        ang_a.total_cmp(&ang_b)
    });
}

// ---------------------------------------------------------------------------
// ID_ARBN (convex half-space intersection via polygon clipping)
// ---------------------------------------------------------------------------

struct ClipFace {
    verts: Vec<[f64; 3]>,
    normal: [f64; 3],
    is_sentinel: bool,
}

pub(crate) fn lower_arbn(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    arbn: &ParsedArbn,
    ir: &mut CadIr,
) -> Result<Option<BodyId>, CodecError> {
    if arbn.planes.len() < 4 || arbn.planes.len() > MAX_ARBN_INTERSECT_PLANES {
        return Ok(None);
    }

    // Normalize planes `n . p <= d`.
    let mut planes = Vec::new();
    if planes.try_reserve_exact(arbn.planes.len()).is_err() {
        return Ok(None);
    }
    let mut max_d = 1.0_f64;
    for &[nx, ny, nz, d] in &arbn.planes {
        let len = v_len([nx, ny, nz]);
        if !len.is_finite() || len <= MIN_GEOM_EPS || !d.is_finite() {
            return Ok(None);
        }
        let unit_n = [nx / len, ny / len, nz / len];
        let nd = d / len;
        max_d = max_d.max(nd.abs());
        planes.push((unit_n, nd));
    }

    let bound = ARBN_BOUND_SCALE * max_d;
    let eps = ARBN_CLIP_REL_EPS * max_d;
    let mut poly = initial_bounding_cube(bound);

    for &(normal, d) in &planes {
        let mut next_faces = Vec::new();
        if next_faces
            .try_reserve_exact(poly.len().checked_add(1).unwrap_or(poly.len()))
            .is_err()
        {
            return Ok(None);
        }
        let mut cap_points: Vec<[f64; 3]> = Vec::new();
        let mut clipped_any = false;

        for face in poly {
            let (kept, inters, dropped) = clip_polygon_halfspace(&face.verts, normal, d, eps);
            if dropped {
                clipped_any = true;
            }
            for p in inters {
                push_unique_point(&mut cap_points, p, eps * 10.0);
            }
            if kept.len() >= 3 {
                next_faces.push(ClipFace {
                    verts: kept,
                    normal: face.normal,
                    is_sentinel: face.is_sentinel,
                });
            }
        }

        if clipped_any && cap_points.len() >= 3 {
            let mut order: Vec<usize> = (0..cap_points.len()).collect();
            order_coplanar_ccw(&cap_points, &mut order, normal);
            let ordered_verts: Vec<[f64; 3]> = order.into_iter().map(|i| cap_points[i]).collect();
            if ordered_verts.len() >= 3 {
                next_faces.push(ClipFace {
                    verts: ordered_verts,
                    normal,
                    is_sentinel: false,
                });
            }
        }

        poly = next_faces;
        if poly.is_empty() {
            return Ok(None);
        }
    }

    // Any surviving sentinel bounding-cube face indicates an unbounded solid.
    if poly.iter().any(|f| f.is_sentinel) || poly.len() < 4 {
        return Ok(None);
    }

    // Deduplicate vertices across all surviving faces.
    let merge_tol = ARBN_MERGE_REL_TOL * max_d;
    let mut grid = cadmpeg_ir::math::point_grid::PointGrid::<[f64; 3], 3>::new(merge_tol);
    let mut faces = Vec::new();
    if faces.try_reserve_exact(poly.len()).is_err() {
        return Ok(None);
    }
    for face in &poly {
        let mut raw_ring = Vec::new();
        if raw_ring.try_reserve_exact(face.verts.len()).is_err() {
            return Ok(None);
        }
        for &p in &face.verts {
            raw_ring.push(grid.weld(p));
        }
        let ring = collapse_ring(&raw_ring);
        if ring.len() >= 3 {
            faces.push(PlanarFaceInput {
                ring,
                normal: face.normal,
            });
        }
    }
    let uniq_verts = grid.into_points();

    emit_planar_convex_solid(ctx, obj_idx, name, color, &uniq_verts, faces, ir)
}

fn initial_bounding_cube(b: f64) -> Vec<ClipFace> {
    let corners = [
        [-b, -b, -b],
        [b, -b, -b],
        [b, b, -b],
        [-b, b, -b],
        [-b, -b, b],
        [b, -b, b],
        [b, b, b],
        [-b, b, b],
    ];
    let spec: [([usize; 4], [f64; 3]); 6] = [
        ([0, 3, 2, 1], [0.0, 0.0, -1.0]),
        ([4, 5, 6, 7], [0.0, 0.0, 1.0]),
        ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
        ([2, 3, 7, 6], [0.0, 1.0, 0.0]),
        ([1, 2, 6, 5], [1.0, 0.0, 0.0]),
        ([3, 0, 4, 7], [-1.0, 0.0, 0.0]),
    ];
    spec.into_iter()
        .map(|(idx, normal)| ClipFace {
            verts: idx.into_iter().map(|i| corners[i]).collect(),
            normal,
            is_sentinel: true,
        })
        .collect()
}

fn push_unique_point(points: &mut Vec<[f64; 3]>, p: [f64; 3], tol: f64) {
    if !points.iter().any(|&q| v_dist(p, q) <= tol) {
        points.push(p);
    }
}

fn clip_polygon_halfspace(
    verts: &[[f64; 3]],
    normal: [f64; 3],
    plane_d: f64,
    eps: f64,
) -> (Vec<[f64; 3]>, Vec<[f64; 3]>, bool) {
    let count = verts.len();
    let mut out = Vec::new();
    if out
        .try_reserve_exact(count.checked_add(1).unwrap_or(count))
        .is_err()
    {
        return (out, Vec::new(), false);
    }
    let mut on_plane = Vec::new();
    let mut dropped_any = false;

    for idx in 0..count {
        let next_idx = idx
            .checked_add(1)
            .map_or(0, |k| if k == count { 0 } else { k });
        let cur_pt = verts[idx];
        let next_pt = verts[next_idx];
        let d_cur = v_dot(normal, cur_pt) - plane_d;
        let d_next = v_dot(normal, next_pt) - plane_d;
        let cur_out = d_cur > eps;
        let next_out = d_next > eps;
        if cur_out {
            dropped_any = true;
        }
        if d_cur.abs() <= eps {
            on_plane.push(cur_pt);
        }
        if !cur_out {
            out.push(cur_pt);
        }
        if cur_out != next_out {
            let denom = d_cur - d_next;
            if denom.abs() > MIN_GEOM_EPS {
                let frac = (d_cur / denom).clamp(0.0, 1.0);
                let hit = v_add(cur_pt, v_scale(v_sub(next_pt, cur_pt), frac));
                out.push(hit);
                on_plane.push(hit);
            }
        }
    }
    (out, on_plane, dropped_any)
}
