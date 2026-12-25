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

// resource-cap: MAX_FOOT_POINT_STEPS = 4
const MAX_FOOT_POINT_STEPS: usize = 16;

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

#[derive(Debug, Clone, Copy)]
pub(crate) struct CachedCurveEval {
    pub(crate) point: Point3,
    pub(crate) tangent: Vector3,
    /// Exact work units charged by a single `point` or `tangent` evaluation on
    /// this curve path (`0` for analytic/degenerate curves).
    pub(crate) charge_units: usize,
}

impl<'ir> CurveChart<'ir> {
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
        let scale = start.distance(Point3::new(0.0, 0.0, 0.0)).max(1.0);
        (start.distance(end) <= scale * (f64::EPSILON * 1024.0)).then_some(high - low)
    }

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

    pub(crate) fn breaks(&self) -> Vec<f64> {
        match self.curve.geometry.solved().map(leaf) {
            Some(Ok((SolvedCurveGeometry::Nurbs(nurbs), _))) => nurbs.knots().to_vec(),
            _ => Vec::new(),
        }
    }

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

    pub(crate) fn point_and_tangent(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
    ) -> Measure<(Point3, Vector3)> {
        let mut local = None;
        self.point_and_tangent_with_local(eval, t, &mut local)
    }

    pub(crate) fn point_and_tangent_with_local(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        local: &mut Option<super::column::CurveSpanPower>,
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
                    if let Some((pt, tg, _)) =
                        super::column::nurbs_curve_point_and_tangent_cached_with_charge(
                            eval,
                            nurbs,
                            t,
                            self.placement,
                            &self.span_cache,
                            local,
                        )?
                    {
                        return Ok((pt, tg));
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

    pub(crate) fn point_and_tangent_matched_charge(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        local: &mut Option<super::column::CurveSpanPower>,
    ) -> Measure<(Point3, Vector3)> {
        match &self.shape {
            CurveShape::Line { .. } | CurveShape::Conic { .. } | CurveShape::Degenerate { .. } => {
                self.point_and_tangent_with_local(eval, t, local)
            }
            CurveShape::Evaluated => {
                if let Some(nurbs) = self.nurbs {
                    if let Some((pt, tg, charge_units)) =
                        super::column::nurbs_curve_point_and_tangent_cached_with_charge(
                            eval,
                            nurbs,
                            t,
                            self.placement,
                            &self.span_cache,
                            local,
                        )?
                    {
                        // Match the separate charge that `self.tangent(eval, t)` would apply.
                        eval.charge(charge_units)?;
                        return Ok((pt, tg));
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

    fn point_and_tangent_with_cache_info(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        local: &mut Option<super::column::CurveSpanPower>,
    ) -> Measure<(Point3, Vector3, Option<usize>)> {
        match &self.shape {
            CurveShape::Line { .. } | CurveShape::Conic { .. } | CurveShape::Degenerate { .. } => {
                let (pt, tg) = self.point_and_tangent_with_local(eval, t, local)?;
                Ok((pt, tg, Some(0)))
            }
            CurveShape::Evaluated => {
                if let Some(nurbs) = self.nurbs {
                    if let Some((pt, tg, charge_units)) =
                        super::column::nurbs_curve_point_and_tangent_cached_with_charge(
                            eval,
                            nurbs,
                            t,
                            self.placement,
                            &self.span_cache,
                            local,
                        )?
                    {
                        return Ok((pt, tg, Some(charge_units)));
                    }
                }
                Ok((self.point(eval, t)?, self.tangent(eval, t)?, None))
            }
            CurveShape::Unsupported(reason) => Err(MeasureFailure::unavailable(
                *reason,
                Some(self.id()),
                "the curve has no parameterization",
            )),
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
                if let Some(nurbs) = self.nurbs {
                    let mut local = None;
                    if let Some((point, _)) = super::column::nurbs_curve_point_and_tangent_cached(
                        eval,
                        nurbs,
                        t,
                        self.placement,
                        &self.span_cache,
                        &mut local,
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
                    let mut local = None;
                    if let Some((_, tangent)) = super::column::nurbs_curve_point_and_tangent_cached(
                        eval,
                        nurbs,
                        t,
                        self.placement,
                        &self.span_cache,
                        &mut local,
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

    pub(crate) fn parameter(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: f64,
        tolerance: f64,
        inverter: Option<&mut CurveInverter<'_>>,
    ) -> Measure<Option<f64>> {
        let mut local = None;
        Ok(self
            .parameter_with_eval(eval, point, seed, tolerance, inverter, &mut local)?
            .map(|(t, _)| t))
    }

    pub(crate) fn parameter_with_eval(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        seed: f64,
        tolerance: f64,
        inverter: Option<&mut CurveInverter<'_>>,
        local_span: &mut Option<super::column::CurveSpanPower>,
    ) -> Measure<Option<(f64, Option<CachedCurveEval>)>> {
        if let Some(parameter) = self.closed_form_parameter(point) {
            let (reached, tangent) =
                self.point_and_tangent_with_local(eval, parameter, local_span)?;
            return Ok((reached.distance(point) <= tolerance).then_some((
                parameter,
                Some(CachedCurveEval {
                    point: reached,
                    tangent,
                    charge_units: 0,
                }),
            )));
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
                        .map(|t| self.foot_parameter_with_eval(eval, point, t.get(), local_span))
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
                    .map(|t| self.foot_parameter_with_eval(eval, point, t.get(), local_span))
                    .transpose()
            }
            _ => Ok(None),
        }
    }

    /// The parameter nearest to `point`, by Gauss-Newton steps from an
    /// accepted parameter `t` within the curve domain, along with the cached
    /// point/tangent evaluation at the returned parameter when available.
    fn foot_parameter_with_eval(
        &self,
        eval: &Eval<'_, '_>,
        point: Point3,
        t: f64,
        last_span: &mut Option<super::column::CurveSpanPower>,
    ) -> Measure<(f64, Option<CachedCurveEval>)> {
        if matches!(
            self.curve.geometry,
            CurveGeometry::Procedural { cache: None, .. }
        ) {
            return Ok((t, None));
        }
        let domain = self.domain();
        let clamp = |value: f64| domain.map_or(value, |[lower, upper]| value.clamp(lower, upper));
        let (mut cur_point, mut cur_tangent, mut cur_charge) =
            self.point_and_tangent_with_cache_info(eval, t, last_span)?;
        let mut residual = cur_point.vector_from(point);
        let mut best_sq = residual.dot(residual);
        let mut best_t = t;
        let mut current = t;
        for _ in 0..MAX_FOOT_POINT_STEPS {
            let speed = cur_tangent.dot(cur_tangent);
            if !speed.is_finite() || speed <= 0.0 {
                break;
            }
            let next = clamp(current - residual.dot(cur_tangent) / speed);
            if !next.is_finite() || next == current {
                break;
            }
            let (next_point, next_tangent, next_charge) =
                self.point_and_tangent_with_cache_info(eval, next, last_span)?;
            let next_residual = next_point.vector_from(point);
            let next_sq = next_residual.dot(next_residual);
            let improved =
                if best_sq.is_finite() && next_sq.is_finite() && (best_sq != 0.0 || next_sq != 0.0)
                {
                    next_sq < best_sq
                } else {
                    next_point.distance(point) < cur_point.distance(point)
                };
            if !improved {
                break;
            }
            best_sq = next_sq;
            best_t = next;
            current = next;
            cur_point = next_point;
            cur_tangent = next_tangent;
            cur_charge = next_charge;
            residual = next_residual;
        }
        let cached = cur_charge.map(|charge_units| CachedCurveEval {
            point: cur_point,
            tangent: cur_tangent,
            charge_units,
        });
        Ok((best_t, cached))
    }
}

#[cfg(test)]
mod h16c_tests {
    use super::CurveChart;
    use crate::budget::{PassAllowance, WorkProfile};
    use crate::canonical::placement::Placement;
    use crate::context::Eval;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, Identity};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::CadIr;

    #[test]
    fn pcurve_witness_fused_eval_matches_separate_and_budget() {
        let nurbs = NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 1.5, 0.2),
                    Point3::new(2.0, 0.5, 0.8),
                    Point3::new(3.0, 2.0, 0.4),
                    Point3::new(4.0, 1.0, 1.0),
                ],
            },
            false,
        )
        .expect("nurbs curve");
        let curve = Curve {
            id: CurveId::from(Identity::try_from("test:model:curve#0").expect("id")),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            parameter_range: None,
            source_object: None,
        };
        let chart = CurveChart::new(&curve, Placement::identity()).expect("chart");
        let ir = CadIr::empty();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("ctx");
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);

        let pass_sep = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).expect("budget"));
        let slice_sep = pass_sep.face_slice();
        let eval_sep = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice_sep,
        };
        let pass_fused =
            PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).expect("budget"));
        let slice_fused = pass_fused.face_slice();
        let eval_fused = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice_fused,
        };

        let mut inv_sep = chart.inverter();
        let mut inv_fused = chart.inverter();
        let mut local_span = None;
        for t_seed in [0.1, 0.35, 0.5, 0.72, 0.9] {
            let target = chart.point(&eval_sep, t_seed).expect("seed pt");
            let rem_sep_before = eval_sep.work.remaining();
            let found_sep = chart
                .parameter(&eval_sep, target, t_seed, 1.0e-4, inv_sep.as_mut())
                .expect("sep param")
                .expect("sep found");
            let pt_sep = chart.point(&eval_sep, found_sep).expect("sep pt");
            let tg_sep = chart.tangent(&eval_sep, found_sep).expect("sep tg");
            let spent_sep = rem_sep_before - eval_sep.work.remaining();

            let rem_fused_before = eval_fused.work.remaining();
            let (found_fused, cached) = chart
                .parameter_with_eval(
                    &eval_fused,
                    target,
                    t_seed,
                    1.0e-4,
                    inv_fused.as_mut(),
                    &mut local_span,
                )
                .expect("fused param")
                .expect("fused found");
            let cached = cached.expect("cached eval present for nurbs curve");
            if cached.charge_units > 0 {
                eval_fused.charge(cached.charge_units).expect("pt charge");
                eval_fused.charge(cached.charge_units).expect("tg charge");
            }
            let spent_fused = rem_fused_before - eval_fused.work.remaining();

            assert_eq!(found_fused.to_bits(), found_sep.to_bits());
            assert_eq!(cached.point.x.to_bits(), pt_sep.x.to_bits());
            assert_eq!(cached.point.y.to_bits(), pt_sep.y.to_bits());
            assert_eq!(cached.point.z.to_bits(), pt_sep.z.to_bits());
            assert_eq!(cached.tangent.x.to_bits(), tg_sep.x.to_bits());
            assert_eq!(cached.tangent.y.to_bits(), tg_sep.y.to_bits());
            assert_eq!(cached.tangent.z.to_bits(), tg_sep.z.to_bits());
            assert_eq!(spent_fused, spent_sep);
        }
    }
}
