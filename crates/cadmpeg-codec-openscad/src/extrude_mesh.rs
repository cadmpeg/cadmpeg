// SPDX-License-Identifier: Apache-2.0
//! Watertight triangle-mesh lowering for twisted/scaled `linear_extrude`,
//! sheared parallelepipeds, ellipsoids, and elliptical/sheared cylinders.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{ShadedTriangle, TessellationMesh};

use crate::ast::CallArg;
use crate::eval::{EvalBudget, EvalEnv, Mat4};
use crate::sketch::{dist_sq, next_wrap, orient, Region2D, GEOM_TOL};

/// Maximum slice subdivisions allowed for a twisted or scaled `linear_extrude`.
// resource-cap: MAX_EXTRUDE_SLICES = 2
pub(crate) const MAX_EXTRUDE_SLICES: usize = 256;

/// Maximum radial segments allowed when tessellating curves, spheres, or cylinders.
// resource-cap: MAX_TESSELLATE_SEGMENTS = 2
pub(crate) const MAX_TESSELLATE_SEGMENTS: usize = 128;

/// Minimum radial segments for closed curved solids.
const MIN_TESSELLATE_SEGMENTS: usize = 8;

/// Maximum vertices allowed in a single generated solid tessellation mesh.
// resource-cap: MAX_GENERATED_VERTICES = 2
const MAX_GENERATED_VERTICES: usize = 100_000;

/// Minimum absolute determinant accepted for non-singular affine transforms.
pub(crate) const MIN_AFFINE_DET: f64 = 1e-12;

/// Tolerance for dropping degenerate collinear vertices when ear-clipping stalls.
const COLLINEAR_EAR_TOL: f64 = 1e-10;

/// Resolves `OpenSCAD` `$fn` / `$fa` / `$fs` tessellation segment count for a
/// curve of radius `r`, bounded to `[MIN_TESSELLATE_SEGMENTS, MAX_TESSELLATE_SEGMENTS]`.
pub(crate) fn resolve_segments(
    env: &EvalEnv,
    args: &[CallArg],
    budget: &mut EvalBudget,
    radius: f64,
) -> usize {
    let mut lookup_num = |name: &str| -> Option<f64> {
        args.iter()
            .find(|a| a.name.as_deref() == Some(name))
            .and_then(|a| env.eval_checked(&a.value, budget).ok())
            .or_else(|| env.get(name).cloned())
            .and_then(|v| v.as_f64())
    };
    if let Some(fn_val) = lookup_num("$fn") {
        if fn_val > 0.0 && fn_val.is_finite() {
            let clamped = fn_val.round().clamp(3.0, 128.0);
            if let Ok(u) = format!("{clamped:.0}").parse::<usize>() {
                return u.clamp(3, MAX_TESSELLATE_SEGMENTS);
            }
        }
    }
    let fa = lookup_num("$fa").unwrap_or(12.0).max(0.01);
    let fs = lookup_num("$fs").unwrap_or(2.0).max(0.01);
    let by_fa = (360.0 / fa).ceil();
    let by_fs = if radius > 0.0 && radius.is_finite() {
        (TAU * radius / fs).ceil()
    } else {
        16.0
    };
    let chosen = by_fa.min(by_fs).clamp(
        f64::from(u32::try_from(MIN_TESSELLATE_SEGMENTS).unwrap_or(8)),
        f64::from(u32::try_from(MAX_TESSELLATE_SEGMENTS).unwrap_or(128)),
    );
    format!("{chosen:.0}")
        .parse::<usize>()
        .unwrap_or(24)
        .clamp(MIN_TESSELLATE_SEGMENTS, MAX_TESSELLATE_SEGMENTS)
}

/// Converts raw `(vertices, outward_triangles)` into a validated
/// [`TessellationMesh::CornerShadedList`] with unit outward face normals.
pub(crate) fn build_corner_shaded_mesh(
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
) -> Option<TessellationMesh> {
    if vertices.len() < 3 || triangles.is_empty() {
        return None;
    }
    let mut shaded = Vec::with_capacity(triangles.len());
    for corners in triangles {
        let (Ok(ia), Ok(ib), Ok(ic)) = (
            usize::try_from(corners[0]),
            usize::try_from(corners[1]),
            usize::try_from(corners[2]),
        ) else {
            return None;
        };
        let pa = *vertices.get(ia)?;
        let pb = *vertices.get(ib)?;
        let pc = *vertices.get(ic)?;
        let e1 = Vector3::new(pb.x - pa.x, pb.y - pa.y, pb.z - pa.z);
        let e2 = Vector3::new(pc.x - pa.x, pc.y - pa.y, pc.z - pa.z);
        let cross = e1.cross(e2);
        let len = cross.norm();
        if !len.is_finite() || len <= 1e-15 {
            continue;
        }
        let n = Vector3::new(cross.x / len, cross.y / len, cross.z / len);
        shaded.push(ShadedTriangle {
            corners,
            normals: [n, n, n],
        });
    }
    if shaded.is_empty() {
        return None;
    }
    Some(TessellationMesh::CornerShadedList {
        vertices,
        triangles: shaded,
    })
}

/// Builds a watertight 8-vertex, 12-triangle parallelepiped mesh for a box
/// `[0, sx] x [0, sy] x [0, sz]` transformed by any non-singular affine `xform`.
pub(crate) fn build_parallelepiped_mesh(
    size: [f64; 3],
    xform: &Mat4,
) -> Option<(Vec<Point3>, Vec<[u32; 3]>)> {
    if !size.iter().all(|s| s.is_finite() && *s > 0.0) {
        return None;
    }
    let det = xform.det3();
    if !det.is_finite() || det.abs() <= MIN_AFFINE_DET {
        return None;
    }
    let [sx, sy, sz] = size;
    let corners = [
        [0.0, 0.0, 0.0],
        [sx, 0.0, 0.0],
        [sx, sy, 0.0],
        [0.0, sy, 0.0],
        [0.0, 0.0, sz],
        [sx, 0.0, sz],
        [sx, sy, sz],
        [0.0, sy, sz],
    ];
    let mut vertices = Vec::with_capacity(8);
    for c in corners {
        vertices.push(xform.transform_point(c)?);
    }
    let flip = det < 0.0;
    // Outward CCW faces of `[0, sx] x [0, sy] x [0, sz]`.
    let raw_tris: [[u32; 3]; 12] = [
        // -Z bottom
        [0, 2, 1],
        [0, 3, 2],
        // +Z top
        [4, 5, 6],
        [4, 6, 7],
        // -Y front
        [0, 1, 5],
        [0, 5, 4],
        // +Y back
        [2, 3, 7],
        [2, 7, 6],
        // -X left
        [0, 4, 7],
        [0, 7, 3],
        // +X right
        [1, 2, 6],
        [1, 6, 5],
    ];
    let triangles = raw_tris
        .into_iter()
        .map(|[a, b, c]| if flip { [a, c, b] } else { [a, b, c] })
        .collect();
    Some((vertices, triangles))
}

/// Samples the world-space 8 corner points of a transformed box for 3D `hull()`.
pub(crate) fn sample_box_points(size: [f64; 3], xform: &Mat4, out: &mut Vec<Point3>) -> bool {
    if !size.iter().all(|s| s.is_finite() && *s > 0.0) {
        return false;
    }
    let [sx, sy, sz] = size;
    for z in [0.0, sz] {
        for y in [0.0, sy] {
            for x in [0.0, sx] {
                let Some(pt) = xform.transform_point([x, y, z]) else {
                    return false;
                };
                out.push(pt);
            }
        }
    }
    true
}

/// Builds a watertight UV-sphere mesh transformed by any non-singular affine
/// matrix `xform` (exact closed ellipsoid / sheared sphere).
pub(crate) fn build_ellipsoid_mesh(
    radius: f64,
    xform: &Mat4,
    segments: usize,
) -> Option<(Vec<Point3>, Vec<[u32; 3]>)> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let det = xform.det3();
    if !det.is_finite() || det.abs() <= MIN_AFFINE_DET {
        return None;
    }
    let segs = segments.clamp(MIN_TESSELLATE_SEGMENTS, MAX_TESSELLATE_SEGMENTS);
    let rings = (segs / 2).clamp(4, MAX_TESSELLATE_SEGMENTS / 2);
    let ring_count = rings.checked_sub(1)?;
    let vert_count = 2usize.checked_add(ring_count.checked_mul(segs)?)?;
    if vert_count > MAX_GENERATED_VERTICES {
        return None;
    }

    let mut vertices = Vec::with_capacity(vert_count);
    let south = xform.transform_point([0.0, 0.0, -radius])?;
    let north = xform.transform_point([0.0, 0.0, radius])?;
    vertices.push(south);
    let segs_f = f64::from(u32::try_from(segs).ok()?);
    let rings_f = f64::from(u32::try_from(rings).ok()?);
    for r in 1..rings {
        let phi = -PI * 0.5 + PI * f64::from(u32::try_from(r).ok()?) / rings_f;
        let (sp, cp) = phi.sin_cos();
        let z = radius * sp;
        let ring_r = radius * cp;
        for s in 0..segs {
            let theta = TAU * f64::from(u32::try_from(s).ok()?) / segs_f;
            let (st, ct) = theta.sin_cos();
            vertices.push(xform.transform_point([ring_r * ct, ring_r * st, z])?);
        }
    }
    let north_idx = u32::try_from(vertices.len()).ok()?;
    vertices.push(north);

    let flip = det < 0.0;
    let push_tri = |tris: &mut Vec<[u32; 3]>, a: u32, b: u32, c: u32| {
        if flip {
            tris.push([a, c, b]);
        } else {
            tris.push([a, b, c]);
        }
    };

    let mut triangles = Vec::new();
    // South pole fan (outward normal points -Z).
    for s in 0..segs {
        let ns = next_wrap(s, segs)?;
        let v0 = u32::try_from(1usize.checked_add(s)?).ok()?;
        let v1 = u32::try_from(1usize.checked_add(ns)?).ok()?;
        push_tri(&mut triangles, 0, v1, v0);
    }
    // Middle quad bands.
    for r in 0..ring_count.checked_sub(1)? {
        let base0 = 1usize.checked_add(r.checked_mul(segs)?)?;
        let base1 = base0.checked_add(segs)?;
        for s in 0..segs {
            let ns = next_wrap(s, segs)?;
            let a = u32::try_from(base0.checked_add(s)?).ok()?;
            let b = u32::try_from(base0.checked_add(ns)?).ok()?;
            let c = u32::try_from(base1.checked_add(ns)?).ok()?;
            let d = u32::try_from(base1.checked_add(s)?).ok()?;
            push_tri(&mut triangles, a, b, c);
            push_tri(&mut triangles, a, c, d);
        }
    }
    // North pole fan (outward normal points +Z).
    let last_base = 1usize.checked_add(ring_count.checked_sub(1)?.checked_mul(segs)?)?;
    for s in 0..segs {
        let ns = next_wrap(s, segs)?;
        let v0 = u32::try_from(last_base.checked_add(s)?).ok()?;
        let v1 = u32::try_from(last_base.checked_add(ns)?).ok()?;
        push_tri(&mut triangles, north_idx, v0, v1);
    }

    Some((vertices, triangles))
}

/// Builds a watertight tapered cylinder/cone mesh along `[0, h]` with radii
/// `(r1, r2)` transformed by any non-singular affine matrix `xform`.
pub(crate) fn build_tapered_cylinder_mesh(
    h: f64,
    r1: f64,
    r2: f64,
    xform: &Mat4,
    segments: usize,
) -> Option<(Vec<Point3>, Vec<[u32; 3]>)> {
    if !h.is_finite() || h <= 0.0 || !r1.is_finite() || !r2.is_finite() || r1 < 0.0 || r2 < 0.0 {
        return None;
    }
    if r1 <= GEOM_TOL && r2 <= GEOM_TOL {
        return None;
    }
    let det = xform.det3();
    if !det.is_finite() || det.abs() <= MIN_AFFINE_DET {
        return None;
    }
    let segs = segments.clamp(MIN_TESSELLATE_SEGMENTS, MAX_TESSELLATE_SEGMENTS);
    let segs_f = f64::from(u32::try_from(segs).ok()?);
    let flip = det < 0.0;
    let push_tri = |tris: &mut Vec<[u32; 3]>, a: u32, b: u32, c: u32| {
        if flip {
            tris.push([a, c, b]);
        } else {
            tris.push([a, b, c]);
        }
    };

    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let bot_center = xform.transform_point([0.0, 0.0, 0.0])?;
    let top_center = xform.transform_point([0.0, 0.0, h])?;

    if r1 > GEOM_TOL && r2 > GEOM_TOL {
        // Frustum / elliptical cylinder with bottom & top caps.
        let bc_idx = 0u32;
        vertices.push(bot_center);
        let tc_idx = 1u32;
        vertices.push(top_center);
        let bot_base = 2usize;
        for s in 0..segs {
            let ang = TAU * f64::from(u32::try_from(s).ok()?) / segs_f;
            let (st, ct) = ang.sin_cos();
            vertices.push(xform.transform_point([r1 * ct, r1 * st, 0.0])?);
        }
        let top_base = bot_base.checked_add(segs)?;
        for s in 0..segs {
            let ang = TAU * f64::from(u32::try_from(s).ok()?) / segs_f;
            let (st, ct) = ang.sin_cos();
            vertices.push(xform.transform_point([r2 * ct, r2 * st, h])?);
        }
        for s in 0..segs {
            let ns = next_wrap(s, segs)?;
            let b0 = u32::try_from(bot_base.checked_add(s)?).ok()?;
            let b1 = u32::try_from(bot_base.checked_add(ns)?).ok()?;
            let t0 = u32::try_from(top_base.checked_add(s)?).ok()?;
            let t1 = u32::try_from(top_base.checked_add(ns)?).ok()?;
            push_tri(&mut triangles, bc_idx, b1, b0);
            push_tri(&mut triangles, tc_idx, t0, t1);
            push_tri(&mut triangles, b0, b1, t1);
            push_tri(&mut triangles, b0, t1, t0);
        }
    } else if r1 > GEOM_TOL {
        // Cone with base at z = 0 and apex at z = h.
        let bc_idx = 0u32;
        vertices.push(bot_center);
        let apex_idx = 1u32;
        vertices.push(top_center);
        let bot_base = 2usize;
        for s in 0..segs {
            let ang = TAU * f64::from(u32::try_from(s).ok()?) / segs_f;
            let (st, ct) = ang.sin_cos();
            vertices.push(xform.transform_point([r1 * ct, r1 * st, 0.0])?);
        }
        for s in 0..segs {
            let ns = next_wrap(s, segs)?;
            let b0 = u32::try_from(bot_base.checked_add(s)?).ok()?;
            let b1 = u32::try_from(bot_base.checked_add(ns)?).ok()?;
            push_tri(&mut triangles, bc_idx, b1, b0);
            push_tri(&mut triangles, b0, b1, apex_idx);
        }
    } else {
        // Inverted cone with apex at z = 0 and cap at z = h.
        let apex_idx = 0u32;
        vertices.push(bot_center);
        let tc_idx = 1u32;
        vertices.push(top_center);
        let top_base = 2usize;
        for s in 0..segs {
            let ang = TAU * f64::from(u32::try_from(s).ok()?) / segs_f;
            let (st, ct) = ang.sin_cos();
            vertices.push(xform.transform_point([r2 * ct, r2 * st, h])?);
        }
        for s in 0..segs {
            let ns = next_wrap(s, segs)?;
            let t0 = u32::try_from(top_base.checked_add(s)?).ok()?;
            let t1 = u32::try_from(top_base.checked_add(ns)?).ok()?;
            push_tri(&mut triangles, tc_idx, t0, t1);
            push_tri(&mut triangles, apex_idx, t1, t0);
        }
    }

    Some((vertices, triangles))
}

/// Parameters for a twisted and/or scaled `linear_extrude` mesh build.
pub(crate) struct ExtrudeMeshParams {
    pub(crate) height: f64,
    pub(crate) center: bool,
    pub(crate) twist_deg: f64,
    pub(crate) scale: [f64; 2],
    pub(crate) slices: usize,
    pub(crate) curve_segs: usize,
}

/// Builds a watertight closed tessellation mesh for a twisted and/or scaled
/// `linear_extrude(height, center, twist, slices, scale)` over `regions`.
pub(crate) fn build_linear_extrude_mesh(
    regions: &[Region2D],
    params: &ExtrudeMeshParams,
    outer_xform: &Mat4,
) -> Option<(Vec<Point3>, Vec<[u32; 3]>)> {
    let ExtrudeMeshParams {
        height,
        center,
        twist_deg,
        scale,
        slices,
        curve_segs,
    } = *params;
    if regions.is_empty() || !height.is_finite() || height <= 0.0 {
        return None;
    }
    if !twist_deg.is_finite() || !scale[0].is_finite() || !scale[1].is_finite() {
        return None;
    }
    if scale[0] < 0.0 || scale[1] < 0.0 {
        return None;
    }
    let collapse_apex = scale[0].abs() <= GEOM_TOL && scale[1].abs() <= GEOM_TOL;
    if !collapse_apex && (scale[0] <= GEOM_TOL || scale[1] <= GEOM_TOL) {
        // One axis collapsing to zero produces a degenerate knife edge.
        return None;
    }
    let det = outer_xform.det3();
    if !det.is_finite() || det.abs() <= MIN_AFFINE_DET {
        return None;
    }
    let flip = det < 0.0;
    let slice_count = slices.clamp(1, MAX_EXTRUDE_SLICES);
    let z0 = if center { -height * 0.5 } else { 0.0 };
    let twist_rad = twist_deg.to_radians();

    let mut all_verts: Vec<Point3> = Vec::new();
    let mut all_tris: Vec<[u32; 3]> = Vec::new();
    let push_tri = |tris: &mut Vec<[u32; 3]>, a: u32, b: u32, c: u32| {
        if a != b && b != c && c != a {
            if flip {
                tris.push([a, c, b]);
            } else {
                tris.push([a, b, c]);
            }
        }
    };

    for region in regions {
        let TriangulatedRegion {
            verts: cap_verts,
            tris: cap_tris,
            loop_ranges,
        } = triangulate_region_with_holes(region, curve_segs)?;
        let ring_len = cap_verts.len();
        let levels = slice_count.checked_add(1)?;
        let needed = if collapse_apex {
            slice_count.checked_mul(ring_len)?.checked_add(1)?
        } else {
            levels.checked_mul(ring_len)?
        };
        if all_verts.len().checked_add(needed)? > MAX_GENERATED_VERTICES {
            return None;
        }
        let base_idx = all_verts.len();

        let map_pt = |p: [f64; 2], t: f64| -> Option<Point3> {
            let sx = 1.0 + (scale[0] - 1.0) * t;
            let sy = 1.0 + (scale[1] - 1.0) * t;
            // OpenSCAD twist rotates clockwise as Z increases (left-hand rule).
            let ang = -twist_rad * t;
            let (s, c) = ang.sin_cos();
            let px = p[0] * sx;
            let py = p[1] * sy;
            let rx = px * c - py * s;
            let ry = px * s + py * c;
            let z = z0 + height * t;
            outer_xform.transform_point([rx, ry, z])
        };

        let slice_f = f64::from(u32::try_from(slice_count).ok()?);
        let ring_levels = if collapse_apex { slice_count } else { levels };
        for k in 0..ring_levels {
            let t = f64::from(u32::try_from(k).ok()?) / slice_f;
            for &p in &cap_verts {
                all_verts.push(map_pt(p, t)?);
            }
        }

        // Bottom cap (reversed winding -> normal -Z).
        for [a, b, c] in &cap_tris {
            let va = u32::try_from(base_idx.checked_add(*a)?).ok()?;
            let vb = u32::try_from(base_idx.checked_add(*b)?).ok()?;
            let vc = u32::try_from(base_idx.checked_add(*c)?).ok()?;
            push_tri(&mut all_tris, va, vc, vb);
        }

        if collapse_apex {
            let apex_idx = u32::try_from(all_verts.len()).ok()?;
            all_verts.push(outer_xform.transform_point([0.0, 0.0, z0 + height])?);
            for k in 0..slice_count.checked_sub(1)? {
                let b0 = base_idx.checked_add(k.checked_mul(ring_len)?)?;
                let b1 = b0.checked_add(ring_len)?;
                for &(start, count) in &loop_ranges {
                    for i in 0..count {
                        let ni = next_wrap(i, count)?;
                        let v00 = u32::try_from(b0.checked_add(start.checked_add(i)?)?).ok()?;
                        let v01 = u32::try_from(b0.checked_add(start.checked_add(ni)?)?).ok()?;
                        let v10 = u32::try_from(b1.checked_add(start.checked_add(i)?)?).ok()?;
                        let v11 = u32::try_from(b1.checked_add(start.checked_add(ni)?)?).ok()?;
                        push_tri(&mut all_tris, v00, v01, v11);
                        push_tri(&mut all_tris, v00, v11, v10);
                    }
                }
            }
            let last_b =
                base_idx.checked_add(slice_count.checked_sub(1)?.checked_mul(ring_len)?)?;
            for &(start, count) in &loop_ranges {
                for i in 0..count {
                    let ni = next_wrap(i, count)?;
                    let v0 = u32::try_from(last_b.checked_add(start.checked_add(i)?)?).ok()?;
                    let v1 = u32::try_from(last_b.checked_add(start.checked_add(ni)?)?).ok()?;
                    push_tri(&mut all_tris, v0, v1, apex_idx);
                }
            }
        } else {
            // Top cap (CCW winding -> normal +Z).
            let top_base = base_idx.checked_add(slice_count.checked_mul(ring_len)?)?;
            for [a, b, c] in &cap_tris {
                let va = u32::try_from(top_base.checked_add(*a)?).ok()?;
                let vb = u32::try_from(top_base.checked_add(*b)?).ok()?;
                let vc = u32::try_from(top_base.checked_add(*c)?).ok()?;
                push_tri(&mut all_tris, va, vb, vc);
            }
            // Side walls for outer CCW loop and every CW hole loop.
            for k in 0..slice_count {
                let b0 = base_idx.checked_add(k.checked_mul(ring_len)?)?;
                let b1 = b0.checked_add(ring_len)?;
                for &(start, count) in &loop_ranges {
                    for i in 0..count {
                        let ni = next_wrap(i, count)?;
                        let v00 = u32::try_from(b0.checked_add(start.checked_add(i)?)?).ok()?;
                        let v01 = u32::try_from(b0.checked_add(start.checked_add(ni)?)?).ok()?;
                        let v10 = u32::try_from(b1.checked_add(start.checked_add(i)?)?).ok()?;
                        let v11 = u32::try_from(b1.checked_add(start.checked_add(ni)?)?).ok()?;
                        push_tri(&mut all_tris, v00, v01, v11);
                        push_tri(&mut all_tris, v00, v11, v10);
                    }
                }
            }
        }
    }

    if all_verts.len() < 4 || all_tris.len() < 4 {
        return None;
    }
    Some((all_verts, all_tris))
}

struct TriangulatedRegion {
    verts: Vec<[f64; 2]>,
    tris: Vec<[usize; 3]>,
    loop_ranges: Vec<(usize, usize)>,
}

/// Samples world-space points on a transformed sphere for 3D `hull()`.
pub(crate) fn sample_sphere_points(
    radius: f64,
    xform: &Mat4,
    segments: usize,
    out: &mut Vec<Point3>,
) -> bool {
    if !radius.is_finite() || radius <= 0.0 {
        return false;
    }
    let segs = segments.clamp(8, 32);
    let rings = (segs / 2).clamp(4, 16);
    let (Ok(segs_f), Ok(rings_f)) = (
        u32::try_from(segs).map(f64::from),
        u32::try_from(rings).map(f64::from),
    ) else {
        return false;
    };
    let Some(south) = xform.transform_point([0.0, 0.0, -radius]) else {
        return false;
    };
    let Some(north) = xform.transform_point([0.0, 0.0, radius]) else {
        return false;
    };
    out.push(south);
    out.push(north);
    for r in 1..rings {
        let Ok(rf) = u32::try_from(r).map(f64::from) else {
            return false;
        };
        let phi = -PI * 0.5 + PI * rf / rings_f;
        let (sp, cp) = phi.sin_cos();
        let z = radius * sp;
        let ring_r = radius * cp;
        for s in 0..segs {
            let Ok(sf) = u32::try_from(s).map(f64::from) else {
                return false;
            };
            let theta = TAU * sf / segs_f;
            let (st, ct) = theta.sin_cos();
            let Some(pt) = xform.transform_point([ring_r * ct, ring_r * st, z]) else {
                return false;
            };
            out.push(pt);
        }
    }
    true
}

/// Samples world-space points on a transformed cylinder/cone for 3D `hull()`.
pub(crate) fn sample_cylinder_points(
    h: f64,
    r1: f64,
    r2: f64,
    xform: &Mat4,
    segments: usize,
    out: &mut Vec<Point3>,
) -> bool {
    if !h.is_finite() || h <= 0.0 || !r1.is_finite() || !r2.is_finite() || r1 < 0.0 || r2 < 0.0 {
        return false;
    }
    if r1 <= GEOM_TOL && r2 <= GEOM_TOL {
        return false;
    }
    let segs = segments.clamp(8, 32);
    let Ok(segs_f) = u32::try_from(segs).map(f64::from) else {
        return false;
    };
    for (z, r) in [(0.0, r1), (h, r2)] {
        if r <= GEOM_TOL {
            let Some(pt) = xform.transform_point([0.0, 0.0, z]) else {
                return false;
            };
            out.push(pt);
        } else {
            for s in 0..segs {
                let Ok(sf) = u32::try_from(s).map(f64::from) else {
                    return false;
                };
                let ang = TAU * sf / segs_f;
                let (st, ct) = ang.sin_cos();
                let Some(pt) = xform.transform_point([r * ct, r * st, z]) else {
                    return false;
                };
                out.push(pt);
            }
        }
    }
    true
}
/// Triangulates a 2D region (CCW outer loop + zero or more CW hole loops)
/// using Eberly's mutually-visible hole bridging and ear clipping.
fn triangulate_region_with_holes(region: &Region2D, segments: usize) -> Option<TriangulatedRegion> {
    let outer = region.outer.to_oriented_vertices(segments, true)?;
    let mut holes: Vec<Vec<[f64; 2]>> = Vec::with_capacity(region.holes.len());
    for h in &region.holes {
        holes.push(h.to_oriented_vertices(segments, false)?);
    }

    // Store unique vertex coordinates in order: outer first, then each hole.
    let mut verts = Vec::new();
    let mut ranges = Vec::with_capacity(1usize.checked_add(holes.len())?);
    let mut poly_idx: Vec<usize> = (0..outer.len()).collect();
    ranges.push((0usize, outer.len()));
    verts.extend(outer);

    let mut hole_entries: Vec<(usize, Vec<usize>, f64)> = Vec::with_capacity(holes.len());
    for hole in holes {
        let start = verts.len();
        let len = hole.len();
        let mut max_x = f64::NEG_INFINITY;
        let mut right_local = 0usize;
        for (i, v) in hole.iter().enumerate() {
            if v[0] > max_x {
                max_x = v[0];
                right_local = i;
            }
        }
        let ring_idx: Vec<usize> = (start..start.checked_add(len)?).collect();
        ranges.push((start, len));
        verts.extend(hole);
        hole_entries.push((right_local, ring_idx, max_x));
    }
    // Sort holes right-to-left so horizontal +X visibility rays only hit outer
    // or already-merged holes.
    hole_entries.sort_by(|a, b| b.2.total_cmp(&a.2));

    for (right_local, ring_idx, _) in hole_entries {
        let m_idx = ring_idx[right_local];
        let bridge_pos = find_bridge_vertex(&verts, &poly_idx, m_idx)?;
        // Splice hole ring into poly_idx at bridge_pos:
        // ... outer[bridge_pos], hole[right], hole[right+1..], hole[..right], hole[right], outer[bridge_pos] ...
        let mut merged =
            Vec::with_capacity(poly_idx.len().checked_add(ring_idx.len())?.checked_add(2)?);
        let after_bridge = bridge_pos.checked_add(1)?;
        merged.extend_from_slice(&poly_idx[..after_bridge]);
        for offset in 0..ring_idx.len() {
            let idx = right_local
                .checked_add(offset)?
                .checked_rem(ring_idx.len())?;
            merged.push(ring_idx[idx]);
        }
        merged.push(m_idx);
        merged.push(poly_idx[bridge_pos]);
        merged.extend_from_slice(&poly_idx[after_bridge..]);
        poly_idx = merged;
    }

    let tris = ear_clip(&verts, &poly_idx)?;
    Some(TriangulatedRegion {
        verts,
        tris,
        loop_ranges: ranges,
    })
}

fn find_bridge_vertex(verts: &[[f64; 2]], outer: &[usize], m_idx: usize) -> Option<usize> {
    let hole_pt = verts[m_idx];
    let count = outer.len();
    let mut best_x = f64::INFINITY;
    let mut best_edge_start: Option<usize> = None;
    let mut best_pt = hole_pt;

    for i in 0..count {
        let next_i = next_wrap(i, count)?;
        let seg_a = verts[outer[i]];
        let seg_b = verts[outer[next_i]];
        // Check exact vertex hit on +X ray.
        if (seg_a[1] - hole_pt[1]).abs() <= GEOM_TOL && seg_a[0] >= hole_pt[0] && seg_a[0] < best_x
        {
            best_x = seg_a[0];
            best_pt = seg_a;
            best_edge_start = Some(i);
            continue;
        }
        let straddles = (seg_a[1] > hole_pt[1]) != (seg_b[1] > hole_pt[1]);
        if straddles {
            let hit_t = (hole_pt[1] - seg_a[1]) / (seg_b[1] - seg_a[1]);
            let hit_x = seg_a[0] + hit_t * (seg_b[0] - seg_a[0]);
            if hit_x >= hole_pt[0] && hit_x < best_x {
                best_x = hit_x;
                best_pt = [hit_x, hole_pt[1]];
                best_edge_start = Some(i);
            }
        }
    }

    let edge_i = best_edge_start?;
    let edge_j = next_wrap(edge_i, count)?;
    let p_pos = if verts[outer[edge_i]][0] >= verts[outer[edge_j]][0] {
        edge_i
    } else {
        edge_j
    };
    let p_pt = verts[outer[p_pos]];

    // Check whether any reflex outer vertex falls inside triangle (M, I, P).
    let tri_ccw = if orient(hole_pt, best_pt, p_pt) >= 0.0 {
        [hole_pt, best_pt, p_pt]
    } else {
        [hole_pt, p_pt, best_pt]
    };
    let mut best_pos = p_pos;
    let mut best_angle = f64::INFINITY;
    for i in 0..count {
        let idx = outer[i];
        if idx == outer[p_pos] {
            continue;
        }
        let vert = verts[idx];
        let prev = verts[outer[if i == 0 {
            count.checked_sub(1)?
        } else {
            i.checked_sub(1)?
        }]];
        let next = verts[outer[next_wrap(i, count)?]];
        if orient(prev, vert, next) >= -GEOM_TOL {
            continue; // Not reflex.
        }
        if point_in_triangle_incl(vert, tri_ccw[0], tri_ccw[1], tri_ccw[2]) {
            let dx = vert[0] - hole_pt[0];
            let dy = (vert[1] - hole_pt[1]).abs();
            let ang = dy.atan2(dx.max(0.0));
            if ang < best_angle
                || ((ang - best_angle).abs() <= GEOM_TOL
                    && dist_sq(vert, hole_pt) < dist_sq(verts[outer[best_pos]], hole_pt))
            {
                best_angle = ang;
                best_pos = i;
            }
        }
    }
    Some(best_pos)
}

fn ear_clip(verts: &[[f64; 2]], initial: &[usize]) -> Option<Vec<[usize; 3]>> {
    let mut ring = initial.to_vec();
    let mut tris = Vec::with_capacity(ring.len());
    let mut guard = ring.len().checked_mul(ring.len())?.checked_add(16)?;

    while ring.len() > 3 {
        if guard == 0 {
            return None;
        }
        guard = guard.checked_sub(1)?;
        let n = ring.len();
        let mut clipped = false;
        for i in 0..n {
            let prev = if i == 0 {
                n.checked_sub(1)?
            } else {
                i.checked_sub(1)?
            };
            let next = next_wrap(i, n)?;
            let ia = ring[prev];
            let ib = ring[i];
            let ic = ring[next];
            if ia == ib || ib == ic || ic == ia {
                ring.remove(i);
                clipped = true;
                break;
            }
            let a = verts[ia];
            let b = verts[ib];
            let c = verts[ic];
            if orient(a, b, c) <= GEOM_TOL {
                continue;
            }
            let mut blocked = false;
            for (k, &ik) in ring.iter().enumerate() {
                if k == prev || k == i || k == next || ik == ia || ik == ib || ik == ic {
                    continue;
                }
                if point_in_triangle_incl(verts[ik], a, b, c) {
                    blocked = true;
                    break;
                }
            }
            if !blocked {
                tris.push([ia, ib, ic]);
                ring.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Drop any zero-area collinear ear vertex if floating-point rounding stalled.
            let mut dropped = false;
            for i in 0..ring.len() {
                let prev = if i == 0 {
                    ring.len().checked_sub(1)?
                } else {
                    i.checked_sub(1)?
                };
                let next = next_wrap(i, ring.len())?;
                if orient(verts[ring[prev]], verts[ring[i]], verts[ring[next]]).abs()
                    <= COLLINEAR_EAR_TOL
                {
                    ring.remove(i);
                    dropped = true;
                    break;
                }
            }
            if !dropped {
                return None;
            }
        }
    }
    if ring.len() == 3 {
        let [ia, ib, ic] = [ring[0], ring[1], ring[2]];
        if ia != ib && ib != ic && ic != ia && orient(verts[ia], verts[ib], verts[ic]) > GEOM_TOL {
            tris.push([ia, ib, ic]);
        }
    }
    if tris.is_empty() {
        None
    } else {
        Some(tris)
    }
}

fn point_in_triangle_incl(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let o1 = orient(a, b, p);
    let o2 = orient(b, c, p);
    let o3 = orient(c, a, p);
    o1 >= -GEOM_TOL && o2 >= -GEOM_TOL && o3 >= -GEOM_TOL
}
