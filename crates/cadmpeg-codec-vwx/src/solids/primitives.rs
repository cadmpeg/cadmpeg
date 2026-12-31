// SPDX-License-Identifier: Apache-2.0
//! Native `Vectorworks` meshes, analytic primitives, NURBS surfaces, NURBS
//! curves, 3D polygons, and 3D loci.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, PlaneSurface, SphereSurface};
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;

/// Maximum vertex count accepted in a single mesh record (`40` or `85`).
// resource-cap: MAX_MESH_VERTICES = 4
const MAX_MESH_VERTICES: usize = 2_000_000;
/// Maximum face/piece count accepted in a single mesh or NURBS curve record.
// resource-cap: MAX_PRIMITIVE_ITEMS = 4
const MAX_PRIMITIVE_ITEMS: usize = 1_000_000;
/// Relative tolerance used to decide whether a primitive solid is circular and
/// right (eligible for an exact analytic B-rep).
const PRIMITIVE_ROUND_REL_TOL: f64 = 1.0e-6;
/// Tolerance used to detect equal start/end vertices on closed wire records.
const CLOSED_ENDPOINT_TOL: f64 = 1.0e-9;
/// Maximum allowed Z magnitude on 2D `(u, v, 0)` trim curve control points.
const TRIM_UV_Z_TOL: f64 = 1.0e-6;

/// Parsed rigid transform and kind parameters of a type-95 primitive record.
#[derive(Debug, Clone)]
pub(crate) struct Primitive95 {
    pub(crate) kind: u16,
    pub(crate) transform: Transform,
    pub(crate) params: [f64; 5],
}

/// Parses a type-95 primitive solid record.
///
/// `ab` is measured from the full record start (`0x80` in `195`/`199`, `0x88`
/// in `203`, `0x8c` in `210..=232`).
pub(crate) fn parse_primitive_95(raw: &[u8], ab: usize) -> Option<Primitive95> {
    let kind = View::u16_le_at(raw, ab.checked_add(2)?)?;
    let mat_off = ab.checked_add(8)?;
    let mat = read_matrix_12(raw, mat_off)?;
    let param_off = ab.checked_add(0x98)?;
    if raw.len() < param_off.checked_add(40)? {
        return None;
    }
    let mut params = [0.0_f64; 5];
    for (i, slot) in params.iter_mut().enumerate() {
        let off = param_off.checked_add(i.checked_mul(8)?)?;
        *slot = View::f64_le_at(raw, off)?;
    }
    Some(Primitive95 {
        kind,
        transform: mat,
        params,
    })
}

/// Reads a `Vectorworks` 12-double row-vector transform (`r0, r1, r2, t`).
pub(crate) fn read_matrix_12(raw: &[u8], offset: usize) -> Option<Transform> {
    if raw.len() < offset.checked_add(96)? {
        return None;
    }
    let mut v = [0.0_f64; 12];
    for (i, slot) in v.iter_mut().enumerate() {
        let off = offset.checked_add(i.checked_mul(8)?)?;
        *slot = View::f64_le_at(raw, off)?;
    }
    // Row-vector storage `[r0, r1, r2, t]` maps `(x, y, z)` to `x*r0 + y*r1 + z*r2 + t`.
    Transform::affine([
        [v[0], v[3], v[6], v[9]],
        [v[1], v[4], v[7], v[10]],
        [v[2], v[5], v[8], v[11]],
    ])
}

/// Emits an exact analytic B-rep body for a type-95 primitive when its
/// parameters describe a round sphere, hemisphere, or right circular cone.
/// Returns `Ok(None)` when the caller should fall back to the type-85 mesh.
pub(crate) fn emit_exact_primitive_95(
    scope: &str,
    prim: &Primitive95,
    parent_transform: Option<Transform>,
    topology: &mut Topology,
) -> Result<Option<BodyId>, String> {
    let composed = compose_optional(parent_transform, Some(prim.transform))?;
    let transform = composed.unwrap_or_else(Transform::identity);
    if !transform.is_proper_rigid() {
        return Ok(None);
    }
    let rows = transform.affine_rows();
    let r0 = Vector3::new(rows[0][0], rows[1][0], rows[2][0]);
    let r2 = Vector3::new(rows[0][2], rows[1][2], rows[2][2]);
    let origin = Point3::new(rows[0][3], rows[1][3], rows[2][3]);

    match prim.kind {
        // Sphere: (rx, ry, rz)
        0 => {
            let [rx, ry, rz, _, _] = prim.params;
            if !all_equal_positive(rx, ry, rz) {
                return Ok(None);
            }
            let body_id = emit_sphere(scope, origin, r2, r0, rx, topology)?;
            Ok(Some(body_id))
        }
        // Hemisphere: (rx, ry, rz), pole along +r2
        4 => {
            let [rx, ry, rz, _, _] = prim.params;
            if !all_equal_positive(rx, ry, rz) {
                return Ok(None);
            }
            let body_id = emit_hemisphere(scope, origin, r2, r0, rx, topology)?;
            Ok(Some(body_id))
        }
        // Cone: (top_x, top_y, height, rx, ry), base at origin, apex at origin + height * r2
        3 => {
            let [top_x, top_y, height, rx, ry] = prim.params;
            if !(height.is_finite()
                && height > 0.0
                && rx.is_finite()
                && rx > 0.0
                && ry.is_finite()
                && ry > 0.0)
            {
                return Ok(None);
            }
            let tol = rx.max(height) * PRIMITIVE_ROUND_REL_TOL;
            if top_x.abs() > tol || top_y.abs() > tol || (rx - ry).abs() > tol {
                return Ok(None);
            }
            let body_id = emit_cone(scope, origin, r2, r0, rx, height, topology)?;
            Ok(Some(body_id))
        }
        _ => Ok(None),
    }
}

fn all_equal_positive(a: f64, b: f64, c: f64) -> bool {
    if !(a.is_finite() && b.is_finite() && c.is_finite() && a > 0.0 && b > 0.0 && c > 0.0) {
        return false;
    }
    let tol = a.max(b).max(c) * PRIMITIVE_ROUND_REL_TOL;
    (a - b).abs() <= tol && (a - c).abs() <= tol
}

fn emit_sphere(
    scope: &str,
    center: Point3,
    axis: Vector3,
    ref_dir: Vector3,
    radius: f64,
    topology: &mut Topology,
) -> Result<BodyId, String> {
    let body_id = mint_id::<BodyId>(scope, "body#0")?;
    let region_id = mint_id::<RegionId>(scope, "region#0")?;
    let shell_id = mint_id::<ShellId>(scope, "shell#0")?;
    let face_id = mint_id::<FaceId>(scope, "face#0")?;
    let surf_id = mint_id::<cadmpeg_ir::ids::SurfaceId>(scope, "surface#0")?;

    let sphere = SphereSurface::try_new(center, axis, ref_dir, radius)?;
    topology.surfaces.push(Surface::new(
        surf_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)),
    ));
    topology.faces.push(Face::new(
        face_id.clone(),
        shell_id.clone(),
        surf_id,
        Sense::Forward,
        FaceLoops::Unspecified { loops: Vec::new() },
    ));
    topology
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    topology
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    topology
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Solid));
    Ok(body_id)
}

fn emit_hemisphere(
    scope: &str,
    center: Point3,
    axis: Vector3,
    ref_dir: Vector3,
    radius: f64,
    topology: &mut Topology,
) -> Result<BodyId, String> {
    let body_id = mint_id::<BodyId>(scope, "body#0")?;
    let region_id = mint_id::<RegionId>(scope, "region#0")?;
    let shell_id = mint_id::<ShellId>(scope, "shell#0")?;
    let face_sph = mint_id::<FaceId>(scope, "face#0")?;
    let face_cap = mint_id::<FaceId>(scope, "face#1")?;
    let loop_sph = mint_id::<LoopId>(scope, "loop#0")?;
    let loop_cap = mint_id::<LoopId>(scope, "loop#1")?;
    let coedge_sph = mint_id::<CoedgeId>(scope, "coedge#0")?;
    let coedge_cap = mint_id::<CoedgeId>(scope, "coedge#1")?;
    let edge_id = mint_id::<EdgeId>(scope, "edge#0")?;
    let curve_id = mint_id::<CurveId>(scope, "curve#0")?;
    let surf_sph = mint_id::<cadmpeg_ir::ids::SurfaceId>(scope, "surface#0")?;
    let surf_cap = mint_id::<cadmpeg_ir::ids::SurfaceId>(scope, "surface#1")?;

    let neg_axis = Vector3::new(-axis.x, -axis.y, -axis.z);
    let sphere = SphereSurface::try_new(center, axis, ref_dir, radius)?;
    let plane = PlaneSurface::try_new(center, neg_axis, ref_dir)?;
    let circle = CircleCurve::try_new(center, axis, ref_dir, radius)?;

    topology.surfaces.push(Surface::new(
        surf_sph.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)),
    ));
    topology.surfaces.push(Surface::new(
        surf_cap.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    topology.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    topology
        .edges
        .push(Edge::new(edge_id.clone(), EdgeCarrier::Curve(curve_id)));
    topology.coedges.push(Coedge::new(
        coedge_sph.clone(),
        loop_sph.clone(),
        edge_id.clone(),
        coedge_cap.clone(),
        Sense::Forward,
    ));
    topology.coedges.push(Coedge::new(
        coedge_cap.clone(),
        loop_cap.clone(),
        edge_id,
        coedge_sph.clone(),
        Sense::Reversed,
    ));
    let ring_sph = LoopRing::new(vec![coedge_sph], Vec::new()).map_err(|e| format!("{e:?}"))?;
    let ring_cap = LoopRing::new(vec![coedge_cap], Vec::new()).map_err(|e| format!("{e:?}"))?;
    topology.loops.push(Loop {
        id: loop_sph.clone(),
        face: face_sph.clone(),
        boundary: LoopBoundary::Ring(ring_sph),
    });
    topology.loops.push(Loop {
        id: loop_cap.clone(),
        face: face_cap.clone(),
        boundary: LoopBoundary::Ring(ring_cap),
    });
    topology.faces.push(Face::new(
        face_sph.clone(),
        shell_id.clone(),
        surf_sph,
        Sense::Forward,
        FaceLoops::Unspecified {
            loops: vec![loop_sph],
        },
    ));
    topology.faces.push(Face::new(
        face_cap.clone(),
        shell_id.clone(),
        surf_cap,
        Sense::Forward,
        FaceLoops::Unspecified {
            loops: vec![loop_cap],
        },
    ));
    topology
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    topology
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    topology
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Solid));
    Ok(body_id)
}

fn emit_cone(
    scope: &str,
    base: Point3,
    axis: Vector3,
    ref_dir: Vector3,
    radius: f64,
    height: f64,
    topology: &mut Topology,
) -> Result<BodyId, String> {
    let body_id = mint_id::<BodyId>(scope, "body#0")?;
    let region_id = mint_id::<RegionId>(scope, "region#0")?;
    let shell_id = mint_id::<ShellId>(scope, "shell#0")?;
    let face_cone = mint_id::<FaceId>(scope, "face#0")?;
    let face_cap = mint_id::<FaceId>(scope, "face#1")?;
    let loop_base = mint_id::<LoopId>(scope, "loop#0")?;
    let loop_apex = mint_id::<LoopId>(scope, "loop#1")?;
    let loop_cap = mint_id::<LoopId>(scope, "loop#2")?;
    let coedge_cone = mint_id::<CoedgeId>(scope, "coedge#0")?;
    let coedge_cap = mint_id::<CoedgeId>(scope, "coedge#1")?;
    let edge_id = mint_id::<EdgeId>(scope, "edge#0")?;
    let curve_id = mint_id::<CurveId>(scope, "curve#0")?;
    let surf_cone = mint_id::<cadmpeg_ir::ids::SurfaceId>(scope, "surface#0")?;
    let surf_cap = mint_id::<cadmpeg_ir::ids::SurfaceId>(scope, "surface#1")?;
    let apex_pt_id = mint_id::<PointId>(scope, "point#0")?;
    let apex_v_id = mint_id::<VertexId>(scope, "vertex#0")?;

    let half_angle = -radius.atan2(height);
    let neg_axis = Vector3::new(-axis.x, -axis.y, -axis.z);
    let apex = Point3::new(
        base.x + axis.x * height,
        base.y + axis.y * height,
        base.z + axis.z * height,
    );
    let apex_pos = FinitePoint3::new(apex).ok_or_else(|| "non-finite cone apex".to_owned())?;

    let cone = ConeSurface::try_new(base, axis, ref_dir, radius, 1.0, half_angle)?;
    let plane = PlaneSurface::try_new(base, neg_axis, ref_dir)?;
    let circle = CircleCurve::try_new(base, axis, ref_dir, radius)?;

    topology
        .points
        .push(Point::new(apex_pt_id.clone(), apex_pos, None));
    topology
        .vertices
        .push(Vertex::new(apex_v_id.clone(), apex_pt_id));
    topology.surfaces.push(Surface::new(
        surf_cone.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)),
    ));
    topology.surfaces.push(Surface::new(
        surf_cap.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    topology.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    topology
        .edges
        .push(Edge::new(edge_id.clone(), EdgeCarrier::Curve(curve_id)));
    topology.coedges.push(Coedge::new(
        coedge_cone.clone(),
        loop_base.clone(),
        edge_id.clone(),
        coedge_cap.clone(),
        Sense::Forward,
    ));
    topology.coedges.push(Coedge::new(
        coedge_cap.clone(),
        loop_cap.clone(),
        edge_id,
        coedge_cone.clone(),
        Sense::Reversed,
    ));
    let ring_cone = LoopRing::new(vec![coedge_cone], Vec::new()).map_err(|e| format!("{e:?}"))?;
    let ring_cap = LoopRing::new(vec![coedge_cap], Vec::new()).map_err(|e| format!("{e:?}"))?;
    topology.loops.push(Loop {
        id: loop_base.clone(),
        face: face_cone.clone(),
        boundary: LoopBoundary::Ring(ring_cone),
    });
    topology.loops.push(Loop {
        id: loop_apex.clone(),
        face: face_cone.clone(),
        boundary: LoopBoundary::Vertex {
            vertex: apex_v_id,
            pcurves: Vec::new(),
        },
    });
    topology.loops.push(Loop {
        id: loop_cap.clone(),
        face: face_cap.clone(),
        boundary: LoopBoundary::Ring(ring_cap),
    });
    topology.faces.push(Face::new(
        face_cone.clone(),
        shell_id.clone(),
        surf_cone,
        Sense::Forward,
        FaceLoops::Unspecified {
            loops: vec![loop_base, loop_apex],
        },
    ));
    topology.faces.push(Face::new(
        face_cap.clone(),
        shell_id.clone(),
        surf_cap,
        Sense::Forward,
        FaceLoops::Unspecified {
            loops: vec![loop_cap],
        },
    ));
    topology
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    topology
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    topology
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Solid));
    Ok(body_id)
}

/// Error returned when decoding a type-85 or type-40/41 mesh.
#[derive(Debug)]
pub(crate) enum MeshError {
    BudgetExceeded,
    Policy(CodecError),
    Malformed(String),
}

impl From<CodecError> for MeshError {
    fn from(err: CodecError) -> Self {
        Self::Policy(err)
    }
}

impl From<String> for MeshError {
    fn from(msg: String) -> Self {
        Self::Malformed(msg)
    }
}

impl From<&str> for MeshError {
    fn from(msg: &str) -> Self {
        Self::Malformed(msg.to_owned())
    }
}

/// Decodes a type-85 poly-mesh (fallback mesh for type-95 primitives).
///
/// Points are stored as `f64` triples in parent coordinates; faces are
/// `(u32 count, u32 first_corner)` pairs referencing 1-based `u32` corner
/// indices.
pub(crate) fn emit_mesh_85(
    ctx: &DecodeContext<'_>,
    work: &WorkBudget,
    scope: &str,
    raw: &[u8],
    ab: usize,
    parent_transform: Option<Transform>,
    tessellations: &mut Vec<Tessellation>,
) -> Result<TessellationId, MeshError> {
    if raw.len() < ab.checked_add(16).ok_or("offset overflow")? {
        return Err("type 85 record truncated before counts".into());
    }
    let np =
        usize::try_from(View::u32_le_at(raw, ab).ok_or("bad np")?).map_err(|_| "np overflow")?;
    let nc = usize::try_from(
        View::u32_le_at(raw, ab.checked_add(4).ok_or("offset overflow")?).ok_or("bad nc")?,
    )
    .map_err(|_| "nc overflow")?;
    let nf = usize::try_from(
        View::u32_le_at(raw, ab.checked_add(8).ok_or("offset overflow")?).ok_or("bad nf")?,
    )
    .map_err(|_| "nf overflow")?;
    let ne = usize::try_from(
        View::u32_le_at(raw, ab.checked_add(12).ok_or("offset overflow")?).ok_or("bad ne")?,
    )
    .map_err(|_| "ne overflow")?;
    let max_corners = MAX_MESH_VERTICES
        .checked_mul(8)
        .ok_or("corner cap overflow")?;
    if np > MAX_MESH_VERTICES || nf > MAX_PRIMITIVE_ITEMS || nc > max_corners {
        return Err("type 85 counts exceed resource cap".into());
    }
    let expected = ab
        .checked_add(16)
        .and_then(|v| v.checked_add(np.checked_mul(24)?))
        .and_then(|v| v.checked_add(nc.checked_mul(4)?))
        .and_then(|v| v.checked_add(nf.checked_mul(8)?))
        .and_then(|v| v.checked_add(ne.checked_mul(16)?))
        .ok_or("type 85 length overflow")?;
    if raw.len() != expected {
        return Err(format!("type 85 length {} != expected {expected}", raw.len()).into());
    }

    let mirrored = is_mirrored(parent_transform);
    let mut pos = ab.checked_add(16).ok_or("offset overflow")?;
    let mut positions = Vec::with_capacity(np);
    for _ in 0..np {
        let p = read_point_3d(raw, pos)?;
        positions.push(apply_opt_point(parent_transform, p)?);
        pos = pos.checked_add(24).ok_or("offset overflow")?;
    }
    let mut corners = Vec::with_capacity(nc);
    for _ in 0..nc {
        let idx = View::u32_le_at(raw, pos).ok_or("bad corner")?;
        corners.push(idx);
        pos = pos.checked_add(4).ok_or("offset overflow")?;
    }
    let mut triangles = Vec::new();
    let mut pts = Vec::new();
    let mut local = Vec::new();
    let mut approximated = 0_usize;
    for _ in 0..nf {
        let count = usize::try_from(View::u32_le_at(raw, pos).ok_or("bad face count")?)
            .map_err(|_| "face count overflow")?;
        let first = usize::try_from(
            View::u32_le_at(raw, pos.checked_add(4).ok_or("offset overflow")?)
                .ok_or("bad face first")?,
        )
        .map_err(|_| "face first overflow")?;
        pos = pos.checked_add(8).ok_or("offset overflow")?;
        let end = first.checked_add(count).ok_or("face range overflow")?;
        let slice = corners
            .get(first..end)
            .ok_or("type 85 face references out-of-range corner")?;
        triangulate_face(
            ctx,
            work,
            slice,
            &positions,
            mirrored,
            &mut pts,
            &mut local,
            &mut approximated,
            &mut triangles,
        )?;
    }
    Ok((
        push_tessellation(scope, positions, triangles, tessellations)?,
        approximated,
    ))
}

/// Budget and record-layout inputs for decoding a type-40/41 mesh.
#[derive(Clone, Copy)]
pub(crate) struct Mesh40Context<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) work: &'a WorkBudget,
    pub(crate) ab: usize,
    pub(crate) is_v195_or_199: bool,
}

/// Decodes a type-40 mesh record with its child type-41 face records.
pub(crate) fn emit_mesh_40_41(
    env: Mesh40Context<'_, '_>,
    scope: &str,
    raw40: &[u8],
    faces41: &[&[u8]],
    parent_transform: Option<Transform>,
    tessellations: &mut Vec<Tessellation>,
) -> Result<TessellationId, MeshError> {
    let Mesh40Context {
        ctx,
        work,
        ab,
        is_v195_or_199,
    } = env;
    let npts_off = ab.checked_add(0x44).ok_or("offset overflow")?;
    let npts = usize::try_from(View::u32_le_at(raw40, npts_off).ok_or("bad npts")?)
        .map_err(|_| "npts overflow")?;
    if npts > MAX_MESH_VERTICES {
        return Err("type 40 vertex count exceeds cap".into());
    }
    let pts_off = ab.checked_add(0x48).ok_or("offset overflow")?;
    let expected = pts_off
        .checked_add(npts.checked_mul(28).ok_or("type 40 length overflow")?)
        .ok_or("type 40 length overflow")?;
    if raw40.len() != expected {
        return Err(format!("type 40 length {} != expected {expected}", raw40.len()).into());
    }
    let mirrored = is_mirrored(parent_transform);
    let mut positions = Vec::with_capacity(npts);
    for i in 0..npts {
        let off = pts_off
            .checked_add(i.checked_mul(28).ok_or("offset overflow")?)
            .ok_or("offset overflow")?;
        let p = read_point_3d(raw40, off)?;
        positions.push(apply_opt_point(parent_transform, p)?);
    }

    let mut triangles = Vec::new();
    let mut pts = Vec::new();
    let mut local = Vec::new();
    let mut approximated = 0_usize;
    for raw41 in faces41 {
        let (cnt_off, idx_off) = if is_v195_or_199 {
            (
                ab.checked_add(0x02).ok_or("offset overflow")?,
                ab.checked_add(0x40).ok_or("offset overflow")?,
            )
        } else {
            (
                ab.checked_add(0x40).ok_or("offset overflow")?,
                ab.checked_add(0x42).ok_or("offset overflow")?,
            )
        };
        let cnt = usize::from(View::u16_le_at(raw41, cnt_off).ok_or("bad 41 count")?);
        let face_expected = idx_off
            .checked_add(cnt.checked_mul(4).ok_or("41 len overflow")?)
            .ok_or("41 len overflow")?;
        if raw41.len() != face_expected {
            return Err(
                format!("type 41 length {} != expected {face_expected}", raw41.len()).into(),
            );
        }
        if !work.charge_by(cnt.max(1)) {
            return Err(MeshError::BudgetExceeded);
        }
        let mut ring = Vec::with_capacity(cnt);
        for i in 0..cnt {
            let off = idx_off
                .checked_add(i.checked_mul(4).ok_or("offset overflow")?)
                .ok_or("offset overflow")?;
            ring.push(View::u32_le_at(raw41, off).ok_or("bad 41 index")?);
        }
        triangulate_face(
            ctx,
            work,
            &ring,
            &positions,
            mirrored,
            &mut pts,
            &mut local,
            &mut approximated,
            &mut triangles,
        )?;
    }

    Ok((
        push_tessellation(scope, positions, triangles, tessellations)?,
        approximated,
    ))
}

#[expect(clippy::too_many_arguments)]
fn triangulate_face(
    ctx: &DecodeContext<'_>,
    work: &WorkBudget,
    raw_one_based: &[u32],
    positions: &[Point3],
    mirrored: bool,
    pts: &mut Vec<Point3>,
    local: &mut Vec<[usize; 3]>,
    approximated: &mut usize,
    out: &mut Vec<[u32; 3]>,
) -> Result<(), MeshError> {
    let vertex_count = positions.len();
    if !work.charge_by(raw_one_based.len().max(1)) {
        return Err(MeshError::BudgetExceeded);
    }
    let mut ring: Vec<u32> = Vec::with_capacity(raw_one_based.len());
    for &idx1 in raw_one_based {
        let idx0 = idx1.checked_sub(1).ok_or("zero 1-based vertex index")?;
        let idx0_usize = usize::try_from(idx0).map_err(|_| "vertex index overflow")?;
        if idx0_usize >= vertex_count {
            return Err(format!("vertex index {idx1} out of range (1..={vertex_count})").into());
        }
        if ring.last().copied() != Some(idx0) {
            ring.push(idx0);
        }
    }
    while ring.len() >= 2 && ring.first() == ring.last() {
        ring.pop();
    }
    if ring.len() < 3 {
        return Ok(());
    }
    let tri_count = ring.len().checked_sub(2).ok_or("ring underflow")?;
    ctx.charge_entities(u64_from_index(tri_count), "admit vwx mesh triangles")?;
    pts.clear();
    pts.extend(
        ring.iter()
            .filter_map(|&idx| positions.get(usize::try_from(idx).ok()?).copied()),
    );
    local.clear();
    if pts.len() != ring.len() {
        return Err("face polygon vertex lookup failed".into());
    }
    if !cadmpeg_tessellate::polygon(pts, cadmpeg_tessellate::POLYGON_EAR_LIMIT, local) {
        if let Some(next) = approximated.checked_add(1) {
            *approximated = next;
        }
    }
    for [a, b, c] in local.iter().copied() {
        let (v0, v1, v2) = (ring[a], ring[b], ring[c]);
        if v0 != v1 && v1 != v2 && v2 != v0 {
            if mirrored {
                out.push([v0, v2, v1]);
            } else {
                out.push([v0, v1, v2]);
            }
        }
    }
    Ok(())
}

fn is_mirrored(transform: Option<Transform>) -> bool {
    transform.is_some_and(|t| t.orientation().is_some_and(|sign| sign < 0.0))
}

fn push_tessellation(
    scope: &str,
    positions: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    tessellations: &mut Vec<Tessellation>,
) -> Result<TessellationId, String> {
    if triangles.is_empty() {
        return Err("mesh produced zero non-degenerate triangles".to_owned());
    }
    let tess_id = mint_id::<TessellationId>(scope, "tess#0")?;
    let mesh = TessellationMesh::from_list_lanes(positions, triangles, None)
        .map_err(|e| format!("{e:?}"))?;
    let tess =
        Tessellation::new(tess_id.clone(), mesh, Vec::new()).map_err(|e| format!("{e:?}"))?;
    tessellations.push(tess);
    Ok(tess_id)
}

/// Emits a type-9 3D locus as a wire body containing one free vertex.
pub(crate) fn emit_locus_9(
    scope: &str,
    raw: &[u8],
    header_len: usize,
    parent_transform: Option<Transform>,
    topology: &mut Topology,
) -> Result<BodyId, String> {
    let expected = header_len.checked_add(0x2e).ok_or("offset overflow")?;
    if raw.len() != expected {
        return Err(format!(
            "type 9 length {} != expected {expected}",
            raw.len()
        ));
    }
    let p = apply_opt_point(
        parent_transform,
        read_point_3d(raw, raw.len().checked_sub(24).ok_or("offset overflow")?)?,
    )?;
    let pos = FinitePoint3::new(p).ok_or_else(|| "non-finite 3D locus".to_owned())?;
    let pt_id = mint_id::<PointId>(scope, "point#0")?;
    let v_id = mint_id::<VertexId>(scope, "vertex#0")?;
    let body_id = mint_id::<BodyId>(scope, "body#0")?;
    let region_id = mint_id::<RegionId>(scope, "region#0")?;
    let shell_id = mint_id::<ShellId>(scope, "shell#0")?;
    topology.points.push(Point::new(pt_id.clone(), pos, None));
    topology.vertices.push(Vertex::new(v_id.clone(), pt_id));
    topology.push_wire_body(
        WireBodyIds {
            body: body_id.clone(),
            region: region_id,
            shell: shell_id,
        },
        Vec::new(),
        vec![v_id],
    );
    Ok(body_id)
}

/// Emits a type-25 3D polygon as a wire body containing a polyline edge (or
/// free vertex if degenerate single point).
pub(crate) fn emit_poly3d_25(
    scope: &str,
    raw: &[u8],
    ab: usize,
    is_v195_or_199: bool,
    parent_transform: Option<Transform>,
    topology: &mut Topology,
) -> Result<BodyId, String> {
    let (cnt_off, pts_off) = if is_v195_or_199 {
        (
            ab.checked_add(0x02).ok_or("offset overflow")?,
            ab.checked_add(0x44).ok_or("offset overflow")?,
        )
    } else {
        (
            ab.checked_add(0x44).ok_or("offset overflow")?,
            ab.checked_add(0x46).ok_or("offset overflow")?,
        )
    };
    let count = usize::from(View::u16_le_at(raw, cnt_off).ok_or("bad 25 count")?);
    let expected = pts_off
        .checked_add(count.checked_mul(24).ok_or("25 len overflow")?)
        .ok_or("25 len overflow")?;
    if raw.len() != expected {
        return Err(format!(
            "type 25 length {} != expected {expected}",
            raw.len()
        ));
    }
    if count == 0 {
        return Err("type 25 has zero vertices".to_owned());
    }
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let off = pts_off
            .checked_add(i.checked_mul(24).ok_or("offset overflow")?)
            .ok_or("offset overflow")?;
        pts.push(apply_opt_point(parent_transform, read_point_3d(raw, off)?)?);
    }

    let body_id = mint_id::<BodyId>(scope, "body#0")?;
    let region_id = mint_id::<RegionId>(scope, "region#0")?;
    let shell_id = mint_id::<ShellId>(scope, "shell#0")?;
    if pts.len() == 1 {
        let pos = FinitePoint3::new(pts[0]).ok_or_else(|| "non-finite poly3d vertex".to_owned())?;
        let pt_id = mint_id::<PointId>(scope, "point#0")?;
        let v_id = mint_id::<VertexId>(scope, "vertex#0")?;
        topology.points.push(Point::new(pt_id.clone(), pos, None));
        topology.vertices.push(Vertex::new(v_id.clone(), pt_id));
        topology.push_wire_body(
            WireBodyIds {
                body: body_id.clone(),
                region: region_id,
                shell: shell_id,
            },
            Vec::new(),
            vec![v_id],
        );
        return Ok(body_id);
    }

    let first = pts[0];
    let Some(&last) = pts.last() else {
        return Err("type 25 has zero vertices".to_owned());
    };
    let closed = dist3(first, last) <= CLOSED_ENDPOINT_TOL;
    let curve_id = mint_id::<CurveId>(scope, "curve#0")?;
    let edge_id = mint_id::<EdgeId>(scope, "edge#0")?;
    let finite_pts: Vec<FinitePoint3> = pts
        .into_iter()
        .map(|p| FinitePoint3::new(p).ok_or_else(|| "non-finite poly3d vertex".to_owned()))
        .collect::<Result<_, _>>()?;
    let points =
        cadmpeg_ir::members::NonEmptyMembers::try_from(finite_pts).map_err(|e| format!("{e:?}"))?;
    let polyline =
        PolylineCurve::from_checked_samples(PolylineSamples::Unparameterized { points }, None)
            .map_err(|e| format!("{e:?}"))?;
    topology.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)),
    ));
    let ends = if closed {
        None
    } else {
        let p0 = FinitePoint3::new(first).ok_or_else(|| "non-finite start".to_owned())?;
        let p1 = FinitePoint3::new(last).ok_or_else(|| "non-finite end".to_owned())?;
        let pt0 = mint_id::<PointId>(scope, "point#0")?;
        let pt1 = mint_id::<PointId>(scope, "point#1")?;
        let v0 = mint_id::<VertexId>(scope, "vertex#0")?;
        let v1 = mint_id::<VertexId>(scope, "vertex#1")?;
        topology.points.push(Point::new(pt0.clone(), p0, None));
        topology.points.push(Point::new(pt1.clone(), p1, None));
        topology.vertices.push(Vertex::new(v0.clone(), pt0));
        topology.vertices.push(Vertex::new(v1.clone(), pt1));
        Some(EdgeEnds::new(v0, v1))
    };
    topology.edges.push(Edge {
        ends,
        ..Edge::new(edge_id.clone(), EdgeCarrier::Curve(curve_id))
    });
    topology.push_wire_body(
        WireBodyIds {
            body: body_id.clone(),
            region: region_id,
            shell: shell_id,
        },
        vec![edge_id],
        Vec::new(),
    );
    Ok(body_id)
}

struct NurbsPiece {
    degree: u32,
    knots: Vec<f64>,
    pts: Vec<Point3>,
    weights: Option<Vec<f64>>,
}

fn parse_nurbs_curve_111(raw: &[u8], ab: usize) -> Result<Vec<NurbsPiece>, String> {
    let np = usize::try_from(View::u32_le_at(raw, ab).ok_or("bad 111 piece count")?)
        .map_err(|_| "piece count overflow")?;
    if np == 0 || np > MAX_PRIMITIVE_ITEMS {
        return Err("type 111 piece count out of range".to_owned());
    }
    let mut pos = ab.checked_add(4).ok_or("offset overflow")?;
    let remaining = raw.len().checked_sub(pos).ok_or("offset overflow")?;
    if remaining / 16 < np {
        return Err("type 111 piece count exceeds remaining bytes".to_owned());
    }
    let mut pieces = Vec::with_capacity(np);
    for _ in 0..np {
        if raw.len() < pos.checked_add(16).ok_or("offset overflow")? {
            return Err("type 111 piece header truncated".to_owned());
        }
        let ncp = usize::try_from(View::u32_le_at(raw, pos).ok_or("bad ncp")?)
            .map_err(|_| "ncp overflow")?;
        let nk = usize::try_from(
            View::u32_le_at(raw, pos.checked_add(4).ok_or("offset overflow")?).ok_or("bad nk")?,
        )
        .map_err(|_| "nk overflow")?;
        let deg =
            View::u32_le_at(raw, pos.checked_add(8).ok_or("offset overflow")?).ok_or("bad deg")?;
        pos = pos.checked_add(16).ok_or("offset overflow")?;
        let data_bytes = ncp
            .checked_mul(32)
            .and_then(|v| v.checked_add(nk.checked_mul(8)?))
            .ok_or("111 piece length overflow")?;
        if raw.len() < pos.checked_add(data_bytes).ok_or("offset overflow")? {
            return Err("type 111 piece payload truncated".to_owned());
        }
        let mut pts = Vec::with_capacity(ncp);
        let mut ws = Vec::with_capacity(ncp);
        let mut rational = false;
        for _ in 0..ncp {
            let (p, w) = read_homog_point(raw, pos)?;
            if w != 1.0 {
                rational = true;
            }
            pts.push(p);
            ws.push(w);
            pos = pos.checked_add(32).ok_or("offset overflow")?;
        }
        let mut knots = Vec::with_capacity(nk);
        for _ in 0..nk {
            knots.push(View::f64_le_at(raw, pos).ok_or("bad knot")?);
            pos = pos.checked_add(8).ok_or("offset overflow")?;
        }
        pieces.push(NurbsPiece {
            degree: deg,
            knots,
            pts,
            weights: rational.then_some(ws),
        });
    }
    // Allow exact end or a trailing 48-byte control-point 3D bounding box.
    if pos != raw.len() && pos.checked_add(48) != Some(raw.len()) {
        return Err(format!(
            "type 111 ended at {pos}, record length is {}",
            raw.len()
        ));
    }
    Ok(pieces)
}

/// Emits a standalone type-111 NURBS curve as a wire body.
pub(crate) fn emit_nurbs_wire_111(
    scope: &str,
    raw: &[u8],
    ab: usize,
    parent_transform: Option<Transform>,
    topology: &mut Topology,
) -> Result<BodyId, String> {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::nurbs_curve_point_at;
    use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;

    let pieces = parse_nurbs_curve_111(raw, ab)?;
    let mut edges = Vec::with_capacity(pieces.len());
    let mut vertex_counter = 0_usize;
    for (i, piece) in pieces.into_iter().enumerate() {
        let mut pts = Vec::with_capacity(piece.pts.len());
        for p in piece.pts {
            pts.push(apply_opt_point(parent_transform, p)?);
        }
        let poles = NurbsPoles3::from_lanes(pts, piece.weights).map_err(|e| format!("{e:?}"))?;
        let curve = NurbsCurve::new(piece.degree, piece.knots, poles, false)
            .map_err(|e| format!("{e:?}"))?;
        let ends = if let Some(domain) = nurbs_curve_parameter_domain(&curve) {
            let [t0, t1] = domain.endpoints();
            match (
                nurbs_curve_point_at(EvaluationAdmission::Standard, &curve, t0),
                nurbs_curve_point_at(EvaluationAdmission::Standard, &curve, t1),
            ) {
                (Ok(p0), Ok(p1)) => {
                    let v0 = push_vertex(scope, &mut vertex_counter, p0, topology)?;
                    let v1 = if dist3(p0.get(), p1.get()) <= CLOSED_ENDPOINT_TOL {
                        v0.clone()
                    } else {
                        push_vertex(scope, &mut vertex_counter, p1, topology)?
                    };
                    Some(EdgeEnds::new(v0, v1))
                }
                _ => None,
            }
        } else {
            None
        };
        let curve_id = mint_id::<CurveId>(scope, &format!("curve#{i}"))?;
        let edge_id = mint_id::<EdgeId>(scope, &format!("edge#{i}"))?;
        topology.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        ));
        topology.edges.push(Edge {
            ends,
            ..Edge::new(edge_id.clone(), EdgeCarrier::Curve(curve_id))
        });
        edges.push(edge_id);
    }
    let body_id = mint_id::<BodyId>(scope, "body#0")?;
    let region_id = mint_id::<RegionId>(scope, "region#0")?;
    let shell_id = mint_id::<ShellId>(scope, "shell#0")?;
    topology.push_wire_body(
        WireBodyIds {
            body: body_id.clone(),
            region: region_id,
            shell: shell_id,
        },
        edges,
        Vec::new(),
    );
    Ok(body_id)
}

/// Emits a type-113 NURBS surface (with optional child type-111 UV trim
/// curves) as a sheet body, returning `(body_id, skipped_trim_pieces)`.
pub(crate) fn emit_nurbs_surface_113(
    scope: &str,
    raw113: &[u8],
    trims111: &[&[u8]],
    ab: usize,
    parent_transform: Option<Transform>,
    topology: &mut Topology,
) -> Result<(BodyId, usize), String> {
    let hdr_off = ab.checked_add(0x0c).ok_or("offset overflow")?;
    if raw113.len() < hdr_off.checked_add(24).ok_or("offset overflow")? {
        return Err("type 113 header truncated".to_owned());
    }
    let nu = usize::try_from(View::u32_le_at(raw113, hdr_off).ok_or("bad nu")?)
        .map_err(|_| "nu overflow")?;
    let nv = usize::try_from(
        View::u32_le_at(raw113, hdr_off.checked_add(4).ok_or("offset overflow")?)
            .ok_or("bad nv")?,
    )
    .map_err(|_| "nv overflow")?;
    let ku = usize::try_from(
        View::u32_le_at(raw113, hdr_off.checked_add(8).ok_or("offset overflow")?)
            .ok_or("bad ku")?,
    )
    .map_err(|_| "ku overflow")?;
    let kv = usize::try_from(
        View::u32_le_at(raw113, hdr_off.checked_add(12).ok_or("offset overflow")?)
            .ok_or("bad kv")?,
    )
    .map_err(|_| "kv overflow")?;
    let du = View::u32_le_at(raw113, hdr_off.checked_add(16).ok_or("offset overflow")?)
        .ok_or("bad du")?;
    let dv = View::u32_le_at(raw113, hdr_off.checked_add(20).ok_or("offset overflow")?)
        .ok_or("bad dv")?;
    let data_off = ab.checked_add(0x24).ok_or("offset overflow")?;
    let pole_count = nu.checked_mul(nv).ok_or("pole count overflow")?;
    let expected = data_off
        .checked_add(pole_count.checked_mul(32).ok_or("pole bytes overflow")?)
        .and_then(|v| v.checked_add(ku.checked_add(kv)?.checked_mul(8)?))
        .ok_or("113 length overflow")?;
    if raw113.len() != expected {
        return Err(format!(
            "type 113 length {} != expected {expected}",
            raw113.len()
        ));
    }

    let mut pos = data_off;
    let mut rows = Vec::with_capacity(nu);
    let mut w_rows = Vec::with_capacity(nu);
    let mut rational = false;
    // `u` runs slowest: `poles[u * nv + v]`.
    for _ in 0..nu {
        let mut row = Vec::with_capacity(nv);
        let mut w_row = Vec::with_capacity(nv);
        for _ in 0..nv {
            let (p, w) = read_homog_point(raw113, pos)?;
            if w != 1.0 {
                rational = true;
            }
            row.push(apply_opt_point(parent_transform, p)?);
            w_row.push(w);
            pos = pos.checked_add(32).ok_or("offset overflow")?;
        }
        rows.push(row);
        w_rows.push(w_row);
    }
    let mut u_knots = Vec::with_capacity(ku);
    for _ in 0..ku {
        u_knots.push(View::f64_le_at(raw113, pos).ok_or("bad u knot")?);
        pos = pos.checked_add(8).ok_or("offset overflow")?;
    }
    let mut v_knots = Vec::with_capacity(kv);
    for _ in 0..kv {
        v_knots.push(View::f64_le_at(raw113, pos).ok_or("bad v knot")?);
        pos = pos.checked_add(8).ok_or("offset overflow")?;
    }

    let grid = NurbsPoleGrid::from_lanes(rows, rational.then_some(w_rows))
        .map_err(|e| format!("{e:?}"))?;
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(du, u_knots, false),
        NurbsSurfaceAxis::new(dv, v_knots, false),
        grid,
        false,
    )
    .map_err(|e| format!("{e:?}"))?;

    let body_id = mint_id::<BodyId>(scope, "body#0")?;
    let region_id = mint_id::<RegionId>(scope, "region#0")?;
    let shell_id = mint_id::<ShellId>(scope, "shell#0")?;
    let face_id = mint_id::<FaceId>(scope, "face#0")?;
    let surf_id = mint_id::<cadmpeg_ir::ids::SurfaceId>(scope, "surface#0")?;

    topology.surfaces.push(Surface::new(
        surf_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
    ));

    let mut loop_ids = Vec::new();
    let mut pcurve_counter = 0_usize;
    let mut coedge_counter = 0_usize;
    let mut vertex_counter = 0_usize;
    let mut skipped_trims = 0_usize;
    let surf_ref = match topology.surfaces.last() {
        Some(s) => match &s.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ns)) => ns.clone(),
            _ => return Err("internal error: expected NURBS surface".to_owned()),
        },
        None => return Err("internal error: missing NURBS surface".to_owned()),
    };
    let mirrored = is_mirrored(parent_transform);
    for (ti, raw111) in trims111.iter().enumerate() {
        let Ok(pieces) = parse_nurbs_curve_111(raw111, ab) else {
            skipped_trims = skipped_trims
                .checked_add(1)
                .ok_or("trim counter overflow")?;
            continue;
        };
        let mut prepared = Vec::with_capacity(pieces.len());
        let mut loop_ok = !pieces.is_empty();
        for piece in pieces {
            if piece.degree == 0 || piece.pts.iter().any(|p| p.z.abs() > TRIM_UV_Z_TOL) {
                loop_ok = false;
                break;
            }
            let uv_pts: Vec<Point2> = piece
                .pts
                .into_iter()
                .map(|p| Point2::new(p.x, p.y))
                .collect();
            let Ok(poles) = PcurveNurbsPoles::from_lanes(uv_pts, piece.weights) else {
                loop_ok = false;
                break;
            };
            let Ok(nurbs) = PcurveNurbs::new(piece.degree, piece.knots, poles, false) else {
                loop_ok = false;
                break;
            };
            let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(
                nurbs.degree(),
                nurbs.knots(),
                nurbs.pole_rows().count(),
            ) else {
                loop_ok = false;
                break;
            };
            let [t0, t1] = domain.endpoints();
            let geom = PcurveGeometry::Nurbs { nurbs };
            let (Ok(uv0), Ok(uv1)) = (
                cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &geom,
                    t0,
                ),
                cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &geom,
                    t1,
                ),
            ) else {
                loop_ok = false;
                break;
            };
            let (Ok(p0), Ok(p1)) = (
                cadmpeg_ir::eval::decode::nurbs_surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &surf_ref,
                    uv0.get().u,
                    uv0.get().v,
                ),
                cadmpeg_ir::eval::decode::nurbs_surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &surf_ref,
                    uv1.get().u,
                    uv1.get().v,
                ),
            ) else {
                loop_ok = false;
                break;
            };
            prepared.push((geom, p0, p1));
        }
        if !loop_ok {
            skipped_trims = skipped_trims
                .checked_add(1)
                .ok_or("trim counter overflow")?;
            continue;
        }
        let loop_id = mint_id::<LoopId>(scope, &format!("loop#{ti}"))?;
        let mut ring_coedges = Vec::with_capacity(prepared.len());
        let mut first_vertex: Option<(Point3, VertexId)> = None;
        let mut prev_vertex: Option<(Point3, VertexId)> = None;
        for (geom, p0, p1) in prepared {
            let v_start = if let Some((prev_p, ref prev_v)) = prev_vertex {
                if dist3(prev_p, p0.get()) <= CLOSED_ENDPOINT_TOL {
                    prev_v.clone()
                } else {
                    push_vertex(scope, &mut vertex_counter, p0, topology)?
                }
            } else {
                push_vertex(scope, &mut vertex_counter, p0, topology)?
            };
            if first_vertex.is_none() {
                first_vertex = Some((p0.get(), v_start.clone()));
            }
            let v_end = if dist3(p0.get(), p1.get()) <= CLOSED_ENDPOINT_TOL {
                v_start.clone()
            } else if let Some((first_p, ref first_v)) = first_vertex {
                if dist3(first_p, p1.get()) <= CLOSED_ENDPOINT_TOL {
                    first_v.clone()
                } else {
                    push_vertex(scope, &mut vertex_counter, p1, topology)?
                }
            } else {
                push_vertex(scope, &mut vertex_counter, p1, topology)?
            };
            prev_vertex = Some((p1.get(), v_end.clone()));

            let pcurve_id = mint_id::<PcurveId>(scope, &format!("pcurve#{pcurve_counter}"))?;
            pcurve_counter = pcurve_counter
                .checked_add(1)
                .ok_or("pcurve counter overflow")?;
            let edge_id = mint_id::<EdgeId>(scope, &format!("edge#{coedge_counter}"))?;
            let coedge_id = mint_id::<CoedgeId>(scope, &format!("coedge#{coedge_counter}"))?;
            coedge_counter = coedge_counter
                .checked_add(1)
                .ok_or("coedge counter overflow")?;
            topology.pcurves.push(Pcurve {
                id: pcurve_id.clone(),
                geometry: geom,
                metadata: PcurveMetadata::default(),
            });
            topology.edges.push(Edge {
                ends: Some(EdgeEnds::new(v_start, v_end)),
                ..Edge::new(edge_id.clone(), EdgeCarrier::Free)
            });
            topology.coedges.push(Coedge {
                pcurves: vec![PcurveUse::new(pcurve_id)],
                ..Coedge::new(
                    coedge_id.clone(),
                    loop_id.clone(),
                    edge_id,
                    coedge_id.clone(),
                    Sense::Forward,
                )
            });
            ring_coedges.push(coedge_id);
        }
        let ring = LoopRing::new(ring_coedges, Vec::new()).map_err(|e| format!("{e:?}"))?;
        topology.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        loop_ids.push(loop_id);
    }

    topology.faces.push(Face::new(
        face_id.clone(),
        shell_id.clone(),
        surf_id,
        if mirrored {
            Sense::Reversed
        } else {
            Sense::Forward
        },
        FaceLoops::Unspecified { loops: loop_ids },
    ));
    topology
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    topology
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    topology
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Sheet));
    Ok((body_id, skipped_trims))
}

pub(crate) fn compose_optional(
    outer: Option<Transform>,
    inner: Option<Transform>,
) -> Result<Option<Transform>, String> {
    match (outer, inner) {
        (None, None) => Ok(None),
        (Some(a), None) => Ok(Some(a)),
        (None, Some(b)) => Ok(Some(b)),
        (Some(a), Some(b)) => a.compose(b).map(Some).map_err(|e| format!("{e:?}")),
    }
}

fn read_point_3d(raw: &[u8], off: usize) -> Result<Point3, String> {
    if raw.len() < off.checked_add(24).ok_or("offset overflow")? {
        return Err("point truncated".to_owned());
    }
    let x = View::f64_le_at(raw, off).ok_or("bad x")?;
    let y = View::f64_le_at(raw, off.checked_add(8).ok_or("offset overflow")?).ok_or("bad y")?;
    let z = View::f64_le_at(raw, off.checked_add(16).ok_or("offset overflow")?).ok_or("bad z")?;
    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
        return Err("non-finite coordinate".to_owned());
    }
    Ok(Point3::new(x, y, z))
}

fn read_homog_point(raw: &[u8], off: usize) -> Result<(Point3, f64), String> {
    let xw = View::f64_le_at(raw, off).ok_or("bad xw")?;
    let yw = View::f64_le_at(raw, off.checked_add(8).ok_or("offset overflow")?).ok_or("bad yw")?;
    let zw = View::f64_le_at(raw, off.checked_add(16).ok_or("offset overflow")?).ok_or("bad zw")?;
    let w = View::f64_le_at(raw, off.checked_add(24).ok_or("offset overflow")?).ok_or("bad w")?;
    if !(xw.is_finite() && yw.is_finite() && zw.is_finite() && w.is_finite() && w != 0.0) {
        return Err("invalid homogeneous pole".to_owned());
    }
    let p = Point3::new(xw / w, yw / w, zw / w);
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err("dehomogenized pole is non-finite".to_owned());
    }
    Ok((p, w))
}

fn apply_opt_point(transform: Option<Transform>, p: Point3) -> Result<Point3, String> {
    match transform {
        Some(t) => t
            .apply_point(p)
            .map(FinitePoint3::get)
            .ok_or_else(|| "transformed point is non-finite".to_owned()),
        None => Ok(p),
    }
}

fn dist3(a: Point3, b: Point3) -> f64 {
    a.distance(b)
}

fn push_vertex(
    scope: &str,
    counter: &mut usize,
    pos: FinitePoint3,
    topology: &mut Topology,
) -> Result<VertexId, String> {
    let idx = *counter;
    *counter = counter.checked_add(1).ok_or("vertex counter overflow")?;
    let pt_id = mint_id::<PointId>(scope, &format!("point#{idx}"))?;
    let v_id = mint_id::<VertexId>(scope, &format!("vertex#{idx}"))?;
    topology.points.push(Point::new(pt_id.clone(), pos, None));
    topology.vertices.push(Vertex::new(v_id.clone(), pt_id));
    Ok(v_id)
}

fn mint_id<T>(scope: &str, suffix: &str) -> Result<T, String>
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("vwx:{scope}:{suffix}")).map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::triangulate_face;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
    use cadmpeg_ir::math::Point3;

    #[test]
    fn concave_l_shape_face_is_ear_cut_with_correct_area() {
        let positions = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(4.0, 1.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(1.0, 4.0, 0.0),
            Point3::new(0.0, 4.0, 0.0),
        ];
        let ring = [2_u32, 3, 4, 5, 6, 1];
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("context");
        let work = WorkBudget::new(1024);
        let mut tris = Vec::new();
        let mut pts = Vec::new();
        let mut local = Vec::new();
        let mut approximated = 0;
        triangulate_face(
            &ctx,
            &work,
            &ring,
            &positions,
            false,
            &mut pts,
            &mut local,
            &mut approximated,
            &mut tris,
        )
        .expect("triangulate");
        ctx.finish_session().expect("finish");
        assert_eq!(approximated, 0);
        assert_eq!(tris.len(), 4);
        let mut area = 0.0_f64;
        for [a, b, c] in tris {
            let pa = positions[usize::try_from(a).unwrap()];
            let pb = positions[usize::try_from(b).unwrap()];
            let pc = positions[usize::try_from(c).unwrap()];
            let cross = pb.vector_from(pa).cross(pc.vector_from(pa));
            assert!(cross.z > 0.0, "inverted concave triangle: {cross:?}");
            area += 0.5 * cross.z;
        }
        assert!((area - 7.0).abs() < 1.0e-12, "area={area}");
    }

    #[test]
    fn self_crossing_face_keeps_mesh_and_counts_approximation() {
        let positions = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(3.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(11.0, 0.0, 0.0),
            Point3::new(10.0, 1.0, 0.0),
        ];
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("context");
        let work = WorkBudget::new(1024);
        let mut tris = Vec::new();
        let mut pts = Vec::new();
        let mut local = Vec::new();
        let mut approximated = 0;
        triangulate_face(
            &ctx,
            &work,
            &[1, 2, 3, 4],
            &positions,
            false,
            &mut pts,
            &mut local,
            &mut approximated,
            &mut tris,
        )
        .expect("bowtie keeps fan triangles");
        triangulate_face(
            &ctx,
            &work,
            &[5, 6, 7],
            &positions,
            false,
            &mut pts,
            &mut local,
            &mut approximated,
            &mut tris,
        )
        .expect("good triangle kept");
        ctx.finish_session().expect("finish");
        assert_eq!(approximated, 1);
        assert_eq!(tris.len(), 3);
    }
}
