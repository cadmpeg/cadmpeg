// SPDX-License-Identifier: Apache-2.0
//! Decoding and exact CADIR conversion of Revit `Surface` carriers.

use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{IncreasingParameterInterval, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::geometry::curves::{self, point_curve_unit_mm, ConvertedCurve, RevitCurve};
use crate::ids::{self, DocKey};
use crate::reader::{GraphObject, ObjectGraph};
use crate::space::{self, FEET_TO_MM};
use crate::value::FieldValue;

// resource-cap: MAX_SURFACE_FOLLOW_DEPTH = 2
const MAX_SURFACE_FOLLOW_DEPTH: usize = 8;
// resource-cap: MAX_NURBS_DEGREE = 2
const MAX_NURBS_DEGREE: usize = 25;
const TRIG_DEG_EPS: f64 = 1.0e-12;
const AXIS_OFFSET_EPS_FT: f64 = 1.0e-7;
const MIN_RADIUS_EPS_FT: f64 = 1.0e-9;
const MIN_DIR_EPS: f64 = 1.0e-9;
const MERIDIAN_DOT_EPS: f64 = 1.0e-6;
const FULL_TURN_EPS: f64 = 1.0e-9;
const POLE_AXIS_EPS: f64 = 1.0e-12;
const RULED_SPAN_MATCH_EPS: f64 = 1.0e-6;
const NURBS_PROJ_FD_STEP: f64 = 1.0e-6;
const NURBS_PROJ_RESIDUAL_SQ_EPS: f64 = 1.0e-22;
const NURBS_PROJ_STEP_EPS: f64 = 1.0e-12;
const NURBS_PROJ_DET_EPS: f64 = 1.0e-18;
const NURBS_PROJ_UV_DELTA_EPS: f64 = 1.0e-12;

/// Parameter-space mapping from Revit `(u, v)` to CADIR surface `(u_c, v_c)`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ParamMap {
    /// `(u * u_scale, v * v_scale)`.
    Scale { u_scale: f64, v_scale: f64 },
    /// Swaps `(u, v)` and optionally maps the profile/angle parameters onto
    /// `RationalArc` knots (for `NurbsSurface::revolved`).
    Revolved {
        profile_range: [f64; 2],
        profile_arc: Option<RationalArc>,
        angle_range: [f64; 2],
        angle_arc: Option<RationalArc>,
    },
    /// Exact closed-form inverse projection of a 3D `SurfRev` point onto the
    /// reduced analytic CADIR surface (`Plane`, `Cylinder`, `Cone`, `Sphere`,
    /// or `Torus`).
    SurfRevAnalytic { profile_az: f64, left_handed: bool },
    /// Maps a linear-angle `RuledSurf` parameter `u` onto the rational
    /// quadratic Bezier parameter of its circular/elliptic rail curve.
    RuledArc { arc: RationalArc },
    /// Projects a 3D `RuledSurf` point onto the converted `NurbsSurface` when
    /// the two rails are rational arcs with differing angular sweeps.
    RuledProject,
    /// Identity `(u, v)`.
    Identity,
}

impl ParamMap {
    /// Maps a Revit `(u, v)` parameter point into the CADIR surface's domain.
    pub(crate) fn map_uv(self, uv: [f64; 2]) -> [f64; 2] {
        match self {
            Self::Scale { u_scale, v_scale } => [uv[0] * u_scale, uv[1] * v_scale],
            Self::Revolved {
                profile_range,
                profile_arc,
                angle_range,
                angle_arc,
            } => {
                let u_c = if let Some(p_arc) = profile_arc {
                    p_arc.parameter(uv[1]).clamp(0.0, 1.0)
                } else {
                    let p_span = profile_range[1] - profile_range[0];
                    if p_span.abs() > 1.0e-18 {
                        (uv[1] - profile_range[0]) / p_span
                    } else {
                        uv[1]
                    }
                };
                let v_c = if let Some(arc) = angle_arc {
                    arc.parameter(uv[0]).clamp(0.0, 1.0)
                } else {
                    let a_span = angle_range[1] - angle_range[0];
                    if a_span.abs() > 1.0e-18 {
                        (uv[0] - angle_range[0]) / a_span
                    } else {
                        uv[0]
                    }
                };
                [u_c, v_c]
            }
            Self::RuledArc { arc } => [arc.parameter_from_even(uv[0]), uv[1]],
            Self::SurfRevAnalytic { .. } | Self::RuledProject | Self::Identity => uv,
        }
    }

    /// Maps a polyline of Revit `(u, v)` parameter points into the CADIR
    /// surface's domain, unwrapping periodic angle jumps along the polyline.
    pub(crate) fn map_uv_polyline(
        self,
        revt_surf: &RevitSurface,
        cadir_surf: &SolvedSurfaceGeometry,
        uv_pts: &[[f64; 2]],
    ) -> Vec<[f64; 2]> {
        if matches!(self, Self::RuledProject) {
            if let SolvedSurfaceGeometry::Nurbs(nurbs) = cadir_surf {
                return uv_pts
                    .iter()
                    .map(|&uv| {
                        let Some(p_ft) = revt_surf.eval_ft(uv) else {
                            return uv;
                        };
                        let target = space::xyz_ft_to_mm(p_ft);
                        project_onto_nurbs(nurbs, target, uv)
                    })
                    .collect();
            }
        }
        let Self::SurfRevAnalytic {
            profile_az,
            left_handed,
        } = self
        else {
            return uv_pts.iter().map(|&uv| self.map_uv(uv)).collect();
        };
        let mut out: Vec<[f64; 2]> = Vec::with_capacity(uv_pts.len());
        let tau = std::f64::consts::TAU;
        let pi = std::f64::consts::PI;
        let (wrap_u, wrap_v) = match cadir_surf {
            SolvedSurfaceGeometry::Torus(_) => (true, true),
            SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_) => (true, false),
            _ => (false, false),
        };
        for &uv in uv_pts {
            let Some(p_ft) = revt_surf.eval_ft(uv) else {
                out.push(uv);
                continue;
            };
            let p_mm = space::point_ft_to_mm(p_ft);
            let raw_u = if left_handed {
                -(uv[0] + profile_az)
            } else {
                uv[0] + profile_az
            };
            let mut mapped = project_onto_analytic(cadir_surf, p_mm, raw_u).unwrap_or(uv);
            if let Some(prev) = out.last() {
                if wrap_u && mapped[0].is_finite() && prev[0].is_finite() {
                    let shift = ((mapped[0] - prev[0] + pi) / tau).floor() * tau;
                    mapped[0] -= shift;
                }
                if wrap_v && mapped[1].is_finite() && prev[1].is_finite() {
                    let shift = ((mapped[1] - prev[1] + pi) / tau).floor() * tau;
                    mapped[1] -= shift;
                }
            }
            out.push(mapped);
        }
        out
    }
}

fn project_onto_analytic(
    cadir_surf: &SolvedSurfaceGeometry,
    p_mm: Point3,
    u_hint: f64,
) -> Option<[f64; 2]> {
    match cadir_surf {
        SolvedSurfaceGeometry::Plane(plane) => {
            let d = p_mm.vector_from(plane.origin().get());
            let u_axis = plane.frame().reference().as_raw();
            let normal = plane.frame().axis().as_raw();
            let v_axis = normal.cross(*u_axis);
            Some([d.dot(*u_axis), d.dot(v_axis)])
        }
        SolvedSurfaceGeometry::Cylinder(cyl) => {
            let d = p_mm.vector_from(cyl.origin().get());
            let axis = cyl.frame().axis().as_raw();
            let ref_dir = cyl.frame().reference().as_raw();
            let trans = axis.cross(*ref_dir);
            let v = d.dot(*axis);
            let u = libm::atan2(d.dot(trans), d.dot(*ref_dir));
            Some([u, v])
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let d = p_mm.vector_from(cone.origin().get());
            let axis = cone.frame().axis().as_raw();
            let ref_dir = cone.frame().reference().as_raw();
            let trans = axis.cross(*ref_dir);
            let v = d.dot(*axis);
            let local_r = cone.radius().get() + v * cone.half_angle().get().tan();
            let px = d.dot(*ref_dir);
            let py = d.dot(trans);
            let u = if local_r.abs() < POLE_AXIS_EPS {
                u_hint
            } else if local_r < 0.0 {
                libm::atan2(-py, -px)
            } else {
                libm::atan2(py, px)
            };
            Some([u, v])
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let d = p_mm.vector_from(sphere.center().get());
            let axis = sphere.frame().axis().as_raw();
            let ref_dir = sphere.frame().reference().as_raw();
            let trans = axis.cross(*ref_dir);
            let r = sphere.radius().get();
            let v = libm::asin((d.dot(*axis) / r).clamp(-1.0, 1.0));
            let u = if libm::cos(v).abs() < POLE_AXIS_EPS {
                u_hint
            } else {
                libm::atan2(d.dot(trans), d.dot(*ref_dir))
            };
            Some([u, v])
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let d = p_mm.vector_from(torus.center().get());
            let axis = torus.frame().axis().as_raw();
            let ref_dir = torus.frame().reference().as_raw();
            let trans = axis.cross(*ref_dir);
            let px = d.dot(*ref_dir);
            let py = d.dot(trans);
            let pz = d.dot(*axis);
            let major = torus.major_radius().get();
            let minor = torus.minor_radius().get();
            let cand = |u: f64| {
                let (us, uc) = libm::sincos(u);
                let rho_signed = px * uc + py * us;
                let v = libm::atan2(pz, rho_signed - major);
                let (vs, vc) = libm::sincos(v);
                let r = major + minor * vc;
                let ex = r * uc - px;
                let ey = r * us - py;
                let ez = minor * vs - pz;
                (u, v, ex * ex + ey * ey + ez * ez)
            };
            let best = if px * px + py * py <= 1.0e-18 {
                cand(u_hint)
            } else {
                let c_a = cand(libm::atan2(py, px));
                let c_b = cand(libm::atan2(-py, -px));
                if c_b.2 < c_a.2 {
                    c_b
                } else {
                    c_a
                }
            };
            Some([best.0, best.1])
        }
        _ => None,
    }
}

/// Decoded Revit surface stored in internal feet/radian coordinates for exact
/// evaluation and CADIR conversion.
#[derive(Debug, Clone)]
pub(crate) enum RevitSurface {
    Plane {
        origin_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        orient_flag: bool,
    },
    Cyl {
        center_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        z_vec: [f64; 3],
        radius_ft: f64,
        orient_flag: bool,
    },
    Cone {
        center_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        z_vec: [f64; 3],
        half_angle: f64,
        orient_flag: bool,
    },
    SurfRev {
        center_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        z_vec: [f64; 3],
        profile: RevitCurve,
        orient_flag: bool,
        envelope: Option<[[f64; 2]; 2]>,
    },
    Ruled {
        curve1: Option<RevitCurve>,
        curve2: Option<RevitCurve>,
        point1_ft: Option<[f64; 3]>,
        point2_ft: Option<[f64; 3]>,
        orient_flag: bool,
        envelope: Option<[[f64; 2]; 2]>,
    },
    Hermite {
        u_params: Vec<f64>,
        v_params: Vec<f64>,
        points_ft: Vec<[f64; 3]>,
        du_ft: Vec<[f64; 3]>,
        dv_ft: Vec<[f64; 3]>,
        duv_ft: Vec<[f64; 3]>,
        orient_flag: bool,
        envelope: Option<[[f64; 2]; 2]>,
    },
}

/// Converted CADIR surface alongside its parameter mapping and normal flip
/// relative to the Revit surface's native orientation.
pub(crate) struct ConvertedSurface {
    pub(crate) geometry: SolvedSurfaceGeometry,
    pub(crate) param_map: ParamMap,
    /// Set when converting a left-handed frame or transposed parameterization
    /// reverses `Pu × Pv` relative to Revit's surface normal.
    pub(crate) flip_normal: bool,
}

/// Reason a Revit surface could not be converted to an exact CADIR carrier.
#[derive(Debug, Clone)]
pub(crate) struct SurfaceDrop {
    pub(crate) class_name: String,
    pub(crate) reason: String,
}

/// Parses a Revit `Surface` graph node, following `SharedSurface` indirection.
pub(crate) fn parse_surface(
    graph: &ObjectGraph,
    surf_idx: usize,
) -> Result<RevitSurface, SurfaceDrop> {
    parse_surface_depth(graph, surf_idx, 0)
}

fn parse_surface_depth(
    graph: &ObjectGraph,
    surf_idx: usize,
    depth: usize,
) -> Result<RevitSurface, SurfaceDrop> {
    if depth >= MAX_SURFACE_FOLLOW_DEPTH {
        return Err(SurfaceDrop {
            class_name: "Surface".to_owned(),
            reason: "SharedSurface indirection exceeded depth limit".to_owned(),
        });
    }
    let obj = graph.objects.get(surf_idx).ok_or_else(|| SurfaceDrop {
        class_name: "Surface".to_owned(),
        reason: "dangling surface index".to_owned(),
    })?;
    let cls = obj.class_name.as_ref();
    let drop = |msg: &str| SurfaceDrop {
        class_name: cls.to_owned(),
        reason: msg.to_owned(),
    };
    let orient_flag = obj
        .field("m_orientFlag")
        .and_then(FieldValue::as_bool)
        .unwrap_or(true);
    let envelope = parse_envelope(obj);

    match cls {
        "SharedSurface" => {
            let geom_ptr = obj
                .field("m_pGeom")
                .and_then(FieldValue::as_ptr)
                .ok_or_else(|| drop("missing m_pGeom"))?;
            let target = graph
                .follow(surf_idx, geom_ptr)
                .ok_or_else(|| drop("dangling m_pGeom"))?;
            parse_surface_depth(graph, target, depth + 1)
        }
        "Plane" => {
            let origin_ft = obj
                .field("m_origin")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_origin"))?;
            let x_vec = obj
                .field("m_xVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_xVec"))?;
            let y_vec = obj
                .field("m_yVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_yVec"))?;
            Ok(RevitSurface::Plane {
                origin_ft,
                x_vec,
                y_vec,
                orient_flag,
            })
        }
        "CylSurf" => {
            let (center_ft, x_vec, y_vec, z_vec) =
                parse_frame(obj).ok_or_else(|| drop("missing cylinder frame"))?;
            let radius_ft = obj
                .field("m_radius")
                .and_then(FieldValue::as_f64)
                .ok_or_else(|| drop("missing m_radius"))?;
            Ok(RevitSurface::Cyl {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                radius_ft,
                orient_flag,
            })
        }
        "ConeSurf" => {
            let (center_ft, x_vec, y_vec, z_vec) =
                parse_frame(obj).ok_or_else(|| drop("missing cone frame"))?;
            let half_angle = obj
                .field("m_halfAngle")
                .and_then(FieldValue::as_f64)
                .ok_or_else(|| drop("missing m_halfAngle"))?;
            Ok(RevitSurface::Cone {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                half_angle,
                orient_flag,
            })
        }
        "SurfRev" => {
            let (center_ft, x_vec, y_vec, z_vec) =
                parse_frame(obj).ok_or_else(|| drop("missing SurfRev frame"))?;
            let prof_ptr = obj
                .field("m_pProfileCurve")
                .and_then(FieldValue::as_ptr)
                .ok_or_else(|| drop("missing m_pProfileCurve"))?;
            let prof_idx = graph
                .follow(surf_idx, prof_ptr)
                .ok_or_else(|| drop("dangling m_pProfileCurve"))?;
            let prof_obj = graph
                .objects
                .get(prof_idx)
                .ok_or_else(|| drop("missing profile node"))?;
            let profile = curves::parse_curve(prof_obj)
                .map_err(|d| drop(&format!("{}: {}", d.class_name, d.reason)))?;
            Ok(RevitSurface::SurfRev {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                profile,
                orient_flag,
                envelope,
            })
        }
        "RuledSurf" => {
            let curve1 = follow_optional_curve(graph, surf_idx, obj, "m_pProfileCurve1")?;
            let curve2 = follow_optional_curve(graph, surf_idx, obj, "m_pProfileCurve2")?;
            let point1_ft = obj.field("m_Point1").and_then(FieldValue::as_point3_ft);
            let point2_ft = obj.field("m_Point2").and_then(FieldValue::as_point3_ft);
            if (curve1.is_none() && point1_ft.is_none())
                || (curve2.is_none() && point2_ft.is_none())
            {
                return Err(drop("missing RuledSurf rail curve and fallback point"));
            }
            Ok(RevitSurface::Ruled {
                curve1,
                curve2,
                point1_ft,
                point2_ft,
                orient_flag,
                envelope,
            })
        }
        "HermiteSurf" => {
            let u_params =
                parse_f64_vec(obj, "m_uParams").ok_or_else(|| drop("missing m_uParams"))?;
            let v_params =
                parse_f64_vec(obj, "m_vParams").ok_or_else(|| drop("missing m_vParams"))?;
            let nu = u_params.len();
            let nv = v_params.len();
            if nu < 2 || nv < 2 {
                return Err(drop("HermiteSurf requires at least 2x2 parameter grid"));
            }
            let expected = nu
                .checked_mul(nv)
                .ok_or_else(|| drop("HermiteSurf grid overflow"))?;
            let nodes = obj
                .field("m_NodeArray")
                .and_then(FieldValue::as_array)
                .ok_or_else(|| drop("missing m_NodeArray"))?;
            if nodes.len() != expected {
                return Err(drop("HermiteSurf m_NodeArray length mismatch"));
            }
            let mut points_ft = Vec::with_capacity(expected);
            let mut du_ft = Vec::with_capacity(expected);
            let mut dv_ft = Vec::with_capacity(expected);
            let mut duv_ft = Vec::with_capacity(expected);
            for node in nodes {
                let nobj = node
                    .as_obj()
                    .ok_or_else(|| drop("malformed Hermite node"))?;
                points_ft.push(
                    nobj.get("m_iPoint")
                        .and_then(FieldValue::as_point3_ft)
                        .ok_or_else(|| drop("missing Hermite m_iPoint"))?,
                );
                let tangs = nobj
                    .array_field("m_iTangent")
                    .filter(|a| a.len() == 2)
                    .ok_or_else(|| drop("missing Hermite m_iTangent[2]"))?;
                du_ft.push(
                    tangs[0]
                        .as_point3_ft()
                        .ok_or_else(|| drop("bad m_iTangent[0]"))?,
                );
                dv_ft.push(
                    tangs[1]
                        .as_point3_ft()
                        .ok_or_else(|| drop("bad m_iTangent[1]"))?,
                );
                duv_ft.push(
                    nobj.get("m_iMixedDer")
                        .and_then(FieldValue::as_point3_ft)
                        .ok_or_else(|| drop("missing Hermite m_iMixedDer"))?,
                );
            }
            Ok(RevitSurface::Hermite {
                u_params,
                v_params,
                points_ft,
                du_ft,
                dv_ft,
                duv_ft,
                orient_flag,
                envelope,
            })
        }
        "OffsetSurf" => Err(drop("OffsetSurf procedural conversion not yet emitted")),
        "TempImportNurbsSurf" => Err(drop("TempImportNurbsSurf carries no surface payload")),
        _ => Err(drop("unsupported surface class")),
    }
}

impl RevitSurface {
    /// Returns Revit's `m_orientFlag` (`true` when surface normal agrees with `Pu × Pv`).
    pub(crate) const fn orient_flag(&self) -> bool {
        match self {
            Self::Plane { orient_flag, .. }
            | Self::Cyl { orient_flag, .. }
            | Self::Cone { orient_flag, .. }
            | Self::SurfRev { orient_flag, .. }
            | Self::Ruled { orient_flag, .. }
            | Self::Hermite { orient_flag, .. } => *orient_flag,
        }
    }

    /// Evaluates the Revit surface at `(u, v)` in feet.
    pub(crate) fn eval_ft(&self, uv: [f64; 2]) -> Option<[f64; 3]> {
        let [u, v] = uv;
        match self {
            Self::Plane {
                origin_ft,
                x_vec,
                y_vec,
                ..
            } => Some([
                origin_ft[0] + u * x_vec[0] + v * y_vec[0],
                origin_ft[1] + u * x_vec[1] + v * y_vec[1],
                origin_ft[2] + u * x_vec[2] + v * y_vec[2],
            ]),
            Self::Cyl {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                radius_ft,
                ..
            } => {
                let (su, cu) = libm::sincos(u);
                Some([
                    center_ft[0] + radius_ft * (cu * x_vec[0] + su * y_vec[0]) + v * z_vec[0],
                    center_ft[1] + radius_ft * (cu * x_vec[1] + su * y_vec[1]) + v * z_vec[1],
                    center_ft[2] + radius_ft * (cu * x_vec[2] + su * y_vec[2]) + v * z_vec[2],
                ])
            }
            Self::Cone {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                half_angle,
                ..
            } => {
                let (su, cu) = libm::sincos(u);
                let (sa, ca) = libm::sincos(*half_angle);
                let r = v * sa;
                let h = v * ca;
                Some([
                    center_ft[0] + r * (cu * x_vec[0] + su * y_vec[0]) + h * z_vec[0],
                    center_ft[1] + r * (cu * x_vec[1] + su * y_vec[1]) + h * z_vec[1],
                    center_ft[2] + r * (cu * x_vec[2] + su * y_vec[2]) + h * z_vec[2],
                ])
            }
            Self::SurfRev {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                profile,
                ..
            } => {
                let q = profile.eval_ft(v)?;
                let (su, cu) = libm::sincos(u);
                let lx = q[0] * cu - q[1] * su;
                let ly = q[0] * su + q[1] * cu;
                let lz = q[2];
                Some([
                    center_ft[0] + lx * x_vec[0] + ly * y_vec[0] + lz * z_vec[0],
                    center_ft[1] + lx * x_vec[1] + ly * y_vec[1] + lz * z_vec[1],
                    center_ft[2] + lx * x_vec[2] + ly * y_vec[2] + lz * z_vec[2],
                ])
            }
            Self::Ruled {
                curve1,
                curve2,
                point1_ft,
                point2_ft,
                ..
            } => {
                let p1 = eval_ruled_end(curve1.as_ref(), *point1_ft, u)?;
                let p2 = eval_ruled_end(curve2.as_ref(), *point2_ft, u)?;
                Some([
                    (1.0 - v) * p1[0] + v * p2[0],
                    (1.0 - v) * p1[1] + v * p2[1],
                    (1.0 - v) * p1[2] + v * p2[2],
                ])
            }
            Self::Hermite {
                u_params,
                v_params,
                points_ft,
                du_ft,
                dv_ft,
                duv_ft,
                ..
            } => {
                let grid = HermiteGrid {
                    u_params,
                    v_params,
                    points_ft,
                    du_ft,
                    dv_ft,
                    duv_ft,
                };
                eval_hermite_2d(&grid, u, v)
            }
        }
    }

    /// Evaluates the Revit surface unit normal at `(u, v)` respecting
    /// `m_orientFlag` and `face_flip` (`face_flags & 2 != 0`).
    pub(crate) fn eval_normal(&self, uv: [f64; 2], face_flip: bool) -> Option<[f64; 3]> {
        let eps = 1.0e-5;
        let p_u0 = self.eval_ft([uv[0] - eps, uv[1]])?;
        let p_u1 = self.eval_ft([uv[0] + eps, uv[1]])?;
        let p_v0 = self.eval_ft([uv[0], uv[1] - eps])?;
        let p_v1 = self.eval_ft([uv[0], uv[1] + eps])?;
        let pu = sub3(p_u1, p_u0);
        let pv = sub3(p_v1, p_v0);
        let n = cross3(pu, pv);
        let len = norm3(n);
        if !len.is_finite() || len <= 1.0e-18 {
            return None;
        }
        let sign = if (!self.orient_flag()) ^ face_flip {
            -1.0 / len
        } else {
            1.0 / len
        };
        Some([n[0] * sign, n[1] * sign, n[2] * sign])
    }

    /// Returns `true` when this surface is a `RuledSurf` with at least one
    /// cylindrical-helix rail, which must be emitted as an exact procedural
    /// ruled surface instead of a NURBS surface.
    pub(crate) const fn has_helix_rail(&self) -> bool {
        matches!(
            self,
            Self::Ruled {
                curve1: Some(RevitCurve::Helix { .. }),
                ..
            } | Self::Ruled {
                curve2: Some(RevitCurve::Helix { .. }),
                ..
            }
        )
    }

    /// Validates that both rails of a helix-rail `RuledSurf` convert cleanly
    /// without mutating `ir`.
    pub(crate) fn validate_helix_ruled(&self) -> Result<(), SurfaceDrop> {
        let drop = |msg: &str| SurfaceDrop {
            class_name: "RuledSurf".to_owned(),
            reason: msg.to_owned(),
        };
        let Self::Ruled {
            curve1,
            curve2,
            point1_ft,
            point2_ft,
            ..
        } = self
        else {
            return Err(drop("expected RuledSurf with helix rail"));
        };
        let check_rail = |label: &str, c: Option<&RevitCurve>, pt: Option<[f64; 3]>| match (c, pt) {
            (Some(curve), _) => curve
                .to_cadir()
                .map(|_| ())
                .map_err(|d| drop(&format!("{label} {}: {}", d.class_name, d.reason))),
            (None, Some(p)) => point_curve_unit_mm(p)
                .map(|_| ())
                .map_err(|e| drop(&format!("{label}: {e}"))),
            (None, None) => Err(drop(&format!("missing {label}"))),
        };
        check_rail("rail 1", curve1.as_ref(), *point1_ft)?;
        check_rail("rail 2", curve2.as_ref(), *point2_ft)
    }

    /// Emits an exact `ProceduralSurfaceDefinition::Ruled` carrier referencing
    /// the converted rail curves (including exact procedural helix curves).
    pub(crate) fn emit_procedural_ruled(
        &self,
        doc: DocKey,
        elem_id: u64,
        surf_ord: u32,
        next_curve: &mut u32,
        ir: &mut CadIr,
    ) -> Result<SurfaceGeometry, SurfaceDrop> {
        let drop = |msg: &str| SurfaceDrop {
            class_name: "RuledSurf".to_owned(),
            reason: msg.to_owned(),
        };
        let Self::Ruled {
            curve1,
            curve2,
            point1_ft,
            point2_ft,
            ..
        } = self
        else {
            return Err(drop("expected RuledSurf with helix rail"));
        };
        let emit_rail = |label: &str,
                         c: Option<&RevitCurve>,
                         pt: Option<[f64; 3]>,
                         next_cv: &mut u32,
                         ir_out: &mut CadIr|
         -> Result<cadmpeg_ir::ids::CurveId, SurfaceDrop> {
            let (geom, range_opt) = match (c, pt) {
                (Some(curve), _) => {
                    let converted = curve
                        .to_cadir()
                        .map_err(|d| drop(&format!("{label} {}: {}", d.class_name, d.reason)))?;
                    match converted {
                        ConvertedCurve::Solved { geometry, range } => {
                            (CurveGeometry::Solved(geometry), range)
                        }
                        ConvertedCurve::Procedural(def) => {
                            let pc_id = ids::procedural_curve_id(doc, elem_id, *next_cv);
                            ir_out
                                .geometry
                                .procedural_curves
                                .push(ProceduralCurve::new(pc_id.clone(), *def));
                            (
                                CurveGeometry::Procedural {
                                    construction: pc_id,
                                    cache: None,
                                },
                                None,
                            )
                        }
                    }
                }
                (None, Some(p)) => {
                    let nurbs =
                        point_curve_unit_mm(p).map_err(|e| drop(&format!("{label}: {e}")))?;
                    (
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
                        Some([0.0, 1.0]),
                    )
                }
                (None, None) => return Err(drop(&format!("missing {label}"))),
            };
            let cv_id = ids::curve_id(doc, elem_id, *next_cv);
            *next_cv += 1;
            let mut curve_rec = Curve::new(cv_id.clone(), geom);
            if let Some(r) = range_opt {
                curve_rec.parameter_range = IncreasingParameterInterval::new(r);
            }
            ir_out.geometry.curves.push(curve_rec);
            Ok(cv_id)
        };
        let first = emit_rail("rail 1", curve1.as_ref(), *point1_ft, next_curve, ir)?;
        let second = emit_rail("rail 2", curve2.as_ref(), *point2_ft, next_curve, ir)?;
        let ps_id = ids::procedural_surface_id(doc, elem_id, surf_ord);
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            ps_id.clone(),
            ProceduralSurfaceDefinition::Ruled {
                first,
                second,
                cache: None,
            },
            None,
        ));
        Ok(SurfaceGeometry::Procedural {
            construction: ps_id,
            cache: None,
        })
    }

    /// Converts this Revit surface to an exact CADIR surface in millimetres.
    pub(crate) fn to_cadir(&self) -> Result<ConvertedSurface, SurfaceDrop> {
        let drop = |cls: &str, msg: &str| SurfaceDrop {
            class_name: cls.to_owned(),
            reason: msg.to_owned(),
        };
        match self {
            Self::Plane {
                origin_ft,
                x_vec,
                y_vec,
                ..
            } => {
                let x = space::unit_dir(*x_vec).ok_or_else(|| drop("Plane", "zero x axis"))?;
                let y = space::unit_dir(*y_vec).ok_or_else(|| drop("Plane", "zero y axis"))?;
                let n = x.cross(y);
                let normal = space::unit_dir([n.x, n.y, n.z])
                    .ok_or_else(|| drop("Plane", "collinear axes"))?;
                let plane = PlaneSurface::try_new(space::point_ft_to_mm(*origin_ft), normal, x)
                    .map_err(|e| drop("Plane", e))?;
                Ok(ConvertedSurface {
                    geometry: SolvedSurfaceGeometry::Plane(plane),
                    param_map: ParamMap::Scale {
                        u_scale: FEET_TO_MM,
                        v_scale: FEET_TO_MM,
                    },
                    flip_normal: false,
                })
            }
            Self::Cyl {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                radius_ft,
                ..
            } => {
                let x = space::unit_dir(*x_vec).ok_or_else(|| drop("CylSurf", "zero x axis"))?;
                let z = space::unit_dir(*z_vec).ok_or_else(|| drop("CylSurf", "zero z axis"))?;
                let left_handed = dot3(cross3(*x_vec, *y_vec), *z_vec) < 0.0;
                let (axis, v_scale, flip_normal) = if left_handed {
                    (Vector3::new(-z.x, -z.y, -z.z), -FEET_TO_MM, true)
                } else {
                    (z, FEET_TO_MM, false)
                };
                let cyl = CylinderSurface::try_new(
                    space::point_ft_to_mm(*center_ft),
                    axis,
                    x,
                    *radius_ft * FEET_TO_MM,
                )
                .map_err(|e| drop("CylSurf", e))?;
                Ok(ConvertedSurface {
                    geometry: SolvedSurfaceGeometry::Cylinder(cyl),
                    param_map: ParamMap::Scale {
                        u_scale: 1.0,
                        v_scale,
                    },
                    flip_normal,
                })
            }
            Self::Cone {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                half_angle,
                ..
            } => {
                let x = space::unit_dir(*x_vec).ok_or_else(|| drop("ConeSurf", "zero x axis"))?;
                let z = space::unit_dir(*z_vec).ok_or_else(|| drop("ConeSurf", "zero z axis"))?;
                let (sa, ca) = libm::sincos(*half_angle);
                if ca.abs() <= TRIG_DEG_EPS || sa.abs() <= TRIG_DEG_EPS {
                    return Err(drop("ConeSurf", "degenerate half-angle"));
                }
                let left_handed = dot3(cross3(*x_vec, *y_vec), *z_vec) < 0.0;
                let (axis, ref_dir, v_scale, flip_normal) = if left_handed {
                    // Negate both axis and ref_direction so negative v_cadir
                    // combined with (-x, -y) matches Revit's (x, y, z) point
                    // map identically while flipping the surface normal.
                    (
                        Vector3::new(-z.x, -z.y, -z.z),
                        Vector3::new(-x.x, -x.y, -x.z),
                        -ca * FEET_TO_MM,
                        true,
                    )
                } else {
                    (z, x, ca * FEET_TO_MM, false)
                };
                let cone = ConeSurface::try_new(
                    space::point_ft_to_mm(*center_ft),
                    axis,
                    ref_dir,
                    0.0,
                    1.0,
                    *half_angle,
                )
                .map_err(|e| drop("ConeSurf", e))?;
                Ok(ConvertedSurface {
                    geometry: SolvedSurfaceGeometry::Cone(cone),
                    param_map: ParamMap::Scale {
                        u_scale: 1.0,
                        v_scale,
                    },
                    flip_normal,
                })
            }
            Self::SurfRev {
                center_ft,
                x_vec,
                y_vec,
                z_vec,
                profile,
                envelope,
                ..
            } => convert_surf_rev(*center_ft, *x_vec, *y_vec, *z_vec, profile, *envelope),
            Self::Ruled {
                curve1,
                curve2,
                point1_ft,
                point2_ft,
                envelope,
                ..
            } => {
                let c1 = match (curve1, point1_ft) {
                    (Some(c), _) => c.to_nurbs_unit_domain_mm().map_err(|d| {
                        drop(
                            "RuledSurf",
                            &format!("rail 1 {}: {}", d.class_name, d.reason),
                        )
                    })?,
                    (None, Some(pt)) => {
                        point_curve_unit_mm(*pt).map_err(|e| drop("RuledSurf", &e))?
                    }
                    (None, None) => return Err(drop("RuledSurf", "missing rail 1")),
                };
                let c2 = match (curve2, point2_ft) {
                    (Some(c), _) => c.to_nurbs_unit_domain_mm().map_err(|d| {
                        drop(
                            "RuledSurf",
                            &format!("rail 2 {}: {}", d.class_name, d.reason),
                        )
                    })?,
                    (None, Some(pt)) => {
                        point_curve_unit_mm(*pt).map_err(|e| drop("RuledSurf", &e))?
                    }
                    (None, None) => return Err(drop("RuledSurf", "missing rail 2")),
                };
                let surf = NurbsSurface::ruled(&c1, &c2, [0.0, 1.0])
                    .map_err(|e| drop("RuledSurf", &e.to_string()))?;
                let surf = match *envelope {
                    Some([mn, mx])
                        if mn[1].is_finite()
                            && mx[1].is_finite()
                            && mx[1] > mn[1]
                            && (mn[1] < 0.0 || mx[1] > 1.0) =>
                    {
                        extrapolate_ruled_v(&surf, mn[1].min(0.0), mx[1].max(1.0))
                            .map_err(|msg| drop("RuledSurf", &msg))?
                    }
                    _ => surf,
                };
                Ok(ConvertedSurface {
                    geometry: SolvedSurfaceGeometry::Nurbs(surf),
                    param_map: ruled_arc_param_map(curve1.as_ref(), curve2.as_ref()),
                    flip_normal: false,
                })
            }
            Self::Hermite {
                u_params,
                v_params,
                points_ft,
                du_ft,
                dv_ft,
                duv_ft,
                envelope,
                ..
            } => {
                let grid = HermiteGrid {
                    u_params,
                    v_params,
                    points_ft,
                    du_ft,
                    dv_ft,
                    duv_ft,
                };
                let surf = hermite_2d_to_nurbs_mm(&grid, *envelope)
                    .map_err(|msg| drop("HermiteSurf", &msg))?;
                Ok(ConvertedSurface {
                    geometry: SolvedSurfaceGeometry::Nurbs(surf),
                    param_map: ParamMap::Identity,
                    flip_normal: false,
                })
            }
        }
    }
}

fn convert_surf_rev(
    center_ft: [f64; 3],
    x_vec: [f64; 3],
    y_vec: [f64; 3],
    z_vec: [f64; 3],
    profile: &RevitCurve,
    envelope: Option<[[f64; 2]; 2]>,
) -> Result<ConvertedSurface, SurfaceDrop> {
    let drop = |msg: &str| SurfaceDrop {
        class_name: "SurfRev".to_owned(),
        reason: msg.to_owned(),
    };
    let x = space::unit_dir(x_vec).ok_or_else(|| drop("zero x axis"))?;
    let z = space::unit_dir(z_vec).ok_or_else(|| drop("zero z axis"))?;
    let left_handed = dot3(cross3(x_vec, y_vec), z_vec) < 0.0;
    let axis = if left_handed {
        Vector3::new(-z.x, -z.y, -z.z)
    } else {
        z
    };

    // Fast exact analytic reductions for GArc (Sphere / Torus) and GLine
    // (Cylinder / Plane / Cone).
    match profile {
        RevitCurve::Arc {
            center_ft: pc,
            x_vec: px,
            y_vec: py,
            radius_ft,
            ..
        } => {
            let rho = libm::hypot(pc[0], pc[1]);
            let arc_normal = cross3(*px, *py);
            let arc_in_meridian = dot3(arc_normal, [0.0, 0.0, 1.0]).abs() <= MERIDIAN_DOT_EPS;
            if rho <= AXIS_OFFSET_EPS_FT && *radius_ft > MIN_RADIUS_EPS_FT {
                let w_center = local_to_world(center_ft, x_vec, y_vec, z_vec, [0.0, 0.0, pc[2]]);
                let sphere = SphereSurface::try_new(
                    space::point_ft_to_mm(w_center),
                    axis,
                    x,
                    *radius_ft * FEET_TO_MM,
                )
                .map_err(&drop)?;
                return Ok(ConvertedSurface {
                    geometry: SolvedSurfaceGeometry::Sphere(sphere),
                    param_map: ParamMap::SurfRevAnalytic {
                        profile_az: 0.0,
                        left_handed,
                    },
                    flip_normal: left_handed,
                });
            }
            if arc_in_meridian && rho > AXIS_OFFSET_EPS_FT && *radius_ft > MIN_RADIUS_EPS_FT {
                let w_center = local_to_world(center_ft, x_vec, y_vec, z_vec, [0.0, 0.0, pc[2]]);
                let torus = TorusSurface::try_new(
                    space::point_ft_to_mm(w_center),
                    axis,
                    x,
                    rho * FEET_TO_MM,
                    *radius_ft * FEET_TO_MM,
                )
                .map_err(&drop)?;
                return Ok(ConvertedSurface {
                    geometry: SolvedSurfaceGeometry::Torus(torus),
                    param_map: ParamMap::SurfRevAnalytic {
                        profile_az: libm::atan2(pc[1], pc[0]),
                        left_handed,
                    },
                    flip_normal: left_handed,
                });
            }
        }
        RevitCurve::Line {
            origin_ft: po,
            dir: pd,
            ..
        } => {
            let p0 = *po;
            let r0 = libm::hypot(p0[0], p0[1]);
            let r_dir = libm::hypot(pd[0], pd[1]);
            let skew = (p0[0] * pd[1] - p0[1] * pd[0]).abs();
            let coplanar_with_axis = r0 <= AXIS_OFFSET_EPS_FT
                || r_dir <= MIN_DIR_EPS
                || skew <= AXIS_OFFSET_EPS_FT * r_dir;
            if coplanar_with_axis {
                let dr = if r0 > AXIS_OFFSET_EPS_FT {
                    (p0[0] * pd[0] + p0[1] * pd[1]) / r0
                } else {
                    r_dir
                };
                let dz = pd[2];
                if dr.abs() <= MIN_DIR_EPS && dz.abs() > MIN_DIR_EPS && r0 > MIN_RADIUS_EPS_FT {
                    let cyl = CylinderSurface::try_new(
                        space::point_ft_to_mm(center_ft),
                        axis,
                        x,
                        r0 * FEET_TO_MM,
                    )
                    .map_err(&drop)?;
                    return Ok(ConvertedSurface {
                        geometry: SolvedSurfaceGeometry::Cylinder(cyl),
                        param_map: ParamMap::SurfRevAnalytic {
                            profile_az: libm::atan2(p0[1], p0[0]),
                            left_handed,
                        },
                        flip_normal: left_handed,
                    });
                }
                if dz.abs() <= MIN_DIR_EPS && dr.abs() > MIN_DIR_EPS {
                    let w_origin =
                        local_to_world(center_ft, x_vec, y_vec, z_vec, [0.0, 0.0, p0[2]]);
                    let plane = PlaneSurface::try_new(space::point_ft_to_mm(w_origin), axis, x)
                        .map_err(&drop)?;
                    return Ok(ConvertedSurface {
                        geometry: SolvedSurfaceGeometry::Plane(plane),
                        param_map: ParamMap::SurfRevAnalytic {
                            profile_az: 0.0,
                            left_handed,
                        },
                        flip_normal: left_handed,
                    });
                }
                if dr.abs() > MIN_DIR_EPS && dz.abs() > MIN_DIR_EPS {
                    let t_apex = if r0 <= AXIS_OFFSET_EPS_FT {
                        0.0
                    } else {
                        -r0 / dr
                    };
                    let z_apex = p0[2] + t_apex * dz;
                    let half_angle = libm::atan2(dr.abs(), dz.abs());
                    let w_apex = local_to_world(center_ft, x_vec, y_vec, z_vec, [0.0, 0.0, z_apex]);
                    let cone = ConeSurface::try_new(
                        space::point_ft_to_mm(w_apex),
                        axis,
                        x,
                        0.0,
                        1.0,
                        half_angle,
                    )
                    .map_err(&drop)?;
                    return Ok(ConvertedSurface {
                        geometry: SolvedSurfaceGeometry::Cone(cone),
                        param_map: ParamMap::SurfRevAnalytic {
                            profile_az: libm::atan2(p0[1], p0[0]),
                            left_handed,
                        },
                        flip_normal: left_handed,
                    });
                }
            }
        }
        _ => {}
    }

    // General exact NURBS surface of revolution.
    let prof_nurbs = profile
        .to_nurbs_unit_domain_mm()
        .map_err(|d| drop(&format!("profile {}: {}", d.class_name, d.reason)))?;
    // Map profile from local frame into world millimetres.
    let world_prof = map_curve_local_to_world(&prof_nurbs, center_ft, x_vec, y_vec, z_vec)
        .ok_or_else(|| drop("failed to place revolution profile in world space"))?;
    let angle_range = envelope
        .map(|env| [env[0][0], env[1][0]])
        .filter(|r| r[1] > r[0])
        .unwrap_or([0.0, std::f64::consts::TAU]);
    let turn = RationalArc::circular(angle_range, [0.0, 1.0])
        .ok_or_else(|| drop("invalid revolution angle span"))?;
    let full = (angle_range[1] - angle_range[0] - std::f64::consts::TAU).abs() <= FULL_TURN_EPS;
    let axis_unit = UnitVector3::new(axis).ok_or_else(|| drop("invalid revolution axis"))?;
    let surf = NurbsSurface::revolved(
        &world_prof,
        space::point_ft_to_mm(center_ft),
        axis_unit,
        turn,
        full,
    )
    .map_err(|e| drop(&e.to_string()))?;
    let profile_arc = match profile {
        RevitCurve::Arc { end_params, .. } | RevitCurve::Ellipse { end_params, .. } => {
            RationalArc::circular(*end_params, [0.0, 1.0])
        }
        _ => None,
    };
    Ok(ConvertedSurface {
        geometry: SolvedSurfaceGeometry::Nurbs(surf),
        param_map: ParamMap::Revolved {
            profile_range: profile.end_params(),
            profile_arc,
            angle_range,
            angle_arc: Some(turn),
        },
        // Revolved swaps (u, v), reversing Pu x Pv relative to Revit's SurfRev.
        flip_normal: !left_handed,
    })
}

fn map_curve_local_to_world(
    local: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    center_ft: [f64; 3],
    x_vec: [f64; 3],
    y_vec: [f64; 3],
    z_vec: [f64; 3],
) -> Option<cadmpeg_ir::geometry::nurbs::NurbsCurve> {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles, WeightedPole};
    use cadmpeg_ir::scalar::FinitePoint3;

    let xform = |p_mm: Point3| {
        let lx = p_mm.x / FEET_TO_MM;
        let ly = p_mm.y / FEET_TO_MM;
        let lz = p_mm.z / FEET_TO_MM;
        let w = local_to_world(center_ft, x_vec, y_vec, z_vec, [lx, ly, lz]);
        FinitePoint3::new(space::point_ft_to_mm(w))
    };
    let poles = match local.pole_rows() {
        NurbsPoles::Polynomial { points } => {
            let mut out = Vec::with_capacity(points.len());
            for pt in points {
                out.push(xform(pt.get())?);
            }
            NurbsPoles::Polynomial { points: out }
        }
        NurbsPoles::Rational { points } => {
            let mut out = Vec::with_capacity(points.len());
            for wp in points {
                out.push(WeightedPole {
                    point: xform(wp.point.get())?,
                    weight: wp.weight,
                });
            }
            NurbsPoles::Rational { points: out }
        }
    };
    NurbsCurve::new(
        local.degree(),
        local.knots().clone(),
        poles,
        local.periodic(),
    )
    .ok()
}

struct HermiteGrid<'a> {
    u_params: &'a [f64],
    v_params: &'a [f64],
    points_ft: &'a [[f64; 3]],
    du_ft: &'a [[f64; 3]],
    dv_ft: &'a [[f64; 3]],
    duv_ft: &'a [[f64; 3]],
}

/// Converts a tensor-product bicubic Hermite patch grid (in feet) to an exact
/// piecewise bicubic C1 `NurbsSurface` with interior knot multiplicity 3 (in
/// millimetres), extending the end cell knot spans if `envelope` exceeds the
/// stored parameter grid.
fn hermite_2d_to_nurbs_mm(
    src: &HermiteGrid<'_>,
    envelope: Option<[[f64; 2]; 2]>,
) -> Result<NurbsSurface, String> {
    let nu = src.u_params.len();
    let nv = src.v_params.len();
    for pair in src.u_params.windows(2) {
        if !(pair[1] > pair[0] && pair[0].is_finite() && pair[1].is_finite()) {
            return Err("m_uParams must be finite and strictly increasing".to_owned());
        }
    }
    for pair in src.v_params.windows(2) {
        if !(pair[1] > pair[0] && pair[0].is_finite() && pair[1].is_finite()) {
            return Err("m_vParams must be finite and strictly increasing".to_owned());
        }
    }

    // Build effective knot lists (extending outer bounds if m_Envelope goes past).
    let mut u_ext = src.u_params.to_vec();
    let mut v_ext = src.v_params.to_vec();
    if let Some([mn, mx]) = envelope {
        if mn[0].is_finite() && mn[0] < u_ext[0] {
            u_ext[0] = mn[0];
        }
        if mx[0].is_finite() && mx[0] > u_ext[nu - 1] {
            u_ext[nu - 1] = mx[0];
        }
        if mn[1].is_finite() && mn[1] < v_ext[0] {
            v_ext[0] = mn[1];
        }
        if mx[1].is_finite() && mx[1] > v_ext[nv - 1] {
            v_ext[nv - 1] = mx[1];
        }
    }

    let u_knots = triple_interior_knots(&u_ext);
    let v_knots = triple_interior_knots(&v_ext);
    let pu_count = 3 * (nu - 1) + 1;
    let pv_count = 3 * (nv - 1) + 1;
    let mut grid: Vec<Vec<Point3>> = (0..pu_count)
        .map(|_| (0..pv_count).map(|_| Point3::new(0.0, 0.0, 0.0)).collect())
        .collect();

    for i in 0..nu - 1 {
        let u0 = u_ext[i];
        let u1 = u_ext[i + 1];
        let du = u1 - u0;
        for j in 0..nv - 1 {
            let v0 = v_ext[j];
            let v1 = v_ext[j + 1];
            let dv = v1 - v0;
            // Sample exact Hermite cell (extrapolated naturally when u_ext != u_params).
            let mut f = [[[0.0_f64; 3]; 4]; 4];
            for (a, &uu) in [u0, u1].iter().enumerate() {
                for (b, &vv) in [v0, v1].iter().enumerate() {
                    let (p, pu, pv, puv) = eval_hermite_2d_jets(src, i, j, uu, vv);
                    let ra = a * 2;
                    let cb = b * 2;
                    f[ra][cb] = p;
                    f[ra + 1][cb] = scale3(pu, du);
                    f[ra][cb + 1] = scale3(pv, dv);
                    f[ra + 1][cb + 1] = scale3(puv, du * dv);
                }
            }
            let bez = hermite_cell_to_bezier(&f);
            for (a, row) in bez.iter().enumerate() {
                for (b, pt) in row.iter().enumerate() {
                    grid[3 * i + a][3 * j + b] = space::point_ft_to_mm(*pt);
                }
            }
        }
    }

    NurbsSurface::new(
        NurbsSurfaceAxis::new(3, u_knots, false),
        NurbsSurfaceAxis::new(3, v_knots, false),
        NurbsPoleGrid::Polynomial { rows: grid },
        false,
    )
    .map_err(|e| e.to_string())
}

fn hermite_cell_to_bezier(f: &[[[f64; 3]; 4]; 4]) -> [[[f64; 3]; 4]; 4] {
    // Basis conversion matrix from [f(0), f'(0), f(1), f'(1)] to cubic Bezier.
    const M: [[f64; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [1.0, 1.0 / 3.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -1.0 / 3.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let mut tmp = [[[0.0_f64; 3]; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let mut acc = [0.0; 3];
            for k in 0..4 {
                for c in 0..3 {
                    acc[c] += M[i][k] * f[k][j][c];
                }
            }
            tmp[i][j] = acc;
        }
    }
    let mut out = [[[0.0_f64; 3]; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let mut acc = [0.0; 3];
            for k in 0..4 {
                for c in 0..3 {
                    acc[c] += tmp[i][k][c] * M[j][k];
                }
            }
            out[i][j] = acc;
        }
    }
    out
}

fn triple_interior_knots(params: &[f64]) -> Vec<f64> {
    let n = params.len();
    let mut knots = Vec::with_capacity(3 * n + 2);
    knots.extend(std::iter::repeat_n(params[0], 4));
    for &p in &params[1..n - 1] {
        knots.extend(std::iter::repeat_n(p, 3));
    }
    knots.extend(std::iter::repeat_n(params[n - 1], 4));
    knots
}

fn eval_hermite_2d(src: &HermiteGrid<'_>, u_param: f64, v_param: f64) -> Option<[f64; 3]> {
    let nu = src.u_params.len();
    let nv = src.v_params.len();
    if nu < 2 || nv < 2 {
        return None;
    }
    let mut cell_u = 0_usize;
    while cell_u + 2 < nu && u_param > src.u_params[cell_u + 1] {
        cell_u += 1;
    }
    let mut cell_v = 0_usize;
    while cell_v + 2 < nv && v_param > src.v_params[cell_v + 1] {
        cell_v += 1;
    }
    let (pos, _, _, _) = eval_hermite_2d_jets(src, cell_u, cell_v, u_param, v_param);
    Some(pos)
}

fn eval_hermite_2d_jets(
    src: &HermiteGrid<'_>,
    cell_u: usize,
    cell_v: usize,
    u_param: f64,
    v_param: f64,
) -> ([f64; 3], [f64; 3], [f64; 3], [f64; 3]) {
    let nu = src.u_params.len();
    let du = src.u_params[cell_u + 1] - src.u_params[cell_u];
    let dv = src.v_params[cell_v + 1] - src.v_params[cell_v];
    let local_u = (u_param - src.u_params[cell_u]) / du;
    let local_v = (v_param - src.v_params[cell_v]) / dv;
    let (hu, dhu) = hermite_basis(local_u);
    let (hv, dhv) = hermite_basis(local_v);

    let mut pos = [0.0; 3];
    let mut pu = [0.0; 3];
    let mut pv = [0.0; 3];
    let mut puv = [0.0; 3];
    for du_idx in 0..2 {
        for dv_idx in 0..2 {
            let idx = (cell_v + dv_idx) * nu + (cell_u + du_idx);
            let node_pt = src.points_ft[idx];
            let qu = scale3(src.du_ft[idx], du);
            let qv = scale3(src.dv_ft[idx], dv);
            let quv = scale3(src.duv_ft[idx], du * dv);
            let vals = [node_pt, qu, qv, quv];
            let bu = [hu[2 * du_idx], hu[2 * du_idx + 1]];
            let dbu = [dhu[2 * du_idx] / du, dhu[2 * du_idx + 1] / du];
            let bv = [hv[2 * dv_idx], hv[2 * dv_idx + 1]];
            let dbv = [dhv[2 * dv_idx] / dv, dhv[2 * dv_idx + 1] / dv];
            for (mi, &fu) in bu.iter().enumerate() {
                for (mj, &fv) in bv.iter().enumerate() {
                    let deriv = vals[mi + 2 * mj];
                    for axis_idx in 0..3 {
                        pos[axis_idx] += fu * fv * deriv[axis_idx];
                        pu[axis_idx] += dbu[mi] * fv * deriv[axis_idx];
                        pv[axis_idx] += fu * dbv[mj] * deriv[axis_idx];
                        puv[axis_idx] += dbu[mi] * dbv[mj] * deriv[axis_idx];
                    }
                }
            }
        }
    }
    (pos, pu, pv, puv)
}

#[inline]
fn hermite_basis(s: f64) -> ([f64; 4], [f64; 4]) {
    let s2 = s * s;
    let s3 = s2 * s;
    let h = [
        2.0 * s3 - 3.0 * s2 + 1.0,
        s3 - 2.0 * s2 + s,
        -2.0 * s3 + 3.0 * s2,
        s3 - s2,
    ];
    let dh = [
        6.0 * s2 - 6.0 * s,
        3.0 * s2 - 4.0 * s + 1.0,
        -6.0 * s2 + 6.0 * s,
        3.0 * s2 - 2.0 * s,
    ];
    (h, dh)
}

fn extrapolate_ruled_v(surf: &NurbsSurface, v0: f64, v1: f64) -> Result<NurbsSurface, String> {
    use cadmpeg_ir::geometry::nurbs::WeightedPole;
    use cadmpeg_ir::scalar::FinitePoint3;

    let lerp_pt = |a: Point3, b: Point3, v: f64| -> Option<Point3> {
        let p = Point3::new(
            (1.0 - v) * a.x + v * b.x,
            (1.0 - v) * a.y + v * b.y,
            (1.0 - v) * a.z + v * b.z,
        );
        (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
    };
    let grid = match surf.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                if row.len() != 2 {
                    return Err("ruled surface does not have 2 v-poles".to_owned());
                }
                let a = row[0].get();
                let b = row[1].get();
                let p0 = FinitePoint3::new(
                    lerp_pt(a, b, v0).ok_or_else(|| "non-finite ruled extrapolation".to_owned())?,
                )
                .ok_or_else(|| "non-finite ruled extrapolation".to_owned())?;
                let p1 = FinitePoint3::new(
                    lerp_pt(a, b, v1).ok_or_else(|| "non-finite ruled extrapolation".to_owned())?,
                )
                .ok_or_else(|| "non-finite ruled extrapolation".to_owned())?;
                out.push(vec![p0, p1]);
            }
            NurbsPoleGrid::Polynomial { rows: out }
        }
        NurbsPoleGrid::Rational { rows } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                if row.len() != 2 {
                    return Err("ruled surface does not have 2 v-poles".to_owned());
                }
                let wa = row[0].weight.get();
                let wb = row[1].weight.get();
                if (wa - wb).abs() > MIN_DIR_EPS * wa.abs().max(wb.abs()).max(1.0) {
                    return Err("ruled extrapolation requires matched rail weights".to_owned());
                }
                let a = row[0].point.get();
                let b = row[1].point.get();
                let p0 = FinitePoint3::new(
                    lerp_pt(a, b, v0).ok_or_else(|| "non-finite ruled extrapolation".to_owned())?,
                )
                .ok_or_else(|| "non-finite ruled extrapolation".to_owned())?;
                let p1 = FinitePoint3::new(
                    lerp_pt(a, b, v1).ok_or_else(|| "non-finite ruled extrapolation".to_owned())?,
                )
                .ok_or_else(|| "non-finite ruled extrapolation".to_owned())?;
                out.push(vec![
                    WeightedPole {
                        point: p0,
                        weight: row[0].weight,
                    },
                    WeightedPole {
                        point: p1,
                        weight: row[1].weight,
                    },
                ]);
            }
            NurbsPoleGrid::Rational { rows: out }
        }
    };
    NurbsSurface::new(
        NurbsSurfaceAxis::new(surf.u_degree(), surf.u_knots().clone(), surf.u_periodic()),
        NurbsSurfaceAxis::new(1, vec![v0, v0, v1, v1], false),
        grid,
        surf.normal_reversed(),
    )
    .map_err(|e| e.to_string())
}

fn ruled_arc_param_map(curve1: Option<&RevitCurve>, curve2: Option<&RevitCurve>) -> ParamMap {
    let arc_of = |c: &RevitCurve| match c {
        RevitCurve::Arc { end_params, .. } | RevitCurve::Ellipse { end_params, .. } => {
            RationalArc::circular(*end_params, [0.0, 1.0])
        }
        _ => None,
    };
    match (curve1, curve2) {
        (Some(c1), None) => arc_of(c1).map_or(ParamMap::Identity, |arc| ParamMap::RuledArc { arc }),
        (None, Some(c2)) => arc_of(c2).map_or(ParamMap::Identity, |arc| ParamMap::RuledArc { arc }),
        (Some(c1), Some(c2)) => match (arc_of(c1), arc_of(c2)) {
            (Some(a1), Some(a2)) => {
                let r1 = a1.range();
                let r2 = a2.range();
                let s1 = r1[1] - r1[0];
                let s2 = r2[1] - r2[0];
                if a1.spans() == a2.spans() && (s1 - s2).abs() <= RULED_SPAN_MATCH_EPS {
                    ParamMap::RuledArc { arc: a1 }
                } else {
                    ParamMap::RuledProject
                }
            }
            (Some(_), None) | (None, Some(_)) => ParamMap::RuledProject,
            (None, None) => ParamMap::Identity,
        },
        (None, None) => ParamMap::Identity,
    }
}

fn eval_de_boor_4(
    deg: usize,
    knots: &[f64],
    pts_w: &[[f64; 4]],
    param: f64,
    work: &mut Vec<[f64; 4]>,
) -> Option<[f64; 4]> {
    let count = pts_w.len();
    if deg > MAX_NURBS_DEGREE || count <= deg || knots.len() < count + deg + 1 {
        return None;
    }
    let t_min = knots[deg];
    let t_max = knots[count];
    let clamped = param.clamp(t_min, t_max);
    let mut knot_idx = deg;
    if clamped >= t_max {
        knot_idx = count - 1;
        while knot_idx > deg && knots[knot_idx] >= t_max {
            knot_idx -= 1;
        }
    } else {
        while knot_idx + 1 < count && knots[knot_idx + 1] <= clamped {
            knot_idx += 1;
        }
    }
    work.clear();
    work.extend_from_slice(&pts_w[knot_idx - deg..=knot_idx]);
    for level in 1..=deg {
        for j in (level..=deg).rev() {
            let idx = knot_idx - deg + j;
            let left = knots[idx];
            let right = knots[idx + deg + 1 - level];
            let denom = right - left;
            let alpha = if denom.abs() <= 1.0e-18 {
                0.0
            } else {
                (clamped - left) / denom
            };
            let prev = work[j - 1];
            let cur = work[j];
            work[j] = [
                (1.0 - alpha) * prev[0] + alpha * cur[0],
                (1.0 - alpha) * prev[1] + alpha * cur[1],
                (1.0 - alpha) * prev[2] + alpha * cur[2],
                (1.0 - alpha) * prev[3] + alpha * cur[3],
            ];
        }
    }
    Some(work[deg])
}

struct NurbsScratch {
    row_pts: Vec<[f64; 4]>,
    col_buf: Vec<[f64; 4]>,
    work: Vec<[f64; 4]>,
}

impl NurbsScratch {
    fn new() -> Self {
        Self {
            row_pts: Vec::new(),
            col_buf: Vec::new(),
            work: Vec::new(),
        }
    }
}

fn eval_nurbs_surface_mm(
    surf: &NurbsSurface,
    u: f64,
    v: f64,
    scratch: &mut NurbsScratch,
) -> Option<[f64; 3]> {
    let v_deg = usize::try_from(surf.v_degree()).ok()?;
    let u_deg = usize::try_from(surf.u_degree()).ok()?;
    if u_deg > MAX_NURBS_DEGREE || v_deg > MAX_NURBS_DEGREE {
        return None;
    }
    let v_knots = surf.v_knots();
    let u_knots = surf.u_knots();
    scratch.row_pts.clear();
    match surf.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            for row in rows {
                scratch.col_buf.clear();
                for fp in row {
                    let p = fp.get();
                    scratch.col_buf.push([p.x, p.y, p.z, 1.0]);
                }
                scratch.row_pts.push(eval_de_boor_4(
                    v_deg,
                    v_knots,
                    &scratch.col_buf,
                    v,
                    &mut scratch.work,
                )?);
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for row in rows {
                scratch.col_buf.clear();
                for wp in row {
                    let p = wp.point.get();
                    let w = wp.weight.get();
                    scratch.col_buf.push([p.x * w, p.y * w, p.z * w, w]);
                }
                scratch.row_pts.push(eval_de_boor_4(
                    v_deg,
                    v_knots,
                    &scratch.col_buf,
                    v,
                    &mut scratch.work,
                )?);
            }
        }
    }
    let out = eval_de_boor_4(u_deg, u_knots, &scratch.row_pts, u, &mut scratch.work)?;
    if !out[3].is_finite() || out[3].abs() <= 1.0e-18 {
        return None;
    }
    Some([out[0] / out[3], out[1] / out[3], out[2] / out[3]])
}

fn project_onto_nurbs(surf: &NurbsSurface, target: [f64; 3], seed_uv: [f64; 2]) -> [f64; 2] {
    let Ok(u_deg) = usize::try_from(surf.u_degree()) else {
        return seed_uv;
    };
    let Ok(v_deg) = usize::try_from(surf.v_degree()) else {
        return seed_uv;
    };
    if u_deg > MAX_NURBS_DEGREE || v_deg > MAX_NURBS_DEGREE {
        return seed_uv;
    }
    let u_knots = surf.u_knots();
    let v_knots = surf.v_knots();
    let (u_count, v_count) = match surf.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => (rows.len(), rows.first().map_or(0, Vec::len)),
        NurbsPoleGrid::Rational { rows } => (rows.len(), rows.first().map_or(0, Vec::len)),
    };
    let (Some(&u_min), Some(&u_max), Some(&v_min), Some(&v_max)) = (
        u_knots.get(u_deg),
        u_knots.get(u_count),
        v_knots.get(v_deg),
        v_knots.get(v_count),
    ) else {
        return seed_uv;
    };
    let mut u = seed_uv[0].clamp(u_min, u_max);
    let mut v = seed_uv[1].clamp(v_min, v_max);
    let eps = NURBS_PROJ_FD_STEP;
    let mut scratch = NurbsScratch::new();
    for _ in 0..16 {
        let Some(p) = eval_nurbs_surface_mm(surf, u, v, &mut scratch) else {
            break;
        };
        let r = sub3(p, target);
        if dot3(r, r) < NURBS_PROJ_RESIDUAL_SQ_EPS {
            break;
        }
        let u_lo = (u - eps).max(u_min);
        let u_hi = (u + eps).min(u_max);
        let v_lo = (v - eps).max(v_min);
        let v_hi = (v + eps).min(v_max);
        let u_step = u_hi - u_lo;
        let v_step = v_hi - v_lo;
        if u_step <= NURBS_PROJ_STEP_EPS || v_step <= NURBS_PROJ_STEP_EPS {
            break;
        }
        let (Some(pu0), Some(pu1), Some(pv0), Some(pv1)) = (
            eval_nurbs_surface_mm(surf, u_lo, v, &mut scratch),
            eval_nurbs_surface_mm(surf, u_hi, v, &mut scratch),
            eval_nurbs_surface_mm(surf, u, v_lo, &mut scratch),
            eval_nurbs_surface_mm(surf, u, v_hi, &mut scratch),
        ) else {
            break;
        };
        let du = scale3(sub3(pu1, pu0), 1.0 / u_step);
        let dv = scale3(sub3(pv1, pv0), 1.0 / v_step);
        let a11 = dot3(du, du);
        let a12 = dot3(du, dv);
        let a22 = dot3(dv, dv);
        let b1 = -dot3(du, r);
        let b2 = -dot3(dv, r);
        let det = a11 * a22 - a12 * a12;
        if !det.is_finite() || det.abs() <= NURBS_PROJ_DET_EPS {
            break;
        }
        let next_u = (u + (a22 * b1 - a12 * b2) / det).clamp(u_min, u_max);
        let next_v = (v + (-a12 * b1 + a11 * b2) / det).clamp(v_min, v_max);
        if (next_u - u).abs() + (next_v - v).abs() <= NURBS_PROJ_UV_DELTA_EPS {
            u = next_u;
            v = next_v;
            break;
        }
        u = next_u;
        v = next_v;
    }
    [u, v]
}

fn eval_ruled_end(
    curve: Option<&RevitCurve>,
    fallback: Option<[f64; 3]>,
    u: f64,
) -> Option<[f64; 3]> {
    if let Some(c) = curve {
        let [t0, t1] = c.end_params();
        c.eval_ft(t0 + u * (t1 - t0))
    } else {
        fallback
    }
}

fn follow_optional_curve(
    graph: &ObjectGraph,
    surf_idx: usize,
    obj: &GraphObject,
    field: &str,
) -> Result<Option<RevitCurve>, SurfaceDrop> {
    let Some(ptr) = obj.field(field).and_then(FieldValue::as_ptr) else {
        return Ok(None);
    };
    if ptr.is_null() {
        return Ok(None);
    }
    let idx = graph.follow(surf_idx, ptr).ok_or_else(|| SurfaceDrop {
        class_name: obj.class_name.to_string(),
        reason: format!("dangling {field}"),
    })?;
    let cobj = graph.objects.get(idx).ok_or_else(|| SurfaceDrop {
        class_name: obj.class_name.to_string(),
        reason: format!("missing target for {field}"),
    })?;
    let curve = curves::parse_curve(cobj).map_err(|d| SurfaceDrop {
        class_name: obj.class_name.to_string(),
        reason: format!("{field} {}: {}", d.class_name, d.reason),
    })?;
    Ok(Some(curve))
}

type FrameFt = ([f64; 3], [f64; 3], [f64; 3], [f64; 3]);

fn parse_frame(obj: &GraphObject) -> Option<FrameFt> {
    Some((
        obj.field("m_center")?.as_point3_ft()?,
        obj.field("m_xVec")?.as_point3_ft()?,
        obj.field("m_yVec")?.as_point3_ft()?,
        obj.field("m_zVec")?.as_point3_ft()?,
    ))
}

fn parse_envelope(obj: &GraphObject) -> Option<[[f64; 2]; 2]> {
    let corners = obj.field("m_Envelope")?.get("m_corners")?.as_array()?;
    if corners.len() != 2 {
        return None;
    }
    let a = corners[0].as_array()?;
    let b = corners[1].as_array()?;
    if a.len() != 2 || b.len() != 2 {
        return None;
    }
    Some([
        [a[0].as_f64()?, a[1].as_f64()?],
        [b[0].as_f64()?, b[1].as_f64()?],
    ])
}

fn parse_f64_vec(obj: &GraphObject, field: &str) -> Option<Vec<f64>> {
    let arr = obj.field(field)?.as_array()?;
    arr.iter().map(FieldValue::as_f64).collect()
}

#[inline]
fn local_to_world(
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    z: [f64; 3],
    q: [f64; 3],
) -> [f64; 3] {
    [
        origin[0] + q[0] * x[0] + q[1] * y[0] + q[2] * z[0],
        origin[1] + q[0] * x[1] + q[1] * y[1] + q[2] * z[1],
        origin[2] + q[0] * x[2] + q[1] * y[2] + q[2] * z[2],
    ]
}

#[inline]
fn scale3(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

#[inline]
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn norm3(v: [f64; 3]) -> f64 {
    libm::sqrt(dot3(v, v))
}
