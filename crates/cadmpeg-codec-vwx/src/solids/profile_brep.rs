// SPDX-License-Identifier: Apache-2.0
//! Exact B-rep reconstruction for `Vectorworks` extrudes (`24`), zero-pitch
//! sweeps (`34`), and proven polygonal multiple extrudes (`38`) that lack an
//! embedded `Parasolid` section-19 cache.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::convert::truncate_f64_to_i64;
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;

use crate::curves::{Curve2d, Shape2d};

/// Maximum number of segments accepted in one reconstructed profile loop.
// resource-cap: MAX_PROFILE_SEGMENTS = 4
const MAX_PROFILE_SEGMENTS: usize = 100_000;
/// Maximum number of hole loops accepted in one reconstructed extrude cap.
// resource-cap: MAX_PROFILE_HOLES = 4
const MAX_PROFILE_HOLES: usize = 4_096;
/// Maximum number of points accepted in one type-42 profile grid.
// resource-cap: MAX_GRID42_POINTS = 4
const MAX_GRID42_POINTS: usize = 100_000;

/// Minimum non-degenerate segment, extrusion height, or radius length (mm).
const DEGENERATE_LEN_TOL: f64 = 1.0e-9;
/// Maximum gap allowed when chaining adjacent profile segments (mm).
const CHAIN_TOL: f64 = 1.0e-4;
/// Distance below which a sweep profile point lies on the revolution axis (mm).
const AXIS_TOL: f64 = 1.0e-6;
/// Angular tolerance in degrees for treating a sweep arc as a full turn.
const FULL_TURN_DEG_TOL: f64 = 0.05;
/// Angular tolerance in degrees below which a sweep is degenerate.
const ZERO_SWEEP_DEG_TOL: f64 = 1.0e-6;
/// Maximum out-of-plane deviation allowed for planar caps and type-38 quads (mm).
const PLANAR_TOL: f64 = 1.0e-4;
/// Distance below which two type-38 profile points coincide (mm).
const VERTEX_MATCH_TOL: f64 = 1.0e-5;
/// Distance above which an edge carries an explicit geometric tolerance (mm).
const CURVE_FIT_TOL: f64 = 1.0e-9;
/// Minimum absolute loop area required to decide winding orientation (mm^2).
const AREA_TOL: f64 = 1.0e-10;
/// Maximum relative ratio tolerance between circle radii on a sphere/torus check.
const COLINEAR_CROSS_TOL: f64 = 1.0e-12;
/// Minimum distance below which an analytic arc curve replaces a near-full circle.
const FULL_CIRCLE_RAD_TOL: f64 = 1.0e-9;
/// Minimum angle in radians below which a partial arc is degenerate.
const ZERO_ARC_RAD_TOL: f64 = 1.0e-9;

/// Parsed type-42 profile points grid (`ppr`, `rings`, `points`).
#[derive(Debug, Clone)]
pub(crate) struct Grid42 {
    pub(crate) ppr: usize,
    pub(crate) rings: usize,
    pub(crate) points: Vec<Point3>,
}

fn wrap_next(index: usize, len: usize) -> Result<usize, String> {
    index
        .checked_add(1)
        .and_then(|v| v.checked_rem(len))
        .ok_or_else(|| "loop index overflow".to_owned())
}

/// Parses a type-42 profile points grid record.
///
/// `header_len` is `0x48` for format versions `195`/`199` and `0x50` for
/// `203..=232`.
pub(crate) fn parse_grid_42(raw: &[u8], header_len: usize, is_v195_or_199: bool) -> Option<Grid42> {
    let ppr_off = header_len.checked_add(0x1c)?;
    let rings_off = header_len.checked_add(0x1e)?;
    let ppr = usize::from(View::u16_le_at(raw, ppr_off)?);
    let rings = usize::from(View::u16_le_at(raw, rings_off)?);
    let count = ppr.checked_mul(rings)?;
    if count == 0 || count > MAX_GRID42_POINTS {
        return None;
    }
    let pts_off = if is_v195_or_199 {
        header_len.checked_add(0x20)?
    } else {
        header_len.checked_add(0x22)?
    };
    let byte_len = count.checked_mul(24)?;
    let end = pts_off.checked_add(byte_len)?;
    if raw.len() < end {
        return None;
    }
    let mut points = Vec::with_capacity(count);
    for i in 0..count {
        let base = pts_off.checked_add(i.checked_mul(24)?)?;
        let x = View::f64_le_at(raw, base)?;
        let y = View::f64_le_at(raw, base.checked_add(8)?)?;
        let z = View::f64_le_at(raw, base.checked_add(16)?)?;
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return None;
        }
        points.push(Point3::new(x, y, z));
    }
    Some(Grid42 { ppr, rings, points })
}

/// Error returned when reconstructing a B-rep body from 2D profiles.
#[derive(Debug)]
pub(crate) enum BrepError {
    Policy(CodecError),
    Malformed(String),
}

impl From<CodecError> for BrepError {
    fn from(err: CodecError) -> Self {
        Self::Policy(err)
    }
}

impl From<String> for BrepError {
    fn from(msg: String) -> Self {
        Self::Malformed(msg)
    }
}

impl From<&str> for BrepError {
    fn from(msg: &str) -> Self {
        Self::Malformed(msg.to_owned())
    }
}

impl std::fmt::Display for BrepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Policy(err) => write!(f, "{err}"),
            Self::Malformed(msg) => f.write_str(msg),
        }
    }
}

/// Parameters for reconstructing one extruded profile (`24`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExtrudeParams {
    pub(crate) bot: f64,
    pub(crate) top: f64,
    pub(crate) placement: Option<Transform>,
}

/// Reconstructs one extruded solid (closed profile) or sheet (open profile)
/// body in `topology`.
pub(crate) fn build_extrude_one(
    ctx: &DecodeContext<'_>,
    scope: &str,
    shape: &Shape2d,
    params: ExtrudeParams,
    work: &WorkBudget,
    topology: &mut Topology,
) -> Result<BodyId, BrepError> {
    let ExtrudeParams {
        bot,
        top,
        placement,
    } = params;
    if !(bot.is_finite() && top.is_finite()) {
        return Err("non-finite extrude heights".into());
    }
    let z0 = bot.min(top);
    let z1 = bot.max(top);
    let dz = z1 - z0;
    if !(dz > DEGENERATE_LEN_TOL && dz.is_finite()) {
        return Err("degenerate extrude height".into());
    }
    if shape.point.is_some() || shape.segments.is_empty() {
        return Err("extrude profile contains no curves".into());
    }
    if shape.holes.len() > MAX_PROFILE_HOLES {
        return Err("extrude profile exceeds maximum hole count".into());
    }

    let mut local = Topology::default();
    let mut b = BodyBuilder::new(ctx, scope, work, &mut local);
    let body_kind = if shape.is_closed {
        BodyKind::Solid
    } else {
        BodyKind::Sheet
    };
    let (body_id, shell_id) = b.begin_body(body_kind)?;

    if shape.is_closed {
        let mut outer = chain_shape(shape, true, work)?;
        orient_loop(&mut outer, true)?;
        let mut holes = Vec::with_capacity(shape.holes.len());
        for hole_shape in &shape.holes {
            if hole_shape.point.is_some() || hole_shape.segments.is_empty() {
                continue;
            }
            if !hole_shape.is_closed {
                return Err("extrude hole profile is not closed".into());
            }
            let mut hole = chain_shape(hole_shape, true, work)?;
            orient_loop(&mut hole, false)?;
            holes.push(hole);
        }

        let (outer_bot, outer_top) = build_extrude_closed_loop(&mut b, &shell_id, &outer, z0, z1)?;
        let mut inner_bot = Vec::with_capacity(holes.len());
        let mut inner_top = Vec::with_capacity(holes.len());
        for hole in &holes {
            let (hb, ht) = build_extrude_closed_loop(&mut b, &shell_id, hole, z0, z1)?;
            inner_bot.push(hb);
            inner_top.push(ht);
        }

        // Bottom cap (normal -Z): reverse outer and hole loops relative to +Z orientation.
        let bot_origin = Point3::new(0.0, 0.0, z0);
        let bot_plane = PlaneSurface::try_new(
            bot_origin,
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )?;
        let bot_surf = b.push_surface(SolvedSurfaceGeometry::Plane(bot_plane))?;
        let bot_face = b.mint::<FaceId>("face")?;
        let bot_outer = b.push_edge_loop(&bot_face, &reverse_edge_uses(&outer_bot))?;
        let mut bot_inner = Vec::with_capacity(inner_bot.len());
        for hl in &inner_bot {
            bot_inner.push(b.push_edge_loop(&bot_face, &reverse_edge_uses(hl))?);
        }
        b.push_face(
            bot_face,
            &shell_id,
            bot_surf,
            Sense::Forward,
            FaceLoops::Classified {
                outer: bot_outer,
                inner: bot_inner,
            },
        );

        // Top cap (normal +Z): preserve outer CCW and hole CW orientation.
        let top_origin = Point3::new(0.0, 0.0, z1);
        let top_plane = PlaneSurface::try_new(
            top_origin,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )?;
        let top_surf = b.push_surface(SolvedSurfaceGeometry::Plane(top_plane))?;
        let top_face = b.mint::<FaceId>("face")?;
        let top_outer = b.push_edge_loop(&top_face, &outer_top)?;
        let mut top_inner = Vec::with_capacity(inner_top.len());
        for hl in &inner_top {
            top_inner.push(b.push_edge_loop(&top_face, hl)?);
        }
        b.push_face(
            top_face,
            &shell_id,
            top_surf,
            Sense::Forward,
            FaceLoops::Classified {
                outer: top_outer,
                inner: top_inner,
            },
        );
    } else {
        let chain = chain_shape(shape, false, work)?;
        build_extrude_open_chain(&mut b, &shell_id, &chain, z0, z1)?;
    }

    b.close_radial_pairs()?;
    if let Some(transform) = placement {
        super::parasolid::apply_placement(&mut local, transform)?;
    }
    topology.append(local);
    Ok(body_id)
}

struct SweepSpec {
    axis_x: f64,
    side_sign: f64,
    is_full: bool,
    a0: f64,
    a1: f64,
}

/// Reconstructs one zero-pitch revolved solid (closed profile) or sheet (open
/// profile) body in `topology`.
///
/// The verified local angle convention places a profile point `(x, y)` at
/// `(axis_x + (x - axis_x) * sin(a), y, z_offset + (x - axis_x) * cos(a))`
/// for `a` in degrees over `[start_deg, start_deg + arc_deg]`.
/// Parameters for reconstructing one zero-pitch revolved sweep (`34`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SweepParams {
    pub(crate) axis_x: f64,
    pub(crate) z_offset: f64,
    pub(crate) angles_deg: [f64; 2],
    pub(crate) placement: Option<Transform>,
}

pub(crate) fn build_sweep_one(
    ctx: &DecodeContext<'_>,
    scope: &str,
    shape: &Shape2d,
    params: SweepParams,
    work: &WorkBudget,
    topology: &mut Topology,
) -> Result<BodyId, BrepError> {
    let SweepParams {
        axis_x,
        z_offset,
        angles_deg: [start_deg, arc_deg],
        placement,
    } = params;
    if !(axis_x.is_finite() && z_offset.is_finite() && start_deg.is_finite() && arc_deg.is_finite())
    {
        return Err("non-finite sweep parameters".into());
    }
    if arc_deg.abs() <= ZERO_SWEEP_DEG_TOL {
        return Err("degenerate sweep angle".into());
    }
    if shape.point.is_some() || shape.segments.is_empty() {
        return Err("sweep profile contains no curves".into());
    }
    if !shape.holes.is_empty() {
        return Err("sweep profile with holes is not yet supported".into());
    }

    let is_full = arc_deg.abs() >= 360.0 - FULL_TURN_DEG_TOL;
    let (a0, a1) = if is_full {
        (0.0_f64, TAU)
    } else if arc_deg > 0.0 {
        (start_deg.to_radians(), (start_deg + arc_deg).to_radians())
    } else {
        ((start_deg + arc_deg).to_radians(), start_deg.to_radians())
    };
    if !is_full && ((a1 - a0).is_nan() || a1 - a0 <= ZERO_ARC_RAD_TOL) {
        return Err("degenerate partial sweep arc".into());
    }

    let side_sign = detect_sweep_side(shape, axis_x)?;
    let mut local = Topology::default();
    let mut b = BodyBuilder::new(ctx, scope, work, &mut local);
    let body_kind = if shape.is_closed {
        BodyKind::Solid
    } else {
        BodyKind::Sheet
    };
    let (body_id, shell_id) = b.begin_body(body_kind)?;

    let mut chain = chain_shape(shape, shape.is_closed, work)?;
    if shape.is_closed {
        orient_sweep_loop(&mut chain, side_sign)?;
    }
    // Check every segment in the chained loop against the revolution axis.
    for seg in &chain.segments {
        let (rmin, rmax) = segment_rho_range(seg.curve, axis_x, side_sign)?;
        if rmin < -AXIS_TOL {
            return Err("sweep profile crosses the revolution axis".into());
        }
        if rmax <= AXIS_TOL && shape.segments.len() == 1 {
            return Err("degenerate sweep profile lies entirely on the axis".into());
        }
    }

    let spec = SweepSpec {
        axis_x,
        side_sign,
        is_full,
        a0,
        a1,
    };
    if chain.single_closed {
        let seg = chain.segments[0];
        build_sweep_single_closed(&mut b, &shell_id, seg, &spec)?;
    } else {
        build_sweep_segmented(&mut b, &shell_id, &chain, shape.is_closed, &spec)?;
    }

    b.close_radial_pairs()?;
    let total_placement = if z_offset.abs() > DEGENERATE_LEN_TOL {
        let z_shift = Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z_offset],
        ])
        .ok_or_else(|| "non-finite sweep z offset".to_owned())?;
        match placement {
            Some(outer) => Some(outer.compose(z_shift).map_err(|e| format!("{e:?}"))?),
            None => Some(z_shift),
        }
    } else {
        placement
    };
    if let Some(transform) = total_placement {
        super::parasolid::apply_placement(&mut local, transform)?;
    }
    topology.append(local);
    Ok(body_id)
}

/// Reconstructs a multiple extrude (`38`) body when its type-42 grid proves
/// an exact planar frustum (matching closed polygonal profiles) or pyramid
/// (closed polygonal profile to locus).
///
/// Returns `Ok(None)` when the geometry is not proven by stored cases (for
/// example, curved profiles, missing grid, or non-planar side quads) so the
/// caller emits a precise loss.
pub(crate) fn build_multiple_extrude(
    ctx: &DecodeContext<'_>,
    scope: &str,
    shapes: &[Shape2d],
    grid42: Option<&Grid42>,
    placement: Option<Transform>,
    work: &WorkBudget,
    topology: &mut Topology,
) -> Result<Option<BodyId>, BrepError> {
    let Some(grid) = grid42 else {
        return Ok(None);
    };
    if grid.rings != 2 || grid.ppr < 3 || shapes.len() != 2 {
        return Ok(None);
    }
    // Only polygonal profiles (or one polygonal profile plus one locus) are proven.
    let mut poly_count = 0_usize;
    let mut locus_count = 0_usize;
    for shape in shapes {
        if shape.point.is_some() {
            locus_count = locus_count.checked_add(1).ok_or("locus count overflow")?;
            continue;
        }
        if !shape.is_closed || !shape.holes.is_empty() {
            return Ok(None);
        }
        if !shape
            .segments
            .iter()
            .all(|seg| matches!(seg.curve, Curve2d::Line { .. }))
        {
            return Ok(None);
        }
        poly_count = poly_count.checked_add(1).ok_or("poly count overflow")?;
    }
    if !((poly_count == 2 && locus_count == 0) || (poly_count == 1 && locus_count == 1)) {
        return Ok(None);
    }

    let n = grid.ppr;
    let mut top_pts = Vec::with_capacity(n);
    let mut bot_pts = Vec::with_capacity(n);
    for i in 0..n {
        if !work.charge() {
            return Err("work budget exhausted while reading type-38 grid".into());
        }
        let top_i = i.checked_mul(2).ok_or("grid index overflow")?;
        let bot_i = top_i.checked_add(1).ok_or("grid index overflow")?;
        let (&top_pt, &bot_pt) = (
            grid.points.get(top_i).ok_or("grid index out of bounds")?,
            grid.points.get(bot_i).ok_or("grid index out of bounds")?,
        );
        top_pts.push(top_pt);
        bot_pts.push(bot_pt);
    }
    if !points_all_distinct(&bot_pts, work)? || !points_coplanar(&bot_pts) {
        return Ok(None);
    }

    let top_collapsed = top_pts
        .iter()
        .all(|p| dist3(*p, top_pts[0]) <= VERTEX_MATCH_TOL);
    let bot_collapsed = bot_pts
        .iter()
        .all(|p| dist3(*p, bot_pts[0]) <= VERTEX_MATCH_TOL);
    if bot_collapsed {
        return Ok(None);
    }

    let mut local = Topology::default();
    let mut b = BodyBuilder::new(ctx, scope, work, &mut local);

    let (body_id, shell_id) = b.begin_body(BodyKind::Solid)?;

    if top_collapsed {
        if locus_count != 1 {
            return Ok(None);
        }
        build_pyramid(&mut b, &shell_id, &bot_pts, top_pts[0])?;
    } else {
        if poly_count != 2 || !points_all_distinct(&top_pts, work)? || !points_coplanar(&top_pts) {
            return Ok(None);
        }
        for i in 0..n {
            let next = wrap_next(i, n)?;
            if quad_nonplanarity(bot_pts[i], bot_pts[next], top_pts[next], top_pts[i]) > PLANAR_TOL
            {
                return Ok(None);
            }
        }
        build_frustum(&mut b, &shell_id, &bot_pts, &top_pts)?;
    }

    b.close_radial_pairs()?;
    if let Some(transform) = placement {
        super::parasolid::apply_placement(&mut local, transform)?;
    }
    topology.append(local);
    Ok(Some(body_id))
}

fn build_pyramid(
    b: &mut BodyBuilder<'_, '_, '_>,
    shell_id: &ShellId,
    base_in: &[Point3],
    apex: Point3,
) -> Result<(), BrepError> {
    let n = base_in.len();
    let (base_n, base_u) = fit_plane_frame(base_in)?;
    let centroid = avg_points(base_in);
    let mut base = base_in.to_vec();
    let to_apex = vec_sub(apex, centroid);
    let mut outward_base = if base_n.dot(to_apex) > 0.0 {
        neg_vec(base_n)
    } else {
        base_n
    };
    if polygon_signed_area_on_plane(&base, outward_base) < 0.0 {
        base.reverse();
    }
    // Check base normal matches outward (away from apex).
    let base_normal = polygon_normal(&base)?;
    if base_normal.dot(to_apex) > 0.0 {
        base.reverse();
        outward_base = neg_vec(base_normal);
    } else {
        outward_base = base_normal;
    }

    let mut base_verts = Vec::with_capacity(n);
    for &p in &base {
        base_verts.push(b.push_vertex(p)?);
    }
    let apex_v = b.push_vertex(apex)?;

    let mut base_edges = Vec::with_capacity(n);
    for i in 0..n {
        let j = wrap_next(i, n)?;
        base_edges.push(b.push_line_edge(&base_verts[i], base[i], &base_verts[j], base[j])?);
    }
    let mut spoke_edges = Vec::with_capacity(n);
    for i in 0..n {
        spoke_edges.push(b.push_line_edge(&base_verts[i], base[i], &apex_v, apex)?);
    }

    // Base face (normal outward away from apex).
    let base_plane = PlaneSurface::try_new(base[0], outward_base, base_u)?;
    let base_surf = b.push_surface(SolvedSurfaceGeometry::Plane(base_plane))?;
    let base_face = b.mint::<FaceId>("face")?;
    let base_uses: Vec<EdgeUse> = base_edges
        .iter()
        .map(|eid| EdgeUse {
            edge: eid.clone(),
            sense: Sense::Forward,
        })
        .collect();
    let base_loop = b.push_edge_loop(&base_face, &base_uses)?;
    b.push_face(
        base_face,
        shell_id,
        base_surf,
        Sense::Forward,
        FaceLoops::Classified {
            outer: base_loop,
            inner: Vec::new(),
        },
    );

    // Side triangles: reverse base edge relative to base cap so edges pair opposite.
    for i in 0..n {
        let j = wrap_next(i, n)?;
        let (fnorm, fu) = triangle_frame(base[j], base[i], apex)?;
        let surf = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
            base[j], fnorm, fu,
        )?))?;
        let fid = b.mint::<FaceId>("face")?;
        let uses = [
            EdgeUse {
                edge: base_edges[i].clone(),
                sense: Sense::Reversed,
            },
            EdgeUse {
                edge: spoke_edges[i].clone(),
                sense: Sense::Forward,
            },
            EdgeUse {
                edge: spoke_edges[j].clone(),
                sense: Sense::Reversed,
            },
        ];
        let lid = b.push_edge_loop(&fid, &uses)?;
        b.push_face(
            fid,
            shell_id,
            surf,
            Sense::Forward,
            FaceLoops::Classified {
                outer: lid,
                inner: Vec::new(),
            },
        );
    }
    Ok(())
}

fn build_frustum(
    b: &mut BodyBuilder<'_, '_, '_>,
    shell_id: &ShellId,
    bot_in: &[Point3],
    top_in: &[Point3],
) -> Result<(), BrepError> {
    let n = bot_in.len();
    let bot_c = avg_points(bot_in);
    let top_c = avg_points(top_in);
    let axis = vec_sub(top_c, bot_c);
    if vec_len(axis) <= DEGENERATE_LEN_TOL {
        return Err("type-38 frustum profiles lie in the same plane".into());
    }
    let mut bot = bot_in.to_vec();
    let mut top = top_in.to_vec();
    // Orient bottom loop so right-hand normal points AWAY from top (outward).
    if polygon_normal(&bot)?.dot(axis) > 0.0 {
        bot.reverse();
        top.reverse();
    }
    let bot_n = polygon_normal(&bot)?;
    let top_n = polygon_normal(&top)?;
    let bot_u = unit_or_fallback(vec_sub(bot[1], bot[0]), bot_n)?;
    let top_u = unit_or_fallback(vec_sub(top[1], top[0]), top_n)?;

    let mut bot_verts = Vec::with_capacity(n);
    let mut top_verts = Vec::with_capacity(n);
    for i in 0..n {
        bot_verts.push(b.push_vertex(bot[i])?);
        top_verts.push(b.push_vertex(top[i])?);
    }
    let mut bot_edges = Vec::with_capacity(n);
    let mut top_edges = Vec::with_capacity(n);
    let mut side_edges = Vec::with_capacity(n);
    for i in 0..n {
        let j = wrap_next(i, n)?;
        bot_edges.push(b.push_line_edge(&bot_verts[i], bot[i], &bot_verts[j], bot[j])?);
        top_edges.push(b.push_line_edge(&top_verts[i], top[i], &top_verts[j], top[j])?);
        side_edges.push(b.push_line_edge(&bot_verts[i], bot[i], &top_verts[i], top[i])?);
    }

    // Bottom cap (outward away from top).
    let bot_surf = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
        bot[0], bot_n, bot_u,
    )?))?;
    let bot_face = b.mint::<FaceId>("face")?;
    let bot_uses: Vec<EdgeUse> = bot_edges
        .iter()
        .map(|e| EdgeUse {
            edge: e.clone(),
            sense: Sense::Forward,
        })
        .collect();
    let bot_loop = b.push_edge_loop(&bot_face, &bot_uses)?;
    b.push_face(
        bot_face,
        shell_id,
        bot_surf,
        Sense::Forward,
        FaceLoops::Classified {
            outer: bot_loop,
            inner: Vec::new(),
        },
    );

    // Top cap (reverse order relative to bottom so outward normal points away from bottom).
    let top_out_n = if top_n.dot(axis) < 0.0 {
        neg_vec(top_n)
    } else {
        top_n
    };
    let top_surf = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
        top[0], top_out_n, top_u,
    )?))?;
    let top_face = b.mint::<FaceId>("face")?;
    let top_uses: Vec<EdgeUse> = top_edges
        .iter()
        .rev()
        .map(|e| EdgeUse {
            edge: e.clone(),
            sense: Sense::Reversed,
        })
        .collect();
    let top_loop = b.push_edge_loop(&top_face, &top_uses)?;
    b.push_face(
        top_face,
        shell_id,
        top_surf,
        Sense::Forward,
        FaceLoops::Classified {
            outer: top_loop,
            inner: Vec::new(),
        },
    );

    // Side faces: walk (bot[j] -> bot[i] -> top[i] -> top[j]).
    for i in 0..n {
        let j = wrap_next(i, n)?;
        let (fnorm, fu) = triangle_frame(bot[j], bot[i], top[i])?;
        let surf = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
            bot[j], fnorm, fu,
        )?))?;
        let fid = b.mint::<FaceId>("face")?;
        let uses = [
            EdgeUse {
                edge: bot_edges[i].clone(),
                sense: Sense::Reversed,
            },
            EdgeUse {
                edge: side_edges[i].clone(),
                sense: Sense::Forward,
            },
            EdgeUse {
                edge: top_edges[i].clone(),
                sense: Sense::Forward,
            },
            EdgeUse {
                edge: side_edges[j].clone(),
                sense: Sense::Reversed,
            },
        ];
        let lid = b.push_edge_loop(&fid, &uses)?;
        b.push_face(
            fid,
            shell_id,
            surf,
            Sense::Forward,
            FaceLoops::Classified {
                outer: lid,
                inner: Vec::new(),
            },
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Extrude loop and open-chain builders
// ---------------------------------------------------------------------------

fn build_extrude_closed_loop(
    b: &mut BodyBuilder<'_, '_, '_>,
    shell_id: &ShellId,
    loop_2d: &ChainedLoop,
    z0: f64,
    z1: f64,
) -> Result<(Vec<EdgeUse>, Vec<EdgeUse>), BrepError> {
    if loop_2d.single_closed {
        let seg = loop_2d.segments[0];
        let e_bot = b.push_closed_planar_edge(seg.curve, z0)?;
        let e_top = b.push_closed_planar_edge(seg.curve, z1)?;
        let (surf_id, sense) = make_extrude_side_surface(b, seg, z0, z1)?;
        let fid = b.mint::<FaceId>("face")?;
        let bot_use = EdgeUse {
            edge: e_bot.clone(),
            sense: if seg.reversed {
                Sense::Reversed
            } else {
                Sense::Forward
            },
        };
        let top_use = EdgeUse {
            edge: e_top.clone(),
            sense: if seg.reversed {
                Sense::Forward
            } else {
                Sense::Reversed
            },
        };
        let cap_bot_use = EdgeUse {
            edge: e_bot,
            sense: bot_use.sense,
        };
        let cap_top_use = EdgeUse {
            edge: e_top,
            sense: top_use.sense.reversed(),
        };
        let l_bot = b.push_edge_loop(&fid, &[bot_use])?;
        let l_top = b.push_edge_loop(&fid, &[top_use])?;
        b.push_face(
            fid,
            shell_id,
            surf_id,
            sense,
            FaceLoops::Unspecified {
                loops: vec![l_bot, l_top],
            },
        );
        return Ok((vec![cap_bot_use], vec![cap_top_use]));
    }

    let m = loop_2d.segments.len();
    let mut bot_verts = Vec::with_capacity(m);
    let mut top_verts = Vec::with_capacity(m);
    let mut vert_edges = Vec::with_capacity(m);
    for &p in &loop_2d.vertices {
        let vb = b.push_vertex(Point3::new(p[0], p[1], z0))?;
        let vt = b.push_vertex(Point3::new(p[0], p[1], z1))?;
        let ev = b.push_line_edge(
            &vb,
            Point3::new(p[0], p[1], z0),
            &vt,
            Point3::new(p[0], p[1], z1),
        )?;
        bot_verts.push(vb);
        top_verts.push(vt);
        vert_edges.push(ev);
    }

    let mut bot_uses = Vec::with_capacity(m);
    let mut top_uses = Vec::with_capacity(m);
    for i in 0..m {
        let j = wrap_next(i, m)?;
        let seg = loop_2d.segments[i];
        let p0 = loop_2d.vertices[i];
        let p1 = loop_2d.vertices[j];
        let (e_bot, bot_fwd_sense) =
            b.push_planar_segment_edge(seg, z0, &bot_verts[i], p0, &bot_verts[j], p1)?;
        let (e_top, top_fwd_sense) =
            b.push_planar_segment_edge(seg, z1, &top_verts[i], p0, &top_verts[j], p1)?;
        let (surf_id, face_sense) = make_extrude_side_surface(b, seg, z0, z1)?;
        let fid = b.mint::<FaceId>("face")?;
        let side_uses = [
            EdgeUse {
                edge: e_bot.clone(),
                sense: bot_fwd_sense,
            },
            EdgeUse {
                edge: vert_edges[j].clone(),
                sense: Sense::Forward,
            },
            EdgeUse {
                edge: e_top.clone(),
                sense: top_fwd_sense.reversed(),
            },
            EdgeUse {
                edge: vert_edges[i].clone(),
                sense: Sense::Reversed,
            },
        ];
        let lid = b.push_edge_loop(&fid, &side_uses)?;
        b.push_face(
            fid,
            shell_id,
            surf_id,
            face_sense,
            FaceLoops::Classified {
                outer: lid,
                inner: Vec::new(),
            },
        );
        bot_uses.push(EdgeUse {
            edge: e_bot,
            sense: bot_fwd_sense,
        });
        top_uses.push(EdgeUse {
            edge: e_top,
            sense: top_fwd_sense,
        });
    }
    Ok((bot_uses, top_uses))
}

fn build_extrude_open_chain(
    b: &mut BodyBuilder<'_, '_, '_>,
    shell_id: &ShellId,
    chain: &ChainedLoop,
    z0: f64,
    z1: f64,
) -> Result<(), BrepError> {
    let nv = chain.vertices.len();
    let mut bot_verts = Vec::with_capacity(nv);
    let mut top_verts = Vec::with_capacity(nv);
    let mut vert_edges = Vec::with_capacity(nv);
    for &p in &chain.vertices {
        let pb = Point3::new(p[0], p[1], z0);
        let pt = Point3::new(p[0], p[1], z1);
        let vb = b.push_vertex(pb)?;
        let vt = b.push_vertex(pt)?;
        let ev = b.push_line_edge(&vb, pb, &vt, pt)?;
        bot_verts.push(vb);
        top_verts.push(vt);
        vert_edges.push(ev);
    }

    for (i, &seg) in chain.segments.iter().enumerate() {
        let j = i.checked_add(1).ok_or("vertex index overflow")?;
        let p0 = chain.vertices[i];
        let p1 = chain.vertices[j];
        let (e_bot, bot_fwd_sense) =
            b.push_planar_segment_edge(seg, z0, &bot_verts[i], p0, &bot_verts[j], p1)?;
        let (e_top, top_fwd_sense) =
            b.push_planar_segment_edge(seg, z1, &top_verts[i], p0, &top_verts[j], p1)?;
        let (surf_id, face_sense) = make_extrude_side_surface(b, seg, z0, z1)?;
        let fid = b.mint::<FaceId>("face")?;
        let side_uses = [
            EdgeUse {
                edge: e_bot,
                sense: bot_fwd_sense,
            },
            EdgeUse {
                edge: vert_edges[j].clone(),
                sense: Sense::Forward,
            },
            EdgeUse {
                edge: e_top,
                sense: top_fwd_sense.reversed(),
            },
            EdgeUse {
                edge: vert_edges[i].clone(),
                sense: Sense::Reversed,
            },
        ];
        let lid = b.push_edge_loop(&fid, &side_uses)?;
        b.push_face(
            fid,
            shell_id,
            surf_id,
            face_sense,
            FaceLoops::Classified {
                outer: lid,
                inner: Vec::new(),
            },
        );
    }
    Ok(())
}

fn make_extrude_side_surface(
    b: &mut BodyBuilder<'_, '_, '_>,
    seg: OrientedSeg,
    z0: f64,
    z1: f64,
) -> Result<(SurfaceId, Sense), BrepError> {
    let sense = if seg.reversed {
        Sense::Reversed
    } else {
        Sense::Forward
    };
    let z_axis = Vector3::new(0.0, 0.0, 1.0);
    match seg.curve {
        Curve2d::Line { start, end } => {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let len = dx.hypot(dy);
            if !(len > DEGENERATE_LEN_TOL && len.is_finite()) {
                return Err("degenerate line segment in extrude".into());
            }
            let ux = dx / len;
            let uy = dy / len;
            let normal = Vector3::new(uy, -ux, 0.0);
            let plane = PlaneSurface::try_new(
                Point3::new(start[0], start[1], z0),
                normal,
                Vector3::new(ux, uy, 0.0),
            )?;
            let sid = b.push_surface(SolvedSurfaceGeometry::Plane(plane))?;
            Ok((sid, sense))
        }
        Curve2d::Circle { center, radius } | Curve2d::Arc { center, radius, .. } => {
            let cyl = CylinderSurface::try_new(
                Point3::new(center[0], center[1], z0),
                z_axis,
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )?;
            let sid = b.push_surface(SolvedSurfaceGeometry::Cylinder(cyl))?;
            Ok((sid, sense))
        }
        Curve2d::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let angles = range.unwrap_or([0.0, TAU]);
            let domain = if range.is_none() {
                [0.0, TAU]
            } else {
                [0.0, 1.0]
            };
            let turn = RationalArc::circular(angles, domain)
                .ok_or_else(|| "invalid ellipse arc range".to_owned())?;
            let minor = [-major[1], major[0]];
            let curve = turn
                .curve(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(major[0] * radii[0], major[1] * radii[0], 0.0),
                    Vector3::new(minor[0] * radii[1], minor[1] * radii[1], 0.0),
                )
                .map_err(|e| format!("{e:?}"))?;
            let surf =
                NurbsSurface::extruded(&curve, z_axis, [z0, z1]).map_err(|e| format!("{e:?}"))?;
            let sid = b.push_surface(SolvedSurfaceGeometry::Nurbs(surf))?;
            Ok((sid, sense))
        }
        Curve2d::QuadBezier { p0, p1, p2 } => {
            let curve = NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point3::new(p0[0], p0[1], 0.0),
                    Point3::new(p1[0], p1[1], 0.0),
                    Point3::new(p2[0], p2[1], 0.0),
                ],
                None,
                false,
            )
            .map_err(|e| format!("{e:?}"))?;
            let surf =
                NurbsSurface::extruded(&curve, z_axis, [z0, z1]).map_err(|e| format!("{e:?}"))?;
            let sid = b.push_surface(SolvedSurfaceGeometry::Nurbs(surf))?;
            Ok((sid, sense))
        }
    }
}

// ---------------------------------------------------------------------------
// Sweep (surface of revolution) builders
// ---------------------------------------------------------------------------

fn sweep_point(axis_x: f64, p: [f64; 2], angle_rad: f64) -> Point3 {
    let dx = p[0] - axis_x;
    let (s, c) = angle_rad.sin_cos();
    Point3::new(axis_x + dx * s, p[1], dx * c)
}

fn sweep_frame(side_sign: f64) -> (Vector3, Vector3, Vector3) {
    let axis = Vector3::new(0.0, 1.0, 0.0);
    let e_u = Vector3::new(0.0, 0.0, side_sign);
    let e_v = Vector3::new(side_sign, 0.0, 0.0);
    (axis, e_u, e_v)
}

fn sweep_radial(angle_rad: f64, e_u: Vector3, e_v: Vector3) -> Vector3 {
    let (s, c) = angle_rad.sin_cos();
    Vector3::new(
        c * e_u.x + s * e_v.x,
        c * e_u.y + s * e_v.y,
        c * e_u.z + s * e_v.z,
    )
}

fn sweep_theta_dir(angle_rad: f64, e_u: Vector3, e_v: Vector3) -> Vector3 {
    let (s, c) = angle_rad.sin_cos();
    Vector3::new(
        -s * e_u.x + c * e_v.x,
        -s * e_u.y + c * e_v.y,
        -s * e_u.z + c * e_v.z,
    )
}

fn detect_sweep_side(shape: &Shape2d, axis_x: f64) -> Result<f64, String> {
    let mut has_pos = false;
    let mut has_neg = false;
    for seg in &shape.segments {
        let (xmin, xmax) = segment_x_range(seg.curve);
        if xmax > axis_x + AXIS_TOL {
            has_pos = true;
        }
        if xmin < axis_x - AXIS_TOL {
            has_neg = true;
        }
    }
    match (has_pos, has_neg) {
        (true, true) => Err("sweep profile crosses the revolution axis".to_owned()),
        (false, true) => Ok(-1.0),
        _ => Ok(1.0),
    }
}

pub(crate) fn segment_x_range(curve: Curve2d) -> (f64, f64) {
    const BEZIER_QUADRATIC_TOL: f64 = 1.0e-12;
    match curve {
        Curve2d::Line { start, end } => (start[0].min(end[0]), start[0].max(end[0])),
        Curve2d::Circle { center, radius } => (center[0] - radius, center[0] + radius),
        Curve2d::Arc {
            center,
            radius,
            start_rad,
            end_rad,
        } => {
            let p0 = circle_pt2(center, radius, start_rad);
            let p1 = circle_pt2(center, radius, end_rad);
            let mut mn = p0[0].min(p1[0]);
            let mut mx = p0[0].max(p1[0]);
            if angle_in_range(0.0, start_rad, end_rad) {
                mx = mx.max(center[0] + radius);
            }
            if angle_in_range(PI, start_rad, end_rad) {
                mn = mn.min(center[0] - radius);
            }
            (mn, mx)
        }
        Curve2d::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let ax = radii[0] * major[0];
            let bx = -radii[1] * major[1];
            match range {
                None => {
                    let half_x = ax.hypot(bx);
                    (center[0] - half_x, center[0] + half_x)
                }
                Some([t0, t1]) => {
                    let p0 = ellipse_pt2(center, major, radii, t0)[0];
                    let p1 = ellipse_pt2(center, major, radii, t1)[0];
                    let mut mn = p0.min(p1);
                    let mut mx = p0.max(p1);
                    let t_ext = bx.atan2(ax);
                    for cand in [t_ext, t_ext + PI] {
                        if angle_in_range(cand, t0, t1) {
                            let x = ellipse_pt2(center, major, radii, cand)[0];
                            mn = mn.min(x);
                            mx = mx.max(x);
                        }
                    }
                    (mn, mx)
                }
            }
        }
        Curve2d::QuadBezier { p0, p1, p2 } => {
            let mut mn = p0[0].min(p2[0]);
            let mut mx = p0[0].max(p2[0]);
            let denom = p0[0] - 2.0 * p1[0] + p2[0];
            if denom.abs() > BEZIER_QUADRATIC_TOL {
                let t = (p0[0] - p1[0]) / denom;
                if t > 0.0 && t < 1.0 {
                    let u = 1.0 - t;
                    let x = u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0];
                    mn = mn.min(x);
                    mx = mx.max(x);
                }
            }
            (mn, mx)
        }
    }
}

fn segment_rho_range(curve: Curve2d, axis_x: f64, side_sign: f64) -> Result<(f64, f64), String> {
    let (xmin, xmax) = segment_x_range(curve);
    if !(xmin.is_finite() && xmax.is_finite()) {
        return Err("non-finite sweep profile coordinates".to_owned());
    }
    let r0 = side_sign * (xmin - axis_x);
    let r1 = side_sign * (xmax - axis_x);
    Ok((r0.min(r1), r0.max(r1)))
}

fn build_sweep_single_closed(
    b: &mut BodyBuilder<'_, '_, '_>,
    shell_id: &ShellId,
    seg: OrientedSeg,
    spec: &SweepSpec,
) -> Result<(), BrepError> {
    let SweepSpec {
        axis_x,
        side_sign,
        is_full,
        a0,
        a1,
    } = *spec;
    let (_axis, e_u, e_v) = sweep_frame(side_sign);
    let (surf_id, sense) = make_sweep_surface(b, seg, spec)?;
    let fid = b.mint::<FaceId>("face")?;
    if is_full {
        b.push_face(
            fid,
            shell_id,
            surf_id,
            sense,
            FaceLoops::Unspecified { loops: Vec::new() },
        );
        return Ok(());
    }

    // Partial revolution of a closed circle/ellipse: two planar end caps.
    let e_start = b.push_revolved_closed_edge(seg.curve, axis_x, side_sign, a0)?;
    let e_end = b.push_revolved_closed_edge(seg.curve, axis_x, side_sign, a1)?;
    let l_start = b.push_edge_loop(
        &fid,
        &[EdgeUse {
            edge: e_start.clone(),
            sense: Sense::Reversed,
        }],
    )?;
    let l_end = b.push_edge_loop(
        &fid,
        &[EdgeUse {
            edge: e_end.clone(),
            sense: Sense::Forward,
        }],
    )?;
    b.push_face(
        fid,
        shell_id,
        surf_id,
        sense,
        FaceLoops::Unspecified {
            loops: vec![l_start, l_end],
        },
    );

    let theta0 = sweep_theta_dir(a0, e_u, e_v);
    let theta1 = sweep_theta_dir(a1, e_u, e_v);
    let origin0 = sweep_point(axis_x, [axis_x, 0.0], a0);
    let origin1 = sweep_point(axis_x, [axis_x, 0.0], a1);
    let r0 = sweep_radial(a0, e_u, e_v);
    let r1 = sweep_radial(a1, e_u, e_v);

    let s_cap = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
        origin0,
        neg_vec(theta0),
        r0,
    )?))?;
    let sfid = b.mint::<FaceId>("face")?;
    let slid = b.push_edge_loop(
        &sfid,
        &[EdgeUse {
            edge: e_start,
            sense: Sense::Forward,
        }],
    )?;
    b.push_face(
        sfid,
        shell_id,
        s_cap,
        Sense::Forward,
        FaceLoops::Classified {
            outer: slid,
            inner: Vec::new(),
        },
    );

    let e_cap = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
        origin1, theta1, r1,
    )?))?;
    let efid = b.mint::<FaceId>("face")?;
    let elid = b.push_edge_loop(
        &efid,
        &[EdgeUse {
            edge: e_end,
            sense: Sense::Reversed,
        }],
    )?;
    b.push_face(
        efid,
        shell_id,
        e_cap,
        Sense::Forward,
        FaceLoops::Classified {
            outer: elid,
            inner: Vec::new(),
        },
    );
    Ok(())
}

fn build_sweep_segmented(
    b: &mut BodyBuilder<'_, '_, '_>,
    shell_id: &ShellId,
    chain: &ChainedLoop,
    is_closed: bool,
    spec: &SweepSpec,
) -> Result<(), BrepError> {
    let SweepSpec {
        axis_x,
        side_sign,
        is_full,
        a0,
        a1,
    } = *spec;
    let (axis, e_u, e_v) = sweep_frame(side_sign);
    let nv = chain.vertices.len();
    let on_axis: Vec<bool> = chain
        .vertices
        .iter()
        .map(|p| (p[0] - axis_x).abs() <= AXIS_TOL)
        .collect();

    if is_full {
        let mut pole_verts: Vec<Option<VertexId>> = std::iter::repeat_n(None, nv).collect();
        let mut ring_edges: Vec<Option<EdgeId>> = std::iter::repeat_n(None, nv).collect();
        for i in 0..nv {
            let p = chain.vertices[i];
            if on_axis[i] {
                pole_verts[i] = Some(b.push_vertex(Point3::new(axis_x, p[1], 0.0))?);
            } else {
                let rho = side_sign * (p[0] - axis_x);
                let circle = CircleCurve::try_new(Point3::new(axis_x, p[1], 0.0), axis, e_u, rho)?;
                ring_edges[i] = Some(b.push_curve_edge(
                    SolvedCurveGeometry::Circle(circle),
                    None,
                    None,
                    None,
                )?);
            }
        }

        let mut built_any = false;
        for (i, &seg) in chain.segments.iter().enumerate() {
            let j = if is_closed {
                wrap_next(i, nv)?
            } else {
                i.checked_add(1).ok_or("vertex index overflow")?
            };
            let (_, rmax) = segment_rho_range(seg.curve, axis_x, side_sign)?;
            if rmax <= AXIS_TOL {
                continue;
            }
            let (surf_id, sense) = make_sweep_surface(b, seg, spec)?;
            let fid = b.mint::<FaceId>("face")?;
            let mut loops = Vec::new();
            // On a side face whose outward normal is theta_hat x d_loop, ring i runs +theta_hat
            // and ring j runs -theta_hat so the face interior stays on the left.
            if let Some(eid) = &ring_edges[i] {
                loops.push(b.push_edge_loop(
                    &fid,
                    &[EdgeUse {
                        edge: eid.clone(),
                        sense: Sense::Forward,
                    }],
                )?);
            } else if let Some(vid) = &pole_verts[i] {
                loops.push(b.push_vertex_loop(&fid, vid.clone())?);
            }
            if let Some(eid) = &ring_edges[j] {
                loops.push(b.push_edge_loop(
                    &fid,
                    &[EdgeUse {
                        edge: eid.clone(),
                        sense: Sense::Reversed,
                    }],
                )?);
            } else if let Some(vid) = &pole_verts[j] {
                loops.push(b.push_vertex_loop(&fid, vid.clone())?);
            }
            b.push_face(
                fid,
                shell_id,
                surf_id,
                sense,
                FaceLoops::Unspecified { loops },
            );
            built_any = true;
        }
        if !built_any {
            return Err("sweep produced no non-degenerate faces".into());
        }
        return Ok(());
    }

    // Partial revolution.
    let mut start_verts = Vec::with_capacity(nv);
    let mut end_verts = Vec::with_capacity(nv);
    let mut arc_edges: Vec<Option<EdgeId>> = Vec::with_capacity(nv);
    for (&p, &is_on_axis) in chain.vertices.iter().take(nv).zip(on_axis.iter().take(nv)) {
        if is_on_axis {
            let p3 = Point3::new(axis_x, p[1], 0.0);
            let v = b.push_vertex(p3)?;
            start_verts.push(v.clone());
            end_verts.push(v);
            arc_edges.push(None);
        } else {
            let ps = sweep_point(axis_x, p, a0);
            let pe = sweep_point(axis_x, p, a1);
            let vs = b.push_vertex(ps)?;
            let ve = b.push_vertex(pe)?;
            let rho = side_sign * (p[0] - axis_x);
            let circle = CircleCurve::try_new(Point3::new(axis_x, p[1], 0.0), axis, e_u, rho)?;
            let interval = wrap_arc_interval(a0, a1)?;
            let ea = b.push_curve_edge(
                SolvedCurveGeometry::Circle(circle),
                Some(interval),
                Some((vs.clone(), ve.clone())),
                None,
            )?;
            start_verts.push(vs);
            end_verts.push(ve);
            arc_edges.push(Some(ea));
        }
    }

    let mut start_cap_uses = Vec::new();
    let mut end_cap_uses = Vec::new();
    let mut built_any = false;
    for (i, &seg) in chain.segments.iter().enumerate() {
        let j = if is_closed {
            wrap_next(i, nv)?
        } else {
            i.checked_add(1).ok_or("vertex index overflow")?
        };
        let (_, rmax) = segment_rho_range(seg.curve, axis_x, side_sign)?;
        let on_axis_seg = rmax <= AXIS_TOL;
        let p0 = chain.vertices[i];
        let p1 = chain.vertices[j];
        if on_axis_seg {
            if is_closed {
                let (e_ax, s_ax) = b.push_revolved_segment_edge(
                    seg,
                    spec,
                    a0,
                    (&start_verts[i], p0),
                    (&start_verts[j], p1),
                )?;
                start_cap_uses.push(EdgeUse {
                    edge: e_ax.clone(),
                    sense: s_ax,
                });
                end_cap_uses.push(EdgeUse {
                    edge: e_ax,
                    sense: s_ax,
                });
            }
            continue;
        }

        let (e_s, s_s) = b.push_revolved_segment_edge(
            seg,
            spec,
            a0,
            (&start_verts[i], p0),
            (&start_verts[j], p1),
        )?;
        let (e_e, s_e) =
            b.push_revolved_segment_edge(seg, spec, a1, (&end_verts[i], p0), (&end_verts[j], p1))?;
        let (surf_id, face_sense) = make_sweep_surface(b, seg, spec)?;
        let fid = b.mint::<FaceId>("face")?;
        // Walk (j -> i at a0, +arc at i, i -> j at a1, -arc at j).
        let mut uses = Vec::with_capacity(4);
        uses.push(EdgeUse {
            edge: e_s.clone(),
            sense: s_s.reversed(),
        });
        if let Some(ai) = &arc_edges[i] {
            uses.push(EdgeUse {
                edge: ai.clone(),
                sense: Sense::Forward,
            });
        }
        uses.push(EdgeUse {
            edge: e_e.clone(),
            sense: s_e,
        });
        if let Some(aj) = &arc_edges[j] {
            uses.push(EdgeUse {
                edge: aj.clone(),
                sense: Sense::Reversed,
            });
        }
        let lid = b.push_edge_loop(&fid, &uses)?;
        b.push_face(
            fid,
            shell_id,
            surf_id,
            face_sense,
            FaceLoops::Classified {
                outer: lid,
                inner: Vec::new(),
            },
        );
        start_cap_uses.push(EdgeUse {
            edge: e_s,
            sense: s_s,
        });
        end_cap_uses.push(EdgeUse {
            edge: e_e,
            sense: s_e,
        });
        built_any = true;
    }
    if !built_any {
        return Err("partial sweep produced no non-degenerate faces".into());
    }

    if is_closed {
        let theta0 = sweep_theta_dir(a0, e_u, e_v);
        let theta1 = sweep_theta_dir(a1, e_u, e_v);
        let origin0 = Point3::new(axis_x, 0.0, 0.0);
        let r0 = sweep_radial(a0, e_u, e_v);
        let r1 = sweep_radial(a1, e_u, e_v);
        let s_cap = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
            origin0,
            neg_vec(theta0),
            r0,
        )?))?;
        let sfid = b.mint::<FaceId>("face")?;
        let slid = b.push_edge_loop(&sfid, &start_cap_uses)?;
        b.push_face(
            sfid,
            shell_id,
            s_cap,
            Sense::Forward,
            FaceLoops::Classified {
                outer: slid,
                inner: Vec::new(),
            },
        );

        let e_cap = b.push_surface(SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
            origin0, theta1, r1,
        )?))?;
        let efid = b.mint::<FaceId>("face")?;
        let e_ordered = reverse_edge_uses(&end_cap_uses);
        let elid = b.push_edge_loop(&efid, &e_ordered)?;
        b.push_face(
            efid,
            shell_id,
            e_cap,
            Sense::Forward,
            FaceLoops::Classified {
                outer: elid,
                inner: Vec::new(),
            },
        );
    }
    Ok(())
}

fn make_sweep_surface(
    b: &mut BodyBuilder<'_, '_, '_>,
    seg: OrientedSeg,
    spec: &SweepSpec,
) -> Result<(SurfaceId, Sense), BrepError> {
    let SweepSpec {
        axis_x,
        side_sign,
        is_full,
        a0,
        a1,
    } = *spec;
    let (axis, e_u, e_v) = sweep_frame(side_sign);
    let mid_a = 0.5 * (a0 + a1);
    let r_hat = sweep_radial(mid_a, e_u, e_v);
    let theta_hat = sweep_theta_dir(mid_a, e_u, e_v);
    let desired_normal = |drho: f64, dy: f64| -> Vector3 {
        let d_loop = Vector3::new(
            drho * r_hat.x + dy * axis.x,
            drho * r_hat.y + dy * axis.y,
            drho * r_hat.z + dy * axis.z,
        );
        // The (e_u, e_v, +Y) frame is right-handed for both side signs, so outward is theta_hat x d_loop.
        theta_hat.cross(d_loop)
    };

    match seg.curve {
        Curve2d::Line { start, end } => {
            let (p0, p1) = if seg.reversed {
                (end, start)
            } else {
                (start, end)
            };
            let rho0 = side_sign * (p0[0] - axis_x);
            let rho1 = side_sign * (p1[0] - axis_x);
            let dr = rho1 - rho0;
            let dy = p1[1] - p0[1];
            let seg_len = dr.hypot(dy);
            if !(seg_len > DEGENERATE_LEN_TOL && seg_len.is_finite()) {
                return Err("degenerate line segment in sweep".into());
            }
            let want_n = desired_normal(dr, dy);
            if dy.abs() <= AXIS_TOL {
                let n = if want_n.y >= 0.0 { axis } else { neg_vec(axis) };
                let plane = PlaneSurface::try_new(Point3::new(axis_x, p0[1], 0.0), n, e_u)?;
                let sid = b.push_surface(SolvedSurfaceGeometry::Plane(plane))?;
                return Ok((sid, Sense::Forward));
            }
            if dr.abs() <= AXIS_TOL {
                let rho = 0.5 * (rho0 + rho1).max(0.0);
                if rho.is_nan() || rho <= AXIS_TOL {
                    return Err("degenerate cylinder on revolution axis".into());
                }
                let cyl =
                    CylinderSurface::try_new(Point3::new(axis_x, p0[1], 0.0), axis, e_u, rho)?;
                let sense = if r_hat.dot(want_n) >= 0.0 {
                    Sense::Forward
                } else {
                    Sense::Reversed
                };
                let sid = b.push_surface(SolvedSurfaceGeometry::Cylinder(cyl))?;
                return Ok((sid, sense));
            }
            // Slanted line -> right circular cone.
            let (base_rho, base_y, top_rho, top_y) = if rho0 >= rho1 {
                (rho0, p0[1], rho1, p1[1])
            } else {
                (rho1, p1[1], rho0, p0[1])
            };
            let c_dy = top_y - base_y;
            let c_axis = if c_dy >= 0.0 { axis } else { neg_vec(axis) };
            let height = c_dy.abs();
            let half_angle = (top_rho - base_rho).atan2(height);
            let cone = ConeSurface::try_new(
                Point3::new(axis_x, base_y, 0.0),
                c_axis,
                e_u,
                base_rho.max(0.0),
                1.0,
                half_angle,
            )?;
            // Intrinsic outward normal of cone at (mid_a, height/2):
            let s_eu = c_axis.cross(r_hat);
            let n_intr = s_eu.cross(Vector3::new(
                half_angle.tan() * r_hat.x + c_axis.x,
                half_angle.tan() * r_hat.y + c_axis.y,
                half_angle.tan() * r_hat.z + c_axis.z,
            ));
            let sense = if n_intr.dot(want_n) >= 0.0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            let sid = b.push_surface(SolvedSurfaceGeometry::Cone(cone))?;
            Ok((sid, sense))
        }
        Curve2d::Circle { center, radius } => {
            let rho_c = side_sign * (center[0] - axis_x);
            let dir = if seg.reversed { -1.0 } else { 1.0 };
            let sense = if dir * side_sign >= 0.0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            if rho_c.abs() <= AXIS_TOL {
                let sph =
                    SphereSurface::try_new(Point3::new(axis_x, center[1], 0.0), axis, e_u, radius)?;
                let sid = b.push_surface(SolvedSurfaceGeometry::Sphere(sph))?;
                Ok((sid, sense))
            } else {
                let tor = TorusSurface::try_new(
                    Point3::new(axis_x, center[1], 0.0),
                    axis,
                    e_u,
                    rho_c.abs(),
                    radius,
                )?;
                let sid = b.push_surface(SolvedSurfaceGeometry::Torus(tor))?;
                Ok((sid, sense))
            }
        }
        Curve2d::Arc {
            center,
            radius,
            start_rad,
            end_rad,
        } => {
            let rho_c = side_sign * (center[0] - axis_x);
            let mid_t = 0.5 * (start_rad + end_rad);
            let (st, ct) = mid_t.sin_cos();
            let dir = if seg.reversed { -1.0 } else { 1.0 };
            let want_n = desired_normal(dir * side_sign * (-st), dir * ct);
            let p_mid_dir = Vector3::new(
                side_sign * ct * r_hat.x + st * axis.x,
                side_sign * ct * r_hat.y + st * axis.y,
                side_sign * ct * r_hat.z + st * axis.z,
            );
            let sense = if p_mid_dir.dot(want_n) >= 0.0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            if rho_c.abs() <= AXIS_TOL {
                let sph =
                    SphereSurface::try_new(Point3::new(axis_x, center[1], 0.0), axis, e_u, radius)?;
                let sid = b.push_surface(SolvedSurfaceGeometry::Sphere(sph))?;
                Ok((sid, sense))
            } else {
                let tor = TorusSurface::try_new(
                    Point3::new(axis_x, center[1], 0.0),
                    axis,
                    e_u,
                    rho_c.abs(),
                    radius,
                )?;
                let sid = b.push_surface(SolvedSurfaceGeometry::Torus(tor))?;
                Ok((sid, sense))
            }
        }
        Curve2d::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let angles = range.unwrap_or([0.0, TAU]);
            let domain = if range.is_none() {
                [0.0, TAU]
            } else {
                [0.0, 1.0]
            };
            let prof_arc = RationalArc::circular(angles, domain)
                .ok_or_else(|| "invalid ellipse arc in sweep".to_owned())?;
            let minor = [-major[1], major[0]];
            let profile = prof_arc
                .curve(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(major[0] * radii[0], major[1] * radii[0], 0.0),
                    Vector3::new(minor[0] * radii[1], minor[1] * radii[1], 0.0),
                )
                .map_err(|e| format!("{e:?}"))?;
            let phi_range = [a0 - FRAC_PI_2, a1 - FRAC_PI_2];
            let turn = RationalArc::circular(phi_range, [a0, a1])
                .ok_or_else(|| "invalid sweep turn arc".to_owned())?;
            let surf = NurbsSurface::revolved(
                &profile,
                Point3::new(axis_x, 0.0, 0.0),
                UnitVector3::Y_AXIS,
                turn,
                is_full,
            )
            .map_err(|e| format!("{e:?}"))?;
            let t_mid = 0.5 * (angles[0] + angles[1]);
            let (st, ct) = t_mid.sin_cos();
            let dir = if seg.reversed { -1.0 } else { 1.0 };
            let dx_p = -radii[0] * major[0] * st + radii[1] * minor[0] * ct;
            let dy_p = -radii[0] * major[1] * st + radii[1] * minor[1] * ct;
            let want_n = desired_normal(side_sign * dir * dx_p, dir * dy_p);
            let du = Vector3::new(
                (side_sign * dx_p) * r_hat.x + dy_p * axis.x,
                (side_sign * dx_p) * r_hat.y + dy_p * axis.y,
                (side_sign * dx_p) * r_hat.z + dy_p * axis.z,
            );
            let sense = if du.cross(theta_hat).dot(want_n) >= 0.0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            let sid = b.push_surface(SolvedSurfaceGeometry::Nurbs(surf))?;
            Ok((sid, sense))
        }
        Curve2d::QuadBezier { p0, p1, p2 } => {
            let profile = NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point3::new(p0[0], p0[1], 0.0),
                    Point3::new(p1[0], p1[1], 0.0),
                    Point3::new(p2[0], p2[1], 0.0),
                ],
                None,
                false,
            )
            .map_err(|e| format!("{e:?}"))?;
            let phi_range = [a0 - FRAC_PI_2, a1 - FRAC_PI_2];
            let turn = RationalArc::circular(phi_range, [a0, a1])
                .ok_or_else(|| "invalid sweep turn arc".to_owned())?;
            let surf = NurbsSurface::revolved(
                &profile,
                Point3::new(axis_x, 0.0, 0.0),
                UnitVector3::Y_AXIS,
                turn,
                is_full,
            )
            .map_err(|e| format!("{e:?}"))?;
            let dir = if seg.reversed { -1.0 } else { 1.0 };
            let mut dx_p = p2[0] - p0[0];
            let mut dy_p = p2[1] - p0[1];
            if dx_p.hypot(dy_p) <= DEGENERATE_LEN_TOL {
                dx_p = 1.5 * (p1[0] - p0[0]) + 0.5 * (p2[0] - p1[0]);
                dy_p = 1.5 * (p1[1] - p0[1]) + 0.5 * (p2[1] - p1[1]);
            }
            let want_n = desired_normal(side_sign * dir * dx_p, dir * dy_p);
            let du = Vector3::new(
                (side_sign * dx_p) * r_hat.x + dy_p * axis.x,
                (side_sign * dx_p) * r_hat.y + dy_p * axis.y,
                (side_sign * dx_p) * r_hat.z + dy_p * axis.z,
            );
            let sense = if du.cross(theta_hat).dot(want_n) >= 0.0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            let sid = b.push_surface(SolvedSurfaceGeometry::Nurbs(surf))?;
            Ok((sid, sense))
        }
    }
}

// ---------------------------------------------------------------------------
// Chaining and orientation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct OrientedSeg {
    curve: Curve2d,
    reversed: bool,
}

#[derive(Debug, Clone)]
struct ChainedLoop {
    segments: Vec<OrientedSeg>,
    /// Ordered 2D vertices: length `segments.len()` if closed, `segments.len() + 1` if open.
    vertices: Vec<[f64; 2]>,
    single_closed: bool,
}

fn chain_shape(
    shape: &Shape2d,
    want_closed: bool,
    work: &WorkBudget,
) -> Result<ChainedLoop, String> {
    type EndpointBuckets = std::collections::HashMap<(i64, i64), Vec<(usize, bool)>>;
    const CHAIN_GRID_LIMIT: f64 = 1.0e10;

    if shape.segments.len() > MAX_PROFILE_SEGMENTS {
        return Err("profile exceeds maximum segment count".to_owned());
    }
    if shape.segments.len() == 1 && shape.segments[0].curve.is_closed() {
        if !want_closed {
            return Err("closed primitive curve marked open".to_owned());
        }
        return Ok(ChainedLoop {
            segments: vec![OrientedSeg {
                curve: shape.segments[0].curve,
                reversed: false,
            }],
            vertices: Vec::new(),
            single_closed: true,
        });
    }

    let mut raw: Vec<Curve2d> = Vec::with_capacity(shape.segments.len());
    for seg in &shape.segments {
        if !work.charge() {
            return Err("work budget exhausted while chaining profile".to_owned());
        }
        if seg.curve.is_closed() {
            return Err("compound loop contains an embedded closed primitive".to_owned());
        }
        let Some((p0, p1)) = curve_endpoints(seg.curve) else {
            return Err("curve has no endpoints".to_owned());
        };
        if !points_finite_2d(p0) || !points_finite_2d(p1) {
            return Err("non-finite profile curve endpoints".to_owned());
        }
        raw.push(seg.curve);
    }
    if raw.is_empty() {
        return Err("profile has no usable segments".to_owned());
    }

    let n = raw.len();
    let mut used: Vec<bool> = std::iter::repeat_n(false, n).collect();
    let mut ordered = Vec::with_capacity(n);
    let mut verts = Vec::with_capacity(n.checked_add(1).ok_or("vertex capacity overflow")?);

    // Choose initial orientation of segment 0 to match segment 1 when possible.
    let (s0, e0) = curve_endpoints(raw[0]).ok_or_else(|| "missing endpoints".to_owned())?;
    let mut rev0 = false;
    if n >= 2 {
        let (s1, e1) = curve_endpoints(raw[1]).ok_or_else(|| "missing endpoints".to_owned())?;
        let d_fwd = dist2(e0, s1).min(dist2(e0, e1));
        let d_rev = dist2(s0, s1).min(dist2(s0, e1));
        if d_rev < d_fwd {
            rev0 = true;
        }
    }
    used[0] = true;
    ordered.push(OrientedSeg {
        curve: raw[0],
        reversed: rev0,
    });
    let (mut cur_start, mut cur_end) = if rev0 { (e0, s0) } else { (s0, e0) };
    verts.push(cur_start);

    let endpoints: Vec<([f64; 2], [f64; 2])> = raw
        .iter()
        .map(|&c| curve_endpoints(c).ok_or_else(|| "missing endpoints".to_owned()))
        .collect::<Result<_, _>>()?;
    let all_gridable = endpoints.iter().all(|&(s, e)| {
        grid_cell_i64(s[0], CHAIN_TOL, CHAIN_GRID_LIMIT).is_some()
            && grid_cell_i64(s[1], CHAIN_TOL, CHAIN_GRID_LIMIT).is_some()
            && grid_cell_i64(e[0], CHAIN_TOL, CHAIN_GRID_LIMIT).is_some()
            && grid_cell_i64(e[1], CHAIN_TOL, CHAIN_GRID_LIMIT).is_some()
    });
    let mut buckets: Option<EndpointBuckets> = if all_gridable {
        let mut map: EndpointBuckets = std::collections::HashMap::with_capacity(
            n.checked_mul(2).ok_or("bucket cap overflow")?,
        );
        for (idx, &(si, ei)) in endpoints.iter().enumerate().skip(1) {
            if !work.charge() {
                return Err("work budget exhausted while indexing profile segments".to_owned());
            }
            if let (Some(sx), Some(sy)) = (
                grid_cell_i64(si[0], CHAIN_TOL, CHAIN_GRID_LIMIT),
                grid_cell_i64(si[1], CHAIN_TOL, CHAIN_GRID_LIMIT),
            ) {
                map.entry((sx, sy)).or_default().push((idx, false));
            }
            if let (Some(ex), Some(ey)) = (
                grid_cell_i64(ei[0], CHAIN_TOL, CHAIN_GRID_LIMIT),
                grid_cell_i64(ei[1], CHAIN_TOL, CHAIN_GRID_LIMIT),
            ) {
                map.entry((ex, ey)).or_default().push((idx, true));
            }
        }
        Some(map)
    } else {
        None
    };

    let mut last_idx = 0_usize;
    while ordered.len() < n {
        if !work.charge() {
            return Err("work budget exhausted while ordering profile segments".to_owned());
        }
        let mut best: Option<(usize, bool, f64)> = None;
        let seq_idx = last_idx.checked_add(1).ok_or("segment index overflow")?;
        if seq_idx < n && !used[seq_idx] {
            let (si, ei) = endpoints[seq_idx];
            let df = dist2(cur_end, si);
            let dr = dist2(cur_end, ei);
            let (rev, d) = if df <= dr { (false, df) } else { (true, dr) };
            if d <= DEGENERATE_LEN_TOL {
                best = Some((seq_idx, rev, d));
            }
        }
        if best.is_none() {
            if let Some(map) = buckets.as_mut() {
                let (Some(cx), Some(cy)) = (
                    grid_cell_i64(cur_end[0], CHAIN_TOL, CHAIN_GRID_LIMIT),
                    grid_cell_i64(cur_end[1], CHAIN_TOL, CHAIN_GRID_LIMIT),
                ) else {
                    return Err("profile segment endpoint out of chaining range".to_owned());
                };
                'search: for dx in -1_i64..=1 {
                    for dy in -1_i64..=1 {
                        let (Some(gx), Some(gy)) = (cx.checked_add(dx), cy.checked_add(dy)) else {
                            continue;
                        };
                        let Some(entries) = map.get_mut(&(gx, gy)) else {
                            continue;
                        };
                        let mut k = 0_usize;
                        while k < entries.len() {
                            let (idx, is_end) = entries[k];
                            if used[idx] {
                                entries.swap_remove(k);
                                continue;
                            }
                            if !work.charge() {
                                return Err(
                                    "work budget exhausted while ordering profile segments"
                                        .to_owned(),
                                );
                            }
                            let (si, ei) = endpoints[idx];
                            let pt = if is_end { ei } else { si };
                            let d = dist2(cur_end, pt);
                            if d <= CHAIN_TOL && best.is_none_or(|(_, _, bd)| d < bd) {
                                best = Some((idx, is_end, d));
                                if d == 0.0 {
                                    break 'search;
                                }
                            }
                            k = k.checked_add(1).ok_or("bucket cursor overflow")?;
                        }
                    }
                }
            } else {
                for (idx, &(si, ei)) in endpoints.iter().enumerate() {
                    if used[idx] {
                        continue;
                    }
                    if !work.charge() {
                        return Err(
                            "work budget exhausted while ordering profile segments".to_owned()
                        );
                    }
                    let df = dist2(cur_end, si);
                    let dr = dist2(cur_end, ei);
                    let (rev, d) = if df <= dr { (false, df) } else { (true, dr) };
                    if best.is_none_or(|(_, _, bd)| d < bd) {
                        best = Some((idx, rev, d));
                    }
                }
            }
        }
        let Some((idx, rev, d)) = best else {
            return Err("profile segment gap exceeds tolerance".to_owned());
        };
        if d > CHAIN_TOL {
            return Err(format!("profile segment gap {d:.6} exceeds tolerance"));
        }
        used[idx] = true;
        last_idx = idx;
        let (si, ei) = endpoints[idx];
        let (entry, exit) = if rev { (ei, si) } else { (si, ei) };
        verts.push([0.5 * (cur_end[0] + entry[0]), 0.5 * (cur_end[1] + entry[1])]);
        ordered.push(OrientedSeg {
            curve: raw[idx],
            reversed: rev,
        });
        cur_end = exit;
    }

    if want_closed {
        let close_gap = dist2(cur_end, cur_start);
        if close_gap > CHAIN_TOL {
            return Err(format!(
                "closed profile loop fails to close (gap {close_gap:.6})"
            ));
        }
        cur_start = [
            0.5 * (cur_start[0] + cur_end[0]),
            0.5 * (cur_start[1] + cur_end[1]),
        ];
        verts[0] = cur_start;
    } else {
        verts.push(cur_end);
    }

    Ok(ChainedLoop {
        segments: ordered,
        vertices: verts,
        single_closed: false,
    })
}

fn orient_loop(loop_2d: &mut ChainedLoop, want_ccw: bool) -> Result<(), String> {
    if loop_2d.single_closed {
        let area = signed_area_seg(loop_2d.segments[0]);
        if area.abs() <= AREA_TOL {
            return Err("zero-area closed profile".to_owned());
        }
        let is_ccw = area > 0.0;
        if is_ccw != want_ccw {
            loop_2d.segments[0].reversed = !loop_2d.segments[0].reversed;
        }
        return Ok(());
    }
    let area: f64 = loop_2d.segments.iter().copied().map(signed_area_seg).sum();
    if area.abs() <= AREA_TOL {
        return Err("zero-area closed profile".to_owned());
    }
    let is_ccw = area > 0.0;
    if is_ccw != want_ccw {
        reverse_chained_loop(loop_2d);
    }
    Ok(())
}

fn orient_sweep_loop(loop_2d: &mut ChainedLoop, side_sign: f64) -> Result<(), String> {
    // Flip want_ccw when side_sign < 0 so (rho, y) stays CCW.
    orient_loop(loop_2d, side_sign > 0.0)
}

fn reverse_chained_loop(loop_2d: &mut ChainedLoop) {
    loop_2d.segments.reverse();
    for seg in &mut loop_2d.segments {
        seg.reversed = !seg.reversed;
    }
    if loop_2d.vertices.len() > 1 {
        loop_2d.vertices[1..].reverse();
    }
}

fn signed_area_seg(seg: OrientedSeg) -> f64 {
    let raw = match seg.curve {
        Curve2d::Line { start, end } => 0.5 * (start[0] * end[1] - end[0] * start[1]),
        Curve2d::Circle { radius, .. } => PI * radius * radius,
        Curve2d::Arc {
            center: [cx, cy],
            radius: r,
            start_rad: t0,
            end_rad: t1,
        } => {
            let dt = t1 - t0;
            0.5 * (r * r * dt + cx * r * (t1.sin() - t0.sin()) - cy * r * (t1.cos() - t0.cos()))
        }
        Curve2d::Ellipse {
            center: [cx, cy],
            major: [ux, uy],
            radii: [a, b],
            range,
        } => match range {
            None => PI * a * b,
            Some([t0, t1]) => {
                let dt = t1 - t0;
                let (vx, vy) = (-uy, ux);
                let dx = a * ux * (t1.cos() - t0.cos()) + b * vx * (t1.sin() - t0.sin());
                let dy = a * uy * (t1.cos() - t0.cos()) + b * vy * (t1.sin() - t0.sin());
                0.5 * (a * b * dt + cx * dy - cy * dx)
            }
        },
        Curve2d::QuadBezier { p0, p1, p2 } => {
            let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
            (2.0 * cross(p0, p1) + cross(p0, p2) + 2.0 * cross(p1, p2)) / 6.0
        }
    };
    if seg.reversed {
        -raw
    } else {
        raw
    }
}

// ---------------------------------------------------------------------------
// Topology builder
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct EdgeUse {
    edge: EdgeId,
    sense: Sense,
}

fn reverse_edge_uses(uses: &[EdgeUse]) -> Vec<EdgeUse> {
    uses.iter()
        .rev()
        .map(|u| EdgeUse {
            edge: u.edge.clone(),
            sense: u.sense.reversed(),
        })
        .collect()
}

struct BodyBuilder<'a, 'c, 't> {
    ctx: &'a DecodeContext<'c>,
    scope: &'a str,
    work: &'a WorkBudget,
    topology: &'t mut Topology,
    next_id: usize,
    coedge_by_edge: std::collections::HashMap<String, Vec<usize>>,
}

impl<'a, 'c, 't> BodyBuilder<'a, 'c, 't> {
    fn new(
        ctx: &'a DecodeContext<'c>,
        scope: &'a str,
        work: &'a WorkBudget,
        topology: &'t mut Topology,
    ) -> Self {
        Self {
            ctx,
            scope,
            work,
            topology,
            next_id: 0,
            coedge_by_edge: std::collections::HashMap::new(),
        }
    }

    fn mint<T>(&mut self, kind: &str) -> Result<T, BrepError>
    where
        T: TryFrom<String>,
        T::Error: std::fmt::Debug,
    {
        if !self.work.charge() {
            return Err("work budget exhausted while building B-rep body".into());
        }
        self.ctx.charge_entities(1, "vwx.brep")?;
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| "B-rep entity counter overflow".to_owned())?;
        T::try_from(format!("vwx:{}:{kind}#{id}", self.scope))
            .map_err(|e| BrepError::Malformed(format!("{e:?}")))
    }

    fn begin_body(&mut self, kind: BodyKind) -> Result<(BodyId, ShellId), BrepError> {
        self.ctx.charge_entities(1, "vwx.brep")?;
        let body_id = BodyId::try_from(format!("vwx:{}:body#0", self.scope))
            .map_err(|e| BrepError::Malformed(format!("{e:?}")))?;
        let region_id = self.mint::<RegionId>("region")?;
        let shell_id = self.mint::<ShellId>("shell")?;
        self.topology
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        self.topology.regions.push(Region::new(
            region_id,
            body_id.clone(),
            vec![shell_id.clone()],
        ));
        self.topology.bodies.push(Body::new(body_id.clone(), kind));
        Ok((body_id, shell_id))
    }

    fn push_vertex(&mut self, pos: Point3) -> Result<VertexId, BrepError> {
        let fp = FinitePoint3::new(pos).ok_or_else(|| "non-finite vertex position".to_owned())?;
        let pid = self.mint::<PointId>("point")?;
        let vid = self.mint::<VertexId>("vertex")?;
        self.topology.points.push(Point::new(pid.clone(), fp, None));
        self.topology.vertices.push(Vertex::new(vid.clone(), pid));
        Ok(vid)
    }

    fn push_surface(&mut self, geom: SolvedSurfaceGeometry) -> Result<SurfaceId, BrepError> {
        let sid = self.mint::<SurfaceId>("surface")?;
        self.topology
            .surfaces
            .push(Surface::new(sid.clone(), SurfaceGeometry::Solved(geom)));
        Ok(sid)
    }

    fn push_curve_edge(
        &mut self,
        geom: SolvedCurveGeometry,
        range: Option<ParameterInterval>,
        ends: Option<(VertexId, VertexId)>,
        tol: Option<f64>,
    ) -> Result<EdgeId, BrepError> {
        let cid = self.mint::<CurveId>("curve")?;
        let eid = self.mint::<EdgeId>("edge")?;
        self.topology
            .curves
            .push(Curve::new(cid.clone(), CurveGeometry::Solved(geom)));
        let carrier = match range {
            Some(interval) => EdgeCarrier::Bounded(cid, interval),
            None => EdgeCarrier::Curve(cid),
        };
        let tolerance = tol.and_then(|t| {
            (t > CURVE_FIT_TOL && t.is_finite())
                .then(|| PositiveLength::new(t))
                .flatten()
        });
        self.topology.edges.push(Edge {
            ends: ends.map(|(s, e)| EdgeEnds::new(s, e)),
            tolerance,
            ..Edge::new(eid.clone(), carrier)
        });
        Ok(eid)
    }

    fn push_line_edge(
        &mut self,
        v0: &VertexId,
        p0: Point3,
        v1: &VertexId,
        p1: Point3,
    ) -> Result<EdgeId, BrepError> {
        let d = vec_sub(p1, p0);
        let len = vec_len(d);
        if !(len > DEGENERATE_LEN_TOL && len.is_finite()) {
            return Err("degenerate line edge".into());
        }
        let line = LineCurve::try_new(p0, Vector3::new(d.x / len, d.y / len, d.z / len))?;
        let interval = ParameterInterval::new([0.0, len]).map_err(str::to_owned)?;
        self.push_curve_edge(
            SolvedCurveGeometry::Line(line),
            Some(interval),
            Some((v0.clone(), v1.clone())),
            None,
        )
    }

    fn push_closed_planar_edge(&mut self, curve: Curve2d, z: f64) -> Result<EdgeId, BrepError> {
        let geom = match curve {
            Curve2d::Circle { center, radius } => {
                SolvedCurveGeometry::Circle(CircleCurve::try_new(
                    Point3::new(center[0], center[1], z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )?)
            }
            Curve2d::Ellipse {
                center,
                major,
                radii,
                range: None,
            } => SolvedCurveGeometry::Ellipse(EllipseCurve::try_new(
                Point3::new(center[0], center[1], z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(major[0], major[1], 0.0),
                radii[0],
                radii[1],
            )?),
            _ => return Err("expected closed primitive curve".into()),
        };
        self.push_curve_edge(geom, None, None, None)
    }

    fn push_planar_segment_edge(
        &mut self,
        seg: OrientedSeg,
        z: f64,
        v_start: &VertexId,
        p_start: [f64; 2],
        v_end: &VertexId,
        p_end: [f64; 2],
    ) -> Result<(EdgeId, Sense), BrepError> {
        let (c_start, c_end) =
            curve_endpoints(seg.curve).ok_or_else(|| "missing curve endpoints".to_owned())?;
        let (ev_s, ev_e, fwd_sense) = if seg.reversed {
            (v_end, v_start, Sense::Reversed)
        } else {
            (v_start, v_end, Sense::Forward)
        };
        let (vp_s, vp_e) = if seg.reversed {
            (p_end, p_start)
        } else {
            (p_start, p_end)
        };
        let tol = dist2(c_start, vp_s).max(dist2(c_end, vp_e));
        let (geom, range) = match seg.curve {
            Curve2d::Line { .. } => {
                let edge_id = self.push_line_edge(
                    ev_s,
                    Point3::new(vp_s[0], vp_s[1], z),
                    ev_e,
                    Point3::new(vp_e[0], vp_e[1], z),
                )?;
                return Ok((edge_id, fwd_sense));
            }
            Curve2d::Arc {
                center,
                radius,
                start_rad,
                end_rad,
            } => {
                let circ = CircleCurve::try_new(
                    Point3::new(center[0], center[1], z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )?;
                let interval = wrap_arc_interval(start_rad, end_rad)?;
                (SolvedCurveGeometry::Circle(circ), Some(interval))
            }
            Curve2d::Ellipse {
                center,
                major,
                radii,
                range: Some([t0, t1]),
            } => {
                let ell = EllipseCurve::try_new(
                    Point3::new(center[0], center[1], z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(major[0], major[1], 0.0),
                    radii[0],
                    radii[1],
                )?;
                let interval = wrap_arc_interval(t0, t1)?;
                (SolvedCurveGeometry::Ellipse(ell), Some(interval))
            }
            Curve2d::QuadBezier { p0, p1, p2 } => {
                let nurbs = NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![
                        Point3::new(p0[0], p0[1], z),
                        Point3::new(p1[0], p1[1], z),
                        Point3::new(p2[0], p2[1], z),
                    ],
                    None,
                    false,
                )
                .map_err(|e| format!("{e:?}"))?;
                let interval = ParameterInterval::new([0.0, 1.0]).map_err(str::to_owned)?;
                (SolvedCurveGeometry::Nurbs(nurbs), Some(interval))
            }
            Curve2d::Circle { .. } | Curve2d::Ellipse { range: None, .. } => {
                return Err("unexpected closed curve in segmented loop".into());
            }
        };
        let eid = self.push_curve_edge(
            geom,
            range,
            Some((ev_s.clone(), ev_e.clone())),
            (tol > CURVE_FIT_TOL).then_some(tol),
        )?;
        Ok((eid, fwd_sense))
    }

    fn push_revolved_closed_edge(
        &mut self,
        curve: Curve2d,
        axis_x: f64,
        side_sign: f64,
        angle: f64,
    ) -> Result<EdgeId, BrepError> {
        let (_axis, e_u, e_v) = sweep_frame(side_sign);
        let r_hat = sweep_radial(angle, e_u, e_v);
        let theta_hat = sweep_theta_dir(angle, e_u, e_v);
        let geom = match curve {
            Curve2d::Circle { center, radius } => {
                let c3 = sweep_point(axis_x, center, angle);
                let normal = if side_sign > 0.0 {
                    neg_vec(theta_hat)
                } else {
                    theta_hat
                };
                SolvedCurveGeometry::Circle(CircleCurve::try_new(c3, normal, r_hat, radius)?)
            }
            Curve2d::Ellipse {
                center,
                major,
                radii,
                range: None,
            } => {
                let c3 = sweep_point(axis_x, center, angle);
                let normal = if side_sign > 0.0 {
                    neg_vec(theta_hat)
                } else {
                    theta_hat
                };
                let maj3 = Vector3::new(
                    side_sign * major[0] * r_hat.x,
                    major[1],
                    side_sign * major[0] * r_hat.z,
                );
                SolvedCurveGeometry::Ellipse(EllipseCurve::try_new(
                    c3, normal, maj3, radii[0], radii[1],
                )?)
            }
            _ => return Err("expected closed primitive curve in sweep".into()),
        };
        self.push_curve_edge(geom, None, None, None)
    }

    fn push_revolved_segment_edge(
        &mut self,
        seg: OrientedSeg,
        spec: &SweepSpec,
        angle: f64,
        start: (&VertexId, [f64; 2]),
        end: (&VertexId, [f64; 2]),
    ) -> Result<(EdgeId, Sense), BrepError> {
        let axis_x = spec.axis_x;
        let side_sign = spec.side_sign;
        let (v_start, p_start) = start;
        let (v_end, p_end) = end;
        let (c_start, c_end) =
            curve_endpoints(seg.curve).ok_or_else(|| "missing curve endpoints".to_owned())?;
        let (ev_s, ev_e, fwd_sense) = if seg.reversed {
            (v_end, v_start, Sense::Reversed)
        } else {
            (v_start, v_end, Sense::Forward)
        };
        let (vp_s, vp_e) = if seg.reversed {
            (p_end, p_start)
        } else {
            (p_start, p_end)
        };
        let ps = sweep_point(axis_x, vp_s, angle);
        let pe = sweep_point(axis_x, vp_e, angle);
        let tol = dist2(c_start, vp_s).max(dist2(c_end, vp_e));
        let (_axis, e_u, e_v) = sweep_frame(side_sign);
        let r_hat = sweep_radial(angle, e_u, e_v);
        let theta_hat = sweep_theta_dir(angle, e_u, e_v);
        let normal = if side_sign > 0.0 {
            neg_vec(theta_hat)
        } else {
            theta_hat
        };
        let map_pt = |p: [f64; 2]| sweep_point(axis_x, p, angle);

        let (geom, range) = match seg.curve {
            Curve2d::Line { .. } => {
                let eid = self.push_line_edge(ev_s, ps, ev_e, pe)?;
                return Ok((eid, fwd_sense));
            }
            Curve2d::Arc {
                center,
                radius,
                start_rad,
                end_rad,
            } => {
                let c3 = map_pt(center);
                let ref_d = Vector3::new(side_sign * r_hat.x, 0.0, side_sign * r_hat.z);
                let circ = CircleCurve::try_new(c3, normal, ref_d, radius)?;
                let interval = wrap_arc_interval(start_rad, end_rad)?;
                (SolvedCurveGeometry::Circle(circ), Some(interval))
            }
            Curve2d::Ellipse {
                center,
                major,
                radii,
                range: Some([t0, t1]),
            } => {
                let c3 = map_pt(center);
                let maj3 = Vector3::new(
                    side_sign * major[0] * r_hat.x,
                    major[1],
                    side_sign * major[0] * r_hat.z,
                );
                let ell = EllipseCurve::try_new(c3, normal, maj3, radii[0], radii[1])?;
                let interval = wrap_arc_interval(t0, t1)?;
                (SolvedCurveGeometry::Ellipse(ell), Some(interval))
            }
            Curve2d::QuadBezier { p0, p1, p2 } => {
                let nurbs = NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![map_pt(p0), map_pt(p1), map_pt(p2)],
                    None,
                    false,
                )
                .map_err(|e| format!("{e:?}"))?;
                let interval = ParameterInterval::new([0.0, 1.0]).map_err(str::to_owned)?;
                (SolvedCurveGeometry::Nurbs(nurbs), Some(interval))
            }
            Curve2d::Circle { .. } | Curve2d::Ellipse { range: None, .. } => {
                return Err("unexpected closed curve in segmented sweep".into());
            }
        };
        let eid = self.push_curve_edge(
            geom,
            range,
            Some((ev_s.clone(), ev_e.clone())),
            (tol > CURVE_FIT_TOL).then_some(tol),
        )?;
        Ok((eid, fwd_sense))
    }

    fn push_edge_loop(&mut self, face_id: &FaceId, uses: &[EdgeUse]) -> Result<LoopId, BrepError> {
        let lid = self.mint::<LoopId>("loop")?;
        let mut coedges = Vec::with_capacity(uses.len());
        for u in uses {
            let cid = self.mint::<CoedgeId>("coedge")?;
            let idx = self.topology.coedges.len();
            self.topology.coedges.push(Coedge::new(
                cid.clone(),
                lid.clone(),
                u.edge.clone(),
                cid.clone(),
                u.sense,
            ));
            self.coedge_by_edge
                .entry(u.edge.as_str().to_owned())
                .or_default()
                .push(idx);
            coedges.push(cid);
        }
        let ring = LoopRing::new(coedges, Vec::new()).map_err(|e| format!("{e:?}"))?;
        self.topology.loops.push(Loop {
            id: lid.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        Ok(lid)
    }

    fn push_vertex_loop(
        &mut self,
        face_id: &FaceId,
        vertex: VertexId,
    ) -> Result<LoopId, BrepError> {
        let lid = self.mint::<LoopId>("loop")?;
        self.topology.loops.push(Loop {
            id: lid.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Vertex {
                vertex,
                pcurves: Vec::new(),
            },
        });
        Ok(lid)
    }

    fn push_face(
        &mut self,
        face_id: FaceId,
        shell_id: &ShellId,
        surface: SurfaceId,
        sense: Sense,
        loops: FaceLoops,
    ) {
        self.topology
            .faces
            .push(Face::new(face_id, shell_id.clone(), surface, sense, loops));
    }

    fn close_radial_pairs(&mut self) -> Result<(), String> {
        for indices in self.coedge_by_edge.values() {
            let n = indices.len();
            if n == 0 {
                continue;
            }
            if n > 2 {
                return Err("non-manifold edge with more than two coedges".to_owned());
            }
            for k in 0..n {
                let next_k = wrap_next(k, n)?;
                let next_id = self.topology.coedges[indices[next_k]].id.clone();
                self.topology.coedges[indices[k]].radial_next = next_id;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Math helpers
// ---------------------------------------------------------------------------

fn curve_endpoints(curve: Curve2d) -> Option<([f64; 2], [f64; 2])> {
    match curve {
        Curve2d::Line { start, end } => Some((start, end)),
        Curve2d::Circle { .. } | Curve2d::Ellipse { range: None, .. } => None,
        Curve2d::Arc {
            center,
            radius,
            start_rad,
            end_rad,
        } => Some((
            circle_pt2(center, radius, start_rad),
            circle_pt2(center, radius, end_rad),
        )),
        Curve2d::Ellipse {
            center,
            major,
            radii,
            range: Some([t0, t1]),
        } => Some((
            ellipse_pt2(center, major, radii, t0),
            ellipse_pt2(center, major, radii, t1),
        )),
        Curve2d::QuadBezier { p0, p2, .. } => Some((p0, p2)),
    }
}

fn circle_pt2(center: [f64; 2], radius: f64, angle: f64) -> [f64; 2] {
    let (s, c) = angle.sin_cos();
    [center[0] + radius * c, center[1] + radius * s]
}

fn ellipse_pt2(center: [f64; 2], major: [f64; 2], radii: [f64; 2], t: f64) -> [f64; 2] {
    let (s, c) = t.sin_cos();
    let minor = [-major[1], major[0]];
    [
        center[0] + radii[0] * c * major[0] + radii[1] * s * minor[0],
        center[1] + radii[0] * c * major[1] + radii[1] * s * minor[1],
    ]
}

fn wrap_arc_interval(start: f64, end: f64) -> Result<ParameterInterval, String> {
    if !(start.is_finite() && end.is_finite() && end >= start) {
        return Err("invalid periodic arc parameter interval".to_owned());
    }
    let sweep = end - start;
    if sweep > TAU + FULL_CIRCLE_RAD_TOL {
        return Err("periodic arc sweep exceeds one turn".to_owned());
    }
    let mut s = f64::rem_euclid(start, TAU);
    if s >= TAU {
        s = 0.0;
    }
    let e = s + sweep;
    ParameterInterval::new([s, e]).map_err(str::to_owned)
}

fn angle_in_range(target: f64, start: f64, end: f64) -> bool {
    let span = end - start;
    if span >= TAU - FULL_CIRCLE_RAD_TOL {
        return true;
    }
    let delta = f64::rem_euclid(target - start, TAU);
    delta <= span + ZERO_ARC_RAD_TOL
}

fn points_finite_2d(p: [f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn dist3(a: Point3, b: Point3) -> f64 {
    vec_len(vec_sub(a, b))
}

fn vec_len(v: Vector3) -> f64 {
    v.dot(v).sqrt()
}

fn vec_sub(a: Point3, b: Point3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn neg_vec(v: Vector3) -> Vector3 {
    Vector3::new(-v.x, -v.y, -v.z)
}

fn avg_points(pts: &[Point3]) -> Point3 {
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut sz = 0.0;
    for p in pts {
        sx += p.x;
        sy += p.y;
        sz += p.z;
    }
    let inv = 1.0 / (u32::try_from(pts.len()).map_or(1.0, f64::from));
    Point3::new(sx * inv, sy * inv, sz * inv)
}

fn grid_cell_i64(value: f64, cell: f64, limit: f64) -> Option<i64> {
    if !value.is_finite() || value.abs() > limit {
        return None;
    }
    truncate_f64_to_i64((value / cell).floor())
}

fn points_all_distinct(pts: &[Point3], work: &WorkBudget) -> Result<bool, String> {
    const GRID_LIMIT: f64 = 1.0e9;
    if pts.len() <= 1 {
        return Ok(true);
    }
    let all_gridable = pts.iter().all(|p| {
        grid_cell_i64(p.x, VERTEX_MATCH_TOL, GRID_LIMIT).is_some()
            && grid_cell_i64(p.y, VERTEX_MATCH_TOL, GRID_LIMIT).is_some()
            && grid_cell_i64(p.z, VERTEX_MATCH_TOL, GRID_LIMIT).is_some()
    });
    if !all_gridable {
        for i in 0..pts.len() {
            let start_j = i.checked_add(1).ok_or("point index overflow")?;
            for j in start_j..pts.len() {
                if !work.charge() {
                    return Err(
                        "work budget exhausted while checking point distinctness".to_owned()
                    );
                }
                if dist3(pts[i], pts[j]) <= VERTEX_MATCH_TOL {
                    return Ok(false);
                }
            }
        }
        return Ok(true);
    }
    let mut grid: std::collections::HashMap<(i64, i64, i64), Vec<usize>> =
        std::collections::HashMap::with_capacity(pts.len());
    for (i, &p) in pts.iter().enumerate() {
        if !work.charge() {
            return Err("work budget exhausted while checking point distinctness".to_owned());
        }
        let (Some(cx), Some(cy), Some(cz)) = (
            grid_cell_i64(p.x, VERTEX_MATCH_TOL, GRID_LIMIT),
            grid_cell_i64(p.y, VERTEX_MATCH_TOL, GRID_LIMIT),
            grid_cell_i64(p.z, VERTEX_MATCH_TOL, GRID_LIMIT),
        ) else {
            return Err("point coordinate out of distinctness grid range".to_owned());
        };
        for dx in -1_i64..=1 {
            for dy in -1_i64..=1 {
                for dz in -1_i64..=1 {
                    let (Some(gx), Some(gy), Some(gz)) =
                        (cx.checked_add(dx), cy.checked_add(dy), cz.checked_add(dz))
                    else {
                        continue;
                    };
                    if let Some(bucket) = grid.get(&(gx, gy, gz)) {
                        for &j in bucket {
                            if !work.charge() {
                                return Err(
                                    "work budget exhausted while checking point distinctness"
                                        .to_owned(),
                                );
                            }
                            if dist3(p, pts[j]) <= VERTEX_MATCH_TOL {
                                return Ok(false);
                            }
                        }
                    }
                }
            }
        }
        grid.entry((cx, cy, cz)).or_default().push(i);
    }
    Ok(true)
}

fn fit_plane_frame(pts: &[Point3]) -> Result<(Vector3, Vector3), String> {
    if pts.len() < 3 {
        return Err("fewer than three points for plane".to_owned());
    }
    let n = polygon_normal(pts)?;
    let u = unit_or_fallback(vec_sub(pts[1], pts[0]), n)?;
    Ok((n, u))
}

fn polygon_normal(pts: &[Point3]) -> Result<Vector3, String> {
    let mut nx = 0.0;
    let mut ny = 0.0;
    let mut nz = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[wrap_next(i, pts.len())?];
        nx += (a.y - b.y) * (a.z + b.z);
        ny += (a.z - b.z) * (a.x + b.x);
        nz += (a.x - b.x) * (a.y + b.y);
    }
    let v = Vector3::new(nx, ny, nz);
    let len = vec_len(v);
    if !(len > COLINEAR_CROSS_TOL && len.is_finite()) {
        return Err("degenerate polygon normal".to_owned());
    }
    Ok(Vector3::new(v.x / len, v.y / len, v.z / len))
}

fn polygon_signed_area_on_plane(pts: &[Point3], normal: Vector3) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = Vector3::new(0.0, 0.0, 0.0);
    let o = pts[0];
    for pair in pts.get(1..).unwrap_or(&[]).windows(2) {
        let c = vec_sub(pair[0], o).cross(vec_sub(pair[1], o));
        sum = Vector3::new(sum.x + c.x, sum.y + c.y, sum.z + c.z);
    }
    0.5 * sum.dot(normal)
}

fn triangle_frame(p0: Point3, p1: Point3, p2: Point3) -> Result<(Vector3, Vector3), String> {
    let edge01 = vec_sub(p1, p0);
    let edge02 = vec_sub(p2, p0);
    let cross = edge01.cross(edge02);
    let len = vec_len(cross);
    if !(len > COLINEAR_CROSS_TOL && len.is_finite()) {
        return Err("degenerate triangle face".to_owned());
    }
    let normal = Vector3::new(cross.x / len, cross.y / len, cross.z / len);
    let u_dir = unit_or_fallback(edge01, normal)?;
    Ok((normal, u_dir))
}

fn unit_or_fallback(v: Vector3, normal: Vector3) -> Result<Vector3, String> {
    let len = vec_len(v);
    if len > DEGENERATE_LEN_TOL && len.is_finite() {
        let raw = Vector3::new(v.x / len, v.y / len, v.z / len);
        let d = raw.dot(normal);
        let ortho = Vector3::new(
            raw.x - d * normal.x,
            raw.y - d * normal.y,
            raw.z - d * normal.z,
        );
        let olen = vec_len(ortho);
        if olen > DEGENERATE_LEN_TOL && olen.is_finite() {
            return Ok(Vector3::new(ortho.x / olen, ortho.y / olen, ortho.z / olen));
        }
    }
    let seed = if normal.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let c = normal.cross(seed);
    let cl = vec_len(c);
    if !(cl > DEGENERATE_LEN_TOL && cl.is_finite()) {
        return Err("cannot construct orthonormal plane axis".to_owned());
    }
    Ok(Vector3::new(c.x / cl, c.y / cl, c.z / cl))
}

fn points_coplanar(pts: &[Point3]) -> bool {
    let Ok(n) = polygon_normal(pts) else {
        return false;
    };
    let o = pts[0];
    pts.iter()
        .all(|p| vec_sub(*p, o).dot(n).abs() <= PLANAR_TOL)
}

fn quad_nonplanarity(a: Point3, b: Point3, c: Point3, d: Point3) -> f64 {
    let cr = vec_sub(b, a).cross(vec_sub(c, a));
    let len = vec_len(cr);
    if len <= COLINEAR_CROSS_TOL {
        return 0.0;
    }
    vec_sub(d, a).dot(cr).abs() / len
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curves::ShapeSegment;
    use cadmpeg_check::validate::validate_neutral;
    use cadmpeg_ir::CadIr;

    fn rect_shape(x0: f64, y0: f64, x1: f64, y1: f64) -> Shape2d {
        Shape2d {
            segments: vec![
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [x0, y0],
                        end: [x1, y0],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [x1, y0],
                        end: [x1, y1],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [x1, y1],
                        end: [x0, y1],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [x0, y1],
                        end: [x0, y0],
                    },
                    visible: true,
                },
            ],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 4,
            unverified_flags: 0,
        }
    }

    fn new_ir() -> CadIr {
        CadIr::empty()
    }

    fn assert_valid(ir: &mut CadIr) {
        ir.geometry.bodies.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.regions.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.shells.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.faces.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.loops.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.coedges.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.edges.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.vertices.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.points.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.surfaces.sort_by(|a, b| a.id.cmp(&b.id));
        ir.geometry.curves.sort_by(|a, b| a.id.cmp(&b.id));
        let mut root = cadmpeg_ir::products::ProductDefinition::root(
            crate::dialect::root_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        );
        root.bodies = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
        ir.model.product_definitions = vec![root];
        let rep = validate_neutral(ir).expect("validate_neutral");
        let errors: Vec<_> = rep
            .findings
            .iter()
            .filter(|f| f.severity == cadmpeg_ir::report::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "validation failed: {errors:#?}");
    }

    #[test]
    fn extrude_rect_negative_height_and_hole() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let work = WorkBudget::new(100_000);
        let mut ir = new_ir();
        let mut outer = rect_shape(0.0, 0.0, 10.0, 8.0);
        outer.holes.push(rect_shape(2.0, 2.0, 4.0, 6.0));
        let bid = build_extrude_one(
            &ctx,
            "t1",
            &outer,
            ExtrudeParams {
                bot: 5.0,
                top: -3.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("extrude with hole");
        let body = ir.geometry.bodies.iter().find(|b| b.id == bid).unwrap();
        assert_eq!(body.kind, BodyKind::Solid);
        let faces: Vec<_> = ir
            .geometry
            .faces
            .iter()
            .filter(|f| f.id.as_str().starts_with("vwx:t1:"))
            .collect();
        // 2 caps + 4 outer sides + 4 hole sides
        assert_eq!(faces.len(), 10);
        let cap_loops: Vec<_> = faces
            .iter()
            .filter(|f| matches!(&f.loops, FaceLoops::Classified { inner, .. } if inner.len() == 1))
            .collect();
        assert_eq!(cap_loops.len(), 2);
        assert_valid(&mut ir);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn extrude_mirrored_and_open_sheet() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let work = WorkBudget::new(100_000);
        let mut ir = new_ir();
        let mirror = Transform::from_matrix([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .expect("mirror transform");
        let bid = build_extrude_one(
            &ctx,
            "t2",
            &rect_shape(1.0, 2.0, 5.0, 4.0),
            ExtrudeParams {
                bot: 0.0,
                top: 6.0,
                placement: Some(mirror),
            },
            &work,
            &mut ir.geometry,
        )
        .expect("mirrored extrude");
        let body = ir.geometry.bodies.iter().find(|b| b.id == bid).unwrap();
        assert_eq!(body.kind, BodyKind::Solid);
        assert_eq!(body.transform, Some(mirror));

        let open = Shape2d {
            segments: vec![
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [0.0, 0.0],
                        end: [5.0, 0.0],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [5.0, 0.0],
                        end: [5.0, 4.0],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [5.0, 4.0],
                        end: [0.0, 0.0],
                    },
                    visible: true,
                },
            ],
            holes: Vec::new(),
            is_closed: false,
            point: None,
            raw_vertex_count: 4,
            unverified_flags: 0,
        };
        let sid = build_extrude_one(
            &ctx,
            "t3",
            &open,
            ExtrudeParams {
                bot: 0.0,
                top: 3.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("open extrude sheet");
        let sheet = ir.geometry.bodies.iter().find(|b| b.id == sid).unwrap();
        assert_eq!(sheet.kind, BodyKind::Sheet);
        assert_valid(&mut ir);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn extrude_circle_ellipse_bezier_and_degenerate_refusals() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let work = WorkBudget::new(100_000);
        let mut ir = new_ir();
        let circle = Shape2d {
            segments: vec![ShapeSegment {
                curve: Curve2d::Circle {
                    center: [2.0, 3.0],
                    radius: 4.0,
                },
                visible: true,
            }],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 1,
            unverified_flags: 0,
        };
        build_extrude_one(
            &ctx,
            "tc",
            &circle,
            ExtrudeParams {
                bot: 1.0,
                top: 6.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("circle extrude");
        let ellipse = Shape2d {
            segments: vec![ShapeSegment {
                curve: Curve2d::Ellipse {
                    center: [0.0, 0.0],
                    major: [1.0, 0.0],
                    radii: [5.0, 3.0],
                    range: None,
                },
                visible: true,
            }],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 1,
            unverified_flags: 0,
        };
        build_extrude_one(
            &ctx,
            "te",
            &ellipse,
            ExtrudeParams {
                bot: 0.0,
                top: 2.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("ellipse extrude");
        let bez = Shape2d {
            segments: vec![
                ShapeSegment {
                    curve: Curve2d::QuadBezier {
                        p0: [0.0, 0.0],
                        p1: [2.0, 3.0],
                        p2: [4.0, 0.0],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [4.0, 0.0],
                        end: [0.0, 0.0],
                    },
                    visible: true,
                },
            ],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 3,
            unverified_flags: 0,
        };
        build_extrude_one(
            &ctx,
            "tb",
            &bez,
            ExtrudeParams {
                bot: 0.0,
                top: 5.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("bezier extrude");
        assert_valid(&mut ir);

        assert!(build_extrude_one(
            &ctx,
            "d0",
            &rect_shape(0.0, 0.0, 1.0, 1.0),
            ExtrudeParams {
                bot: 2.0,
                top: 2.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .is_err());
        assert!(build_extrude_one(
            &ctx,
            "d1",
            &rect_shape(0.0, 0.0, 1.0, 1.0),
            ExtrudeParams {
                bot: f64::NAN,
                top: 2.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .is_err());
        ctx.finish_session().unwrap();
    }

    #[test]
    fn sweep_primitives_partial_negative_side_and_refusals() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let work = WorkBudget::new(100_000);
        let mut ir = new_ir();
        // Full-turn off-axis rectangle (2 planes + 2 cylinders).
        build_sweep_one(
            &ctx,
            "s1",
            &rect_shape(2.0, 0.0, 5.0, 4.0),
            SweepParams {
                axis_x: 0.0,
                z_offset: 1.5,
                angles_deg: [0.0, 360.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("full rect sweep");
        // Partial-turn 90-degree sweep on -X side (6 faces with end caps).
        build_sweep_one(
            &ctx,
            "s2",
            &rect_shape(-6.0, 0.0, -3.0, 4.0),
            SweepParams {
                axis_x: 0.0,
                z_offset: 0.0,
                angles_deg: [15.0, 90.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("partial negative-side sweep");
        // Axis-touching triangle (cone + plane).
        let tri = Shape2d {
            segments: vec![
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [0.0, 0.0],
                        end: [4.0, 0.0],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [4.0, 0.0],
                        end: [0.0, 5.0],
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [0.0, 5.0],
                        end: [0.0, 0.0],
                    },
                    visible: true,
                },
            ],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 3,
            unverified_flags: 0,
        };
        build_sweep_one(
            &ctx,
            "s3",
            &tri,
            SweepParams {
                axis_x: 0.0,
                z_offset: 0.0,
                angles_deg: [0.0, 360.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("axis-touching cone sweep");
        // Axis-centered semicircle -> sphere.
        let semi = Shape2d {
            segments: vec![
                ShapeSegment {
                    curve: Curve2d::Arc {
                        center: [0.0, 0.0],
                        radius: 5.0,
                        start_rad: -FRAC_PI_2,
                        end_rad: FRAC_PI_2,
                    },
                    visible: true,
                },
                ShapeSegment {
                    curve: Curve2d::Line {
                        start: [0.0, 5.0],
                        end: [0.0, -5.0],
                    },
                    visible: true,
                },
            ],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 2,
            unverified_flags: 0,
        };
        let (arc_min_x, _) = segment_x_range(semi.segments[0].curve);
        assert!(arc_min_x.abs() < 1e-9, "semicircle min_x must be 0, not -r");
        build_sweep_one(
            &ctx,
            "s4",
            &semi,
            SweepParams {
                axis_x: arc_min_x,
                z_offset: 0.0,
                angles_deg: [0.0, 360.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("sphere sweep");
        assert!(ir.geometry.surfaces.iter().any(|s| matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
        )));
        // Off-axis circle -> torus.
        let circ = Shape2d {
            segments: vec![ShapeSegment {
                curve: Curve2d::Circle {
                    center: [10.0, 0.0],
                    radius: 2.0,
                },
                visible: true,
            }],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 1,
            unverified_flags: 0,
        };
        build_sweep_one(
            &ctx,
            "s5",
            &circ,
            SweepParams {
                axis_x: 0.0,
                z_offset: 0.0,
                angles_deg: [0.0, 360.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("torus sweep");
        assert!(ir.geometry.surfaces.iter().any(|s| matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_))
        )));
        // Open line profile -> sheet body.
        let line = Shape2d {
            segments: vec![ShapeSegment {
                curve: Curve2d::Line {
                    start: [3.0, 0.0],
                    end: [3.0, 4.0],
                },
                visible: true,
            }],
            holes: Vec::new(),
            is_closed: false,
            point: None,
            raw_vertex_count: 2,
            unverified_flags: 0,
        };
        let lid = build_sweep_one(
            &ctx,
            "s6",
            &line,
            SweepParams {
                axis_x: 0.0,
                z_offset: 0.0,
                angles_deg: [0.0, 180.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("open line sweep sheet");
        assert_eq!(
            ir.geometry
                .bodies
                .iter()
                .find(|b| b.id == lid)
                .unwrap()
                .kind,
            BodyKind::Sheet
        );
        // Crossing axis is refused.
        assert!(build_sweep_one(
            &ctx,
            "s7",
            &rect_shape(-2.0, 0.0, 2.0, 4.0),
            SweepParams {
                axis_x: 0.0,
                z_offset: 0.0,
                angles_deg: [0.0, 360.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .is_err());
        assert_valid(&mut ir);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn multiple_extrude_frustum_pyramid_grid42_and_refusals() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let work = WorkBudget::new(100_000);
        let mut ir = new_ir();
        // Alternating (top_i, bot_i) pairs for a frustum.
        let frustum_grid = Grid42 {
            ppr: 4,
            rings: 2,
            points: vec![
                Point3::new(1.0, 1.0, 5.0),
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(4.0, 1.0, 5.0),
                Point3::new(6.0, 0.0, 0.0),
                Point3::new(4.0, 3.0, 5.0),
                Point3::new(6.0, 4.0, 0.0),
                Point3::new(1.0, 3.0, 5.0),
                Point3::new(0.0, 4.0, 0.0),
            ],
        };
        let shapes = vec![
            rect_shape(0.0, 0.0, 6.0, 4.0),
            rect_shape(1.0, 1.0, 4.0, 3.0),
        ];
        let fid = build_multiple_extrude(
            &ctx,
            "m1",
            &shapes,
            Some(&frustum_grid),
            None,
            &work,
            &mut ir.geometry,
        )
        .expect("frustum ok")
        .expect("frustum body");
        assert_eq!(
            ir.geometry
                .bodies
                .iter()
                .find(|b| b.id == fid)
                .unwrap()
                .kind,
            BodyKind::Solid
        );
        assert_eq!(
            ir.geometry
                .faces
                .iter()
                .filter(|f| f.id.as_str().starts_with("vwx:m1:"))
                .count(),
            6
        );
        // Pyramid: base square + apex locus.
        let locus = Shape2d {
            segments: Vec::new(),
            holes: Vec::new(),
            is_closed: false,
            point: Some([2.0, 2.0]),
            raw_vertex_count: 1,
            unverified_flags: 0,
        };
        let pyr_grid = Grid42 {
            ppr: 4,
            rings: 2,
            points: vec![
                Point3::new(2.0, 2.0, 6.0),
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(2.0, 2.0, 6.0),
                Point3::new(4.0, 0.0, 0.0),
                Point3::new(2.0, 2.0, 6.0),
                Point3::new(4.0, 4.0, 0.0),
                Point3::new(2.0, 2.0, 6.0),
                Point3::new(0.0, 4.0, 0.0),
            ],
        };
        let pid = build_multiple_extrude(
            &ctx,
            "m2",
            &[rect_shape(0.0, 0.0, 4.0, 4.0), locus],
            Some(&pyr_grid),
            None,
            &work,
            &mut ir.geometry,
        )
        .expect("pyramid ok")
        .expect("pyramid body");
        assert_eq!(
            ir.geometry
                .bodies
                .iter()
                .find(|b| b.id == pid)
                .unwrap()
                .kind,
            BodyKind::Solid
        );
        assert_eq!(
            ir.geometry
                .faces
                .iter()
                .filter(|f| f.id.as_str().starts_with("vwx:m2:"))
                .count(),
            5
        );
        // Non-planar quad is refused.
        let mut twisted = frustum_grid.clone();
        twisted.points[0] = Point3::new(1.0, 0.0, 5.5);
        twisted.points[4] = Point3::new(4.0, 3.0, 4.0);
        assert!(build_multiple_extrude(
            &ctx,
            "m3",
            &shapes,
            Some(&twisted),
            None,
            &work,
            &mut ir.geometry
        )
        .expect("non-planar quad returns Ok(None)")
        .is_none());
        // Truncated or overflowing type-42 grid parses to None safely.
        assert!(parse_grid_42(&[0_u8; 4], 0x50, false).is_none());
        let mut bad = vec![0_u8; 0x80];
        bad[0x50 + 0x1c..0x50 + 0x1e].copy_from_slice(&0xffff_u16.to_le_bytes());
        bad[0x50 + 0x1e..0x50 + 0x20].copy_from_slice(&0xffff_u16.to_le_bytes());
        assert!(parse_grid_42(&bad, 0x50, false).is_none());
        assert_valid(&mut ir);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn sweep_ellipse_quad_bezier_and_circle_normals_point_outward() {
        use cadmpeg_ir::eval::admission::EvaluationAdmission;
        use cadmpeg_ir::eval::decode::nurbs_surface_point;

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        let work = WorkBudget::new(200_000);
        let mut ir = new_ir();
        let mut seq = 0_usize;

        let check_nurbs_outward =
            |ir: &CadIr, scope: &str, expected_outward_at_mid: &dyn Fn(Point3) -> Vector3| {
                let face = ir
                    .geometry
                    .faces
                    .iter()
                    .find(|f| {
                        f.id.as_str().starts_with(&format!("vwx:{scope}:"))
                            && ir.geometry.surfaces.iter().any(|s| {
                                s.id == f.surface
                                    && matches!(
                                        s.geometry,
                                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                                    )
                            })
                    })
                    .expect("revolved NURBS face");
                let ns = ir
                    .geometry
                    .surfaces
                    .iter()
                    .find(|s| s.id == face.surface)
                    .and_then(|s| match &s.geometry {
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(ns)) => Some(ns),
                        _ => None,
                    })
                    .expect("NURBS surface");
                let u_dom = ns.u_knots().as_slice();
                let v_dom = ns.v_knots().as_slice();
                let ud = usize::try_from(ns.u_degree()).unwrap();
                let vd = usize::try_from(ns.v_degree()).unwrap();
                let u0 = u_dom[ud];
                let u1 = u_dom[u_dom.len() - ud - 1];
                let v0 = v_dom[vd];
                let v1 = v_dom[v_dom.len() - vd - 1];
                let um = 0.5 * (u0 + u1);
                let vm = 0.5 * (v0 + v1);
                let eps_u = 1.0e-5 * (u1 - u0);
                let eps_v = 1.0e-5 * (v1 - v0);
                let adm = EvaluationAdmission::Standard;
                let pm = nurbs_surface_point(adm, ns, um, vm).unwrap().get();
                let pu = nurbs_surface_point(adm, ns, um + eps_u, vm).unwrap().get();
                let pv = nurbs_surface_point(adm, ns, um, vm + eps_v).unwrap().get();
                let raw_n = vec_sub(pu, pm).cross(vec_sub(pv, pm));
                let face_n = match face.sense {
                    Sense::Forward => raw_n,
                    Sense::Reversed => neg_vec(raw_n),
                };
                let want = expected_outward_at_mid(pm);
                assert!(
                    face_n.dot(want) > 0.0,
                    "scope={scope} sense={:?} face_n={face_n:?} want={want:?}",
                    face.sense
                );
            };

        for side in [1.0_f64, -1.0_f64] {
            let cx = side * 10.0;
            for start_deg in [0.0_f64, 40.0, 90.0, 150.0, 225.0, 310.0] {
                for arc_deg in [45.0_f64, -45.0, 360.0] {
                    // Closed ellipse revolved around axis_x = 0.
                    seq += 1;
                    let scope_e = format!("ell-{seq}");
                    let ellipse = Shape2d {
                        segments: vec![ShapeSegment {
                            curve: Curve2d::Ellipse {
                                center: [cx, 0.0],
                                major: [1.0, 0.0],
                                radii: [3.0, 1.5],
                                range: None,
                            },
                            visible: true,
                        }],
                        holes: Vec::new(),
                        is_closed: true,
                        point: None,
                        raw_vertex_count: 1,
                        unverified_flags: 0,
                    };
                    build_sweep_one(
                        &ctx,
                        &scope_e,
                        &ellipse,
                        SweepParams {
                            axis_x: 0.0,
                            z_offset: 0.0,
                            angles_deg: [start_deg, arc_deg],
                            placement: None,
                        },
                        &work,
                        &mut ir.geometry,
                    )
                    .expect("ellipse sweep");
                    check_nurbs_outward(&ir, &scope_e, &|pm| {
                        let rho = pm.x.hypot(pm.z);
                        let c_rad = cx.abs();
                        let scale = if rho > 1.0e-9 { c_rad / rho } else { 0.0 };
                        Vector3::new(pm.x * (1.0 - scale), pm.y, pm.z * (1.0 - scale))
                    });

                    // Closed quadratic Bezier arch + flat chord revolved around axis_x = 0.
                    seq += 1;
                    let scope_b = format!("bez-{seq}");
                    let x0 = side * 2.0;
                    let x2 = side * 3.0;
                    let bez = Shape2d {
                        segments: vec![
                            ShapeSegment {
                                curve: Curve2d::QuadBezier {
                                    p0: [x0, 0.0],
                                    p1: [side * 2.5, 2.0],
                                    p2: [x2, 1.0],
                                },
                                visible: true,
                            },
                            ShapeSegment {
                                curve: Curve2d::Line {
                                    start: [x2, 1.0],
                                    end: [x0, 0.0],
                                },
                                visible: true,
                            },
                        ],
                        holes: Vec::new(),
                        is_closed: true,
                        point: None,
                        raw_vertex_count: 3,
                        unverified_flags: 0,
                    };
                    build_sweep_one(
                        &ctx,
                        &scope_b,
                        &bez,
                        SweepParams {
                            axis_x: 0.0,
                            z_offset: 0.0,
                            angles_deg: [start_deg, arc_deg],
                            placement: None,
                        },
                        &work,
                        &mut ir.geometry,
                    )
                    .expect("bezier sweep");
                    // Arch bulges upward (+Y) above the chord, so outward normal has positive +Y.
                    check_nurbs_outward(&ir, &scope_b, &|_pm| Vector3::new(0.0, 1.0, 0.0));
                }
            }
            // Off-axis circle on both sides of axis must keep Sense::Forward.
            seq += 1;
            let scope_c = format!("circ-{seq}");
            let circ = Shape2d {
                segments: vec![ShapeSegment {
                    curve: Curve2d::Circle {
                        center: [cx, 0.0],
                        radius: 2.0,
                    },
                    visible: true,
                }],
                holes: Vec::new(),
                is_closed: true,
                point: None,
                raw_vertex_count: 1,
                unverified_flags: 0,
            };
            build_sweep_one(
                &ctx,
                &scope_c,
                &circ,
                SweepParams {
                    axis_x: 0.0,
                    z_offset: 0.0,
                    angles_deg: [0.0, 360.0],
                    placement: None,
                },
                &work,
                &mut ir.geometry,
            )
            .expect("circle sweep");
            let cface = ir
                .geometry
                .faces
                .iter()
                .find(|f| f.id.as_str().starts_with(&format!("vwx:{scope_c}:")))
                .unwrap();
            assert_eq!(cface.sense, Sense::Forward);
        }

        // Loop-back QuadBezier (p0 == p2) must also point outward.
        let loop_bez = Shape2d {
            segments: vec![ShapeSegment {
                curve: Curve2d::QuadBezier {
                    p0: [4.0, 0.0],
                    p1: [8.0, 2.0],
                    p2: [4.0, 0.0],
                },
                visible: true,
            }],
            holes: Vec::new(),
            is_closed: false,
            point: None,
            raw_vertex_count: 3,
            unverified_flags: 0,
        };
        build_sweep_one(
            &ctx,
            "bez-open",
            &loop_bez,
            SweepParams {
                axis_x: 0.0,
                z_offset: 0.0,
                angles_deg: [20.0, 60.0],
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("open loop-back bezier sweep");

        // Sweeps reject profiles with holes cleanly.
        let mut with_hole = rect_shape(2.0, 0.0, 8.0, 6.0);
        with_hole.holes.push(rect_shape(3.0, 1.0, 5.0, 3.0));
        assert!(matches!(
            build_sweep_one(
                &ctx,
                "s-hole",
                &with_hole,
                SweepParams {
                    axis_x: 0.0,
                    z_offset: 0.0,
                    angles_deg: [0.0, 360.0],
                    placement: None,
                },
                &work,
                &mut ir.geometry,
            ),
            Err(BrepError::Malformed(_))
        ));

        // Extrude supports ellipse and quadratic Bezier holes.
        let mut ext_hole = rect_shape(-10.0, -10.0, 10.0, 10.0);
        ext_hole.holes.push(Shape2d {
            segments: vec![ShapeSegment {
                curve: Curve2d::Ellipse {
                    center: [0.0, 0.0],
                    major: [1.0, 0.0],
                    radii: [3.0, 2.0],
                    range: None,
                },
                visible: true,
            }],
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: 1,
            unverified_flags: 0,
        });
        build_extrude_one(
            &ctx,
            "ext-ell-hole",
            &ext_hole,
            ExtrudeParams {
                bot: 0.0,
                top: 4.0,
                placement: None,
            },
            &work,
            &mut ir.geometry,
        )
        .expect("extrude with ellipse hole");
        assert_valid(&mut ir);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn chain_shape_and_points_all_distinct_scale_linearly_and_charge_work() {
        // Slit C-profile with coincident opposite edges preserves sequential source order.
        let slit_pts: &[[f64; 2]] = &[
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 5.0],
            [8.0, 5.0],
            [8.0, 2.0],
            [2.0, 2.0],
            [2.0, 8.0],
            [8.0, 8.0],
            [8.0, 5.0],
            [10.0, 5.0],
            [10.0, 10.0],
            [0.0, 10.0],
        ];
        let slit_segs: Vec<ShapeSegment> = (0..slit_pts.len())
            .map(|i| ShapeSegment {
                curve: Curve2d::Line {
                    start: slit_pts[i],
                    end: slit_pts[(i + 1) % slit_pts.len()],
                },
                visible: true,
            })
            .collect();
        let slit = Shape2d {
            segments: slit_segs,
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: slit_pts.len(),
            unverified_flags: 0,
        };
        let slit_chain = chain_shape(&slit, true, &WorkBudget::new(1000)).expect("slit chains");
        assert_eq!(slit_chain.segments.len(), slit_pts.len());

        // Shuffled 20,000-segment polygon chains in linear time.
        let n = 20_000_usize;
        let nf = f64::from(u32::try_from(n).unwrap());
        let mut segs = Vec::with_capacity(n);
        for i in 0..n {
            let a0 = TAU * f64::from(u32::try_from(i).unwrap()) / nf;
            let a1 = TAU * f64::from(u32::try_from((i + 1) % n).unwrap()) / nf;
            segs.push(ShapeSegment {
                curve: Curve2d::Line {
                    start: [100.0 * a0.cos(), 100.0 * a0.sin()],
                    end: [100.0 * a1.cos(), 100.0 * a1.sin()],
                },
                visible: true,
            });
        }
        // Deterministically reorder segments to defeat sequential shortcuts.
        let mut shuffled = Vec::with_capacity(n);
        let step = 7919_usize;
        for i in 0..n {
            shuffled.push(segs[(i * step) % n]);
        }
        let shape = Shape2d {
            segments: shuffled,
            holes: Vec::new(),
            is_closed: true,
            point: None,
            raw_vertex_count: n,
            unverified_flags: 0,
        };
        let work = WorkBudget::new(200_000);
        let chained = chain_shape(&shape, true, &work).expect("20k polygon chains linearly");
        assert_eq!(chained.segments.len(), n);

        // Adversarial near-coincident segments inside one cell exhaust WorkBudget.
        let cluster_n = 2_000_usize;
        let mut cluster_segs = Vec::with_capacity(cluster_n);
        for i in 0..cluster_n {
            let t = 1.0e-6 + f64::from(u32::try_from(i).unwrap()) * 1.0e-8;
            cluster_segs.push(ShapeSegment {
                curve: Curve2d::Line {
                    start: [t, 0.0],
                    end: [t + 5.0e-9, 1.0e-6],
                },
                visible: true,
            });
        }
        let cluster = Shape2d {
            segments: cluster_segs,
            holes: Vec::new(),
            is_closed: false,
            point: None,
            raw_vertex_count: cluster_n + 1,
            unverified_flags: 0,
        };
        let tight = WorkBudget::new(5_000);
        let err = chain_shape(&cluster, false, &tight).expect_err("must hit work budget");
        assert!(err.contains("work budget"));

        // 50,000 distinct 3D points verify linearly.
        let pts_n = 50_000_usize;
        let pts: Vec<Point3> = (0..pts_n)
            .map(|i| {
                let x = f64::from(u32::try_from(i).unwrap()) * 1.0e-3;
                Point3::new(x, 0.0, 0.0)
            })
            .collect();
        let pwork = WorkBudget::new(300_000);
        assert!(points_all_distinct(&pts, &pwork).expect("50k distinct ok"));

        // Duplicate across cell boundary is detected.
        let boundary = [
            Point3::new(VERTEX_MATCH_TOL - 1.0e-9, 0.0, 0.0),
            Point3::new(VERTEX_MATCH_TOL + 1.0e-9, 0.0, 0.0),
        ];
        assert!(!points_all_distinct(&boundary, &WorkBudget::new(100)).unwrap());

        // Non-gridable huge points still charge work budget.
        let huge: Vec<Point3> = (0..20)
            .map(|i| {
                Point3::new(
                    1.0e12 + f64::from(u32::try_from(i).unwrap()) * 100.0,
                    0.0,
                    0.0,
                )
            })
            .collect();
        assert!(points_all_distinct(&huge, &WorkBudget::new(5))
            .expect_err("must charge work budget")
            .contains("work budget"));
    }

    #[test]
    fn brep_builder_charges_decode_context_entities() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_entities = 10;
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let work = WorkBudget::new(10_000);
        let mut ir = new_ir();
        assert!(matches!(
            build_extrude_one(
                &ctx,
                "cap-e",
                &rect_shape(0.0, 0.0, 4.0, 4.0),
                ExtrudeParams {
                    bot: 0.0,
                    top: 5.0,
                    placement: None,
                },
                &work,
                &mut ir.geometry,
            ),
            Err(BrepError::Policy(_))
        ));
        assert!(matches!(
            build_sweep_one(
                &ctx,
                "cap-s",
                &rect_shape(2.0, 0.0, 5.0, 4.0),
                SweepParams {
                    axis_x: 0.0,
                    z_offset: 0.0,
                    angles_deg: [0.0, 360.0],
                    placement: None,
                },
                &work,
                &mut ir.geometry,
            ),
            Err(BrepError::Policy(_))
        ));
        let frustum_grid = Grid42 {
            ppr: 4,
            rings: 2,
            points: vec![
                Point3::new(1.0, 1.0, 5.0),
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(4.0, 1.0, 5.0),
                Point3::new(6.0, 0.0, 0.0),
                Point3::new(4.0, 3.0, 5.0),
                Point3::new(6.0, 4.0, 0.0),
                Point3::new(1.0, 3.0, 5.0),
                Point3::new(0.0, 4.0, 0.0),
            ],
        };
        let shapes = vec![
            rect_shape(0.0, 0.0, 6.0, 4.0),
            rect_shape(1.0, 1.0, 4.0, 3.0),
        ];
        assert!(matches!(
            build_multiple_extrude(
                &ctx,
                "cap-m",
                &shapes,
                Some(&frustum_grid),
                None,
                &work,
                &mut ir.geometry,
            ),
            Err(BrepError::Policy(_))
        ));
    }
}
