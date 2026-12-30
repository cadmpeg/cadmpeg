// SPDX-License-Identifier: Apache-2.0
//! Decoding and exact CADIR conversion of Revit `GCurve` carriers.

use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles, WeightedPole};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, NonZeroReal};

use crate::reader::GraphObject;
use crate::space::{self, FEET_TO_MM};
use crate::value::FieldValue;

/// Parsed Revit curve stored in internal units (feet, radians) for exact
/// evaluation and CADIR conversion.
#[derive(Debug, Clone)]
pub(crate) enum RevitCurve {
    Line {
        origin_ft: [f64; 3],
        dir: [f64; 3],
        end_params: [f64; 2],
    },
    Arc {
        center_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        radius_ft: f64,
        end_params: [f64; 2],
    },
    Ellipse {
        center_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        x_len_ft: f64,
        y_len_ft: f64,
        end_params: [f64; 2],
    },
    Hermite {
        params: Vec<f64>,
        points_ft: Vec<[f64; 3]>,
        tangents_ft: Vec<[f64; 3]>,
        end_params: [f64; 2],
    },
    Nurb {
        degree: u32,
        rational: bool,
        points_ft: Vec<[f64; 3]>,
        weights: Vec<f64>,
        knots: Vec<f64>,
        end_params: [f64; 2],
    },
    Helix {
        base_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        z_vec: [f64; 3],
        radius_ft: f64,
        pitch_over_2pi_ft: f64,
        end_params: [f64; 2],
    },
}

/// Reason a Revit curve cannot be converted into an exact CADIR carrier.
#[derive(Debug, Clone)]
pub(crate) struct CurveDrop {
    pub(crate) class_name: String,
    pub(crate) reason: String,
}

/// Exact CADIR representation of a curve (either solved or procedural).
pub(crate) enum ConvertedCurve {
    Solved {
        geometry: SolvedCurveGeometry,
        range: Option<[f64; 2]>,
    },
    Procedural(Box<ProceduralCurveDefinition>),
}

/// Reads a Revit `GCurve` object into [`RevitCurve`].
pub(crate) fn parse_curve(obj: &GraphObject) -> Result<RevitCurve, CurveDrop> {
    let cls = obj.class_name.as_ref();
    let end_params = parse_end_params(obj);
    let drop = |reason: &str| CurveDrop {
        class_name: cls.to_owned(),
        reason: reason.to_owned(),
    };
    match cls {
        "GLine" => {
            let origin_ft = obj
                .field("m_origin")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_origin"))?;
            let dir = obj
                .field("m_dirVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_dirVec"))?;
            Ok(RevitCurve::Line {
                origin_ft,
                dir,
                end_params,
            })
        }
        "GArc" => {
            let center_ft = obj
                .field("m_center")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_center"))?;
            let x_vec = obj
                .field("m_xVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_xVec"))?;
            let y_vec = obj
                .field("m_yVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_yVec"))?;
            let radius_ft = obj
                .field("m_radius")
                .and_then(FieldValue::as_f64)
                .ok_or_else(|| drop("missing m_radius"))?;
            Ok(RevitCurve::Arc {
                center_ft,
                x_vec,
                y_vec,
                radius_ft,
                end_params,
            })
        }
        "GEllipse" => {
            let center_ft = obj
                .field("m_center")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_center"))?;
            let x_vec = obj
                .field("m_xVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_xVec"))?;
            let y_vec = obj
                .field("m_yVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_yVec"))?;
            let x_len_ft = obj
                .field("m_xLen")
                .and_then(FieldValue::as_f64)
                .ok_or_else(|| drop("missing m_xLen"))?;
            let y_len_ft = obj
                .field("m_yLen")
                .and_then(FieldValue::as_f64)
                .ok_or_else(|| drop("missing m_yLen"))?;
            Ok(RevitCurve::Ellipse {
                center_ft,
                x_vec,
                y_vec,
                x_len_ft,
                y_len_ft,
                end_params,
            })
        }
        "GHermiteSpline" => {
            let nodes = obj
                .field("m_NodeArray")
                .and_then(FieldValue::as_array)
                .ok_or_else(|| drop("missing m_NodeArray"))?;
            if nodes.len() < 2 {
                return Err(drop("fewer than two Hermite nodes"));
            }
            let mut params = Vec::with_capacity(nodes.len());
            let mut points_ft = Vec::with_capacity(nodes.len());
            let mut tangents_ft = Vec::with_capacity(nodes.len());
            for node in nodes {
                let nobj = node
                    .as_obj()
                    .ok_or_else(|| drop("malformed Hermite node"))?;
                let t = nobj
                    .f64_field("m_iParametr")
                    .ok_or_else(|| drop("missing m_iParametr"))?;
                let p = nobj
                    .get("m_iPoint")
                    .and_then(FieldValue::as_point3_ft)
                    .ok_or_else(|| drop("missing m_iPoint"))?;
                let d = nobj
                    .get("m_iTangent")
                    .and_then(FieldValue::as_point3_ft)
                    .ok_or_else(|| drop("missing m_iTangent"))?;
                params.push(t);
                points_ft.push(p);
                tangents_ft.push(d);
            }
            Ok(RevitCurve::Hermite {
                params,
                points_ft,
                tangents_ft,
                end_params,
            })
        }
        "GNurbSpline" => {
            let degree_i = obj
                .field("m_Degree")
                .and_then(FieldValue::as_i64)
                .ok_or_else(|| drop("missing m_Degree"))?;
            let degree = u32::try_from(degree_i).map_err(|_| drop("invalid m_Degree"))?;
            if degree > 25 {
                return Err(drop("NURBS degree exceeds cap"));
            }
            let rational = obj
                .field("m_Rational")
                .and_then(FieldValue::as_bool)
                .unwrap_or(false);
            let ctrls = obj
                .field("m_ctrlPoints")
                .and_then(FieldValue::as_array)
                .ok_or_else(|| drop("missing m_ctrlPoints"))?;
            let knots_arr = obj
                .field("m_Knots")
                .and_then(FieldValue::as_array)
                .ok_or_else(|| drop("missing m_Knots"))?;
            let mut points_ft = Vec::with_capacity(ctrls.len());
            let mut weights = Vec::with_capacity(ctrls.len());
            for cp in ctrls {
                let cobj = cp.as_obj().ok_or_else(|| drop("malformed control point"))?;
                let p = cobj
                    .get("m_Point")
                    .and_then(FieldValue::as_point3_ft)
                    .ok_or_else(|| drop("missing control m_Point"))?;
                let w = cobj.f64_field("m_w").unwrap_or(1.0);
                points_ft.push(p);
                weights.push(w);
            }
            let mut knots = Vec::with_capacity(knots_arr.len());
            for k in knots_arr {
                knots.push(k.as_f64().ok_or_else(|| drop("non-numeric knot"))?);
            }
            Ok(RevitCurve::Nurb {
                degree,
                rational,
                points_ft,
                weights,
                knots,
                end_params,
            })
        }
        "GCylindricalHelix" => {
            let base_ft = obj
                .field("m_basePnt")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_basePnt"))?;
            let x_vec = obj
                .field("m_xVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_xVec"))?;
            let y_vec = obj
                .field("m_yVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_yVec"))?;
            let z_vec = obj
                .field("m_zVec")
                .and_then(FieldValue::as_point3_ft)
                .ok_or_else(|| drop("missing m_zVec"))?;
            let radius_ft = obj
                .field("m_radius")
                .and_then(FieldValue::as_f64)
                .ok_or_else(|| drop("missing m_radius"))?;
            let pitch_over_2pi_ft = obj
                .field("m_pitchOver2PI")
                .and_then(FieldValue::as_f64)
                .ok_or_else(|| drop("missing m_pitchOver2PI"))?;
            Ok(RevitCurve::Helix {
                base_ft,
                x_vec,
                y_vec,
                z_vec,
                radius_ft,
                pitch_over_2pi_ft,
                end_params,
            })
        }
        _ => Err(drop("unsupported curve class")),
    }
}

impl RevitCurve {
    /// Returns the stored `[t0, t1]` parameter interval.
    pub(crate) const fn end_params(&self) -> [f64; 2] {
        match self {
            Self::Line { end_params, .. }
            | Self::Arc { end_params, .. }
            | Self::Ellipse { end_params, .. }
            | Self::Hermite { end_params, .. }
            | Self::Nurb { end_params, .. }
            | Self::Helix { end_params, .. } => *end_params,
        }
    }

    /// Evaluates the curve at parameter `t` in feet.
    pub(crate) fn eval_ft(&self, t: f64) -> Option<[f64; 3]> {
        match self {
            Self::Line { origin_ft, dir, .. } => Some([
                origin_ft[0] + t * dir[0],
                origin_ft[1] + t * dir[1],
                origin_ft[2] + t * dir[2],
            ]),
            Self::Arc {
                center_ft,
                x_vec,
                y_vec,
                radius_ft,
                ..
            } => {
                let (s, c) = libm::sincos(t);
                Some([
                    center_ft[0] + radius_ft * (c * x_vec[0] + s * y_vec[0]),
                    center_ft[1] + radius_ft * (c * x_vec[1] + s * y_vec[1]),
                    center_ft[2] + radius_ft * (c * x_vec[2] + s * y_vec[2]),
                ])
            }
            Self::Ellipse {
                center_ft,
                x_vec,
                y_vec,
                x_len_ft,
                y_len_ft,
                ..
            } => {
                let (s, c) = libm::sincos(t);
                Some([
                    center_ft[0] + x_len_ft * c * x_vec[0] + y_len_ft * s * y_vec[0],
                    center_ft[1] + x_len_ft * c * x_vec[1] + y_len_ft * s * y_vec[1],
                    center_ft[2] + x_len_ft * c * x_vec[2] + y_len_ft * s * y_vec[2],
                ])
            }
            Self::Hermite {
                params,
                points_ft,
                tangents_ft,
                ..
            } => eval_hermite_1d(params, points_ft, tangents_ft, t),
            Self::Nurb {
                degree,
                points_ft,
                weights,
                knots,
                ..
            } => {
                let deg = usize::try_from(*degree).ok()?;
                eval_nurbs_1d(deg, points_ft, weights, knots, t)
            }
            Self::Helix {
                base_ft,
                x_vec,
                y_vec,
                z_vec,
                radius_ft,
                pitch_over_2pi_ft,
                ..
            } => {
                let (s, c) = libm::sincos(t);
                let z = pitch_over_2pi_ft * t;
                Some([
                    base_ft[0] + radius_ft * (c * x_vec[0] + s * y_vec[0]) + z * z_vec[0],
                    base_ft[1] + radius_ft * (c * x_vec[1] + s * y_vec[1]) + z * z_vec[1],
                    base_ft[2] + radius_ft * (c * x_vec[2] + s * y_vec[2]) + z * z_vec[2],
                ])
            }
        }
    }

    /// Converts this curve to an exact CADIR curve in millimetres.
    pub(crate) fn to_cadir(&self) -> Result<ConvertedCurve, CurveDrop> {
        let drop = |cls: &str, msg: &str| CurveDrop {
            class_name: cls.to_owned(),
            reason: msg.to_owned(),
        };
        match self {
            Self::Line {
                origin_ft,
                dir,
                end_params,
            } => {
                let dir_len = norm3(*dir);
                let unit =
                    space::unit_dir(*dir).ok_or_else(|| drop("GLine", "degenerate direction"))?;
                let origin = space::point_ft_to_mm(*origin_ft);
                let line = LineCurve::try_new(origin, unit).map_err(|e| drop("GLine", e))?;
                let scale = dir_len * FEET_TO_MM;
                let range = ordered_pair(end_params[0] * scale, end_params[1] * scale);
                Ok(ConvertedCurve::Solved {
                    geometry: SolvedCurveGeometry::Line(line),
                    range,
                })
            }
            Self::Arc {
                center_ft,
                x_vec,
                y_vec,
                radius_ft,
                end_params,
            } => {
                let x = space::unit_dir(*x_vec).ok_or_else(|| drop("GArc", "zero x vector"))?;
                let y = space::unit_dir(*y_vec).ok_or_else(|| drop("GArc", "zero y vector"))?;
                let axis = x.cross(y);
                let axis_unit = space::unit_dir([axis.x, axis.y, axis.z])
                    .ok_or_else(|| drop("GArc", "collinear frame"))?;
                let center = space::point_ft_to_mm(*center_ft);
                let circle = CircleCurve::try_new(center, axis_unit, x, *radius_ft * FEET_TO_MM)
                    .map_err(|e| drop("GArc", e))?;
                Ok(ConvertedCurve::Solved {
                    geometry: SolvedCurveGeometry::Circle(circle),
                    range: canonical_periodic_range(end_params[0], end_params[1]),
                })
            }
            Self::Ellipse {
                center_ft,
                x_vec,
                y_vec,
                x_len_ft,
                y_len_ft,
                end_params,
            } => {
                let (major_vec, minor_vec, major_len, minor_len, range) = if *x_len_ft >= *y_len_ft
                {
                    (
                        *x_vec,
                        *y_vec,
                        *x_len_ft,
                        *y_len_ft,
                        canonical_periodic_range(end_params[0], end_params[1]),
                    )
                } else {
                    (
                        *y_vec,
                        [-x_vec[0], -x_vec[1], -x_vec[2]],
                        *y_len_ft,
                        *x_len_ft,
                        canonical_periodic_range(
                            end_params[0] - std::f64::consts::FRAC_PI_2,
                            end_params[1] - std::f64::consts::FRAC_PI_2,
                        ),
                    )
                };
                let maj = space::unit_dir(major_vec)
                    .ok_or_else(|| drop("GEllipse", "zero major axis"))?;
                let min = space::unit_dir(minor_vec)
                    .ok_or_else(|| drop("GEllipse", "zero minor axis"))?;
                let axis = maj.cross(min);
                let axis_unit = space::unit_dir([axis.x, axis.y, axis.z])
                    .ok_or_else(|| drop("GEllipse", "collinear frame"))?;
                let center = space::point_ft_to_mm(*center_ft);
                let ellipse = EllipseCurve::try_new(
                    center,
                    axis_unit,
                    maj,
                    major_len * FEET_TO_MM,
                    minor_len * FEET_TO_MM,
                )
                .map_err(|e| drop("GEllipse", e))?;
                Ok(ConvertedCurve::Solved {
                    geometry: SolvedCurveGeometry::Ellipse(ellipse),
                    range,
                })
            }
            Self::Hermite { end_params, .. } => {
                let nurbs = self.to_nurbs_mm_raw()?;
                Ok(ConvertedCurve::Solved {
                    geometry: SolvedCurveGeometry::Nurbs(nurbs),
                    range: ordered_pair(end_params[0], end_params[1]),
                })
            }
            Self::Nurb { end_params, .. } => {
                let nurbs = self.to_nurbs_mm_raw()?;
                Ok(ConvertedCurve::Solved {
                    geometry: SolvedCurveGeometry::Nurbs(nurbs),
                    range: ordered_pair(end_params[0], end_params[1]),
                })
            }
            Self::Helix {
                base_ft,
                x_vec,
                y_vec,
                z_vec,
                radius_ft,
                pitch_over_2pi_ft,
                end_params,
            } => {
                let x =
                    space::unit_dir(*x_vec).ok_or_else(|| drop("GCylindricalHelix", "zero x"))?;
                let y =
                    space::unit_dir(*y_vec).ok_or_else(|| drop("GCylindricalHelix", "zero y"))?;
                let z =
                    space::unit_dir(*z_vec).ok_or_else(|| drop("GCylindricalHelix", "zero z"))?;
                let r_mm = *radius_ft * FEET_TO_MM;
                let pitch_mm = std::f64::consts::TAU * *pitch_over_2pi_ft * FEET_TO_MM;
                let frame = HelixFrame {
                    center: space::point_ft_to_mm(*base_ft),
                    major: Vector3::new(x.x * r_mm, x.y * r_mm, x.z * r_mm),
                    minor: Vector3::new(y.x * r_mm, y.y * r_mm, y.z * r_mm),
                    pitch: Vector3::new(z.x * pitch_mm, z.y * pitch_mm, z.z * pitch_mm),
                    axis: z,
                };
                let helix = HelixCurveConstruction::try_new(*end_params, frame, 0.0, None)
                    .map_err(|e| drop("GCylindricalHelix", e))?;
                Ok(ConvertedCurve::Procedural(Box::new(
                    ProceduralCurveDefinition::Helix(helix),
                )))
            }
        }
    }

    /// Converts this curve into an exact [`NurbsCurve`] in millimetres with
    /// knot domain normalized to `[0.0, 1.0]` for ruled/revolved surface
    /// construction.
    pub(crate) fn to_nurbs_unit_domain_mm(&self) -> Result<NurbsCurve, CurveDrop> {
        let curve = self.to_nurbs_mm_raw()?;
        reparameterize_curve_unit(&curve).ok_or_else(|| CurveDrop {
            class_name: "NurbsCurve".to_owned(),
            reason: "failed to normalize knot domain to [0, 1]".to_owned(),
        })
    }

    /// Converts this curve into an exact [`NurbsCurve`] in millimetres keeping
    /// its native parameter domain where possible.
    pub(crate) fn to_nurbs_mm_raw(&self) -> Result<NurbsCurve, CurveDrop> {
        match self {
            Self::Line {
                origin_ft,
                dir,
                end_params,
            } => {
                let [t0, t1] = *end_params;
                let p0 = [
                    (origin_ft[0] + t0 * dir[0]) * FEET_TO_MM,
                    (origin_ft[1] + t0 * dir[1]) * FEET_TO_MM,
                    (origin_ft[2] + t0 * dir[2]) * FEET_TO_MM,
                ];
                let p1 = [
                    (origin_ft[0] + t1 * dir[0]) * FEET_TO_MM,
                    (origin_ft[1] + t1 * dir[1]) * FEET_TO_MM,
                    (origin_ft[2] + t1 * dir[2]) * FEET_TO_MM,
                ];
                let (k0, k1) = if t1 > t0 { (t0, t1) } else { (0.0, 1.0) };
                let (q0, q1) = if t1 > t0 { (p0, p1) } else { (p1, p0) };
                NurbsCurve::new(
                    1,
                    vec![k0, k0, k1, k1],
                    NurbsPoles::Polynomial {
                        points: vec![
                            Point3::new(q0[0], q0[1], q0[2]),
                            Point3::new(q1[0], q1[1], q1[2]),
                        ],
                    },
                    false,
                )
                .map_err(|e| CurveDrop {
                    class_name: "GLine".to_owned(),
                    reason: e.to_string(),
                })
            }
            Self::Arc {
                center_ft,
                x_vec,
                y_vec,
                radius_ft,
                end_params,
            } => {
                let arc = cadmpeg_ir::geometry::nurbs::arc::RationalArc::circular(
                    *end_params,
                    [0.0, 1.0],
                )
                .ok_or_else(|| CurveDrop {
                    class_name: "GArc".to_owned(),
                    reason: "invalid circular arc range".to_owned(),
                })?;
                let center = Point3::new(
                    center_ft[0] * FEET_TO_MM,
                    center_ft[1] * FEET_TO_MM,
                    center_ft[2] * FEET_TO_MM,
                );
                let rx = Vector3::new(
                    x_vec[0] * radius_ft * FEET_TO_MM,
                    x_vec[1] * radius_ft * FEET_TO_MM,
                    x_vec[2] * radius_ft * FEET_TO_MM,
                );
                let ry = Vector3::new(
                    y_vec[0] * radius_ft * FEET_TO_MM,
                    y_vec[1] * radius_ft * FEET_TO_MM,
                    y_vec[2] * radius_ft * FEET_TO_MM,
                );
                arc.curve(center, rx, ry).map_err(|e| CurveDrop {
                    class_name: "GArc".to_owned(),
                    reason: e.to_string(),
                })
            }
            Self::Ellipse {
                center_ft,
                x_vec,
                y_vec,
                x_len_ft,
                y_len_ft,
                end_params,
            } => {
                let arc = cadmpeg_ir::geometry::nurbs::arc::RationalArc::circular(
                    *end_params,
                    [0.0, 1.0],
                )
                .ok_or_else(|| CurveDrop {
                    class_name: "GEllipse".to_owned(),
                    reason: "invalid ellipse arc range".to_owned(),
                })?;
                let center = Point3::new(
                    center_ft[0] * FEET_TO_MM,
                    center_ft[1] * FEET_TO_MM,
                    center_ft[2] * FEET_TO_MM,
                );
                let rx = Vector3::new(
                    x_vec[0] * x_len_ft * FEET_TO_MM,
                    x_vec[1] * x_len_ft * FEET_TO_MM,
                    x_vec[2] * x_len_ft * FEET_TO_MM,
                );
                let ry = Vector3::new(
                    y_vec[0] * y_len_ft * FEET_TO_MM,
                    y_vec[1] * y_len_ft * FEET_TO_MM,
                    y_vec[2] * y_len_ft * FEET_TO_MM,
                );
                arc.curve(center, rx, ry).map_err(|e| CurveDrop {
                    class_name: "GEllipse".to_owned(),
                    reason: e.to_string(),
                })
            }
            Self::Hermite {
                params,
                points_ft,
                tangents_ft,
                end_params,
            } => {
                hermite_1d_to_nurbs_mm(params, points_ft, tangents_ft, *end_params).map_err(|msg| {
                    CurveDrop {
                        class_name: "GHermiteSpline".to_owned(),
                        reason: msg,
                    }
                })
            }
            Self::Nurb {
                degree,
                rational,
                points_ft,
                weights,
                knots,
                ..
            } => {
                let poles = if *rational {
                    let mut wps = Vec::with_capacity(points_ft.len());
                    for (p, &w) in points_ft.iter().zip(weights.iter()) {
                        let pt = FinitePoint3::new(space::point_ft_to_mm(*p)).ok_or_else(|| {
                            CurveDrop {
                                class_name: "GNurbSpline".to_owned(),
                                reason: "non-finite control point".to_owned(),
                            }
                        })?;
                        let weight = NonZeroReal::new(w).ok_or_else(|| CurveDrop {
                            class_name: "GNurbSpline".to_owned(),
                            reason: "zero or non-finite weight".to_owned(),
                        })?;
                        wps.push(WeightedPole { point: pt, weight });
                    }
                    NurbsPoles::Rational { points: wps }
                } else {
                    let mut pts = Vec::with_capacity(points_ft.len());
                    for p in points_ft {
                        let pt = FinitePoint3::new(space::point_ft_to_mm(*p)).ok_or_else(|| {
                            CurveDrop {
                                class_name: "GNurbSpline".to_owned(),
                                reason: "non-finite control point".to_owned(),
                            }
                        })?;
                        pts.push(pt);
                    }
                    NurbsPoles::Polynomial { points: pts }
                };
                NurbsCurve::new(*degree, knots.clone(), poles, false).map_err(|e| CurveDrop {
                    class_name: "GNurbSpline".to_owned(),
                    reason: e.to_string(),
                })
            }
            Self::Helix { .. } => Err(CurveDrop {
                class_name: "GCylindricalHelix".to_owned(),
                reason: "cylindrical helix is procedural, not a rational B-spline".to_owned(),
            }),
        }
    }
}

const HERMITE_PARAM_MATCH_EPS: f64 = 1.0e-12;

/// Converts a piecewise cubic Hermite curve (in feet) over `end_params` to an
/// exact C0/C1 cubic B-spline with interior knot multiplicity 3 (in
/// millimetres), trimming or naturally extrapolating the end segments when
/// `end_params` differs from the stored node parameter bounds.
pub(crate) fn hermite_1d_to_nurbs_mm(
    params: &[f64],
    points_ft: &[[f64; 3]],
    tangents_ft: &[[f64; 3]],
    end_params: [f64; 2],
) -> Result<NurbsCurve, String> {
    let node_count = params.len();
    if node_count < 2 || points_ft.len() != node_count || tangents_ft.len() != node_count {
        return Err("mismatched Hermite node arrays".to_owned());
    }
    for pair in params.windows(2) {
        if !(pair[1] > pair[0] && pair[0].is_finite() && pair[1].is_finite()) {
            return Err("Hermite parameters must be finite and strictly increasing".to_owned());
        }
    }
    let [t0, t1] = end_params;
    let use_ends = t0.is_finite()
        && t1.is_finite()
        && t1 > t0
        && ((t0 - params[0]).abs() > HERMITE_PARAM_MATCH_EPS
            || (t1 - params[node_count - 1]).abs() > HERMITE_PARAM_MATCH_EPS);
    let breaks: Vec<f64> = if use_ends {
        let mut out = Vec::with_capacity(node_count + 2);
        out.push(t0);
        for &param in params {
            if param > t0 + HERMITE_PARAM_MATCH_EPS && param < t1 - HERMITE_PARAM_MATCH_EPS {
                out.push(param);
            }
        }
        out.push(t1);
        out
    } else {
        params.to_vec()
    };
    let break_count = breaks.len();
    let mut knots = Vec::with_capacity(3 * break_count + 2);
    knots.extend(std::iter::repeat_n(breaks[0], 4));
    for &brk in &breaks[1..break_count - 1] {
        knots.extend(std::iter::repeat_n(brk, 3));
    }
    knots.extend(std::iter::repeat_n(breaks[break_count - 1], 4));

    let mut poles = Vec::with_capacity(3 * (break_count - 1) + 1);
    for (seg_idx, pair) in breaks.windows(2).enumerate() {
        let seg_start = pair[0];
        let seg_end = pair[1];
        let mid = 0.5 * (seg_start + seg_end);
        let mut orig_seg = 0_usize;
        while orig_seg + 2 < node_count && mid > params[orig_seg + 1] {
            orig_seg += 1;
        }
        let (p0, d0) = eval_hermite_1d_jet(params, points_ft, tangents_ft, orig_seg, seg_start)
            .ok_or_else(|| "degenerate Hermite segment".to_owned())?;
        let (p1, d1) = eval_hermite_1d_jet(params, points_ft, tangents_ft, orig_seg, seg_end)
            .ok_or_else(|| "degenerate Hermite segment".to_owned())?;
        let third_span = (seg_end - seg_start) / 3.0;
        if seg_idx == 0 {
            poles.push(space::point_ft_to_mm(p0));
        }
        let b1 = [
            (p0[0] + third_span * d0[0]) * FEET_TO_MM,
            (p0[1] + third_span * d0[1]) * FEET_TO_MM,
            (p0[2] + third_span * d0[2]) * FEET_TO_MM,
        ];
        let b2 = [
            (p1[0] - third_span * d1[0]) * FEET_TO_MM,
            (p1[1] - third_span * d1[1]) * FEET_TO_MM,
            (p1[2] - third_span * d1[2]) * FEET_TO_MM,
        ];
        poles.push(Point3::new(b1[0], b1[1], b1[2]));
        poles.push(Point3::new(b2[0], b2[1], b2[2]));
        poles.push(space::point_ft_to_mm(p1));
    }
    NurbsCurve::new(3, knots, NurbsPoles::Polynomial { points: poles }, false)
        .map_err(|e| e.to_string())
}

fn eval_hermite_1d_jet(
    params: &[f64],
    points: &[[f64; 3]],
    tangents: &[[f64; 3]],
    seg: usize,
    param: f64,
) -> Option<([f64; 3], [f64; 3])> {
    let span = params[seg + 1] - params[seg];
    if !span.is_finite() || span.abs() <= 1.0e-18 {
        return None;
    }
    let frac = (param - params[seg]) / span;
    let frac2 = frac * frac;
    let frac3 = frac2 * frac;
    let h00 = 2.0 * frac3 - 3.0 * frac2 + 1.0;
    let h10 = frac3 - 2.0 * frac2 + frac;
    let h01 = -2.0 * frac3 + 3.0 * frac2;
    let h11 = frac3 - frac2;
    let dh00 = 6.0 * frac2 - 6.0 * frac;
    let dh10 = 3.0 * frac2 - 4.0 * frac + 1.0;
    let dh01 = -6.0 * frac2 + 6.0 * frac;
    let dh11 = 3.0 * frac2 - 2.0 * frac;
    let p0 = points[seg];
    let p1 = points[seg + 1];
    let d0 = tangents[seg];
    let d1 = tangents[seg + 1];
    let pos = [
        h00 * p0[0] + h10 * span * d0[0] + h01 * p1[0] + h11 * span * d1[0],
        h00 * p0[1] + h10 * span * d0[1] + h01 * p1[1] + h11 * span * d1[1],
        h00 * p0[2] + h10 * span * d0[2] + h01 * p1[2] + h11 * span * d1[2],
    ];
    let deriv = [
        (dh00 * p0[0] + dh01 * p1[0]) / span + dh10 * d0[0] + dh11 * d1[0],
        (dh00 * p0[1] + dh01 * p1[1]) / span + dh10 * d0[1] + dh11 * d1[1],
        (dh00 * p0[2] + dh01 * p1[2]) / span + dh10 * d0[2] + dh11 * d1[2],
    ];
    Some((pos, deriv))
}

/// Evaluates a piecewise cubic Hermite spline in feet at `t`.
fn eval_hermite_1d(
    params: &[f64],
    points: &[[f64; 3]],
    tangents: &[[f64; 3]],
    param: f64,
) -> Option<[f64; 3]> {
    let count = params.len();
    if count < 2 {
        return None;
    }
    let mut seg = 0_usize;
    while seg + 2 < count && param > params[seg + 1] {
        seg += 1;
    }
    let span = params[seg + 1] - params[seg];
    if !span.is_finite() || span.abs() <= 1.0e-18 {
        return None;
    }
    let frac = (param - params[seg]) / span;
    let frac2 = frac * frac;
    let frac3 = frac2 * frac;
    let h00 = 2.0 * frac3 - 3.0 * frac2 + 1.0;
    let h10 = frac3 - 2.0 * frac2 + frac;
    let h01 = -2.0 * frac3 + 3.0 * frac2;
    let h11 = frac3 - frac2;
    let p0 = points[seg];
    let p1 = points[seg + 1];
    let d0 = tangents[seg];
    let d1 = tangents[seg + 1];
    Some([
        h00 * p0[0] + h10 * span * d0[0] + h01 * p1[0] + h11 * span * d1[0],
        h00 * p0[1] + h10 * span * d0[1] + h01 * p1[1] + h11 * span * d1[1],
        h00 * p0[2] + h10 * span * d0[2] + h01 * p1[2] + h11 * span * d1[2],
    ])
}

/// Evaluates a B-spline / NURBS curve in feet using de Boor's algorithm.
fn eval_nurbs_1d(
    degree: usize,
    points: &[[f64; 3]],
    weights: &[f64],
    knots: &[f64],
    param: f64,
) -> Option<[f64; 3]> {
    let count = points.len();
    if count <= degree || knots.len() < count + degree + 1 {
        return None;
    }
    let t_min = knots[degree];
    let t_max = knots[count];
    let clamped = param.clamp(t_min, t_max);
    let mut knot_idx = degree;
    if clamped >= t_max {
        knot_idx = count - 1;
        while knot_idx > degree && knots[knot_idx] >= t_max {
            knot_idx -= 1;
        }
    } else {
        while knot_idx + 1 < count && knots[knot_idx + 1] <= clamped {
            knot_idx += 1;
        }
    }
    let mut work = Vec::with_capacity(degree + 1);
    for ctrl_j in 0..=degree {
        let idx = knot_idx - degree + ctrl_j;
        let pt = points.get(idx)?;
        let weight = *weights.get(idx).unwrap_or(&1.0);
        work.push([pt[0] * weight, pt[1] * weight, pt[2] * weight, weight]);
    }
    for level in 1..=degree {
        for ctrl_j in (level..=degree).rev() {
            let idx = knot_idx - degree + ctrl_j;
            let left = knots[idx];
            let right = knots[idx + degree + 1 - level];
            let denom = right - left;
            let alpha = if denom.abs() <= 1.0e-18 {
                0.0
            } else {
                (clamped - left) / denom
            };
            let prev = work[ctrl_j - 1];
            let cur = work[ctrl_j];
            work[ctrl_j] = [
                (1.0 - alpha) * prev[0] + alpha * cur[0],
                (1.0 - alpha) * prev[1] + alpha * cur[1],
                (1.0 - alpha) * prev[2] + alpha * cur[2],
                (1.0 - alpha) * prev[3] + alpha * cur[3],
            ];
        }
    }
    let out = work[degree];
    if !out[3].is_finite() || out[3].abs() <= 1.0e-18 {
        return None;
    }
    Some([out[0] / out[3], out[1] / out[3], out[2] / out[3]])
}

/// Affinely reparameterizes `curve`'s effective knot domain onto `[0.0, 1.0]`.
fn reparameterize_curve_unit(curve: &NurbsCurve) -> Option<NurbsCurve> {
    let knots = curve.knots();
    let deg = usize::try_from(curve.degree()).ok()?;
    let count = curve.pole_count();
    let t0 = *knots.get(deg)?;
    let t1 = *knots.get(count)?;
    let span = t1 - t0;
    if !span.is_finite() || span <= 1.0e-18 {
        return None;
    }
    let norm_knots: Vec<f64> = knots.iter().map(|&k| (k - t0) / span).collect();
    NurbsCurve::new(
        curve.degree(),
        norm_knots,
        curve.pole_rows().clone(),
        curve.periodic(),
    )
    .ok()
}

/// Builds a degenerate degree-1 curve at a single point in millimetres over
/// `[0.0, 1.0]` for apex/cap `RuledSurf` faces with a null profile curve.
pub(crate) fn point_curve_unit_mm(pt_ft: [f64; 3]) -> Result<NurbsCurve, String> {
    let p = space::point_ft_to_mm(pt_ft);
    NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles::Polynomial { points: vec![p, p] },
        false,
    )
    .map_err(|e| e.to_string())
}

fn parse_end_params(obj: &GraphObject) -> [f64; 2] {
    obj.field("m_endParams")
        .and_then(FieldValue::as_array)
        .filter(|a| a.len() == 2)
        .and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]))
        .unwrap_or([0.0, 1.0])
}

fn ordered_pair(a: f64, b: f64) -> Option<[f64; 2]> {
    (a.is_finite() && b.is_finite() && a < b).then_some([a, b])
}

fn canonical_periodic_range(a: f64, b: f64) -> Option<[f64; 2]> {
    let [mut start, mut end] = ordered_pair(a, b)?;
    let tau = std::f64::consts::TAU;
    let sweep = end - start;
    if sweep > tau {
        return Some([0.0, tau]);
    }
    if !cadmpeg_ir::eval::edge_range::is_full_turn(sweep) {
        let shift = (start / tau).floor() * tau;
        start -= shift;
        end -= shift;
        if start >= tau {
            start -= tau;
            end -= tau;
        } else if start < 0.0 {
            start += tau;
            end += tau;
        }
    }
    Some([start, end])
}

fn norm3(v: [f64; 3]) -> f64 {
    libm::sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
}
