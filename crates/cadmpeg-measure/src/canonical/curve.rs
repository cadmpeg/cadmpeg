// SPDX-License-Identifier: Apache-2.0
//! Model-space charts of 3D curve carriers.
//!
//! Lines, circles and ellipses, bare or under a similarity chain, have closed
//! forms. Every other carrier is evaluated by the IR evaluators in its own
//! coordinates and mapped by the body placement.

mod inversion;

use cadmpeg_ir::eval::decode::{curve_point, curve_tangent};
use cadmpeg_ir::eval::model_curve_point_by_id;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use inversion::CurveInverter;

use super::placement::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::{combine, offset};
use crate::reason::UnavailableReason;
use crate::report::CurveKind;

/// Gauss-Newton steps that move an accepted curve parameter to the foot point.
// resource-cap: MAX_FOOT_POINT_STEPS = 4
const MAX_FOOT_POINT_STEPS: usize = 16;

/// A model-space chart of a curve.
#[derive(Debug, Clone)]
pub(crate) enum CurveShape {
    /// `P = origin + t·direction`; `direction` has the curve's speed.
    Line { origin: Point3, direction: Vector3 },
    /// `P = center + a·cos t·e1 + b·sin t·e2` with unit orthogonal `e1`, `e2`.
    Conic {
        center: Point3,
        e1: Vector3,
        e2: Vector3,
        major: f64,
        minor: f64,
    },
    /// One point.
    Degenerate { point: Point3 },
    /// Evaluated by the IR evaluators and mapped by the body placement.
    Evaluated,
    /// No parameterization in this build.
    Unsupported(UnavailableReason),
}

/// A curve carrier in model space.
#[derive(Debug)]
pub(crate) struct CurveChart<'ir> {
    pub(crate) curve: &'ir Curve,
    pub(crate) kind: CurveKind,
    pub(crate) body: Placement,
    /// The composed placement of the curve's chain and the body.
    pub(crate) placement: Placement,
    pub(crate) shape: CurveShape,
    nurbs: Option<&'ir cadmpeg_ir::geometry::nurbs::NurbsCurve>,
    span_power: Option<std::sync::Mutex<Option<super::column::CurveSpanPower>>>,
}

impl Clone for CurveChart<'_> {
    fn clone(&self) -> Self {
        Self {
            curve: self.curve,
            kind: self.kind,
            body: self.body,
            placement: self.placement,
            shape: self.shape.clone(),
            nurbs: self.nurbs,
            span_power: self
                .nurbs
                .filter(|n| (1..=3).contains(&n.degree()))
                .map(|_| std::sync::Mutex::new(None)),
        }
    }
}

/// The leaf of a curve's placement chain and the chain's composed placement.
fn leaf(geometry: &SolvedCurveGeometry) -> Measure<(&SolvedCurveGeometry, Placement)> {
    let mut chain = Placement::identity();
    let mut current = geometry;
    while let SolvedCurveGeometry::Transformed(placed) = current {
        chain = Placement::of(*placed.transform())?.then(chain)?;
        current = placed.basis();
    }
    Ok((current, chain))
}

fn solved_kind(geometry: &SolvedCurveGeometry) -> CurveKind {
    match geometry {
        SolvedCurveGeometry::Line(_) => CurveKind::Line,
        SolvedCurveGeometry::Circle(_) => CurveKind::Circle,
        SolvedCurveGeometry::Ellipse(_) => CurveKind::Ellipse,
        SolvedCurveGeometry::Parabola(_) => CurveKind::Parabola,
        SolvedCurveGeometry::Hyperbola(_) => CurveKind::Hyperbola,
        SolvedCurveGeometry::Degenerate(_) => CurveKind::Degenerate,
        SolvedCurveGeometry::Composite { .. } => CurveKind::Composite,
        SolvedCurveGeometry::Nurbs(_) => CurveKind::Nurbs,
        SolvedCurveGeometry::Polyline(_) => CurveKind::Polyline,
        SolvedCurveGeometry::Transformed(placed) => solved_kind(placed.basis()),
        SolvedCurveGeometry::Unknown { .. } => CurveKind::Unknown,
    }
}

impl<'ir> CurveChart<'ir> {
    /// The chart of `curve` placed by `body`.
    pub(crate) fn new(curve: &'ir Curve, body: Placement) -> Measure<Self> {
        let (kind, placement, shape, nurbs) = match &curve.geometry {
            CurveGeometry::Procedural {
                cache: Some(cache), ..
            } => {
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
            CurveGeometry::Procedural { cache: None, .. } => {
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
        let span_power = nurbs
            .filter(|n| (1..=3).contains(&n.degree()))
            .map(|_| std::sync::Mutex::new(None));
        Ok(Self {
            curve,
            kind,
            body,
            placement,
            shape,
            nurbs,
            span_power,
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

    /// The curve's ID.
    pub(crate) fn id(&self) -> &'ir str {
        self.curve.id.as_str()
    }

    /// The underlying NURBS leaf curve, if this chart wraps one.
    pub(crate) fn nurbs(&self) -> Option<&'ir cadmpeg_ir::geometry::nurbs::NurbsCurve> {
        self.nurbs
    }

    /// Evaluate curve speeds `|C'(t)|` across `K` ordered nodes inside one
    /// knot span using a single cache lock and `SoA` Horner loop.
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
            self.span_power.as_ref(),
        )
    }

    /// The parameter period of a closed curve.
    pub(crate) fn period(&self) -> Option<f64> {
        match (&self.shape, &self.curve.geometry) {
            (CurveShape::Conic { .. }, _) => Some(std::f64::consts::TAU),
            (_, geometry) => match geometry.solved().map(leaf) {
                Some(Ok((SolvedCurveGeometry::Nurbs(nurbs), _))) if nurbs.periodic() => {
                    cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                        .map(|domain| domain.upper() - domain.lower())
                }
                Some(Ok((SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_), _))) => {
                    Some(std::f64::consts::TAU)
                }
                _ => None,
            },
        }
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
        let scale = start.distance(Point3::new(0.0, 0.0, 0.0)).max(1.0);
        (start.distance(end) <= scale * (f64::EPSILON * 1024.0)).then_some(high - low)
    }

    /// The finite parameter domain the carrier states, when it states one.
    pub(crate) fn domain(&self) -> Option<[f64; 2]> {
        if let Some(range) = self.curve.parameter_range {
            return Some(range.endpoints());
        }
        match self.curve.geometry.solved().map(leaf) {
            Some(Ok((SolvedCurveGeometry::Nurbs(nurbs), _))) => {
                cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                    .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
            }
            _ => None,
        }
    }

    /// Parameters where the curve's smoothness may break: the knots of a
    /// NURBS leaf.
    pub(crate) fn breaks(&self) -> Vec<f64> {
        match self.curve.geometry.solved().map(leaf) {
            Some(Ok((SolvedCurveGeometry::Nurbs(nurbs), _))) => nurbs.knots().to_vec(),
            _ => Vec::new(),
        }
    }

    /// Arithmetic scale of a continuous, nonperiodic spline of degree one to three.
    pub(crate) fn cubic_box_magnitude(&self) -> Option<f64> {
        let (SolvedCurveGeometry::Nurbs(nurbs), _) = self
            .curve
            .geometry
            .solved()
            .and_then(|geometry| leaf(geometry).ok())?
        else {
            return None;
        };
        let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = nurbs.pole_rows()
        else {
            return None;
        };
        if nurbs.periodic() || !matches!(nurbs.degree(), 1..=3) {
            return None;
        }
        let degree = usize::try_from(nurbs.degree()).ok()?;
        let knots = nurbs.knots();
        let low = *knots.get(degree)?;
        let high = *knots.get(nurbs.pole_count())?;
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

    /// The model-space point and first derivative at `t`, computed in one pass
    /// for closed-form and NURBS curves.
    pub(crate) fn point_and_tangent(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
    ) -> Measure<(Point3, Vector3)> {
        self.point_and_tangent_with_fast_units(eval, t)
            .map(|(point, tangent, _)| (point, tangent))
    }

    /// [`Self::point_and_tangent`], also returning the fast NURBS work charge
    /// when both point and tangent were fused into one evaluation.
    pub(crate) fn point_and_tangent_with_fast_units(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
    ) -> Measure<(Point3, Vector3, usize)> {
        match &self.shape {
            CurveShape::Line { origin, direction } => {
                Ok((offset(*origin, direction.scale(t)), *direction, 0))
            }
            CurveShape::Conic {
                center,
                e1,
                e2,
                major,
                minor,
            } => {
                let (sine, cosine) = t.sin_cos();
                Ok((
                    offset(
                        *center,
                        combine(&[(major * cosine, *e1), (minor * sine, *e2)]),
                    ),
                    combine(&[(-major * sine, *e1), (minor * cosine, *e2)]),
                    0,
                ))
            }
            CurveShape::Degenerate { point } => Ok((*point, Vector3::new(0.0, 0.0, 0.0), 0)),
            CurveShape::Evaluated => {
                if let Some(nurbs) = self.nurbs {
                    let before = eval.work.slice().consumed();
                    if let Some((point, tangent)) =
                        super::column::nurbs_curve_point_and_tangent_cached(
                            eval,
                            nurbs,
                            t,
                            self.placement,
                            self.span_power.as_ref(),
                        )?
                    {
                        let units = eval.consumed_since(before)?;
                        return Ok((point, tangent, units));
                    }
                }
                Ok((self.point(eval, t)?, self.tangent(eval, t)?, 0))
            }
            CurveShape::Unsupported(reason) => Err(MeasureFailure::unavailable(
                *reason,
                Some(self.id()),
                "the curve has no parameterization",
            )),
        }
    }

    /// Mutex-free fused point and tangent evaluation using a stack-local
    /// [`super::column::CurveSpanPower`] cache. When `charge_count == 2`, charges
    /// twice the fast-path work units to preserve exact `WorkBudget` parity with
    /// separate `point()` and `tangent()` calls.
    pub(crate) fn point_and_tangent_local_cached(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        local_cache: &mut Option<super::column::CurveSpanPower>,
        charge_count: usize,
    ) -> Measure<(Point3, Vector3)> {
        match &self.shape {
            CurveShape::Line { origin, direction } => {
                Ok((offset(*origin, direction.scale(t)), *direction))
            }
            CurveShape::Conic {
                center,
                e1,
                e2,
                major,
                minor,
            } => {
                let (sine, cosine) = t.sin_cos();
                Ok((
                    offset(
                        *center,
                        combine(&[(major * cosine, *e1), (minor * sine, *e2)]),
                    ),
                    combine(&[(-major * sine, *e1), (minor * cosine, *e2)]),
                ))
            }
            CurveShape::Degenerate { point } => Ok((*point, Vector3::new(0.0, 0.0, 0.0))),
            CurveShape::Evaluated => {
                if let Some(nurbs) = self.nurbs {
                    if let Some(pair) = super::column::nurbs_curve_point_and_tangent_local_cached(
                        eval,
                        nurbs,
                        t,
                        self.placement,
                        local_cache,
                        charge_count,
                    )? {
                        return Ok(pair);
                    }
                }
                Ok((self.point(eval, t)?, self.tangent(eval, t)?))
            }
            CurveShape::Unsupported(reason) => Err(MeasureFailure::unavailable(
                *reason,
                Some(self.id()),
                "the curve has no parameterization",
            )),
        }
    }

    /// The model-space point at `t`.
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
                if let Some(nurbs) = self.nurbs {
                    if let Some((point, _)) = super::column::nurbs_curve_point_and_tangent_cached(
                        eval,
                        nurbs,
                        t,
                        self.placement,
                        self.span_power.as_ref(),
                    )? {
                        return Ok(point);
                    }
                }
                eval.charge(1)?;
                let local = match &self.curve.geometry {
                    CurveGeometry::Procedural { cache: None, .. } => {
                        eval.work.evaluate(eval.ctx, |admission| {
                            model_curve_point_by_id(admission, eval.index, &self.curve.id, t)
                        })?
                    }
                    geometry => eval
                        .work
                        .evaluate(eval.ctx, |admission| curve_point(admission, geometry, t))?,
                };
                Ok(self.body.point(local.get()))
            }
            CurveShape::Unsupported(reason) => Err(MeasureFailure::unavailable(
                *reason,
                Some(self.id()),
                "the curve has no parameterization",
            )),
        }
    }

    /// The model-space derivative at `t`.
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
                if let Some(nurbs) = self.nurbs {
                    if let Some((_, tangent)) = super::column::nurbs_curve_point_and_tangent_cached(
                        eval,
                        nurbs,
                        t,
                        self.placement,
                        self.span_power.as_ref(),
                    )? {
                        return Ok(tangent);
                    }
                }
                if matches!(
                    self.curve.geometry,
                    CurveGeometry::Procedural { cache: None, .. }
                ) {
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
            CurveShape::Unsupported(reason) => Err(MeasureFailure::unavailable(
                *reason,
                Some(self.id()),
                "the curve has no parameterization",
            )),
        }
    }

    /// The model-space second derivative at `t`; `None` for a curve with no
    /// second-derivative evaluator: a procedural curve without a solved
    /// cache, a degenerate curve, or one without a parameterization.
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
                if matches!(
                    self.curve.geometry,
                    CurveGeometry::Procedural { cache: None, .. }
                ) {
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

    /// The parameter of `point` on a closed-form chart, or `None` for an
    /// evaluated chart.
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
        let (basis, _) = leaf(record.geometry.solved()?).ok()?;
        CurveInverter::new(basis)
    }

    /// The parameter of a model point on the curve within `tolerance`, near
    /// `seed`.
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
                if let Some(Ok((SolvedCurveGeometry::Nurbs(nurbs), _))) =
                    self.curve.geometry.solved().map(leaf)
                {
                    let Some(local) = self.placement.inverse_point(point) else {
                        return Ok(None);
                    };
                    eval.charge(1)?;
                    let found = match inverter {
                        Some(inverter) if std::ptr::eq(inverter.curve(), nurbs) => inverter
                            .parameter(eval.ctx, local, tolerance / self.placement.scale, seed),
                        _ => cadmpeg_ir::eval::nurbs_curve_parameter_near_point(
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
        if matches!(
            self.curve.geometry,
            CurveGeometry::Procedural { cache: None, .. }
        ) {
            return Ok(t);
        }
        let clamp = |value: f64| {
            self.domain()
                .map_or(value, |[lower, upper]| value.clamp(lower, upper))
        };
        let mut local_cache = None;
        let mut best = (self.point(eval, t)?.distance(point), t);
        let mut current = t;
        for _ in 0..MAX_FOOT_POINT_STEPS {
            let (current_point, tangent) =
                self.point_and_tangent_local_cached(eval, current, &mut local_cache, 2)?;
            let speed = tangent.dot(tangent);
            if !speed.is_finite() || speed <= 0.0 {
                break;
            }
            let residual = current_point.vector_from(point);
            let next = clamp(current - residual.dot(tangent) / speed);
            if !next.is_finite() || next == current {
                break;
            }
            let next_point = match self.nurbs {
                Some(nurbs) => match super::column::nurbs_curve_point_and_tangent_local_cached(
                    eval,
                    nurbs,
                    next,
                    self.placement,
                    &mut local_cache,
                    1,
                )? {
                    Some((pt, _)) => pt,
                    None => self.point(eval, next)?,
                },
                None => self.point(eval, next)?,
            };
            let distance = next_point.distance(point);
            if distance >= best.0 {
                break;
            }
            best = (distance, next);
            current = next;
        }
        Ok(best.1)
    }
}
