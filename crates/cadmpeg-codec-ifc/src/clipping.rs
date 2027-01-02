// SPDX-License-Identifier: Apache-2.0
//! Half-space plane clipping for `IFCBOOLEANCLIPPINGRESULT` (`DIFFERENCE`) solids.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::tessellation::fan_indices;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

use crate::geom_math::{
    cross, cross_2d, dot, ear_clip_2d, ear_clip_holed, fallback_x_for_z, normalize,
    orthonormal_xy_from_z, signed_area_2d, strip_closing_duplicate_2d, sub, RawMesh, Vec2, Vec3,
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
    off_outline: &std::cell::Cell<usize>,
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
        for [a, b, c] in fan_indices(poly.iter().copied()) {
            let i0 = intern(a, &mut out_verts)?;
            let i1 = intern(b, &mut out_verts)?;
            let i2 = intern(c, &mut out_verts)?;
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
            append_cap_loops(
                &out_verts,
                &loops,
                plane_pt,
                u_ax,
                v_ax,
                &mut out_tris,
                off_outline,
            );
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
    off_outline: &std::cell::Cell<usize>,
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
        let mut points = outer_pts;
        let mut ids = outer_ids;
        let outer_ring = (0..points.len()).collect();
        let mut hole_rings = Vec::with_capacity(outer_holes.len());
        for (hole_pts, hole_ids) in outer_holes {
            let base = points.len();
            points.extend(hole_pts);
            ids.extend(hole_ids);
            hole_rings.push((base..points.len()).collect());
        }
        for [a, b, c] in ear_clip_holed(&points, outer_ring, hole_rings, off_outline) {
            let (Ok(ia), Ok(ib), Ok(ic)) = (
                u32::try_from(ids[a]),
                u32::try_from(ids[b]),
                u32::try_from(ids[c]),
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

const SLICE_OFFSET_EPS: f64 = 1e-4;
const POLY_INTERSECT_EPS: f64 = 1e-9;

/// Clips `mesh` against an `IFCPOLYGONALBOUNDEDHALFSPACE`.
///
/// The removed region is `{ p | proj_xy(p) in poly_2d AND dot(p - plane_pt, keep_normal) < 0 }`
/// where `proj_xy` projects into the prism frame `(prism_origin, prism_x, prism_y, prism_z)`.
pub(crate) fn clip_mesh_by_polygonal_bounded_half_space(
    mesh: &RawMesh,
    plane_pt: Vec3,
    keep_normal: Vec3,
    [prism_origin, prism_x, prism_y]: [Vec3; 3],
    raw_poly: &[Vec2],
    off_outline: &std::cell::Cell<usize>,
) -> Result<RawMesh, &'static str> {
    let mut poly = raw_poly.to_vec();
    strip_closing_duplicate_2d(&mut poly);
    if poly.len() < 3 {
        return Err("PolygonalBoundary has fewer than 3 distinct vertices");
    }
    let area = signed_area_2d(&poly);
    if !area.is_finite() || area.abs() <= MIN_LOOP_AREA {
        return Err("PolygonalBoundary is degenerate (zero area)");
    }
    if area < 0.0 {
        poly.reverse();
    }
    if has_self_intersection_2d(&poly) {
        return Err("PolygonalBoundary is self-intersecting");
    }

    let proj_2d = |p: Vec3| -> Vec2 {
        let rel = sub(p, prism_origin);
        [dot(rel, prism_x), dot(rel, prism_y)]
    };

    // Fast path: if every mesh vertex lies inside (or on) the polygonal boundary,
    // the cut reduces directly to an unbounded half-space clip.
    let all_inside = mesh.vertices.iter().all(|v| {
        let p2 = proj_2d([v.x, v.y, v.z]);
        point_in_polygon_2d(p2, &poly) || point_on_polygon_edge_2d(p2, &poly)
    });
    if all_inside {
        return clip_mesh_by_half_space(mesh, plane_pt, keep_normal, off_outline);
    }

    // Decompose the simple CCW polygon into convex triangles.
    let tri_indices = ear_clip_2d(&poly, off_outline);
    if tri_indices.is_empty() {
        return Err("PolygonalBoundary triangulation failed");
    }
    let convex_pieces: Vec<[Vec2; 3]> = tri_indices
        .into_iter()
        .map(|[a, b, c]| [poly[a], poly[b], poly[c]])
        .collect();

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

    // Partition every mesh triangle into fragments outside vs inside the polygonal prism,
    // and clip only the inside fragments against the BaseSurface half-space.
    for tri in &mesh.triangles {
        let (Ok(i0), Ok(i1), Ok(i2)) = (
            usize::try_from(tri[0]),
            usize::try_from(tri[1]),
            usize::try_from(tri[2]),
        ) else {
            continue;
        };
        let (Some(v0), Some(v1), Some(v2)) = (
            mesh.vertices.get(i0),
            mesh.vertices.get(i1),
            mesh.vertices.get(i2),
        ) else {
            continue;
        };
        let orig_tri = [[v0.x, v0.y, v0.z], [v1.x, v1.y, v1.z], [v2.x, v2.y, v2.z]];
        let mut remaining: Vec<Vec<Vec3>> = vec![orig_tri.to_vec()];
        let mut inside_polys: Vec<Vec<Vec3>> = Vec::new();

        for piece in &convex_pieces {
            let mut next_remaining: Vec<Vec<Vec3>> = Vec::new();
            for frag in remaining {
                let (in_opt, outs) =
                    split_polygon_by_convex_prism(&frag, piece, prism_origin, prism_x, prism_y);
                if let Some(in_poly) = in_opt {
                    if in_poly.len() >= 3 {
                        inside_polys.push(in_poly);
                    }
                }
                next_remaining.extend(outs);
            }
            remaining = next_remaining;
        }

        // Fragments strictly outside the prism remain untouched.
        for frag in remaining {
            emit_fan_polygon(&frag, &mut intern, &mut out_verts, &mut out_tris)?;
        }

        // Fragments inside the prism are clipped against signed_dist >= 0.
        for frag in inside_polys {
            let clipped = clip_general_polygon_to_plane(&frag, &signed_dist);
            if clipped.len() >= 3 {
                emit_fan_polygon(&clipped, &mut intern, &mut out_verts, &mut out_tris)?;
            }
        }
    }

    if out_tris.is_empty() {
        return Err("polygonal bounded half-space removed entire solid");
    }

    // 1. Cut-plane cap: slice mesh just on the kept side of BaseSurface, project back,
    //    and clip to each convex piece of `poly` (outward normal = -keep_normal).
    let cap_normal = [-keep_normal[0], -keep_normal[1], -keep_normal[2]];
    let keep_probe_pt = [
        plane_pt[0] + SLICE_OFFSET_EPS * keep_normal[0],
        plane_pt[1] + SLICE_OFFSET_EPS * keep_normal[1],
        plane_pt[2] + SLICE_OFFSET_EPS * keep_normal[2],
    ];
    let base_slice_tris =
        slice_mesh_into_filled_triangles(mesh, keep_probe_pt, cap_normal, off_outline);
    for mut tri3 in base_slice_tris {
        // Snap onto exact BaseSurface plane.
        for pt in &mut tri3 {
            let d = signed_dist(*pt);
            *pt = [
                pt[0] - d * keep_normal[0],
                pt[1] - d * keep_normal[1],
                pt[2] - d * keep_normal[2],
            ];
        }
        for piece in &convex_pieces {
            let (in_opt, _) =
                split_polygon_by_convex_prism(&tri3, piece, prism_origin, prism_x, prism_y);
            if let Some(in_poly) = in_opt {
                if in_poly.len() >= 3 {
                    emit_fan_polygon(&in_poly, &mut intern, &mut out_verts, &mut out_tris)?;
                }
            }
        }
    }

    // 2. Vertical prism side-wall caps: for each CCW edge of `poly`, slice mesh just
    //    outside the prism wall (-n_in), snap back onto the wall, clip to the edge span
    //    AND the removed half-space (signed_dist <= 0), emitting with outward normal +n_in.
    let n_poly = poly.len();
    for i in 0..n_poly {
        let next = i
            .checked_add(1)
            .and_then(|v| v.checked_rem(n_poly))
            .unwrap_or(0);
        let a = poly[i];
        let b = poly[next];
        let ex = b[0] - a[0];
        let ey = b[1] - a[1];
        let edge_len = (ex * ex + ey * ey).sqrt();
        if edge_len <= POLY_INTERSECT_EPS {
            continue;
        }
        // CCW edge tangent in 3D.
        let t_dir = [
            (ex * prism_x[0] + ey * prism_y[0]) / edge_len,
            (ex * prism_x[1] + ey * prism_y[1]) / edge_len,
            (ex * prism_x[2] + ey * prism_y[2]) / edge_len,
        ];
        // Inward normal in prism XY plane: (-ey, ex) / len.
        let Some(n_in) = normalize([
            (-ey * prism_x[0] + ex * prism_y[0]) / edge_len,
            (-ey * prism_x[1] + ex * prism_y[1]) / edge_len,
            (-ey * prism_x[2] + ex * prism_y[2]) / edge_len,
        ]) else {
            continue;
        };
        let wall_origin = [
            prism_origin[0] + a[0] * prism_x[0] + a[1] * prism_y[0],
            prism_origin[1] + a[0] * prism_x[1] + a[1] * prism_y[1],
            prism_origin[2] + a[0] * prism_x[2] + a[1] * prism_y[2],
        ];
        let wall_probe = [
            wall_origin[0] - SLICE_OFFSET_EPS * n_in[0],
            wall_origin[1] - SLICE_OFFSET_EPS * n_in[1],
            wall_origin[2] - SLICE_OFFSET_EPS * n_in[2],
        ];
        let wall_tris = slice_mesh_into_filled_triangles(mesh, wall_probe, n_in, off_outline);
        let end_pt = [
            wall_origin[0] + edge_len * t_dir[0],
            wall_origin[1] + edge_len * t_dir[1],
            wall_origin[2] + edge_len * t_dir[2],
        ];
        for mut tri3 in wall_tris {
            for pt in &mut tri3 {
                let d = dot(sub(*pt, wall_origin), n_in);
                *pt = [
                    pt[0] - d * n_in[0],
                    pt[1] - d * n_in[1],
                    pt[2] - d * n_in[2],
                ];
            }
            // Clip to edge start (dot(p - wall_origin, t_dir) >= 0),
            // edge end (dot(p - end_pt, -t_dir) >= 0),
            // and removed half-space (dot(p - plane_pt, -keep_normal) >= 0).
            let c1 = clip_general_polygon_to_plane(&tri3, &|p| dot(sub(p, wall_origin), t_dir));
            if c1.len() < 3 {
                continue;
            }
            let c2 = clip_general_polygon_to_plane(&c1, &|p| -dot(sub(p, end_pt), t_dir));
            if c2.len() < 3 {
                continue;
            }
            let c3 = clip_general_polygon_to_plane(&c2, &|p| -signed_dist(p));
            if c3.len() >= 3 {
                emit_fan_polygon(&c3, &mut intern, &mut out_verts, &mut out_tris)?;
            }
        }
    }

    let vertices = out_verts
        .into_iter()
        .map(|v| FinitePoint3::new(Point3::new(v[0], v[1], v[2])))
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex after polygonal bounded clipping")?;

    Ok(RawMesh {
        vertices,
        triangles: out_tris,
        normals: None,
    })
}

fn emit_fan_polygon(
    poly: &[Vec3],
    intern: &mut impl FnMut(Vec3, &mut Vec<Vec3>) -> Result<u32, &'static str>,
    verts: &mut Vec<Vec3>,
    out_tris: &mut Vec<[u32; 3]>,
) -> Result<(), &'static str> {
    for [c0, c1, c2] in fan_indices(poly.iter().copied()) {
        let i0 = intern(c0, verts)?;
        let i1 = intern(c1, verts)?;
        let i2 = intern(c2, verts)?;
        if i0 != i1 && i1 != i2 && i2 != i0 {
            let p0 = verts[usize::try_from(i0).unwrap_or(0)];
            let p1 = verts[usize::try_from(i1).unwrap_or(0)];
            let p2 = verts[usize::try_from(i2).unwrap_or(0)];
            let n = cross(sub(p1, p0), sub(p2, p0));
            if dot(n, n) > 1e-18 {
                out_tris.push([i0, i1, i2]);
            }
        }
    }
    Ok(())
}

fn split_polygon_by_convex_prism(
    poly: &[Vec3],
    tri_2d: &[Vec2; 3],
    origin: Vec3,
    x_ax: Vec3,
    y_ax: Vec3,
) -> (Option<Vec<Vec3>>, Vec<Vec<Vec3>>) {
    let mut current = poly.to_vec();
    let mut outs = Vec::new();
    let poly_normal = if poly.len() >= 3 {
        cross(sub(poly[1], poly[0]), sub(poly[2], poly[0]))
    } else {
        [0.0, 0.0, 0.0]
    };
    for i in 0usize..3usize {
        let next = i.checked_add(1).and_then(|v| v.checked_rem(3)).unwrap_or(0);
        let a = tri_2d[i];
        let b = tri_2d[next];
        let ex = b[0] - a[0];
        let ey = b[1] - a[1];
        let len = (ex * ex + ey * ey).sqrt();
        if len <= POLY_INTERSECT_EPS {
            continue;
        }
        let n_in = [
            (-ey * x_ax[0] + ex * y_ax[0]) / len,
            (-ey * x_ax[1] + ex * y_ax[1]) / len,
            (-ey * x_ax[2] + ex * y_ax[2]) / len,
        ];
        let edge_pt = [
            origin[0] + a[0] * x_ax[0] + a[1] * y_ax[0],
            origin[1] + a[0] * x_ax[1] + a[1] * y_ax[1],
            origin[2] + a[0] * x_ax[2] + a[1] * y_ax[2],
        ];
        let dist_fn = |p: Vec3| -> f64 { dot(sub(p, edge_pt), n_in) };
        let all_on = current.iter().all(|&p| dist_fn(p).abs() <= PLANE_CLIP_EPS);
        if all_on {
            // Coplanar with prism side wall: assign by outward normal.
            // If normal faces into the prism (+n_in), solid is outside -> keep in outs.
            // If normal faces out of the prism (-n_in), solid is inside -> keep in current.
            if dot(poly_normal, n_in) > 0.0 {
                outs.push(current);
                return (None, outs);
            }
            continue;
        }
        let outside = clip_general_polygon_to_plane(&current, &|p| -dist_fn(p));
        if outside.len() >= 3 {
            outs.push(outside);
        }
        current = clip_general_polygon_to_plane(&current, &dist_fn);
        if current.len() < 3 {
            return (None, outs);
        }
    }
    (Some(current), outs)
}

fn clip_general_polygon_to_plane(pts: &[Vec3], signed_dist: &impl Fn(Vec3) -> f64) -> Vec<Vec3> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let dists: Vec<f64> = pts.iter().map(|&p| signed_dist(p)).collect();
    if dists.iter().all(|&d| d >= -PLANE_CLIP_EPS) {
        return pts.to_vec();
    }
    if dists.iter().all(|&d| d <= PLANE_CLIP_EPS) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(n.checked_add(1).unwrap_or(n));
    for i in 0..n {
        let next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
        let a = pts[i];
        let b = pts[next];
        let da = dists[i];
        let db = dists[next];
        let a_in = da >= -PLANE_CLIP_EPS;
        let b_in = db >= -PLANE_CLIP_EPS;
        if a_in && b_in {
            out.push(b);
        } else if a_in && !b_in {
            let denom = da - db;
            if denom.abs() > 1e-18 {
                let t = (da / denom).clamp(0.0, 1.0);
                out.push(lerp(a, b, t));
            }
        } else if !a_in && b_in {
            let denom = db - da;
            if denom.abs() > 1e-18 {
                let t = (-da / denom).clamp(0.0, 1.0);
                out.push(lerp(a, b, t));
            }
            out.push(b);
        }
    }
    out
}

/// Slices a closed `mesh` with plane `(plane_pt, out_normal)` and returns
/// filled cap triangles oriented with outward normal `out_normal`.
fn slice_mesh_into_filled_triangles(
    mesh: &RawMesh,
    plane_pt: Vec3,
    out_normal: Vec3,
    off_outline: &std::cell::Cell<usize>,
) -> Vec<[Vec3; 3]> {
    let mut verts: Vec<Vec3> = Vec::new();
    let mut vmap: BTreeMap<QKey, u32> = BTreeMap::new();
    let mut intern = |p: Vec3| -> Option<u32> {
        let key = quantize(p)?;
        if let Some(&id) = vmap.get(&key) {
            return Some(id);
        }
        let id = u32::try_from(verts.len()).ok()?;
        verts.push(p);
        vmap.insert(key, id);
        Some(id)
    };

    // Plane signed distance along `out_normal`.
    // Kept side of the solid is dot(p - plane_pt, out_normal) < 0.
    // On a triangle straddling the plane, the cut segment oriented so that
    // cap normal is `+out_normal` runs from the (- -> +) crossing to the (+ -> -) crossing
    // when viewed from `+out_normal`! Wait: check right-hand rule with `out_normal = +Z`
    // and box side `x = 100` (normal `+X`, triangle `(100,0,0)->(100,100,0)->(100,100,100)`):
    //   d(100,0,0)=-50, d(100,100,0)=-50, d(100,100,100)=+50.
    //   Crossing (+ -> -) is on edge (100,100,100)->(100,0,0) = (100,50,50).
    //   Crossing (- -> +) is on edge (100,100,0)->(100,100,100) = (100,100,50).
    //   Segment from (100,50,50) to (100,100,50) goes +Y (CCW around +Z!).
    //   Wait: check reverse order! (100,50,50) is (+ -> -), (100,100,50) is (- -> +).
    //   So the CCW loop segment is `(+ -> -) crossing -> (- -> +) crossing`!
    let mut adj: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for tri in &mesh.triangles {
        let (Ok(i0), Ok(i1), Ok(i2)) = (
            usize::try_from(tri[0]),
            usize::try_from(tri[1]),
            usize::try_from(tri[2]),
        ) else {
            continue;
        };
        let (Some(p0), Some(p1), Some(p2)) = (
            mesh.vertices.get(i0),
            mesh.vertices.get(i1),
            mesh.vertices.get(i2),
        ) else {
            continue;
        };
        let pts = [[p0.x, p0.y, p0.z], [p1.x, p1.y, p1.z], [p2.x, p2.y, p2.z]];
        let dists = [
            dot(sub(pts[0], plane_pt), out_normal),
            dot(sub(pts[1], plane_pt), out_normal),
            dot(sub(pts[2], plane_pt), out_normal),
        ];
        let mut neg_to_pos: Option<Vec3> = None;
        let mut pos_to_neg: Option<Vec3> = None;
        for i in 0usize..3usize {
            let next = i.checked_add(1).and_then(|v| v.checked_rem(3)).unwrap_or(0);
            let da = dists[i];
            let db = dists[next];
            if da < 0.0 && db >= 0.0 {
                let denom = db - da;
                if denom.abs() > 1e-18 {
                    neg_to_pos = Some(lerp(pts[i], pts[next], (-da / denom).clamp(0.0, 1.0)));
                }
            } else if da >= 0.0 && db < 0.0 {
                let denom = da - db;
                if denom.abs() > 1e-18 {
                    pos_to_neg = Some(lerp(pts[i], pts[next], (da / denom).clamp(0.0, 1.0)));
                }
            }
        }
        if let (Some(start), Some(end)) = (pos_to_neg, neg_to_pos) {
            if let (Some(su), Some(eu)) = (intern(start), intern(end)) {
                if su != eu {
                    adj.entry(su).or_default().push(eu);
                }
            }
        }
    }

    if adj.is_empty() {
        return Vec::new();
    }
    let loops = extract_closed_loops(&mut adj);
    if loops.is_empty() {
        return Vec::new();
    }
    let (u_ax, v_ax) = orthonormal_xy_from_z(out_normal, fallback_x_for_z(out_normal));
    let mut cap_tris_idx: Vec<[u32; 3]> = Vec::new();
    append_cap_loops(
        &verts,
        &loops,
        plane_pt,
        u_ax,
        v_ax,
        &mut cap_tris_idx,
        off_outline,
    );
    cap_tris_idx
        .into_iter()
        .filter_map(|[a, b, c]| {
            let pa = *verts.get(usize::try_from(a).ok()?)?;
            let pb = *verts.get(usize::try_from(b).ok()?)?;
            let pc = *verts.get(usize::try_from(c).ok()?)?;
            Some([pa, pb, pc])
        })
        .collect()
}

fn point_on_polygon_edge_2d(p: Vec2, poly: &[Vec2]) -> bool {
    let n = poly.len();
    for i in 0..n {
        let next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
        let a = poly[i];
        let b = poly[next];
        if cross_2d(a, b, p).abs() <= PLANE_CLIP_EPS {
            let min_x = a[0].min(b[0]) - PLANE_CLIP_EPS;
            let max_x = a[0].max(b[0]) + PLANE_CLIP_EPS;
            let min_y = a[1].min(b[1]) - PLANE_CLIP_EPS;
            let max_y = a[1].max(b[1]) + PLANE_CLIP_EPS;
            if p[0] >= min_x && p[0] <= max_x && p[1] >= min_y && p[1] <= max_y {
                return true;
            }
        }
    }
    false
}

fn has_self_intersection_2d(poly: &[Vec2]) -> bool {
    let n = poly.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        let i_next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
        let a = poly[i];
        let b = poly[i_next];
        for j in (i.checked_add(2).unwrap_or(n))..n {
            let j_next = j.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
            if j_next == i {
                continue;
            }
            if segments_intersect_2d(a, b, poly[j], poly[j_next]) {
                return true;
            }
        }
    }
    false
}

fn segments_intersect_2d(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o1 = cross_2d(a, b, c);
    let o2 = cross_2d(a, b, d);
    let o3 = cross_2d(c, d, a);
    let o4 = cross_2d(c, d, b);
    if (o1 > POLY_INTERSECT_EPS && o2 < -POLY_INTERSECT_EPS
        || o1 < -POLY_INTERSECT_EPS && o2 > POLY_INTERSECT_EPS)
        && (o3 > POLY_INTERSECT_EPS && o4 < -POLY_INTERSECT_EPS
            || o3 < -POLY_INTERSECT_EPS && o4 > POLY_INTERSECT_EPS)
    {
        return true;
    }
    false
}
