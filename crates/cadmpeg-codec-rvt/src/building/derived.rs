// SPDX-License-Identifier: Apache-2.0
//! Exact closed B-rep body builders for building elements that lack saved
//! geometry and satisfy deterministic geometric conditions:
//! - unjoined, uncut vertical straight walls with known layer thickness and height;
//! - straight rectangular ducts with known section and normal;
//! - straight circular pipes with known outer diameter.
//!
//! Bounding boxes are never substituted for missing bodies.

use std::f64::consts::PI;

use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::reference::derive_reference_direction;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

type PrismFaceDef = ([f64; 3], [f64; 3], [(u32, bool); 4]);

use crate::ids::{self, DocKey};
use crate::space;

const MIN_NORM_LEN_SQ: f64 = 1.0e-20;
const MIN_EXTENT_FT: f64 = 1.0e-9;
const MIN_RADIUS_FT: f64 = 1.0e-9;
const MIN_LENGTH_MM: f64 = 1.0e-6;
const MIN_RIGHT_HANDED_DOT: f64 = 0.99;

/// Frame and extents (in feet) defining a closed rectangular prism.
pub(super) struct PrismSpec<'a> {
    pub(super) origin_ft: [f64; 3],
    pub(super) u_dir: [f64; 3],
    pub(super) v_dir: [f64; 3],
    pub(super) w_dir: [f64; 3],
    pub(super) len_u_ft: f64,
    pub(super) len_v_ft: f64,
    pub(super) len_w_ft: f64,
    pub(super) name: &'a str,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    if !v.iter().all(|c| c.is_finite()) {
        return None;
    }
    let len_sq = dot(v, v);
    if !len_sq.is_finite() || len_sq <= MIN_NORM_LEN_SQ {
        return None;
    }
    let inv = 1.0 / libm::sqrt(len_sq);
    Some([v[0] * inv, v[1] * inv, v[2] * inv])
}

fn add_scaled(base: [f64; 3], dir: [f64; 3], t: f64) -> [f64; 3] {
    [
        base[0] + t * dir[0],
        base[1] + t * dir[1],
        base[2] + t * dir[2],
    ]
}

fn to_point3(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

fn to_vec3(v: [f64; 3]) -> Vector3 {
    Vector3::new(v[0], v[1], v[2])
}

/// Builds a closed 6-face rectangular prism B-rep in millimetres aligned to an
/// orthonormal right-handed frame.
pub(super) fn build_prism_body(
    ir: &mut CadIr,
    doc: DocKey,
    elem_id: u64,
    spec: &PrismSpec<'_>,
) -> Option<BodyId> {
    let PrismSpec {
        origin_ft,
        u_dir,
        v_dir,
        w_dir,
        len_u_ft,
        len_v_ft,
        len_w_ft,
        name,
    } = *spec;
    if len_u_ft <= MIN_EXTENT_FT || len_v_ft <= MIN_EXTENT_FT || len_w_ft <= MIN_EXTENT_FT {
        return None;
    }
    let u = normalize(u_dir)?;
    let v = normalize(v_dir)?;
    let w = normalize(w_dir)?;
    if dot(cross(u, v), w) <= MIN_RIGHT_HANDED_DOT {
        return None;
    }

    let origin_mm = space::xyz_ft_to_mm(origin_ft);
    let lu = space::feet_to_mm(len_u_ft);
    let lv = space::feet_to_mm(len_v_ft);
    let lw = space::feet_to_mm(len_w_ft);

    let corner = |su: f64, sv: f64, sw: f64| -> [f64; 3] {
        let p = add_scaled(origin_mm, u, su);
        let p = add_scaled(p, v, sv);
        add_scaled(p, w, sw)
    };
    let corners = [
        corner(0.0, 0.0, 0.0),
        corner(lu, 0.0, 0.0),
        corner(lu, lv, 0.0),
        corner(0.0, lv, 0.0),
        corner(0.0, 0.0, lw),
        corner(lu, 0.0, lw),
        corner(lu, lv, lw),
        corner(0.0, lv, lw),
    ];

    let edge_defs: [(u32, u32); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    let face_defs: [PrismFaceDef; 6] = [
        (
            [-w[0], -w[1], -w[2]],
            corners[0],
            [(0, false), (3, false), (2, false), (1, false)],
        ),
        (w, corners[4], [(7, true), (4, true), (5, true), (6, true)]),
        (
            [-v[0], -v[1], -v[2]],
            corners[0],
            [(0, true), (9, true), (4, false), (8, false)],
        ),
        (
            u,
            corners[1],
            [(1, true), (10, true), (5, false), (9, false)],
        ),
        (
            v,
            corners[3],
            [(2, true), (11, true), (6, false), (10, false)],
        ),
        (
            [-u[0], -u[1], -u[2]],
            corners[0],
            [(3, true), (8, true), (7, false), (11, false)],
        ),
    ];

    let mut points = Vec::with_capacity(8);
    let mut vertices = Vec::with_capacity(8);
    for (i, c) in corners.iter().enumerate() {
        let idx = u32::try_from(i).ok()?;
        let pos = FinitePoint3::new(to_point3(*c))?;
        let pid = ids::point_id(doc, elem_id, idx);
        let vid = ids::vertex_id(doc, elem_id, idx);
        points.push(Point::new(pid.clone(), pos, None));
        vertices.push(Vertex::new(vid, pid));
    }

    let mut curves = Vec::with_capacity(12);
    let mut edges = Vec::with_capacity(12);
    for (i, &(a, b)) in edge_defs.iter().enumerate() {
        let idx = u32::try_from(i).ok()?;
        let pa = corners[usize::try_from(a).ok()?];
        let pb = corners[usize::try_from(b).ok()?];
        let delta = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let len = libm::sqrt(dot(delta, delta));
        let dir = normalize(delta)?;
        let line = LineCurve::try_new(to_point3(pa), to_vec3(dir)).ok()?;
        let cid = ids::curve_id(doc, elem_id, idx);
        let eid = ids::edge_id(doc, elem_id, idx);
        let carrier = EdgeCarrier::new(Some(cid.clone()), Some([0.0, len])).ok()?;
        curves.push(Curve::new(
            cid,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        edges.push(Edge {
            ends: Some(EdgeEnds::new(
                ids::vertex_id(doc, elem_id, a),
                ids::vertex_id(doc, elem_id, b),
            )),
            ..Edge::new(eid, carrier)
        });
    }

    let shell_id = ids::shell_id(doc, elem_id, 0);
    let region_id = ids::region_id(doc, elem_id, 0);
    let body_id = ids::body_id(doc, elem_id, 0);

    let mut surfaces = Vec::with_capacity(6);
    let mut faces = Vec::with_capacity(6);
    let mut loops = Vec::with_capacity(6);
    let mut coedges = Vec::with_capacity(24);

    for (fi, (normal, origin, ring_edges)) in face_defs.iter().enumerate() {
        let fidx = u32::try_from(fi).ok()?;
        let n = to_vec3(*normal);
        let ref_dir = derive_reference_direction(n);
        let plane = PlaneSurface::try_new(to_point3(*origin), n, ref_dir).ok()?;
        let surf_id = ids::surface_id(doc, elem_id, fidx);
        let face_id = ids::face_id(doc, elem_id, fidx);
        let loop_id = ids::loop_id(doc, elem_id, fidx, 0);

        let coedge_ids: Vec<_> = (0_u32..4_u32)
            .map(|ci| ids::coedge_id(doc, elem_id, fidx, 0, ci))
            .collect();
        for (ci, &(edge_idx, forward)) in ring_edges.iter().enumerate() {
            coedges.push(Coedge::new(
                coedge_ids[ci].clone(),
                loop_id.clone(),
                ids::edge_id(doc, elem_id, edge_idx),
                coedge_ids[ci].clone(),
                if forward {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
            ));
        }
        let ring = LoopRing::new(coedge_ids, Vec::new()).ok()?;
        loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        ));
        faces.push(Face::new(
            face_id,
            shell_id.clone(),
            surf_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![loop_id]),
        ));
    }

    radial_rings::link(&mut coedges);

    ir.geometry.points.extend(points);
    ir.geometry.vertices.extend(vertices);
    ir.geometry.curves.extend(curves);
    ir.geometry.edges.extend(edges);
    ir.geometry.surfaces.extend(surfaces);
    ir.geometry.faces.extend(faces);
    ir.geometry.loops.extend(loops);
    ir.geometry.coedges.extend(coedges);
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body {
        name: Some(name.to_owned()),
        ..Body::new(body_id.clone(), BodyKind::Solid)
    });
    Some(body_id)
}

/// Builds a closed 4-face analytic right circular cylinder B-rep in millimetres
/// (2 planar circular caps + 2 half-cylinder faces, 4 vertices, 6 edges) so
/// every edge joins two distinct vertices.
pub(super) fn build_cylinder_body(
    ir: &mut CadIr,
    doc: DocKey,
    elem_id: u64,
    start_ft: [f64; 3],
    end_ft: [f64; 3],
    radius_ft: f64,
    name: &str,
) -> Option<BodyId> {
    if radius_ft <= MIN_RADIUS_FT {
        return None;
    }
    let s_mm = space::xyz_ft_to_mm(start_ft);
    let e_mm = space::xyz_ft_to_mm(end_ft);
    let axis_vec = [e_mm[0] - s_mm[0], e_mm[1] - s_mm[1], e_mm[2] - s_mm[2]];
    let length_mm = libm::sqrt(dot(axis_vec, axis_vec));
    if !length_mm.is_finite() || length_mm <= MIN_LENGTH_MM {
        return None;
    }
    let axis = normalize(axis_vec)?;
    let r_mm = space::feet_to_mm(radius_ft);
    let ref_v = derive_reference_direction(to_vec3(axis));
    let ref_dir = normalize([ref_v.x, ref_v.y, ref_v.z])?;

    // Vertices: 0 = bottom +ref, 1 = bottom -ref, 2 = top +ref, 3 = top -ref.
    let v_pos = [
        add_scaled(s_mm, ref_dir, r_mm),
        add_scaled(s_mm, ref_dir, -r_mm),
        add_scaled(e_mm, ref_dir, r_mm),
        add_scaled(e_mm, ref_dir, -r_mm),
    ];

    let mut points = Vec::with_capacity(4);
    let mut vertices = Vec::with_capacity(4);
    for (i, pos_arr) in v_pos.iter().enumerate() {
        let idx = u32::try_from(i).ok()?;
        let pos = FinitePoint3::new(to_point3(*pos_arr))?;
        let pid = ids::point_id(doc, elem_id, idx);
        let vid = ids::vertex_id(doc, elem_id, idx);
        points.push(Point::new(pid.clone(), pos, None));
        vertices.push(Vertex::new(vid, pid));
    }

    let bot_circle =
        CircleCurve::try_new(to_point3(s_mm), to_vec3(axis), to_vec3(ref_dir), r_mm).ok()?;
    let top_circle =
        CircleCurve::try_new(to_point3(e_mm), to_vec3(axis), to_vec3(ref_dir), r_mm).ok()?;
    let seam0_line = LineCurve::try_new(to_point3(v_pos[0]), to_vec3(axis)).ok()?;
    let seam1_line = LineCurve::try_new(to_point3(v_pos[1]), to_vec3(axis)).ok()?;

    let curves = vec![
        Curve::new(
            ids::curve_id(doc, elem_id, 0),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(bot_circle)),
        ),
        Curve::new(
            ids::curve_id(doc, elem_id, 1),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(top_circle)),
        ),
        Curve::new(
            ids::curve_id(doc, elem_id, 2),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(seam0_line)),
        ),
        Curve::new(
            ids::curve_id(doc, elem_id, 3),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(seam1_line)),
        ),
    ];

    // Edges:
    // 0: bottom [0, PI]  (v0 -> v1)
    // 1: bottom [PI, 2PI] (v1 -> v0)
    // 2: top    [0, PI]  (v2 -> v3)
    // 3: top    [PI, 2PI] (v3 -> v2)
    // 4: seam0  [0, L]   (v0 -> v2)
    // 5: seam1  [0, L]   (v1 -> v3)
    let edge_specs = [
        (0_u32, 0_u32, [0.0, PI], 0_u32, 1_u32),
        (1, 0, [PI, 2.0 * PI], 1, 0),
        (2, 1, [0.0, PI], 2, 3),
        (3, 1, [PI, 2.0 * PI], 3, 2),
        (4, 2, [0.0, length_mm], 0, 2),
        (5, 3, [0.0, length_mm], 1, 3),
    ];
    let mut edges = Vec::with_capacity(6);
    for (ei, ci, range, va, vb) in edge_specs {
        let carrier = EdgeCarrier::new(Some(ids::curve_id(doc, elem_id, ci)), Some(range)).ok()?;
        edges.push(Edge {
            ends: Some(EdgeEnds::new(
                ids::vertex_id(doc, elem_id, va),
                ids::vertex_id(doc, elem_id, vb),
            )),
            ..Edge::new(ids::edge_id(doc, elem_id, ei), carrier)
        });
    }

    let neg_axis = [-axis[0], -axis[1], -axis[2]];
    let bot_plane = PlaneSurface::try_new(
        to_point3(s_mm),
        to_vec3(neg_axis),
        derive_reference_direction(to_vec3(neg_axis)),
    )
    .ok()?;
    let top_plane = PlaneSurface::try_new(
        to_point3(e_mm),
        to_vec3(axis),
        derive_reference_direction(to_vec3(axis)),
    )
    .ok()?;
    let cyl =
        CylinderSurface::try_new(to_point3(s_mm), to_vec3(axis), to_vec3(ref_dir), r_mm).ok()?;

    let surfaces = vec![
        Surface::new(
            ids::surface_id(doc, elem_id, 0),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(bot_plane)),
        ),
        Surface::new(
            ids::surface_id(doc, elem_id, 1),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(top_plane)),
        ),
        Surface::new(
            ids::surface_id(doc, elem_id, 2),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)),
        ),
    ];

    let shell_id = ids::shell_id(doc, elem_id, 0);
    let region_id = ids::region_id(doc, elem_id, 0);
    let body_id = ids::body_id(doc, elem_id, 0);

    // Every edge appears once Forward and once Reversed across the 4 faces.
    let face_specs: [(u32, &[(u32, bool)]); 4] = [
        (0, &[(1, false), (0, false)]),
        (1, &[(2, true), (3, true)]),
        (2, &[(0, true), (5, true), (2, false), (4, false)]),
        (2, &[(1, true), (4, true), (3, false), (5, false)]),
    ];

    let mut faces = Vec::with_capacity(4);
    let mut loops = Vec::with_capacity(4);
    let mut coedges = Vec::with_capacity(12);
    for (fi, (si, ring_edges)) in face_specs.iter().enumerate() {
        let fidx = u32::try_from(fi).ok()?;
        let face_id = ids::face_id(doc, elem_id, fidx);
        let loop_id = ids::loop_id(doc, elem_id, fidx, 0);
        let mut cids = Vec::with_capacity(ring_edges.len());
        for ci in 0..ring_edges.len() {
            cids.push(ids::coedge_id(
                doc,
                elem_id,
                fidx,
                0,
                u32::try_from(ci).ok()?,
            ));
        }
        for (ci, &(ei, forward)) in ring_edges.iter().enumerate() {
            coedges.push(Coedge::new(
                cids[ci].clone(),
                loop_id.clone(),
                ids::edge_id(doc, elem_id, ei),
                cids[ci].clone(),
                if forward {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
            ));
        }
        let ring = LoopRing::new(cids, Vec::new()).ok()?;
        loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        faces.push(Face::new(
            face_id,
            shell_id.clone(),
            ids::surface_id(doc, elem_id, *si),
            Sense::Forward,
            FaceLoops::unspecified(vec![loop_id]),
        ));
    }

    radial_rings::link(&mut coedges);

    ir.geometry.points.extend(points);
    ir.geometry.vertices.extend(vertices);
    ir.geometry.curves.extend(curves);
    ir.geometry.edges.extend(edges);
    ir.geometry.surfaces.extend(surfaces);
    ir.geometry.faces.extend(faces);
    ir.geometry.loops.extend(loops);
    ir.geometry.coedges.extend(coedges);
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body {
        name: Some(name.to_owned()),
        ..Body::new(body_id.clone(), BodyKind::Solid)
    });
    Some(body_id)
}
