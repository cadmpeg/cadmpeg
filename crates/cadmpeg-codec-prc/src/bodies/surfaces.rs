// SPDX-License-Identifier: Apache-2.0
//! Lowering of normalized PRC surfaces into CADIR surface carriers.

use std::collections::HashSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::decode::nurbs_curve_point_at;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::blends::{
    BlendCrossSection, BlendRadiusLaw, BlendSupport, RollingBallJetDerivative, RollingBallJetSite,
    RollingBallJetStation, RollingBallJetStations,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::placement::placed_surface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    BlendSurfacePayload, ExtrusionSurfaceConstruction, ParallelOffsetSurfaceConstruction,
    RevolutionSurfaceConstruction, SumSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    PlacedSurface, ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};

use crate::space::cross;

use super::curves::CurveLowerer;
use super::input::{
    Affine3, BallRadius, BodyLoss, CurveInput, CurveInputKind, SurfaceInput, SurfaceInputKind,
    UvParam, RADIUS_TOLERANCE,
};
use super::math::index_sum;
use super::math::{
    apply_affine2, apply_affine3_point, apply_affine3_vector, carrier_reverses_normal,
    cone_origin_shift, dist3, implicit_uv_map, is_domain_sentinel, is_identity_affine3, normalize3,
    scale_affine3_translation, scale_point3, to_ir_transform, TURN_TOLERANCE,
};

// resource-cap: MAX_SURFACE_DEPTH = 1
pub(super) const MAX_SURFACE_DEPTH: usize = 32;

/// Largest entry difference at which a placement is the identity.
const IDENTITY_TOLERANCE: f64 = 1.0e-12;

/// The distance from the spine to the origin curve of a `SURF_Blend01`, where
/// it is the same at every knot of the spine. The two splines share their knots;
/// between knots each only approximates its curve.
fn ball_radius(
    ctx: &DecodeContext<'_>,
    curves: &[CurveInput],
    spine: usize,
    origin: usize,
) -> Result<Option<f64>, CodecError> {
    let spline = |index: usize| {
        let curve = curves.get(index).filter(|c| c.transform.is_none())?;
        let CurveInputKind::Nurbs {
            degree,
            knots,
            poles,
            weights,
            closed,
        } = &curve.kind
        else {
            return None;
        };
        let poles = poles
            .iter()
            .map(|p| Point3::new(p[0], p[1], p[2]))
            .collect();
        let nurbs =
            NurbsCurve::from_lanes(*degree, knots.clone(), poles, weights.clone(), *closed).ok()?;
        Some((
            nurbs,
            degree,
            knots,
            curve.param.map(|p| [p.coeff_a, p.coeff_b]),
        ))
    };
    let (Some((spine, degree, knots, map)), Some((origin, degree_o, knots_o, map_o))) =
        (spline(spine), spline(origin))
    else {
        return Ok(None);
    };
    if degree != degree_o || knots != knots_o || map != map_o {
        return Ok(None);
    }
    let Some(domain) = usize::try_from(*degree).ok().and_then(|order| {
        let end = knots.len().checked_sub(order)?;
        knots.get(order..end)
    }) else {
        return Ok(None);
    };
    let mut radius: Option<f64> = None;
    let mut last = None;
    for &knot in domain {
        if last.replace(knot) == Some(knot) {
            continue;
        }
        let a = finite_or_refusal(nurbs_curve_point_at(ctx, &spine, knot))?;
        let b = finite_or_refusal(nurbs_curve_point_at(ctx, &origin, knot))?;
        let (Some(a), Some(b)) = (a, b) else {
            return Ok(None);
        };
        let (a, b) = (a.get(), b.get());
        let distance = dist3([a.x, a.y, a.z], [b.x, b.y, b.z]);
        let first = *radius.get_or_insert(distance);
        if (distance - first).abs() > RADIUS_TOLERANCE * first {
            return Ok(None);
        }
    }
    Ok(radius.filter(|r| *r > 0.0))
}

/// Arena sink for lowered surfaces and procedural surfaces.
pub(crate) struct SurfaceLowerer<'a> {
    pub(crate) stream_index: usize,
    pub(crate) fs_index: usize,
    pub(crate) ctx_index: usize,
    pub(crate) body_index: usize,
    pub(crate) id_prefix: &'a str,
    pub(crate) scale: f64,
    pub(crate) surfaces_in: &'a [SurfaceInput],
    pub(crate) surfaces_out: &'a mut Vec<Surface>,
    pub(crate) proc_surfaces_out: &'a mut Vec<ProceduralSurface>,
    pub(crate) surface_ids: Vec<Option<SurfaceId>>,
    pub(crate) visiting: HashSet<usize>,
    pub(crate) next_proc_idx: usize,
    pub(crate) losses: &'a mut Vec<BodyLoss>,
}

impl SurfaceLowerer<'_> {
    fn mint_surface_id(&self, idx: usize) -> Result<SurfaceId, CodecError> {
        crate::ids::surface_id(
            self.stream_index,
            self.fs_index,
            self.ctx_index,
            &format!("b{}-surf{idx}", self.body_index),
        )
    }

    fn mint_proc_surface_id(&mut self) -> Result<ProceduralSurfaceId, CodecError> {
        let idx = self.next_proc_idx;
        self.next_proc_idx = index_sum(idx, 1)?;
        ProceduralSurfaceId::mint(format!(
            "prc:model:procedural-surface#{}-psurf{idx}",
            self.id_prefix
        ))
        .map_err(|e| CodecError::malformed(format_args!("prc procedural surface id: {e}")))
    }

    fn push_solved(
        &mut self,
        idx: usize,
        geometry: SolvedSurfaceGeometry,
    ) -> Result<SurfaceId, CodecError> {
        let id = self.mint_surface_id(idx)?;
        self.surfaces_out
            .push(Surface::new(id.clone(), SurfaceGeometry::Solved(geometry)));
        if let Some(slot) = self.surface_ids.get_mut(idx) {
            *slot = Some(id.clone());
        }
        Ok(id)
    }

    fn push_procedural(
        &mut self,
        idx: usize,
        def: ProceduralSurfaceDefinition,
    ) -> Result<SurfaceId, CodecError> {
        let id = self.mint_surface_id(idx)?;
        let proc_id = self.mint_proc_surface_id()?;
        self.proc_surfaces_out
            .push(ProceduralSurface::new(proc_id.clone(), def, None));
        self.surfaces_out.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Procedural {
                construction: proc_id,
                cache: None,
            },
        ));
        if let Some(slot) = self.surface_ids.get_mut(idx) {
            *slot = Some(id.clone());
        }
        Ok(id)
    }

    /// Adds the surface `def` under the placement `affine`.
    fn push_placed_procedural(
        &mut self,
        idx: usize,
        def: ProceduralSurfaceDefinition,
        affine: Option<Affine3>,
    ) -> Result<SurfaceId, CodecError> {
        let Some(affine) = affine.filter(|a| !is_identity_affine3(*a, IDENTITY_TOLERANCE)) else {
            return self.push_procedural(idx, def);
        };
        let Some(transform) = to_ir_transform(scale_affine3_translation(affine, self.scale)) else {
            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                "surface #{idx} has a non-finite placement"
            )));
            return self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None });
        };
        let source = crate::ids::surface_id(
            self.stream_index,
            self.fs_index,
            self.ctx_index,
            &format!("b{}-surf{idx}-base", self.body_index),
        )?;
        let source_construction = self.mint_proc_surface_id()?;
        self.proc_surfaces_out.push(ProceduralSurface::new(
            source_construction.clone(),
            def,
            None,
        ));
        self.surfaces_out.push(Surface::new(
            source.clone(),
            SurfaceGeometry::Procedural {
                construction: source_construction,
                cache: None,
            },
        ));
        self.push_procedural(
            idx,
            ProceduralSurfaceDefinition::Replica { source, transform },
        )
    }

    fn wrap_transform(
        &mut self,
        base: SolvedSurfaceGeometry,
        affine: Option<Affine3>,
        label: &str,
    ) -> SolvedSurfaceGeometry {
        let Some(raw) = affine else {
            return base;
        };
        let scaled = scale_affine3_translation(raw, self.scale);
        let Some(tx) = to_ir_transform(scaled) else {
            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                "{label} transform contains non-finite coefficients"
            )));
            return base;
        };
        if let Some(folded) = placed_surface(tx, &base) {
            return folded;
        }
        match PlacedSurface::try_new(Box::new(base), tx) {
            Ok(placed) => SolvedSurfaceGeometry::Transformed(placed),
            Err(err) => {
                self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                    "{label} placement exceeds nesting limit: {err}"
                )));
                SolvedSurfaceGeometry::Unknown { record: None }
            }
        }
    }

    /// The angles a surface of revolution covers: the implicit `u` of its
    /// declared domain, or one turn where the domain states no finite arc.
    fn turn_interval(uv: Option<UvParam>) -> [f64; 2] {
        let turn = [0.0, std::f64::consts::TAU];
        let Some(domain) = uv.map(|uv| uv.domain) else {
            return turn;
        };
        if domain.iter().flatten().any(|v| is_domain_sentinel(*v)) {
            return turn;
        }
        let map = implicit_uv_map(uv);
        let [a, b] = domain.map(|corner| apply_affine2(map, corner).u);
        let (low, high) = (a.min(b), a.max(b));
        if low < high && high - low <= std::f64::consts::TAU + TURN_TOLERANCE {
            [low, high]
        } else {
            turn
        }
    }

    /// Lowers surface `idx` into CADIR once, returning its `SurfaceId`.
    pub(crate) fn lower_surface(
        &mut self,
        ctx: &DecodeContext<'_>,
        idx: usize,
        curves: &mut CurveLowerer<'_>,
        depth: usize,
    ) -> Result<Option<SurfaceId>, CodecError> {
        if depth > MAX_SURFACE_DEPTH {
            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                "surface #{idx} exceeds nesting limit {MAX_SURFACE_DEPTH}"
            )));
            return Ok(None);
        }
        if let Some(Some(existing)) = self.surface_ids.get(idx) {
            return Ok(Some(existing.clone()));
        }
        let Some(input) = self.surfaces_in.get(idx) else {
            return Ok(None);
        };
        if !self.visiting.insert(idx) {
            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                "cyclic surface reference at #{idx}"
            )));
            return Ok(None);
        }
        ctx.charge_entities(1, "prc brep surface")?;
        let res = self.lower_surface_inner(ctx, idx, input, curves, depth);
        self.visiting.remove(&idx);
        res
    }

    fn lower_surface_inner(
        &mut self,
        ctx: &DecodeContext<'_>,
        idx: usize,
        input: &SurfaceInput,
        curves: &mut CurveLowerer<'_>,
        depth: usize,
    ) -> Result<Option<SurfaceId>, CodecError> {
        let s = self.scale;
        let id = match &input.kind {
            SurfaceInputKind::Plane => {
                let Ok(plane) = PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                ) else {
                    return Ok(None);
                };
                let geom = self.wrap_transform(
                    SolvedSurfaceGeometry::Plane(plane),
                    input.transform,
                    "SURF_Plane",
                );
                self.push_solved(idx, geom)?
            }
            SurfaceInputKind::Cylinder { radius } => {
                match CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius.abs() * s,
                ) {
                    Ok(cyl) => {
                        let geom = self.wrap_transform(
                            SolvedSurfaceGeometry::Cylinder(cyl),
                            input.transform,
                            "SURF_Cylinder",
                        );
                        self.push_solved(idx, geom)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "SURF_Cylinder #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                    }
                }
            }
            SurfaceInputKind::Cone {
                radius_at_origin,
                semi_angle,
            } => {
                let r = *radius_at_origin * s;
                let z_shift = cone_origin_shift(r, *semi_angle);
                let r_adj = r.max(0.0);
                match ConeSurface::try_new(
                    Point3::new(0.0, 0.0, z_shift),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    r_adj,
                    1.0,
                    *semi_angle,
                ) {
                    Ok(cone) => {
                        let geom = self.wrap_transform(
                            SolvedSurfaceGeometry::Cone(cone),
                            input.transform,
                            "SURF_Cone",
                        );
                        self.push_solved(idx, geom)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "SURF_Cone #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                    }
                }
            }
            SurfaceInputKind::Sphere { radius } => {
                match SphereSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    *radius * s,
                ) {
                    Ok(sphere) => {
                        let geom = self.wrap_transform(
                            SolvedSurfaceGeometry::Sphere(sphere),
                            input.transform,
                            "SURF_Sphere",
                        );
                        self.push_solved(idx, geom)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "SURF_Sphere #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                    }
                }
            }
            SurfaceInputKind::Torus {
                major_radius,
                minor_radius,
            } => {
                match TorusSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    major_radius.abs() * s,
                    *minor_radius * s,
                ) {
                    Ok(torus) => {
                        let geom = self.wrap_transform(
                            SolvedSurfaceGeometry::Torus(torus),
                            input.transform,
                            "SURF_Torus",
                        );
                        self.push_solved(idx, geom)?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "SURF_Torus #{idx}: {err}"
                        )));
                        self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                    }
                }
            }
            SurfaceInputKind::Nurbs {
                degree_u,
                degree_v,
                knots_u,
                knots_v,
                poles_u_major,
                weights,
                closed_u,
                closed_v,
            } => {
                let poles_along = |knots: &[f64], degree: u32| {
                    usize::try_from(degree)
                        .ok()
                        .and_then(|degree| degree.checked_add(1))
                        .and_then(|order| knots.len().checked_sub(order))
                        .unwrap_or(0)
                };
                let nu = poles_along(knots_u, *degree_u);
                let nv = poles_along(knots_v, *degree_v);
                let expected = nu.checked_mul(nv);
                if expected != Some(poles_u_major.len()) || nu == 0 || nv == 0 {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_NURBS #{idx} pole count mismatch ({} vs {nu}x{nv})",
                        poles_u_major.len()
                    )));
                    self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                } else {
                    let rows: Vec<Vec<Point3>> = poles_u_major
                        .chunks_exact(nv)
                        .map(|row| {
                            row.iter()
                                .map(|p| Point3::new(p[0] * s, p[1] * s, p[2] * s))
                                .collect()
                        })
                        .collect();
                    let w_rows = weights
                        .as_ref()
                        .filter(|ws| ws.len() == poles_u_major.len())
                        .map(|ws| ws.chunks_exact(nv).map(<[_]>::to_vec).collect());
                    match NurbsPoleGrid::from_lanes(rows, w_rows).and_then(|grid| {
                        NurbsSurface::new(
                            NurbsSurfaceAxis::new(*degree_u, knots_u.clone(), *closed_u),
                            NurbsSurfaceAxis::new(*degree_v, knots_v.clone(), *closed_v),
                            grid,
                            false,
                        )
                    }) {
                        Ok(nurbs) => {
                            let geom = self.wrap_transform(
                                SolvedSurfaceGeometry::Nurbs(nurbs),
                                input.transform,
                                "SURF_NURBS",
                            );
                            self.push_solved(idx, geom)?
                        }
                        Err(err) => {
                            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                                "SURF_NURBS #{idx}: {err}"
                            )));
                            self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                        }
                    }
                }
            }
            SurfaceInputKind::Extrusion {
                base_curve,
                sweep_vector,
            } => {
                let curve_id = curves.lower_curve(ctx, *base_curve, index_sum(depth, 1)?)?;
                let dir = scale_point3(*sweep_vector, s);
                if let (Some(cid), Some(dv)) = (
                    curve_id,
                    FiniteVector3::new(Vector3::new(dir[0], dir[1], dir[2])),
                ) {
                    let ext = ExtrusionSurfaceConstruction::legacy(cid, None, dv, None, None);
                    self.push_placed_procedural(
                        idx,
                        ProceduralSurfaceDefinition::Extrusion(ext),
                        input.transform,
                    )?
                } else {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_Extrusion #{idx} missing base curve or finite sweep vector"
                    )));
                    self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                }
            }
            SurfaceInputKind::Revolution {
                base_curve,
                origin,
                x_axis,
                y_axis,
            } => {
                let curve_id = curves.lower_curve(ctx, *base_curve, index_sum(depth, 1)?)?;
                let axis_dir = normalize3(cross(*x_axis, *y_axis));
                let orig = scale_point3(*origin, s);
                let u_iv = Self::turn_interval(input.uv_param);
                if let (Some(cid), Some(ax), Some(op)) = (
                    curve_id,
                    axis_dir.and_then(|v| UnitVector3::new(Vector3::new(v[0], v[1], v[2]))),
                    FinitePoint3::new(Point3::new(orig[0], orig[1], orig[2])),
                ) {
                    match RevolutionSurfaceConstruction::try_new(
                        cid,
                        (op, ax),
                        u_iv,
                        None,
                        None,
                        true,
                        None,
                    ) {
                        Ok(rev) => self.push_placed_procedural(
                            idx,
                            ProceduralSurfaceDefinition::Revolution(rev),
                            input.transform,
                        )?,
                        Err(err) => {
                            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                                "SURF_Revolution #{idx}: {err}"
                            )));
                            self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                        }
                    }
                } else {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_Revolution #{idx} missing base curve or valid axis"
                    )));
                    self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                }
            }
            SurfaceInputKind::Ruled { first, second } => {
                let c1 = curves.lower_curve(ctx, *first, index_sum(depth, 1)?)?;
                let c2 = curves.lower_curve(ctx, *second, index_sum(depth, 1)?)?;
                if let (Some(a), Some(b)) = (c1, c2) {
                    self.push_placed_procedural(
                        idx,
                        ProceduralSurfaceDefinition::Ruled {
                            first: a,
                            second: b,
                            cache: None,
                        },
                        input.transform,
                    )?
                } else {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_Ruled #{idx} missing directrix curve"
                    )));
                    self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                }
            }
            SurfaceInputKind::FromCurves {
                origin,
                first,
                second,
            } => {
                let c1 = curves.lower_curve(ctx, *first, index_sum(depth, 1)?)?;
                let c2 = curves.lower_curve(ctx, *second, index_sum(depth, 1)?)?;
                let o = scale_point3(*origin, s);
                if let (Some(a), Some(b)) = (c1, c2) {
                    match SumSurfaceConstruction::try_new(
                        a,
                        b,
                        Vector3::new(o[0], o[1], o[2]),
                        None,
                    ) {
                        Ok(sum) => self.push_placed_procedural(
                            idx,
                            ProceduralSurfaceDefinition::Sum(sum),
                            input.transform,
                        )?,
                        Err(err) => {
                            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                                "SURF_FromCurves #{idx}: {err}"
                            )));
                            self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                        }
                    }
                } else {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_FromCurves #{idx} missing directrix curve"
                    )));
                    self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                }
            }
            SurfaceInputKind::Offset { base, distance } => {
                if let Some(base_id) =
                    self.lower_surface(ctx, *base, curves, index_sum(depth, 1)?)?
                {
                    match ParallelOffsetSurfaceConstruction::try_new(
                        base_id,
                        if carrier_reverses_normal(self.surfaces_in, curves.curves_in, *base)
                            == Some(true)
                        {
                            -*distance * s
                        } else {
                            *distance * s
                        },
                        None,
                    ) {
                        Ok(off) => self.push_placed_procedural(
                            idx,
                            ProceduralSurfaceDefinition::ParallelOffset(off),
                            input.transform,
                        )?,
                        Err(err) => {
                            self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                                "SURF_Offset #{idx}: {err}"
                            )));
                            self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                        }
                    }
                } else {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_Offset #{idx} references missing base surface #{base}"
                    )));
                    self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                }
            }
            SurfaceInputKind::Transformed {
                base,
                affine,
                nonlinear,
            } => {
                if *nonlinear {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_Transform #{idx} uses nonlinear MATH_FCT_3D"
                    )));
                    self.push_procedural(
                        idx,
                        ProceduralSurfaceDefinition::Unknown {
                            record: None,
                            cache: None,
                        },
                    )?
                } else if let Some(base_id) =
                    self.lower_surface(ctx, *base, curves, index_sum(depth, 1)?)?
                {
                    let scaled_math = scale_affine3_translation(*affine, s);
                    let composed = match input.transform {
                        Some(outer) => {
                            let outer_tx = scale_affine3_translation(outer, s);
                            match (to_ir_transform(outer_tx), to_ir_transform(scaled_math)) {
                                (Some(a), Some(b)) => a.compose(b).ok(),
                                _ => None,
                            }
                        }
                        None => to_ir_transform(scaled_math),
                    };
                    if let Some(tx) = composed {
                        self.push_procedural(
                            idx,
                            ProceduralSurfaceDefinition::Replica {
                                source: base_id,
                                transform: tx,
                            },
                        )?
                    } else {
                        self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "SURF_Transform #{idx} produced non-finite matrix"
                        )));
                        self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                    }
                } else {
                    self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                        "SURF_Transform #{idx} references missing base surface #{base}"
                    )));
                    self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
                }
            }
            SurfaceInputKind::Blend {
                source_kind,
                detail,
            } => {
                self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                    "{source_kind} #{idx}: {detail}"
                )));
                self.push_procedural(
                    idx,
                    ProceduralSurfaceDefinition::Unknown {
                        record: None,
                        cache: None,
                    },
                )?
            }
            SurfaceInputKind::RollingBall {
                spine,
                radius,
                supports,
            } => {
                // A support states its side against its PRC normal and CADIR
                // against the normal of its carrier. The radius takes the sign
                // of the first support.
                let turned = supports.map(|support| {
                    support.and_then(|support| {
                        carrier_reverses_normal(self.surfaces_in, curves.curves_in, support.surface)
                    })
                });
                for (side, (support, turned)) in supports.iter().zip(turned).enumerate() {
                    if support.is_some() && turned.is_none() {
                        self.losses.push(BodyLoss::OrientationUnstated(format!(
                            "blend surface #{idx}: support {side} is ruled between curves that run opposite ways; the side of its normal is not known"
                        )));
                    }
                }
                let radius = match radius {
                    BallRadius::Stated(radius) if turned[0] == Some(true) => Some(-*radius),
                    BallRadius::Stated(radius) => Some(*radius),
                    BallRadius::Through(origin) => {
                        ball_radius(ctx, curves.curves_in, *spine, *origin)?
                    }
                }
                .and_then(|radius| BlendRadiusLaw::constant(radius * s).ok());
                let spine_id = curves.lower_curve(ctx, *spine, 0)?;
                let mut lowered = [None, None];
                for ((slot, support), turned) in lowered.iter_mut().zip(supports).zip(turned) {
                    if let Some(support) = support {
                        *slot = self
                            .lower_surface(ctx, support.surface, curves, index_sum(depth, 1)?)?
                            .map(|surface| BlendSupport {
                                surface,
                                reversed: support.reversed != (turned == Some(true)),
                            });
                    }
                }
                let payload = radius.zip(spine_id).and_then(|(radius, spine)| {
                    BlendSurfacePayload::try_new(
                        lowered,
                        Some(spine),
                        radius,
                        BlendCrossSection::Circular,
                        None,
                    )
                    .ok()
                });
                match payload {
                    Some(payload) => self.push_placed_procedural(
                        idx,
                        ProceduralSurfaceDefinition::Blend(payload),
                        input.transform,
                    )?,
                    None => {
                        self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "blend surface #{idx} has no readable spine or no constant radius"
                        )));
                        self.push_procedural(
                            idx,
                            ProceduralSurfaceDefinition::Unknown {
                                record: None,
                                cache: None,
                            },
                        )?
                    }
                }
            }
            SurfaceInputKind::Blend03 {
                degree, stations, ..
            } => {
                let tx_scaled = input.transform.map(|t| scale_affine3_translation(t, s));
                let map_pt = |p: [f64; 3]| -> Point3 {
                    let sp = scale_point3(p, s);
                    let q = match tx_scaled {
                        Some(tx) => apply_affine3_point(tx, sp),
                        None => sp,
                    };
                    Point3::new(q[0], q[1], q[2])
                };
                let map_vec = |v: [f64; 3]| -> Vector3 {
                    let sv = scale_point3(v, s);
                    let q = match tx_scaled {
                        Some(tx) => apply_affine3_vector(tx, sv),
                        None => sv,
                    };
                    Vector3::new(q[0], q[1], q[2])
                };
                let jet_rows: Vec<RollingBallJetStation> = stations
                    .iter()
                    .map(|st| RollingBallJetStation {
                        knot: st.knot,
                        multiplicity: st.multiplicity,
                        site: RollingBallJetSite {
                            first_limit: map_pt(st.rail_1),
                            second_limit: map_pt(st.rail_2),
                            center: map_pt(st.center),
                            angle: st.angle,
                            first_derivative: RollingBallJetDerivative {
                                first_limit: map_vec(st.d_rail_1),
                                second_limit: map_vec(st.d_rail_2),
                                center: map_vec(st.d_center),
                                angle: st.d_angle,
                            },
                            second_derivative: RollingBallJetDerivative {
                                first_limit: map_vec(st.d2_rail_1),
                                second_limit: map_vec(st.d2_rail_2),
                                center: map_vec(st.d2_center),
                                angle: st.d2_angle,
                            },
                        },
                    })
                    .collect();
                match RollingBallJetStations::try_new(*degree, jet_rows) {
                    Ok(jet) => {
                        self.push_procedural(idx, ProceduralSurfaceDefinition::RollingBallJet(jet))?
                    }
                    Err(err) => {
                        self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                            "SURF_Blend03 #{idx}: {err}"
                        )));
                        self.push_procedural(
                            idx,
                            ProceduralSurfaceDefinition::Unknown {
                                record: None,
                                cache: None,
                            },
                        )?
                    }
                }
            }
            SurfaceInputKind::Pipe {
                center_curve,
                radius,
                ..
            } => {
                self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                    "SURF_Pipe #{idx} (center=#{center_curve}, r={}) has no direct CADIR carrier",
                    radius * s
                )));
                self.push_procedural(
                    idx,
                    ProceduralSurfaceDefinition::Unknown {
                        record: None,
                        cache: None,
                    },
                )?
            }
            SurfaceInputKind::Cylindrical { base, tolerance } => {
                self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                    "SURF_Cylindrical #{idx} (base=#{base}, tol={:?}) has no direct CADIR carrier",
                    tolerance.map(|t| t * s)
                )));
                self.push_procedural(
                    idx,
                    ProceduralSurfaceDefinition::Unknown {
                        record: None,
                        cache: None,
                    },
                )?
            }
            SurfaceInputKind::Unsupported {
                source_kind,
                detail,
            } => {
                self.losses.push(BodyLoss::SurfaceUnsupported(format!(
                    "{source_kind} #{idx}: {detail}"
                )));
                self.push_solved(idx, SolvedSurfaceGeometry::Unknown { record: None })?
            }
        };
        Ok(Some(id))
    }
}
