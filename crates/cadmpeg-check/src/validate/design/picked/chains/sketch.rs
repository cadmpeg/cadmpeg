// SPDX-License-Identifier: Apache-2.0
//! The chain a selection's sketch curves form, read from the solved curves
//! of one sketch whose solve is current, and the picked sketch curves that
//! are no line segments.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, EntityDefinition, EntityForm, PlanarCurve, SketchEntity, SketchSpace,
    SpatialCurve,
};
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Selection};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{InlineCurve, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FinitePoint3;

use super::super::super::index::DesignIndex;
use super::super::picks;
use super::{collinear_points, link, Shape};

#[derive(Clone, Copy)]
enum Curve<'a> {
    Planar(&'a PlanarCurve),
    Spatial(&'a SpatialCurve),
}

enum Ends {
    Two(Point3, Point3),
    Closed,
}

fn at(point: FinitePoint2) -> Point3 {
    let point = point.get();
    Point3::new(point.u, point.v, 0.0)
}

fn clamped(knots: &[f64], degree: u32) -> Option<[f64; 2]> {
    let degree = usize::try_from(degree).ok()?;
    let start = *knots.get(degree)?;
    let end = *knots.get(knots.len().checked_sub(degree)?.checked_sub(1)?)?;
    (knots.first() == Some(&start) && knots.last() == Some(&end)).then_some([start, end])
}

fn ends(curve: Curve<'_>) -> Result<Option<Ends>, cadmpeg_core::decode::ResourceLimit> {
    match curve {
        Curve::Planar(curve) => Ok(planar_ends(curve)),
        Curve::Spatial(SpatialCurve::Bounded(piece)) => spatial_ends(piece),
        Curve::Spatial(SpatialCurve::Point(_)) => Ok(None),
    }
}

fn spatial_ends(piece: &BoundedCurve) -> Result<Option<Ends>, cadmpeg_core::decode::ResourceLimit> {
    let range = piece.range.map(|range| [range.lower(), range.upper()]);
    let eval_range = |geometry: &SolvedCurveGeometry, closed_if_unbounded: bool| {
        let Some([start, end]) = range else {
            return Ok(closed_if_unbounded.then_some(Ends::Closed));
        };
        let point = |t| {
            Ok(
                finite_or_refusal(curve_point(EvaluationAdmission::Standard, geometry, t))?
                    .map(FinitePoint3::get),
            )
        };
        let (Some(start), Some(end)) = (point(start)?, point(end)?) else {
            return Ok(None);
        };
        Ok(Some(Ends::Two(start, end)))
    };
    match &piece.carrier {
        InlineCurve::Line(line) => eval_range(&SolvedCurveGeometry::Line(*line), false),
        InlineCurve::Circle(circle) => eval_range(&SolvedCurveGeometry::Circle(*circle), true),
        InlineCurve::Ellipse(curve) => eval_range(&SolvedCurveGeometry::Ellipse(*curve), true),
        InlineCurve::Nurbs(nurbs) if !nurbs.periodic() => {
            let Some(whole) = clamped(nurbs.knots().as_slice(), nurbs.degree()) else {
                return Ok(None);
            };
            let points = nurbs.control_points();
            if !range.is_none_or(|range| range == whole) {
                return Ok(None);
            }
            let (Some(first), Some(last)) = (points.first(), points.last()) else {
                return Ok(None);
            };
            Ok(Some(Ends::Two(first.get(), last.get())))
        }
        InlineCurve::Nurbs(_)
        | InlineCurve::Parabola(_)
        | InlineCurve::Hyperbola(_)
        | InlineCurve::Polyline(_)
        | InlineCurve::Transformed { .. } => Ok(None),
    }
}

fn planar_ends(curve: &PlanarCurve) -> Option<Ends> {
    if curve.closes() {
        return Some(Ends::Closed);
    }
    curve
        .ends()
        .map(|[start, end]| Ends::Two(at(start), at(end)))
}

fn solved<S: SketchSpace>(entity: &SketchEntity<S>) -> Option<&S::Curve> {
    match &entity.definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { form, solved } => match **form {
            EntityForm::Interpolated(_)
            | EntityForm::Conic { .. }
            | EntityForm::Derived(_)
            | EntityForm::Instanced { .. } => solved.as_ref(),
            _ => None,
        },
    }
}

fn entities<'a, O: MemberOrder>(
    index: &DesignIndex<'a>,
    selection: &'a Selection<O>,
) -> Option<Vec<(&'a str, Option<Curve<'a>>)>> {
    let mut sketch = None;
    let mut found = Vec::new();
    for pick in picks(selection) {
        // The ends of a piece are not the ends of its curve.
        if pick.domain.is_some() {
            return None;
        }
        let (in_sketch, id, curve) = match (&pick.context, &pick.target) {
            (None, PickTarget::SketchEntity(id)) => {
                let entity = *index.sketch_entities.get(id.as_str())?;
                let curve = solved(entity).map(Curve::Planar);
                (entity.sketch.as_str(), id.as_str(), curve)
            }
            (None, PickTarget::SpatialSketchEntity(id)) => {
                let entity = *index.spatial_sketch_entities.get(id.as_str())?;
                let curve = solved(entity).map(Curve::Spatial);
                (entity.sketch.as_str(), id.as_str(), curve)
            }
            _ => return None,
        };
        if *sketch.get_or_insert(in_sketch) != in_sketch {
            return None;
        }
        found.push((id, curve));
    }
    let records = &index.records;
    let solve = match records.sketches.get(sketch?) {
        Some(sketch) => &sketch.solve,
        None => &records.spatial_sketches.get(sketch?)?.solve,
    };
    matches!(solve.status, EvaluationStatus::Current).then_some(found)
}

pub(super) fn shape<'a, O: MemberOrder>(
    index: &DesignIndex<'a>,
    selection: &'a Selection<O>,
    tolerance: f64,
) -> Result<Option<Shape>, cadmpeg_core::decode::ResourceLimit> {
    let picked = picks(selection);
    let regions = picked.iter().all(|pick| {
        pick.context.is_none()
            && matches!(
                pick.target,
                PickTarget::SketchRegion { .. } | PickTarget::SketchLoopRegion { .. }
            )
    });
    if !picked.is_empty() && regions {
        return Ok(Some(Shape::Closed));
    }
    let Some(entities) = entities(index, selection) else {
        return Ok(None);
    };
    let mut points = Vec::new();
    let mut curves = Vec::new();
    for (_, curve) in &entities {
        let Some(curve) = *curve else {
            return Ok(None);
        };
        match ends(curve)? {
            Some(Ends::Closed) if entities.len() == 1 => return Ok(Some(Shape::Closed)),
            Some(Ends::Closed) | None => return Ok(None),
            Some(Ends::Two(start, end)) => {
                let first = points.len();
                let Some(second) = first.checked_add(1) else {
                    return Ok(None);
                };
                points.extend([start, end]);
                curves.push([first, second]);
            }
        }
    }
    Ok(Some(link(&points, &curves, tolerance).shape))
}

fn straight(curve: Curve<'_>, tolerance: f64) -> Option<bool> {
    let curve = match curve {
        Curve::Planar(PlanarCurve::Spatial(curve)) | Curve::Spatial(curve) => {
            return match curve {
                SpatialCurve::Bounded(piece) => straight_piece(piece, tolerance),
                SpatialCurve::Point(_) => None,
            };
        }
        Curve::Planar(curve) => curve,
    };
    match curve {
        PlanarCurve::Line { .. } | PlanarCurve::InfiniteLine { .. } => Some(true),
        PlanarCurve::Arc { .. }
        | PlanarCurve::Circle { .. }
        | PlanarCurve::Ellipse { .. }
        | PlanarCurve::Parabola { .. }
        | PlanarCurve::Hyperbola { .. } => Some(false),
        PlanarCurve::Nurbs(nurbs) => {
            let points: Vec<Point3> = nurbs.control_points().into_iter().map(at).collect();
            collinear_points(&points, tolerance)
        }
        PlanarCurve::Point(_) | PlanarCurve::Spatial(_) => None,
    }
}

fn straight_piece(piece: &BoundedCurve, tolerance: f64) -> Option<bool> {
    let mut carrier = &piece.carrier;
    let mut transform: Option<cadmpeg_ir::transform::Transform> = None;
    loop {
        match carrier {
            InlineCurve::Line(_) => return Some(true),
            InlineCurve::Circle(_)
            | InlineCurve::Ellipse(_)
            | InlineCurve::Parabola(_)
            | InlineCurve::Hyperbola(_) => return Some(false),
            InlineCurve::Nurbs(nurbs) => {
                let points: Vec<Point3> = nurbs
                    .control_points()
                    .into_iter()
                    .map(|point| match transform {
                        Some(transform) => {
                            transform.apply_point(point.get()).map(FinitePoint3::get)
                        }
                        None => Some(point.get()),
                    })
                    .collect::<Option<Vec<_>>>()?;
                return collinear_points(&points, tolerance);
            }
            InlineCurve::Transformed {
                basis,
                transform: inner,
            } => {
                transform = Some(match transform {
                    Some(outer) => outer.compose(*inner).ok()?,
                    None => *inner,
                });
                carrier = basis;
            }
            InlineCurve::Polyline(_) => return None,
        }
    }
}

pub(super) fn curved<'a, O: MemberOrder>(
    index: &DesignIndex<'a>,
    selection: &'a Selection<O>,
    tolerance: f64,
) -> Vec<&'a str> {
    entities(index, selection)
        .into_iter()
        .flatten()
        .filter(|(_, curve)| curve.and_then(|curve| straight(curve, tolerance)) == Some(false))
        .map(|(id, _)| id)
        .collect()
}
