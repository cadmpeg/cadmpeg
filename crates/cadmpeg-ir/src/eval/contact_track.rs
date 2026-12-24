// SPDX-License-Identifier: Apache-2.0
//! The contact tracks of variable-blend sides on their supports.

use super::{
    admission, admit_derivative, model_surface_jet, model_surface_with_base,
    pcurve_point_and_tangent, refusal_of, unit_cross_direction, unit_direction,
    unit_vector_with_derivative, vector_sum, EvaluationFailure, SurfaceFirstOrder, SurfaceJet,
    SurfaceOrder,
};
use crate::geometry::pcurve::PcurveGeometry;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::units::{FinitePoint2, FinitePoint3, FiniteVector3};

/// The contact track of a blend side at a parameter: the support's point
/// with its first partials, the side pcurve's tangent, and the derivative of
/// the support's unit normal along the track, each derivative with its own
/// outcome.
#[derive(Clone, Copy)]
pub(super) struct ContactTrack {
    pub(super) support: SurfaceFirstOrder,
    pub(super) uv_tangent: Result<FinitePoint2, EvaluationFailure<()>>,
    pub(super) normal_derivative: Result<Vector3, EvaluationFailure<()>>,
}

impl ContactTrack {
    /// The support point.
    pub(super) fn point(&self) -> Point3 {
        self.support.point.get()
    }

    /// The support's unit normal: a degenerate normal has no direction.
    pub(super) fn normal(&self) -> Result<Vector3, EvaluationFailure<()>> {
        let [du, dv] = self.support.first?;
        let cross = du.get().cross(dv.get());
        if cross.is_finite() {
            unit_direction(cross)
        } else {
            unit_cross_direction(du, dv)
        }
    }

    /// The track tangent: the pcurve tangent carried by the support's first
    /// partials.
    pub(super) fn tangent(&self) -> Result<Vector3, EvaluationFailure<()>> {
        let uv_tangent = self.uv_tangent?;
        let [du, dv] = self.support.first?;
        Ok(vector_sum(&[
            (uv_tangent.u, du.get()),
            (uv_tangent.v, dv.get()),
        ]))
    }
}

/// The highest derivative of a contact track that a caller reads. A
/// derivative past it is not evaluated and has no value.
#[derive(Clone, Copy)]
pub(super) enum TrackOrder {
    Point,
    Tangent,
    NormalDerivative,
}

/// The contact track of a blend side at `parameter`, or why its support
/// point has none. A side without a support or pcurve, and a pcurve without
/// a point there, have no value. The track's derivatives state their own
/// outcomes.
pub(super) fn variable_blend_contact_track(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'_>,
    side: &crate::geometry::blends::RollingBallSide<
        crate::ids::SurfaceId,
        crate::ids::CurveId,
        PcurveGeometry,
        FiniteReal,
        FinitePoint3,
    >,
    parameter: f64,
    order: TrackOrder,
) -> Result<ContactTrack, EvaluationFailure<()>> {
    let no_value = EvaluationFailure::NoValue;
    let surface = &side.surface.as_ref().ok_or(no_value)?.surface;
    let pcurve = side.pcurve.as_ref().ok_or(no_value)?;
    let (uv, uv_tangent) = match order {
        TrackOrder::Point => (
            crate::eval::decode::pcurve_uv(admission, pcurve, parameter),
            Err(no_value),
        ),
        TrackOrder::Tangent | TrackOrder::NormalDerivative => {
            let evaluated = pcurve_point_and_tangent(admission, pcurve, parameter);
            let tangent = evaluated.tangent.map_err(|failure| failure.map(|_| ()));
            (evaluated.point, tangent)
        }
    };
    // A non-finite offset-pcurve point is evaluated on its support as a
    // finite one is.
    let uv = match uv {
        Ok(uv) => uv.get(),
        Err(EvaluationFailure::NonFinite(uv)) => uv,
        Err(EvaluationFailure::NoValue) => return Err(no_value),
        Err(EvaluationFailure::WorkExhausted) => return Err(EvaluationFailure::WorkExhausted),
        Err(EvaluationFailure::ResourceLimit(limit)) => {
            return Err(EvaluationFailure::ResourceLimit(limit))
        }
    };
    let (support, base) = match order {
        TrackOrder::Point | TrackOrder::Tangent => {
            let order = SurfaceOrder::First;
            model_surface_jet(admission, index, surface, uv.u, uv.v, order, None)
                .map(|support| (support.first_order(), None))
        }
        TrackOrder::NormalDerivative => {
            model_surface_with_base(admission, index, surface, [uv.u, uv.v])
                .map(|support| (support.surface, Some(support.base)))
        }
    }
    .map_err(|failure| failure.map(|_| ()))?;
    if let Some(refusal) = refusal_of(&uv_tangent) {
        return Err(refusal.into());
    }
    let normal_derivative = uv_tangent.and_then(|uv_tangent| {
        let base = base.ok_or(no_value)?;
        unit_normal_derivative(support, base, *uv_tangent.as_raw())
    });
    if let Some(refusal) = refusal_of(&normal_derivative) {
        return Err(refusal.into());
    }
    Ok(ContactTrack {
        support,
        uv_tangent,
        normal_derivative,
    })
}

/// The derivative of the unit normal of `support` along `direction` of its
/// parameters. `base` is the surface that `support` is an offset of, whose
/// normal turns with that of `support`. Past the center of its curvature an
/// offset has the opposite normal.
fn unit_normal_derivative(
    support: SurfaceFirstOrder,
    base: SurfaceJet,
    direction: Point2,
) -> Result<Vector3, EvaluationFailure<()>> {
    let [support_du, support_dv] = FiniteVector3::raw_array(support.first?);
    let [du, dv] = FiniteVector3::raw_array(base.first?);
    let [duu, duv, dvv] = FiniteVector3::raw_array(base.second?);
    let du_along = vector_sum(&[(direction.u, duu), (direction.v, duv)]);
    let dv_along = vector_sum(&[(direction.u, duv), (direction.v, dvv)]);
    let normal = admit_derivative(du.cross(dv))?;
    let normal_derivative = admit_derivative(du_along.cross(dv) + du.cross(dv_along));
    let (_, derivative) =
        unit_vector_with_derivative(normal, normal_derivative).ok_or(EvaluationFailure::NoValue)?;
    if support_du.cross(support_dv).dot(normal.get()) < 0.0 {
        derivative.map(|derivative| derivative.scale(-1.0))
    } else {
        derivative
    }
}
