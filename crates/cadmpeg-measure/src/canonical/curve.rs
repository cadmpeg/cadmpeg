// SPDX-License-Identifier: Apache-2.0
//! Model-space charts of 3D curve carriers.
//!
//! Lines, circles and ellipses, bare or under a similarity chain, have closed
//! forms. Every other carrier is evaluated by the IR evaluators in its own
//! coordinates and mapped by the body placement.

mod inversion;

use cadmpeg_ir::eval::decode::{curve_point, curve_tangent};
use cadmpeg_ir::eval::edge_range::closes_within_rounding;
use cadmpeg_ir::eval::foot::{curve_foot_plain, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::model_curve_point_by_id;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use inversion::CurveInverter;

use crate::cached_values::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::{combine, offset};
use crate::reason::UnavailableReason;
use crate::report::CurveKind;

// resource-cap: MAX_FOOT_POINT_STEPS = 4
const MAX_FOOT_POINT_STEPS: usize = 16;

const FOOT_POINT_TRIALS: usize = 8;

#[derive(Debug, Clone)]
pub(crate) enum CurveShape {
    Line {
        origin: Point3,
        direction: Vector3,
    },
    Conic {
        center: Point3,
        e1: Vector3,
        e2: Vector3,
        major: f64,
        minor: f64,
    },
    Degenerate {
        point: Point3,
    },
    Evaluated,
    Unsupported(UnavailableReason),
}

#[derive(Debug)]
pub(crate) struct CurveChart<'ir> {
    pub(crate) curve: &'ir Curve,
    pub(crate) kind: CurveKind,
    pub(crate) body: Placement,
    pub(crate) placement: Placement,
    pub(crate) shape: CurveShape,
    /// A procedural curve whose points are not read from a solved cache.
    uncached: bool,
    nurbs: Option<&'ir cadmpeg_ir::geometry::nurbs::NurbsCurve>,
    span_cache: super::column::CurveSpanCache,
}

impl Clone for CurveChart<'_> {
    fn clone(&self) -> Self {
        Self {
            curve: self.curve,
            kind: self.kind,
            body: self.body,
            placement: self.placement,
            shape: self.shape.clone(),
            uncached: self.uncached,
            nurbs: self.nurbs,
            span_cache: self.span_cache.clone(),
        }
    }
}

fn leaf(geometry: &SolvedCurveGeometry) -> Measure<(&SolvedCurveGeometry, Placement)> {
    let mut chain = Placement::identity();
    for transform in geometry.placements() {
        chain = Placement::of(*transform)?.then(chain)?;
    }
    Ok((geometry.unplaced(), chain))
}

fn solved_kind(geometry: &SolvedCurveGeometry) -> CurveKind {
    match geometry.unplaced() {
        SolvedCurveGeometry::Line(_) => CurveKind::Line,
        SolvedCurveGeometry::Circle(_) => CurveKind::Circle,
        SolvedCurveGeometry::Ellipse(_) => CurveKind::Ellipse,
        SolvedCurveGeometry::Parabola(_) => CurveKind::Parabola,
        SolvedCurveGeometry::Hyperbola(_) => CurveKind::Hyperbola,
        SolvedCurveGeometry::Degenerate(_) => CurveKind::Degenerate,
        SolvedCurveGeometry::Composite { .. } => CurveKind::Composite,
        SolvedCurveGeometry::Nurbs(_) => CurveKind::Nurbs,
        SolvedCurveGeometry::Polyline(_) => CurveKind::Polyline,
        SolvedCurveGeometry::Transformed(_) | SolvedCurveGeometry::Unknown { .. } => {
            CurveKind::Unknown
        }
    }
}

impl<'ir> CurveChart<'ir> {
    pub(crate) fn new(index: &ModelIndex<'_>, curve: &'ir Curve, body: Placement) -> Measure<Self> {
        // A parameterized tolerant intersection is evaluated on its supports,
        // cache or not.
        let uncached = match &curve.geometry {
            CurveGeometry::Procedural {
                construction,
                cache,
            } => {
                cache.is_none()
                    || index
                        .procedural_curves(construction.as_str(), StandardIndex)
                        .is_some_and(|procedural| {
                            matches!(
                                procedural.definition(),
                                ProceduralCurveDefinition::TolerantIntersection {
                                    parameterization: Some(_),
                                    ..
                                }
                            )
                        })
            }
            CurveGeometry::Solved(_) => false,
        };
        let (kind, placement, shape, nurbs) = match &curve.geometry {
            CurveGeometry::Procedural {
                cache: Some(cache), ..
            } if !uncached => {
                let (leaf_geometry, chain) = leaf(cache)?;
                let placement = chain.then(body)?;
                let nurbs = match leaf_geometry {
                    SolvedCurveGeometry::Nurbs(nurbs) => Some(nurbs),
                    _ => None,
                };
                (
                    CurveKind::Procedural,
                    placement,
                    Self::closed_form(leaf_geometry, placement),
                    nurbs,
                )
            }
            CurveGeometry::Procedural { .. } => {
                (CurveKind::Procedural, body, CurveShape::Evaluated, None)
            }
            CurveGeometry::Solved(geometry) => {
                let (leaf_geometry, chain) = leaf(geometry)?;
                let placement = chain.then(body)?;
                let nurbs = match leaf_geometry {
                    SolvedCurveGeometry::Nurbs(nurbs) => Some(nurbs),
                    _ => None,
                };
                (
                    solved_kind(geometry),
                    placement,
                    Self::closed_form(leaf_geometry, placement),
                    nurbs,
                )
            }
        };
        let span_cache = if matches!(shape, CurveShape::Evaluated) {
            nurbs.map_or(
                super::column::CurveSpanCache::None,
                super::column::CurveSpanCache::for_nurbs,
            )
        } else {
            super::column::CurveSpanCache::None
        };
        Ok(Self {
            curve,
            kind,
            body,
            placement,
            shape,
            uncached,
            nurbs,
            span_cache,
        })
    }

    fn closed_form(geometry: &SolvedCurveGeometry, placement: Placement) -> CurveShape {
        match geometry {
            SolvedCurveGeometry::Composite { .. } => {
                return CurveShape::Unsupported(UnavailableReason::CarrierCompositeCurve)
            }
            SolvedCurveGeometry::Unknown { .. } => {
                return CurveShape::Unsupported(UnavailableReason::CarrierUnknown)
            }
            SolvedCurveGeometry::Degenerate(curve) => {
                return CurveShape::Degenerate {
                    point: placement.point(curve.point().get()),
                }
            }
            _ => {}
        }
        if !placement.is_similarity() {
            return CurveShape::Evaluated;
        }
        let identity = placement.class == crate::report::PlacementClass::Identity;
        let point = |point: Point3| {
            if identity {
                point
            } else {
                placement.point(point)
            }
        };
        let rotate = |vector: Vector3| {
            if identity {
                vector
            } else {
                placement.rotate(vector)
            }
        };
        let vector = |vector: Vector3| {
            if identity {
                vector
            } else {
                placement.vector(vector)
            }
        };
        match geometry {
            SolvedCurveGeometry::Line(line) => CurveShape::Line {
                origin: point(line.origin().get()),
                direction: vector(*line.direction().as_raw()),
            },
            SolvedCurveGeometry::Circle(circle) => {
                let axis = *circle.frame().axis().as_raw();
                let reference = *circle.frame().reference().as_raw();
                let radius = circle.radius().get() * placement.scale;
                CurveShape::Conic {
                    center: point(circle.center().get()),
                    e1: rotate(reference),
                    e2: rotate(axis.cross(reference)),
                    major: radius,
                    minor: radius,
                }
            }
            SolvedCurveGeometry::Ellipse(ellipse) => {
                let axis = *ellipse.frame().axis().as_raw();
                let reference = *ellipse.frame().reference().as_raw();
                CurveShape::Conic {
                    center: point(ellipse.center().get()),
                    e1: rotate(reference),
                    e2: rotate(axis.cross(reference)),
                    major: ellipse.major_radius().get() * placement.scale,
                    minor: ellipse.minor_radius().get() * placement.scale,
                }
            }
            _ => CurveShape::Evaluated,
        }
    }

    pub(crate) fn id(&self) -> &'ir str {
        self.curve.id.as_str()
    }

    pub(crate) fn nurbs(&self) -> Option<&'ir cadmpeg_ir::geometry::nurbs::NurbsCurve> {
        self.nurbs
    }

    pub(crate) fn sample_speeds_batch<const K: usize>(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64; K],
    ) -> Measure<Option<[f64; K]>> {
        if !matches!(self.shape, CurveShape::Evaluated) {
            return Ok(None);
        }
        let Some(nurbs) = self.nurbs else {
            return Ok(None);
        };
        super::column::nurbs_curve_speeds_batch_cached(
            eval,
            nurbs,
            xs,
            self.placement,
            &self.span_cache,
        )
    }

    pub(crate) fn period(&self) -> Option<f64> {
        if matches!(self.shape, CurveShape::Conic { .. }) {
            return Some(std::f64::consts::TAU);
        }
        if self.uncached {
            return None;
        }
        let period = self.curve.geometry.solved()?.period()?;
        Some(period.upper() - period.lower())
    }

    /// The parameter period of a periodic curve, or of a clamped NURBS curve
    /// whose endpoints coincide within relative rounding.
    pub(crate) fn closed_period(&self) -> Option<f64> {
        if let Some(period) = self.period() {
            return Some(period);
        }
        let nurbs = self.nurbs?;
        let [low, high] = self.domain()?;
        if low >= high || !low.is_finite() || !high.is_finite() {
            return None;
        }
        let degree = usize::try_from(nurbs.degree()).ok()?;
        let knots = nurbs.knots().as_slice();
        if knots.len() < 2 * (degree + 1)
            || knots[..=degree].iter().any(|knot| *knot != low)
            || knots[knots.len() - degree - 1..]
                .iter()
                .any(|knot| *knot != high)
        {
            return None;
        }
        let (start, end) = match nurbs.pole_rows() {
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
                (points.first()?.get(), points.last()?.get())
            }
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
                (points.first()?.point.get(), points.last()?.point.get())
            }
        };
        let (start, end) = (self.placement.point(start), self.placement.point(end));
        closes_within_rounding(start, start.distance(end)).then_some(high - low)
    }

    pub(crate) fn domain(&self) -> Option<[f64; 2]> {
        if let Some(range) = self.curve.parameter_range {
            return Some(range.endpoints());
        }
        cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(self.nurbs?)
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
    }

    pub(crate) fn breaks(&self) -> Vec<f64> {
        self.nurbs
            .map_or_else(Vec::new, |nurbs| nurbs.knots().to_vec())
    }

    pub(crate) fn cubic_box_magnitude(&self) -> Option<f64> {
        let nurbs = self.nurbs?;
        let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = nurbs.pole_rows()
        else {
            return None;
        };
        if nurbs.periodic() {
            return None;
        }
        let degree = crate::canonical::column::cubic_degree(nurbs.degree())?;
        let knots = nurbs.knots();
        let (low, high) =
            crate::canonical::column::knots_domain(knots, degree, nurbs.pole_count())?;
        let mut run = 0;
        let mut previous = None;
        for knot in knots {
            run = if previous == Some(knot) { run + 1 } else { 1 };
            if *knot > low && *knot < high && run > degree {
                return None;
            }
            previous = Some(knot);
        }
        let origin = self.placement.point(Point3::new(0.0, 0.0, 0.0));
        let translation = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
        let magnitude = points
            .iter()
            .map(|point| {
                let point = point.get();
                (point.x.abs() + point.y.abs() + point.z.abs())
                    * self.placement.scale
                    * 3.0_f64.sqrt()
                    + translation
            })
            .fold(0.0, f64::max);
        magnitude.is_finite().then_some(magnitude)
    }

    fn cached_nurbs_point_and_tangent(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        local: &mut Option<super::column::CurveSpanPower>,
    ) -> Measure<Option<(Point3, Vector3)>> {
        let Some(nurbs) = self.nurbs else {
            return Ok(None);
        };
        super::column::nurbs_curve_point_and_tangent_cached(
            eval,
            nurbs,
            t,
            &self.placement,
            &self.span_cache,
            local,
        )
    }

    fn unsupported(&self, reason: UnavailableReason) -> MeasureFailure {
        MeasureFailure::unavailable(reason, Some(self.id()), "the curve has no parameterization")
    }

    pub(crate) fn point_and_tangent(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
    ) -> Measure<(Point3, Vector3)> {
        let mut local = None;
        self.point_and_tangent_with_local(eval, t, &mut local)
    }

    /// The point and tangent at `t` of a line, a circle or an ellipse, which
    /// need no evaluator. The tangent of a degenerate curve is zero.
    pub(crate) fn closed_point_and_tangent(&self, t: f64) -> Option<(Point3, Vector3)> {
        match &self.shape {
            CurveShape::Line { origin, direction } => {
                Some((offset(*origin, direction.scale(t)), *direction))
            }
            CurveShape::Conic {
                center,
                e1,
                e2,
                major,
                minor,
            } => {
                let (sine, cosine) = t.sin_cos();
                Some((
                    offset(
                        *center,
                        combine(&[(major * cosine, *e1), (minor * sine, *e2)]),
                    ),
                    combine(&[(-major * sine, *e1), (minor * cosine, *e2)]),
                ))
            }
            CurveShape::Degenerate { point } => Some((*point, Vector3::new(0.0, 0.0, 0.0))),
            CurveShape::Evaluated | CurveShape::Unsupported(_) => None,
        }
    }

    fn point_and_tangent_with_local(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        local: &mut Option<super::column::CurveSpanPower>,
    ) -> Measure<(Point3, Vector3)> {
        if let Some(closed) = self.closed_point_and_tangent(t) {
            return Ok(closed);
        }
        match &self.shape {
            CurveShape::Evaluated => {
                if let Some(evaluated) = self.cached_nurbs_point_and_tangent(eval, t, local)? {
                    return Ok(evaluated);
                }
                Ok((self.point(eval, t)?, self.tangent(eval, t)?))
            }
            CurveShape::Unsupported(reason) => Err(self.unsupported(*reason)),
            CurveShape::Line { .. } | CurveShape::Conic { .. } | CurveShape::Degenerate { .. } => {
                Err(self.unsupported(UnavailableReason::LengthDerivativeUnavailable))
            }
        }
    }

    pub(crate) fn point(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<Point3> {
        match &self.shape {
            CurveShape::Line { origin, direction } => Ok(offset(*origin, direction.scale(t))),
            CurveShape::Conic {
                center,
                e1,
                e2,
                major,
                minor,
            } => {
                let (sine, cosine) = t.sin_cos();
                Ok(offset(
                    *center,
                    combine(&[(major * cosine, *e1), (minor * sine, *e2)]),
                ))
            }
            CurveShape::Degenerate { point } => Ok(*point),
            CurveShape::Evaluated => {
                let mut local = None;
                if let Some((point, _)) =
                    self.cached_nurbs_point_and_tangent(eval, t, &mut local)?
                {
                    return Ok(point);
                }
                eval.charge(1)?;
                let local = if self.uncached {
                    eval.work.evaluate(eval.ctx, |admission| {
                        model_curve_point_by_id(admission, eval.index, &self.curve.id, t)
                    })?
                } else {
                    eval.work.evaluate(eval.ctx, |admission| {
                        curve_point(admission, &self.curve.geometry, t)
                    })?
                };
                Ok(self.body.point(local.get()))
            }
            CurveShape::Unsupported(reason) => Err(self.unsupported(*reason)),
        }
    }

    pub(crate) fn tangent(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<Vector3> {
        match &self.shape {
            CurveShape::Line { direction, .. } => Ok(*direction),
            CurveShape::Conic {
                e1,
                e2,
                major,
                minor,
                ..
            } => {
                let (sine, cosine) = t.sin_cos();
                Ok(combine(&[(-major * sine, *e1), (minor * cosine, *e2)]))
            }
            CurveShape::Degenerate { .. } => Ok(Vector3::new(0.0, 0.0, 0.0)),
            CurveShape::Evaluated => {
                let mut local = None;
                if let Some((_, tangent)) =
                    self.cached_nurbs_point_and_tangent(eval, t, &mut local)?
                {
                    return Ok(tangent);
                }
                if self.uncached {
                    return Err(MeasureFailure::unavailable(
                        UnavailableReason::LengthDerivativeUnavailable,
                        Some(self.id()),
                        "a procedural curve without a solved cache has no derivative evaluator",
                    ));
                }
                eval.charge(1)?;
                let local = eval.work.evaluate(eval.ctx, |admission| {
                    curve_tangent(admission, &self.curve.geometry, t)
                })?;
                Ok(self.body.vector(local.get()))
            }
            CurveShape::Unsupported(reason) => Err(self.unsupported(*reason)),
        }
    }

    pub(crate) fn second_derivative(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
    ) -> Measure<Option<Vector3>> {
        match &self.shape {
            CurveShape::Line { .. } => Ok(Some(Vector3::new(0.0, 0.0, 0.0))),
            CurveShape::Conic {
                e1,
                e2,
                major,
                minor,
                ..
            } => {
                let (sine, cosine) = t.sin_cos();
                Ok(Some(combine(&[
                    (-major * cosine, *e1),
                    (-minor * sine, *e2),
                ])))
            }
            CurveShape::Degenerate { .. } | CurveShape::Unsupported(_) => Ok(None),
            CurveShape::Evaluated => {
                if let Some(nurbs) = self.nurbs {
                    eval.charge(1)?;
                    let mut local = None;
                    if let Some(second) = super::column::nurbs_curve_second_derivative_cached(
                        eval,
                        nurbs,
                        t,
                        self.placement,
                        &self.span_cache,
                        &mut local,
                    )? {
                        return Ok(Some(second));
                    }
                    let local = eval.work.evaluate(eval.ctx, |admission| {
                        cadmpeg_ir::eval::curve_second_derivative(
                            admission,
                            &self.curve.geometry,
                            t,
                        )
                    })?;
                    return Ok(Some(self.body.vector(local.get())));
                }
                if self.uncached {
                    return Ok(None);
                }
                eval.charge(1)?;
                let local = eval.work.evaluate(eval.ctx, |admission| {
                    cadmpeg_ir::eval::curve_second_derivative(admission, &self.curve.geometry, t)
                })?;
                Ok(Some(self.body.vector(local.get())))
            }
        }
    }

    pub(crate) fn closed_form_parameter(&self, point: Point3) -> Option<f64> {
        match &self.shape {
            CurveShape::Line { origin, direction } => {
                let speed = direction.dot(*direction);
                (speed > 0.0).then(|| point.vector_from(*origin).dot(*direction) / speed)
            }
            CurveShape::Conic {
                center,
                e1,
                e2,
                major,
                minor,
            } => {
                let d = point.vector_from(*center);
                Some((d.dot(*e2) / minor).atan2(d.dot(*e1) / major))
            }
            CurveShape::Degenerate { .. } | CurveShape::Evaluated | CurveShape::Unsupported(_) => {
                None
            }
        }
    }

    pub(crate) fn inverter(&self) -> Option<CurveInverter<'ir>> {
        let record: &'ir Curve = self.curve;
        if self.uncached {
            return None;
        }
        let (basis, _) = leaf(record.geometry.solved()?).ok()?;
        CurveInverter::new(basis)
    }

    pub(crate) fn parameter(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: f64,
        tolerance: f64,
        inverter: Option<&mut CurveInverter<'_>>,
    ) -> Measure<Option<f64>> {
        if let Some(parameter) = self.closed_form_parameter(point) {
            let reached = self.point(eval, parameter)?;
            return Ok((reached.distance(point) <= tolerance).then_some(parameter));
        }
        match self.shape {
            CurveShape::Evaluated => {
                if let Some(nurbs) = self.nurbs {
                    let Some(local) = self.placement.inverse_point(point) else {
                        return Ok(None);
                    };
                    eval.charge(1)?;
                    let found = match inverter {
                        Some(inverter) if std::ptr::eq(inverter.curve(), nurbs) => inverter
                            .parameter(eval.ctx, local, tolerance / self.placement.scale, seed),
                        _ => cadmpeg_ir::eval::nurbs_curve_witness_near_point(
                            eval.ctx,
                            nurbs,
                            local,
                            tolerance / self.placement.scale,
                            seed,
                        ),
                    }
                    .map_err(MeasureFailure::from_codec)?;
                    return found
                        .map(|t| self.foot_parameter(eval, point, t.get()))
                        .transpose();
                }
                let Some(local) = self.body.inverse_point(point) else {
                    return Ok(None);
                };
                eval.charge(1)?;
                let found =
                    cadmpeg_ir::eval::model_curve_parameter_near_point_in_index_with_tolerance(
                        eval.ctx,
                        eval.index,
                        &self.curve.id,
                        local,
                        seed,
                        tolerance / self.body.scale,
                    )
                    .map_err(MeasureFailure::from_codec)?;
                found
                    .map(|t| self.foot_parameter(eval, point, t.get()))
                    .transpose()
            }
            _ => Ok(None),
        }
    }

    /// The parameter nearest to `point`, by Gauss-Newton steps from an
    /// accepted parameter `t` within the curve domain.
    fn foot_parameter(&self, eval: &Eval<'_, '_>, point: Point3, t: f64) -> Measure<f64> {
        if self.uncached {
            return Ok(t);
        }
        let Some(start) = FiniteReal::new(t) else {
            return Ok(t);
        };
        let search = FootSearch {
            axes: [self.domain().map_or(FootAxis::Free, FootAxis::between)],
            steps: MAX_FOOT_POINT_STEPS,
            trials: FOOT_POINT_TRIALS,
            reach: 0.0,
        };
        let mut last_span = None;
        let foot = curve_foot_plain(&search, point, start, |at| {
            let (place, tangent) =
                self.point_and_tangent_with_local(eval, at.get(), &mut last_span)?;
            Ok::<_, MeasureFailure>(FinitePoint3::new(place).map(|point| FootJet {
                partials: FiniteVector3::new(tangent).map(|tangent| [tangent]),
                ..FootJet::new(point)
            }))
        })?;
        Ok(foot.map_or(t, |foot| foot.parameters[0].get()))
    }
}
