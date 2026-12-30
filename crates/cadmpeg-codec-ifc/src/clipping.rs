// SPDX-License-Identifier: Apache-2.0
//! Half-space plane clipping for `IFCBOOLEANCLIPPINGRESULT` (`DIFFERENCE`) solids.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

use crate::geom_math::{
    bridge_holes_2d, cross, dot, ear_clip_2d, fallback_x_for_z, orthonormal_xy_from_z,
    signed_area_2d, sub, RawMesh, Vec2, Vec3,
};

const PLANE_CLIP_EPS: f64 = 1e-6;
const QUANTIZE_SCALE: f64 = 1e4; // 0.0001 mm snapping for manifold cut-edge matching.
const MIN_LOOP_AREA: f64 = 1e-9;

/// Quantized 3D key used to weld coincident cut-plane boundary vertices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct QKey([i64; 3]);

fn quantize(p: Vec3) -> Option<QKey> {
    let q = |v: f64| -> Option<i64> {
        let s = (v * QUANTIZE_SCALE).round();
        cadmpeg_core::convert::truncate_f64_to_i64(s)
    };
    Some(QKey([q(p[0])?, q(p[1])?, q(p[2])?]))
}

/// Clips `mesh` against the half-space `{ p | dot(p - plane_pt, keep_normal) >= 0 }`
/// and reconstructs planar cap loop(s) on the cut plane so closed solids remain watertight.
pub(crate) fn clip_mesh_by_half_space(
    mesh: &RawMesh,
    plane_pt: Vec3,
    keep_normal: Vec3,
) -> Result<RawMesh, &'static str> {
    let mut out_verts: Vec<Vec3> = Vec::new();
    let mut out_tris: Vec<[u32; 3]> = Vec::new();
    let mut vert_map: BTreeMap<QKey, u32> = BTreeMap::new();

    let mut intern = |p: Vec3, verts: &mut Vec<Vec3>| -> Result<u32, &'static str> {
        let key = quantize(p).ok_or("clipped vertex coordinate out of range")?;
        if let Some(&idx) = vert_map.get(&key) {
            return Ok(idx);
        }
        let idx = u32::try_from(verts.len()).map_err(|_| "clipped vertex index overflow")?;
        verts.push(p);
        vert_map.insert(key, idx);
        Ok(idx)
    };

    let signed_dist = |p: Vec3| -> f64 { dot(sub(p, plane_pt), keep_normal) };

    for tri in &mesh.triangles {
        let (Ok(i0), Ok(i1), Ok(i2)) = (
            usize::try_from(tri[0]),
            usize::try_from(tri[1]),
            usize::try_from(tri[2]),
        ) else {
            continue;
        };
        let (Some(vp0), Some(vp1), Some(vp2)) = (
            mesh.vertices.get(i0),
            mesh.vertices.get(i1),
            mesh.vertices.get(i2),
        ) else {
            continue;
        };
        let p = [
            [vp0.x, vp0.y, vp0.z],
            [vp1.x, vp1.y, vp1.z],
            [vp2.x, vp2.y, vp2.z],
        ];
        let d = [signed_dist(p[0]), signed_dist(p[1]), signed_dist(p[2])];

        // Completely discarded.
        if d[0] <= PLANE_CLIP_EPS && d[1] <= PLANE_CLIP_EPS && d[2] <= PLANE_CLIP_EPS {
            // Retain strictly coplanar faces lying on the cut plane with outward normal = -keep_normal.
            // (If all three distances are ~0 and normal agrees with cap normal, keep it; otherwise discard.)
            let all_on = d[0].abs() <= PLANE_CLIP_EPS
                && d[1].abs() <= PLANE_CLIP_EPS
                && d[2].abs() <= PLANE_CLIP_EPS;
            if all_on {
                let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
                if dot(n, keep_normal) < 0.0 {
                    let i0 = intern(p[0], &mut out_verts)?;
                    let i1 = intern(p[1], &mut out_verts)?;
                    let i2 = intern(p[2], &mut out_verts)?;
                    if i0 != i1 && i1 != i2 && i2 != i0 {
                        out_tris.push([i0, i1, i2]);
                    }
                }
            }
            continue;
        }

        // Completely kept.
        if d[0] >= -PLANE_CLIP_EPS && d[1] >= -PLANE_CLIP_EPS && d[2] >= -PLANE_CLIP_EPS {
            let i0 = intern(p[0], &mut out_verts)?;
            let i1 = intern(p[1], &mut out_verts)?;
            let i2 = intern(p[2], &mut out_verts)?;
            if i0 != i1 && i1 != i2 && i2 != i0 {
                out_tris.push([i0, i1, i2]);
            }
            continue;
        }

        // Sutherland-Hodgman clip against signed_dist >= 0.
        let poly = clip_polygon_to_plane(&p, &d);
        if poly.len() < 3 {
            continue;
        }
        let i0 = intern(poly[0], &mut out_verts)?;
        for pair in poly[1..].windows(2) {
            let i1 = intern(pair[0], &mut out_verts)?;
            let i2 = intern(pair[1], &mut out_verts)?;
            if i0 != i1 && i1 != i2 && i2 != i0 {
                out_tris.push([i0, i1, i2]);
            }
        }
    }

    if out_tris.is_empty() {
        return Err("boolean clipping removed entire solid");
    }

    // Collect unmatched directed boundary edges lying on the cut plane.
    // Every open edge (u -> v) on the cut plane needs a reversed cap edge (v -> u).
    let cap_normal = [-keep_normal[0], -keep_normal[1], -keep_normal[2]];
    let mut directed_edges: BTreeSet<(u32, u32)> = BTreeSet::new();
    for &[a, b, c] in &out_tris {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let (Ok(iu), Ok(iv)) = (usize::try_from(u), usize::try_from(v)) else {
                continue;
            };
            let Some(&pu) = out_verts.get(iu) else {
                continue;
            };
            let Some(&pv) = out_verts.get(iv) else {
                continue;
            };
            if signed_dist(pu).abs() <= PLANE_CLIP_EPS
                && signed_dist(pv).abs() <= PLANE_CLIP_EPS
                && !directed_edges.remove(&(v, u))
            {
                directed_edges.insert((u, v));
            }
        }
    }

    // Chain reversed cut-plane edges (v -> u) into closed cap loops and triangulate them.
    if !directed_edges.is_empty() {
        let mut adj: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (u, v) in directed_edges {
            adj.entry(v).or_default().push(u);
        }
        let loops = extract_closed_loops(&mut adj);
        if !loops.is_empty() {
            let (u_ax, v_ax) = orthonormal_xy_from_z(cap_normal, fallback_x_for_z(cap_normal));
            append_cap_loops(&out_verts, &loops, plane_pt, u_ax, v_ax, &mut out_tris);
        }
    }

    let vertices = out_verts
        .into_iter()
        .map(|v| FinitePoint3::new(Point3::new(v[0], v[1], v[2])))
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex after clipping")?;

    Ok(RawMesh {
        vertices,
        triangles: out_tris,
        normals: None,
    })
}

fn clip_polygon_to_plane(pts: &[Vec3; 3], dists: &[f64; 3]) -> Vec<Vec3> {
    let mut poly = Vec::with_capacity(4);
    for i in 0usize..3usize {
        let next = i.checked_add(1).and_then(|v| v.checked_rem(3)).unwrap_or(0);
        let a = pts[i];
        let b = pts[next];
        let da = dists[i];
        let db = dists[next];
        let a_in = da >= -PLANE_CLIP_EPS;
        let b_in = db >= -PLANE_CLIP_EPS;
        if a_in && b_in {
            poly.push(b);
        } else if a_in && !b_in {
            let denom = da - db;
            if denom.abs() > 1e-18 {
                let t = (da / denom).clamp(0.0, 1.0);
                poly.push(lerp(a, b, t));
            }
        } else if !a_in && b_in {
            let denom = db - da;
            if denom.abs() > 1e-18 {
                let t = (-da / denom).clamp(0.0, 1.0);
                poly.push(lerp(a, b, t));
            }
            poly.push(b);
        }
    }
    poly
}

fn lerp(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn extract_closed_loops(adj: &mut BTreeMap<u32, Vec<u32>>) -> Vec<Vec<u32>> {
    let mut loops = Vec::new();
    while let Some((&start, _)) = adj.iter().find(|(_, nexts)| !nexts.is_empty()) {
        let mut ring = Vec::new();
        let mut current = start;
        let mut guard = 100_000usize;
        while guard > 0 {
            let Some(next_guard) = guard.checked_sub(1) else {
                break;
            };
            guard = next_guard;
            ring.push(current);
            let Some(next_list) = adj.get_mut(&current) else {
                break;
            };
            let Some(next) = next_list.pop() else {
                break;
            };
            if next_list.is_empty() {
                adj.remove(&current);
            }
            if next == start {
                break;
            }
            current = next;
        }
        if ring.len() >= 3 {
            loops.push(ring);
        }
    }
    loops
}

fn append_cap_loops(
    verts: &[Vec3],
    loops: &[Vec<u32>],
    plane_pt: Vec3,
    u_ax: Vec3,
    v_ax: Vec3,
    out_tris: &mut Vec<[u32; 3]>,
) {
    let mut outers: Vec<(Vec<Vec2>, Vec<usize>, f64)> = Vec::new();
    let mut holes: Vec<(Vec<Vec2>, Vec<usize>)> = Vec::new();

    for ring in loops {
        let mut pts_2d = Vec::with_capacity(ring.len());
        let mut ids = Vec::with_capacity(ring.len());
        for &vid in ring {
            let Ok(idx) = usize::try_from(vid) else {
                continue;
            };
            let Some(&p) = verts.get(idx) else {
                continue;
            };
            let rel = sub(p, plane_pt);
            pts_2d.push([dot(rel, u_ax), dot(rel, v_ax)]);
            ids.push(idx);
        }
        if ids.len() < 3 {
            continue;
        }
        let area = signed_area_2d(&pts_2d);
        if area.abs() <= MIN_LOOP_AREA {
            continue;
        }
        if area > 0.0 {
            outers.push((pts_2d, ids, area));
        } else {
            holes.push((pts_2d, ids));
        }
    }

    // Assign each hole to the smallest-area outer loop containing its first vertex.
    let mut holes_by_outer: Vec<Vec<(Vec<Vec2>, Vec<usize>)>> = vec![Vec::new(); outers.len()];
    for hole in holes {
        let Some(&probe) = hole.0.first() else {
            continue;
        };
        let best = outers
            .iter()
            .enumerate()
            .filter(|(_, (outer_pts, _, _))| point_in_polygon_2d(probe, outer_pts))
            .min_by(|a, b| a.1 .2.total_cmp(&b.1 .2))
            .map(|(idx, _)| idx);
        if let Some(outer_idx) = best {
            holes_by_outer[outer_idx].push(hole);
        }
    }

    for ((outer_pts, outer_ids, _), outer_holes) in outers.into_iter().zip(holes_by_outer) {
        let (merged_2d, merged_ids) = if outer_holes.is_empty() {
            (outer_pts, outer_ids)
        } else {
            bridge_holes_2d(outer_pts, outer_ids, outer_holes)
        };
        for [a, b, c] in ear_clip_2d(&merged_2d) {
            let (Ok(ia), Ok(ib), Ok(ic)) = (
                u32::try_from(merged_ids[a]),
                u32::try_from(merged_ids[b]),
                u32::try_from(merged_ids[c]),
            ) else {
                continue;
            };
            if ia != ib && ib != ic && ic != ia {
                out_tris.push([ia, ib, ic]);
            }
        }
    }
}

fn point_in_polygon_2d(p: Vec2, poly: &[Vec2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let Some(mut j) = n.checked_sub(1) else {
        return false;
    };
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        let crosses = (pi[1] > p[1]) != (pj[1] > p[1]);
        if crosses {
            let denom = pj[1] - pi[1];
            if denom.abs() > 1e-18 && p[0] < (pj[0] - pi[0]) * (p[1] - pi[1]) / denom + pi[0] {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}
