// SPDX-License-Identifier: Apache-2.0
//! Points of projected curves and of oriented planar offsets.

use super::admission::EvaluationAdmission;
use super::{
    admit_derivative, model_curve_differential_by_id_inner, model_curve_point_by_id_inner,
    refusal_of, EvaluationFailure, ModelCurveDifferential,
};
use crate::geometry::analytic::{CircleCurve, LineCurve, Nappe};
use crate::geometry::curve_offsets::PlaneOffset;
use crate::geometry::curve_payloads::ProjectionCurvePayload;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::index::ModelIndex;
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::units::{FinitePoint2, FinitePoint3, FiniteVector3};

/// The largest sine of the angle between the normal of an offset and the axis
/// of a circle that it offsets as a circle. The two directions can come from
/// different records, each with its own rounding.
const EPS_OFFSET_CIRCLE_AXIS: f64 = 1.0e-9;
// resource-cap: MAX_AFFINE_PROJECTION_STEPS = 4
const MAX_AFFINE_PROJECTION_STEPS: usize = 12;

impl PlaneOffset<'_> {
    /// The offset of a solved source as a curve of the same kind and
    /// parameterization: a line, or a circle about the normal. An offset by
    /// zero is its source.
    #[must_use]
    pub fn solve(&self, source: &SolvedCurveGeometry) -> Option<SolvedCurveGeometry> {
        match source {
            _ if self.distance == 0.0 => Some(source.clone()),
            SolvedCurveGeometry::Line(line) => {
                let direction = line.direction();
                let origin = offset(
                    line.origin().get(),
                    *direction.as_raw(),
                    self.normal,
                    self.distance,
                )?;
                Some(SolvedCurveGeometry::Line(LineCurve::new(origin, direction)))
            }
            SolvedCurveGeometry::Circle(circle) => {
                let axis = *circle.frame().axis().as_raw();
                if self.normal.cross(axis).norm() > EPS_OFFSET_CIRCLE_AXIS {
                    return None;
                }
                let inward = self.distance * self.normal.dot(axis).signum();
                CircleCurve::try_new(
                    circle.center().get(),
                    axis,
                    *circle.frame().reference().as_raw(),
                    circle.radius().get() - inward,
                )
                .ok()
                .map(SolvedCurveGeometry::Circle)
            }
            _ => None,
        }
    }
}

pub(crate) fn offset(
    point: Point3,
    tangent: Vector3,
    normal: Vector3,
    distance: f64,
) -> Option<FinitePoint3> {
    let tangent = FiniteVector3::new(tangent)?.unit_nonzero()?;
    let side = FiniteVector3::new(normal.cross(tangent))?.unit_nonzero()?;
    FinitePoint3::new(point.translated(side, distance))
}

fn projection_support_surface<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'ir>,
    payload: &ProjectionCurvePayload,
) -> Result<&'ir SolvedSurfaceGeometry, EvaluationFailure<Point3>> {
    let mut supports = payload
        .context()
        .sides()
        .iter()
        .filter_map(|side| side.surface.as_ref());
    let support = supports.next().ok_or(EvaluationFailure::NoValue)?;
    if supports.next().is_some() {
        return Err(EvaluationFailure::NoValue);
    }
    let surface = index
        .surfaces(support.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .ok_or(EvaluationFailure::NoValue)?;
    surface.geometry.solved().ok_or(EvaluationFailure::NoValue)
}

/// Dimensionless column-scaled symmetric 2x2 Weingarten operator for
/// orthogonal projection onto a smooth surface: `A_ij = S_i·S_j - d·S_ij`,
/// scaled by `s0 = ||S_u||` and `s1 = ||S_v||` so singularity detection is
/// invariant under uniform scaling and anisotropic parameterizations.
struct Weingarten2x2 {
    s0: f64,
    s1: f64,
    u_hat: Vector3,
    v_hat: Vector3,
    a00: f64,
    a01: f64,
    a11: f64,
    det: f64,
}

impl Weingarten2x2 {
    fn factor(
        su: Vector3,
        sv: Vector3,
        d: Vector3,
        suu: Vector3,
        suv: Vector3,
        svv: Vector3,
    ) -> Option<Self> {
        let s0 = su.norm();
        let s1 = sv.norm();
        if !(s0 > 0.0 && s1 > 0.0 && s0.is_finite() && s1.is_finite()) {
            return None;
        }
        let inv_s0 = s0.recip();
        let inv_s1 = s1.recip();
        let u_hat = su.scale(inv_s0);
        let v_hat = sv.scale(inv_s1);
        let d_over_s0 = d.scale(inv_s0);
        let d_over_s1 = d.scale(inv_s1);
        let a00 = u_hat.dot(u_hat) - d_over_s0.dot(suu.scale(inv_s0));
        let a01 = u_hat.dot(v_hat) - d_over_s0.dot(suv.scale(inv_s1));
        let a11 = v_hat.dot(v_hat) - d_over_s1.dot(svv.scale(inv_s1));
        let det = a00.mul_add(a11, -(a01 * a01));
        // Relative test matching LeastSquares2x3::new / foot.rs: scale-invariant
        // across tiny radii and prevents focal-point division by near-zero det.
        let scale_ref = (a00.abs() * a11.abs()).max(1.0);
        if !det.is_finite() || det.abs() <= f64::EPSILON * scale_ref {
            return None;
        }
        Some(Self {
            s0,
            s1,
            u_hat,
            v_hat,
            a00,
            a01,
            a11,
            det,
        })
    }

    fn solve_scaled(&self, rhs0_hat: f64, rhs1_hat: f64) -> Option<[f64; 2]> {
        let du_s = (self.a11 * rhs0_hat - self.a01 * rhs1_hat) / self.det;
        let dv_s = (self.a00 * rhs1_hat - self.a01 * rhs0_hat) / self.det;
        (du_s.is_finite() && dv_s.is_finite()).then_some([du_s, dv_s])
    }
}

fn project_onto_surface_with_uv(
    admission: EvaluationAdmission<'_, '_>,
    solved: &SolvedSurfaceGeometry,
    source_point: Point3,
) -> Result<(Option<FinitePoint2>, FinitePoint3), EvaluationFailure<Point3>> {
    match solved {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let (uv, point) = super::near_point::nurbs_surface_parameter_and_point_near_point(
                admission,
                nurbs,
                source_point,
                None,
                None,
            )
            .map_err(EvaluationFailure::ResourceLimit)?
            .ok_or(EvaluationFailure::NoValue)?;
            Ok((Some(uv), point))
        }
        SolvedSurfaceGeometry::Transformed(placed) => {
            let transform = *placed.transform();
            let inverse = transform
                .try_inverse_affine()
                .map_err(|_| EvaluationFailure::NoValue)?;
            let local_point = inverse
                .apply_point(source_point)
                .ok_or(EvaluationFailure::NoValue)?
                .get();
            let (seed_uv, local_foot) =
                project_onto_surface_with_uv(admission, placed.basis(), local_point)?;
            if transform.is_proper_rigid() {
                let point = transform
                    .apply_point(local_foot.get())
                    .ok_or(EvaluationFailure::NoValue)?;
                return Ok((seed_uv, point));
            }
            let Some(mut uv) = seed_uv else {
                return Err(EvaluationFailure::NoValue);
            };
            let mut best_point = transform
                .apply_point(local_foot.get())
                .ok_or(EvaluationFailure::NoValue)?;
            let mut best_dist_sq = source_point
                .vector_from(best_point.get())
                .dot(source_point.vector_from(best_point.get()));
            for _ in 0..MAX_AFFINE_PROJECTION_STEPS {
                let jet = super::surface_second_partials(admission, solved, uv.u, uv.v)?;
                let d = source_point.vector_from(jet.point.get());
                let (su, sv) = (jet.du.get(), jet.dv.get());
                let (suu, suv, svv) = (jet.duu.get(), jet.duv.get(), jet.dvv.get());
                let Some(op) = Weingarten2x2::factor(su, sv, d, suu, suv, svv) else {
                    break;
                };
                let rhs0_hat = d.dot(op.u_hat);
                let rhs1_hat = d.dot(op.v_hat);
                let d_norm = d.norm();
                if d_norm == 0.0
                    || (rhs0_hat.abs() <= 16.0 * f64::EPSILON * d_norm
                        && rhs1_hat.abs() <= 16.0 * f64::EPSILON * d_norm)
                {
                    return Ok((Some(uv), jet.point));
                }
                let Some([du_s, dv_s]) = op.solve_scaled(rhs0_hat, rhs1_hat) else {
                    break;
                };
                let (du, dv) = (du_s / op.s0, dv_s / op.s1);
                if !(du.is_finite() && dv.is_finite()) {
                    break;
                }
                let mut step = 1.0;
                let mut accepted = None;
                for _ in 0..8 {
                    let (Some(nu), Some(nv)) = (
                        FiniteReal::new(uv.u + step * du),
                        FiniteReal::new(uv.v + step * dv),
                    ) else {
                        step *= 0.5;
                        continue;
                    };
                    let candidate =
                        super::decode::surface_point(admission, solved, nu.get(), nv.get())?;
                    let cd = source_point.vector_from(candidate.get());
                    let cd_sq = cd.dot(cd);
                    if cd_sq.is_finite() && cd_sq < best_dist_sq {
                        accepted = Some((FinitePoint2::from_coordinates(nu, nv), candidate, cd_sq));
                        break;
                    }
                    step *= 0.5;
                }
                match accepted {
                    Some((next_uv, next_point, next_sq)) => {
                        uv = next_uv;
                        best_point = next_point;
                        best_dist_sq = next_sq;
                    }
                    None => break,
                }
            }
            Ok((Some(uv), best_point))
        }
        _ => {
            let point = solved
                .nearest_point(source_point)
                .ok_or(EvaluationFailure::NoValue)?;
            let uv = super::analytic_surface_parameters_solved(solved, point.get());
            Ok((uv, point))
        }
    }
}

pub(super) fn projection_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &ProjectionCurvePayload,
    parameter: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let solved = projection_support_surface(admission, index, payload)?;
    let point = model_curve_point_by_id_inner(admission, index, payload.source(), parameter)?;
    if solved.nappe_at(point.get()) == Some(Nappe::Negative) {
        return Err(EvaluationFailure::NoValue);
    }
    project_onto_surface_with_uv(admission, solved, point.get()).map(|(_, projected)| projected)
}

pub(super) fn projection_differential(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &ProjectionCurvePayload,
    parameter: f64,
) -> Result<ModelCurveDifferential, EvaluationFailure<Point3>> {
    let solved = projection_support_surface(admission, index, payload)?;
    let source =
        model_curve_differential_by_id_inner(admission, index, payload.source(), parameter)?;
    if solved.nappe_at(source.point.get()) == Some(Nappe::Negative) {
        return Err(EvaluationFailure::NoValue);
    }
    let (uv, point) = project_onto_surface_with_uv(admission, solved, source.point.get())?;
    if let Some(refusal) = refusal_of(&source.tangent).or_else(|| refusal_of(&source.acceleration))
    {
        return Err(refusal.into());
    }
    if let SolvedSurfaceGeometry::Plane(plane) = solved {
        let normal = *plane.frame().axis().as_raw();
        let project = |vector: Vector3| vector - normal.scale(vector.dot(normal));
        return Ok(ModelCurveDifferential {
            point,
            tangent: source
                .tangent
                .and_then(|tangent| admit_derivative(project(tangent.get()))),
            acceleration: source
                .acceleration
                .and_then(|acceleration| admit_derivative(project(acceleration.get()))),
        });
    }
    let (uv, jet, op, du_dv, tangent) = match (source.tangent, uv) {
        (Ok(c_prime), Some(uv)) => {
            let jet = super::surface_second_partials(admission, solved, uv.u, uv.v)?;
            let d = source.point.get().vector_from(point.get());
            let (su, sv) = (jet.du.get(), jet.dv.get());
            let (suu, suv, svv) = (jet.duu.get(), jet.duv.get(), jet.dvv.get());
            match Weingarten2x2::factor(su, sv, d, suu, suv, svv) {
                Some(op) => {
                    let b0_hat = c_prime.get().dot(op.u_hat);
                    let b1_hat = c_prime.get().dot(op.v_hat);
                    match op.solve_scaled(b0_hat, b1_hat) {
                        Some([du_s, dv_s]) => {
                            let p_prime = op.u_hat.scale(du_s) + op.v_hat.scale(dv_s);
                            let tangent = admit_derivative(p_prime);
                            (Some(uv), Some(jet), Some(op), Some([du_s, dv_s]), tangent)
                        }
                        None => (
                            Some(uv),
                            Some(jet),
                            None,
                            None,
                            Err(EvaluationFailure::NoValue),
                        ),
                    }
                }
                None => (
                    Some(uv),
                    Some(jet),
                    None,
                    None,
                    Err(EvaluationFailure::NoValue),
                ),
            }
        }
        (Err(failure), _) => (uv, None, None, None, Err(failure)),
        (Ok(_), None) => (None, None, None, None, Err(EvaluationFailure::NoValue)),
    };
    if let Some(refusal) = refusal_of(&tangent) {
        return Err(refusal.into());
    }
    if let Some(refusal) = refusal_of(&source.acceleration) {
        return Err(refusal.into());
    }
    let acceleration = match (
        source.acceleration,
        source.tangent,
        tangent,
        uv,
        jet,
        op,
        du_dv,
    ) {
        (
            Ok(c_second),
            Ok(c_prime),
            Ok(p_prime),
            Some(uv),
            Some(jet),
            Some(op),
            Some([du_s, dv_s]),
        ) => {
            let d = source.point.get().vector_from(point.get());
            let (suu, suv, svv) = (jet.duu.get(), jet.duv.get(), jet.dvv.get());
            let (du, dv) = (du_s / op.s0, dv_s / op.s1);
            let s_tt = suu.scale(du * du) + suv.scale(2.0 * du * dv) + svv.scale(dv * dv);
            let d_prime = c_prime.get() - p_prime.get();
            let s_ut = suu.scale(du) + suv.scale(dv);
            let s_vt = suv.scale(du) + svv.scale(dv);
            let third = if d.x == 0.0 && d.y == 0.0 && d.z == 0.0 {
                Ok([Vector3::new(0.0, 0.0, 0.0); 4])
            } else {
                super::surface_third_partials(admission, solved, uv.u, uv.v)
            };
            match third {
                Ok([suuu, suuv, suvv, svvv]) => {
                    let s_utt =
                        suuu.scale(du * du) + suuv.scale(2.0 * du * dv) + suvv.scale(dv * dv);
                    let s_vtt =
                        suuv.scale(du * du) + suvv.scale(2.0 * du * dv) + svvv.scale(dv * dv);
                    let rhs_base = c_second.get() - s_tt;
                    let r0_hat =
                        op.u_hat.dot(rhs_base) + (2.0 * d_prime.dot(s_ut) + d.dot(s_utt)) / op.s0;
                    let r1_hat =
                        op.v_hat.dot(rhs_base) + (2.0 * d_prime.dot(s_vt) + d.dot(s_vtt)) / op.s1;
                    match op.solve_scaled(r0_hat, r1_hat) {
                        Some([ddu_s, ddv_s]) => {
                            let p_second = op.u_hat.scale(ddu_s) + op.v_hat.scale(ddv_s) + s_tt;
                            admit_derivative(p_second)
                        }
                        None => Err(EvaluationFailure::NoValue),
                    }
                }
                Err(failure) => Err(failure),
            }
        }
        (Err(failure), _, _, _, _, _, _) => Err(failure),
        _ => Err(EvaluationFailure::NoValue),
    };
    if let Some(refusal) = refusal_of(&acceleration) {
        return Err(refusal.into());
    }
    Ok(ModelCurveDifferential {
        point,
        tangent,
        acceleration,
    })
}

pub(super) fn offset_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    curve: PlaneOffset<'_>,
    parameter: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    offset_differential(admission, index, curve, parameter).map(|offset| offset.point)
}

pub(super) fn offset_differential(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    curve: PlaneOffset<'_>,
    parameter: f64,
) -> Result<ModelCurveDifferential, EvaluationFailure<Point3>> {
    let source = model_curve_differential_by_id_inner(admission, index, curve.source, parameter)?;
    if curve.distance == 0.0 {
        return Ok(source);
    }
    if let Some(refusal) = refusal_of(&source.acceleration) {
        return Err(refusal.into());
    }
    let first = source.tangent()?.get();
    let point = offset(source.point.get(), first, curve.normal, curve.distance)
        .ok_or(EvaluationFailure::NoValue)?;
    // The side is `u = (V x C') / |V x C'|`, so `u'` is the part of
    // `(V x C") / |V x C'|` that is perpendicular to `u`.
    let tangent = source.acceleration.and_then(|second| {
        let across = curve.normal.cross(first);
        let speed = across.norm();
        let side = across.scale(1.0 / speed);
        let turn = curve.normal.cross(second.get());
        let turn = (turn - side.scale(turn.dot(side))).scale(1.0 / speed);
        admit_derivative(first + turn.scale(curve.distance))
    });
    Ok(ModelCurveDifferential {
        point,
        tangent,
        acceleration: Err(EvaluationFailure::NoValue),
    })
}

#[cfg(test)]
mod tests;
