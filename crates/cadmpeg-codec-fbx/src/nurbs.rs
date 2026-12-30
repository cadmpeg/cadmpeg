// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX `NurbsCurve` and `NurbsSurface` exact geometry parsing and
//! CADIR wire/sheet `Body` lowering.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, FaceId, PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::CadIr;

use crate::ast::{FbxNode, FbxProperty};
use crate::loss::FbxLossCode;

/// Maximum number of control points accepted in a single FBX NURBS curve or surface.
// resource-cap: MAX_NURBS_CONTROL_POINTS = 2
const MAX_NURBS_CONTROL_POINTS: usize = 65_536;

/// Tolerance for checking clamped endpoint knot multiplicity and closed curve endpoints.
const KNOT_CLAMP_EPS: f64 = 1e-9;

/// Tolerance for checking whether a curve's weights are all unit polynomial weights.
const UNIT_WEIGHT_EPS: f64 = 1e-12;

/// Parsed exact FBX `NurbsCurve` or `NurbsSurface` geometry.
#[derive(Debug, Clone)]
pub(crate) enum FbxNurbsGeometry {
    Curve {
        fbx_id: i64,
        name: String,
        order: usize,
        knots: Vec<f64>,
        /// Homogeneous control points `(x, y, z, w)`.
        points: Vec<[f64; 4]>,
        closed: bool,
    },
    Surface {
        fbx_id: i64,
        name: String,
        order_u: usize,
        order_v: usize,
        knots_u: Vec<f64>,
        knots_v: Vec<f64>,
        /// Homogeneous control points `(x, y, z, w)` with U varying fastest (`v * nu + u`).
        points: Vec<[f64; 4]>,
    },
}

impl FbxNurbsGeometry {
    pub(crate) fn fbx_id(&self) -> i64 {
        match self {
            Self::Curve { fbx_id, .. } | Self::Surface { fbx_id, .. } => *fbx_id,
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Curve { name, .. } | Self::Surface { name, .. } => name.as_str(),
        }
    }
}

fn read_form_str(node: &FbxNode, name: &str) -> Option<String> {
    node.child(name)
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
}

fn read_order(node: &FbxNode, name: &str) -> Option<usize> {
    let raw = node
        .child(name)
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_i64)?;
    let order = usize::try_from(raw).ok()?;
    (order >= 2).then_some(order)
}

fn read_homogeneous_points(node: &FbxNode) -> Option<Vec<[f64; 4]>> {
    let raw = node.child("Points")?.extract_f64_values()?;
    if raw.is_empty() || !raw.len().is_multiple_of(4) {
        return None;
    }
    let count = raw.len() / 4;
    if count > MAX_NURBS_CONTROL_POINTS {
        return None;
    }
    let points = raw
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect::<Vec<_>>();
    Some(points)
}

fn is_clamped_knots(knots: &[f64], order: usize, count: usize) -> bool {
    let Some(expected_len) = count.checked_add(order) else {
        return false;
    };
    if knots.len() != expected_len || order < 2 || count < order {
        return false;
    }
    if knots.iter().any(|k| !k.is_finite()) {
        return false;
    }
    if knots.windows(2).any(|w| w[1] < w[0]) {
        return false;
    }
    let Some(first) = knots.first().copied() else {
        return false;
    };
    let Some(last) = knots.last().copied() else {
        return false;
    };
    let start_clamped = knots[..order]
        .iter()
        .all(|&k| (k - first).abs() <= KNOT_CLAMP_EPS);
    let Some(tail_start) = knots.len().checked_sub(order) else {
        return false;
    };
    let end_clamped = knots[tail_start..]
        .iter()
        .all(|&k| (k - last).abs() <= KNOT_CLAMP_EPS);
    let Some(degree) = order.checked_sub(1) else {
        return false;
    };
    let domain_ok = knots[count] > knots[degree];
    start_clamped && end_clamped && domain_ok
}

fn is_supported_form(form: Option<&str>) -> bool {
    matches!(form, None | Some("open" | "closed" | ""))
}

/// Attempts to parse an FBX `NurbsCurve` node. Returns `None` for periodic,
/// invalid, or non-clamped curves (caller emits `fbx/geometry.nurbs-subd-not-transferred`).
pub(crate) fn parse_nurbs_curve(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
) -> Option<FbxNurbsGeometry> {
    let form = read_form_str(node, "Form");
    if !is_supported_form(form.as_deref()) {
        return None;
    }
    let closed = matches!(form.as_deref(), Some("closed"));
    let order = read_order(node, "Order")?;
    let knots = node.child("KnotVector")?.extract_f64_values()?;
    let points = read_homogeneous_points(node)?;
    if !is_clamped_knots(&knots, order, points.len()) {
        return None;
    }
    if points
        .iter()
        .any(|p| !p.iter().all(|c| c.is_finite()) || p[3] <= 0.0)
    {
        return None;
    }
    Some(FbxNurbsGeometry::Curve {
        fbx_id,
        name,
        order,
        knots,
        points,
        closed,
    })
}

/// Attempts to parse an FBX `NurbsSurface` node. Returns `None` for periodic,
/// invalid, or non-clamped surfaces (caller emits `fbx/geometry.nurbs-subd-not-transferred`).
pub(crate) fn parse_nurbs_surface(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
) -> Option<FbxNurbsGeometry> {
    let form_u = read_form_str(node, "FormU");
    let form_v = read_form_str(node, "FormV");
    if !is_supported_form(form_u.as_deref()) || !is_supported_form(form_v.as_deref()) {
        return None;
    }
    let order_u = read_order(node, "OrderU")?;
    let order_v = read_order(node, "OrderV")?;
    let knots_u = node.child("KnotVectorU")?.extract_f64_values()?;
    let knots_v = node.child("KnotVectorV")?.extract_f64_values()?;
    let points = read_homogeneous_points(node)?;

    let nu = knots_u.len().checked_sub(order_u)?;
    let nv = knots_v.len().checked_sub(order_v)?;
    if nu.checked_mul(nv) != Some(points.len()) {
        return None;
    }
    if !is_clamped_knots(&knots_u, order_u, nu) || !is_clamped_knots(&knots_v, order_v, nv) {
        return None;
    }
    if points
        .iter()
        .any(|p| !p.iter().all(|c| c.is_finite()) || p[3] <= 0.0)
    {
        return None;
    }

    Some(FbxNurbsGeometry::Surface {
        fbx_id,
        name,
        order_u,
        order_v,
        knots_u,
        knots_v,
        points,
    })
}

fn apply_affine(rows: Option<&[[f64; 4]; 3]>, pt: [f64; 3]) -> [f64; 3] {
    match rows {
        Some(m) => [
            m[0][0] * pt[0] + m[0][1] * pt[1] + m[0][2] * pt[2] + m[0][3],
            m[1][0] * pt[0] + m[1][1] * pt[1] + m[1][2] * pt[2] + m[1][3],
            m[2][0] * pt[0] + m[2][1] * pt[1] + m[2][2] * pt[2] + m[2][3],
        ],
        None => pt,
    }
}

/// Shared placement context for lowering a parsed FBX NURBS geometry.
pub(crate) struct NurbsEmitEnv<'a> {
    pub(crate) nurbs_idx: usize,
    pub(crate) scale_to_mm: f64,
    pub(crate) geom_offset_rows: Option<&'a [[f64; 4]; 3]>,
}

/// Lowers one parsed exact FBX NURBS curve or surface into CADIR wire/sheet
/// geometry and attaches the resulting [`BodyId`] to `owner_def`.
pub(crate) fn emit_nurbs_body(
    ctx: &DecodeContext<'_>,
    geom: &FbxNurbsGeometry,
    env: &NurbsEmitEnv<'_>,
    owner_def: &mut ProductDefinition,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    match geom {
        FbxNurbsGeometry::Curve { .. } => emit_curve_body(ctx, geom, env, owner_def, ir, losses),
        FbxNurbsGeometry::Surface { .. } => {
            emit_surface_body(ctx, geom, env, owner_def, ir, losses)
        }
    }
}

fn emit_curve_body(
    ctx: &DecodeContext<'_>,
    geom: &FbxNurbsGeometry,
    env: &NurbsEmitEnv<'_>,
    owner_def: &mut ProductDefinition,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let FbxNurbsGeometry::Curve {
        fbx_id,
        name,
        order,
        knots,
        points,
        closed,
    } = geom
    else {
        return Ok(());
    };
    let fbx_id = *fbx_id;
    let order = *order;
    let closed = *closed;
    let nurbs_idx = env.nurbs_idx;
    let scale_to_mm = env.scale_to_mm;
    let geom_offset_rows = env.geom_offset_rows;
    let Some(degree_usize) = order.checked_sub(1) else {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX NurbsCurve `{name}` (id {fbx_id}) has invalid order {order}"
        )));
        return Ok(());
    };
    let Ok(degree) = u32::try_from(degree_usize) else {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX NurbsCurve `{name}` (id {fbx_id}) degree exceeds u32"
        )));
        return Ok(());
    };

    let mut ctrl_pts = Vec::with_capacity(points.len());
    let mut weights = Vec::with_capacity(points.len());
    let mut has_non_unit_weight = false;
    for &[x, y, z, w] in points {
        let scaled = [x * scale_to_mm, y * scale_to_mm, z * scale_to_mm];
        let [tx, ty, tz] = apply_affine(geom_offset_rows, scaled);
        if !tx.is_finite() || !ty.is_finite() || !tz.is_finite() || !w.is_finite() || w <= 0.0 {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX NurbsCurve `{name}` (id {fbx_id}) contains non-finite coordinate or non-positive weight"
            )));
            return Ok(());
        }
        if (w - 1.0).abs() > UNIT_WEIGHT_EPS {
            has_non_unit_weight = true;
        }
        ctrl_pts.push(Point3::new(tx, ty, tz));
        weights.push(w);
    }

    let weight_lane = has_non_unit_weight.then_some(weights);
    let nurbs = match NurbsCurve::from_lanes(degree, knots.clone(), ctrl_pts, weight_lane, false) {
        Ok(curve) => curve,
        Err(err) => {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX NurbsCurve `{name}` (id {fbx_id}) rejected: {err}"
            )));
            return Ok(());
        }
    };

    let t0 = knots[degree_usize];
    let t1 = knots[points.len()];
    let Some(first_pt) = nurbs.pole_rows().point_at(0) else {
        return Ok(());
    };
    let Some(last_idx) = nurbs.pole_rows().count().checked_sub(1) else {
        return Ok(());
    };
    let Some(last_pt) = nurbs.pole_rows().point_at(last_idx) else {
        return Ok(());
    };
    let endpoints_coincident = first_pt.get().distance(last_pt.get()) <= KNOT_CLAMP_EPS;
    let treat_closed = closed && endpoints_coincident;

    let curve_id = CurveId::mint(format!("fbx:geometry:curve#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx curve id: {err}")))?;
    let edge_id = EdgeId::mint(format!("fbx:geometry:edge#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx edge id: {err}")))?;
    let p0_id = PointId::mint(format!("fbx:geometry:point#nurbs-{nurbs_idx}-0"))
        .map_err(|err| CodecError::malformed(format_args!("fbx point id: {err}")))?;
    let v0_id = VertexId::mint(format!("fbx:geometry:vertex#nurbs-{nurbs_idx}-0"))
        .map_err(|err| CodecError::malformed(format_args!("fbx vertex id: {err}")))?;
    let body_id = BodyId::mint(format!("fbx:geometry:body#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx body id: {err}")))?;
    let region_id = RegionId::mint(format!("fbx:geometry:region#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx region id: {err}")))?;
    let shell_id = ShellId::mint(format!("fbx:geometry:shell#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx shell id: {err}")))?;

    let ends = if treat_closed {
        ctx.charge_entities(4, "FBX closed NURBS curve")?;
        ir.geometry
            .points
            .push(Point::new(p0_id.clone(), first_pt, None));
        ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));
        EdgeEnds::new(v0_id.clone(), v0_id)
    } else {
        let p1_id = PointId::mint(format!("fbx:geometry:point#nurbs-{nurbs_idx}-1"))
            .map_err(|err| CodecError::malformed(format_args!("fbx point id: {err}")))?;
        let v1_id = VertexId::mint(format!("fbx:geometry:vertex#nurbs-{nurbs_idx}-1"))
            .map_err(|err| CodecError::malformed(format_args!("fbx vertex id: {err}")))?;
        ctx.charge_entities(6, "FBX open NURBS curve")?;
        ir.geometry
            .points
            .push(Point::new(p0_id.clone(), first_pt, None));
        ir.geometry
            .points
            .push(Point::new(p1_id.clone(), last_pt, None));
        ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));
        ir.geometry.vertices.push(Vertex::new(v1_id.clone(), p1_id));
        EdgeEnds::new(v0_id, v1_id)
    };

    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
    ));
    let mut edge = Edge::new(
        edge_id.clone(),
        EdgeCarrier::new(Some(curve_id), Some([t0, t1])).map_err(CodecError::malformed)?,
    );
    edge.ends = Some(ends);
    ir.geometry.edges.push(edge);

    ctx.charge_entities(3, "FBX NURBS wire body")?;
    let wire_ids = WireBodyIds {
        body: body_id.clone(),
        region: region_id,
        shell: shell_id,
    };
    if let Some(body) = ir
        .geometry
        .push_wire_body(wire_ids, vec![edge_id], Vec::new())
    {
        if !name.trim().is_empty() {
            body.name = Some(name.to_owned());
        }
    }
    owner_def.bodies.push(body_id);
    Ok(())
}

fn emit_surface_body(
    ctx: &DecodeContext<'_>,
    geom: &FbxNurbsGeometry,
    env: &NurbsEmitEnv<'_>,
    owner_def: &mut ProductDefinition,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let FbxNurbsGeometry::Surface {
        fbx_id,
        name,
        order_u,
        order_v,
        knots_u,
        knots_v,
        points,
    } = geom
    else {
        return Ok(());
    };
    let fbx_id = *fbx_id;
    let order_u = *order_u;
    let order_v = *order_v;
    let nurbs_idx = env.nurbs_idx;
    let scale_to_mm = env.scale_to_mm;
    let geom_offset_rows = env.geom_offset_rows;
    let (Some(deg_u_usize), Some(deg_v_usize)) = (order_u.checked_sub(1), order_v.checked_sub(1))
    else {
        return Ok(());
    };
    let (Ok(deg_u), Ok(deg_v)) = (u32::try_from(deg_u_usize), u32::try_from(deg_v_usize)) else {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX NurbsSurface `{name}` (id {fbx_id}) degree exceeds u32"
        )));
        return Ok(());
    };
    let (Some(nu), Some(nv)) = (
        knots_u.len().checked_sub(order_u),
        knots_v.len().checked_sub(order_v),
    ) else {
        return Ok(());
    };

    // FBX stores NurbsSurface control points with U varying fastest (v * nu + u);
    // CADIR expects outer index U and inner index V (grid[u][v]).
    let mut grid_pts: Vec<Vec<FinitePoint3>> = Vec::with_capacity(nu);
    let mut grid_weights: Vec<Vec<f64>> = Vec::with_capacity(nu);
    let mut has_non_unit_weight = false;

    for u in 0..nu {
        let mut col_pts = Vec::with_capacity(nv);
        let mut col_w = Vec::with_capacity(nv);
        for v in 0..nv {
            let Some(flat_idx) = v.checked_mul(nu).and_then(|base| base.checked_add(u)) else {
                return Ok(());
            };
            let Some(&[x, y, z, w]) = points.get(flat_idx) else {
                return Ok(());
            };
            let scaled = [x * scale_to_mm, y * scale_to_mm, z * scale_to_mm];
            let [tx, ty, tz] = apply_affine(geom_offset_rows, scaled);
            let Some(fp) = FinitePoint3::new(Point3::new(tx, ty, tz)) else {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX NurbsSurface `{name}` (id {fbx_id}) contains non-finite control point"
                )));
                return Ok(());
            };
            if !w.is_finite() || w <= 0.0 {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX NurbsSurface `{name}` (id {fbx_id}) contains non-positive weight"
                )));
                return Ok(());
            }
            if (w - 1.0).abs() > UNIT_WEIGHT_EPS {
                has_non_unit_weight = true;
            }
            col_pts.push(fp);
            col_w.push(w);
        }
        grid_pts.push(col_pts);
        grid_weights.push(col_w);
    }

    let lanes = NurbsSurfaceLanes::new(grid_pts, has_non_unit_weight.then_some(grid_weights));
    let u_axis = NurbsSurfaceAxis::new(deg_u, knots_u.clone(), false);
    let v_axis = NurbsSurfaceAxis::new(deg_v, knots_v.clone(), false);
    let nurbs = match NurbsSurface::from_lanes(u_axis, v_axis, lanes, false) {
        Ok(surf) => surf,
        Err(err) => {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX NurbsSurface `{name}` (id {fbx_id}) rejected: {err}"
            )));
            return Ok(());
        }
    };

    let surf_id = SurfaceId::mint(format!("fbx:geometry:surface#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx surface id: {err}")))?;
    let face_id = FaceId::mint(format!("fbx:geometry:face#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx face id: {err}")))?;
    let body_id = BodyId::mint(format!("fbx:geometry:body#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx body id: {err}")))?;
    let region_id = RegionId::mint(format!("fbx:geometry:region#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx region id: {err}")))?;
    let shell_id = ShellId::mint(format!("fbx:geometry:shell#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx shell id: {err}")))?;

    ctx.charge_entities(5, "FBX NURBS sheet body")?;
    ir.geometry.surfaces.push(Surface::new(
        surf_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
    ));
    let mut face = Face::new(
        face_id,
        shell_id.clone(),
        surf_id,
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    );
    if !name.trim().is_empty() {
        face.name = Some(name.to_owned());
    }
    ir.geometry.faces.push(face);
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    let mut body = Body::new(body_id.clone(), BodyKind::Sheet);
    if !name.trim().is_empty() {
        body.name = Some(name.to_owned());
    }
    ir.geometry.bodies.push(body);
    owner_def.bodies.push(body_id);
    Ok(())
}
