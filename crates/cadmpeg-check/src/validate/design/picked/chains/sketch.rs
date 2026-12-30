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
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FinitePoint3;

use super::super::super::index::DesignIndex;
use super::super::picks;
use super::{link, Shape};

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

fn ends(curve: Curve<'_>) -> Option<Ends> {
    match curve {
        Curve::Planar(curve) => planar_ends(curve),
        Curve::Spatial(SpatialCurve::Bounded(piece)) => spatial_ends(piece),
        Curve::Spatial(SpatialCurve::Point(_)) => None,
    }
}

fn spatial_ends(piece: &BoundedCurve) -> Option<Ends> {
    let range = piece.range.map(|range| [range.lower(), range.upper()]);
    let ellipse = |center: Point3, axis: Vector3, major: Vector3, radii: [f64; 2]| {
        let minor = axis.cross(major);
        let at = |angle: f64| {
            let major_offset = major.scale(radii[0] * angle.portable_cos());
            let minor_offset = minor.scale(radii[1] * angle.portable_sin());
            Point3::new(
                center.x + major_offset.x + minor_offset.x,
                center.y + major_offset.y + minor_offset.y,
                center.z + major_offset.z + minor_offset.z,
            )
        };
        range.map_or(Ends::Closed, |[start, end]| Ends::Two(at(start), at(end)))
    };
    match &piece.carrier {
        InlineCurve::Line(line) => {
            let (origin, direction) = (line.origin().get(), Vector3::from(line.direction()));
            let at = |parameter: f64| {
                let offset = direction.scale(parameter);
                Point3::new(
                    origin.x + offset.x,
                    origin.y + offset.y,
                    origin.z + offset.z,
                )
            };
            range.map(|[start, end]| Ends::Two(at(start), at(end)))
        }
        InlineCurve::Circle(circle) => Some(ellipse(
            circle.center().get(),
            *circle.frame().axis().as_raw(),
            *circle.frame().reference().as_raw(),
            [circle.radius().get(); 2],
        )),
        InlineCurve::Ellipse(curve) => Some(ellipse(
            curve.center().get(),
            *curve.frame().axis().as_raw(),
            *curve.frame().reference().as_raw(),
            [curve.major_radius().get(), curve.minor_radius().get()],
        )),
        InlineCurve::Nurbs(nurbs) if !nurbs.periodic() => {
            let whole = clamped(nurbs.knots().as_slice(), nurbs.degree())?;
            let points = nurbs.control_points();
            range.is_none_or(|range| range == whole).then_some(())?;
            Some(Ends::Two(points.first()?.get(), points.last()?.get()))
        }
        InlineCurve::Nurbs(_)
        | InlineCurve::Parabola(_)
        | InlineCurve::Hyperbola(_)
        | InlineCurve::Polyline(_)
        | InlineCurve::Transformed { .. } => None,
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
) -> Option<Shape> {
    let picked = picks(selection);
    let regions = picked.iter().all(|pick| {
        pick.context.is_none()
            && matches!(
                pick.target,
                PickTarget::SketchRegion { .. } | PickTarget::SketchLoopRegion { .. }
            )
    });
    if !picked.is_empty() && regions {
        return Some(Shape::Closed);
    }
    let entities = entities(index, selection)?;
    let mut points = Vec::new();
    let mut curves = Vec::new();
    for (_, curve) in &entities {
        match ends((*curve)?)? {
            Ends::Closed if entities.len() == 1 => return Some(Shape::Closed),
            Ends::Closed => return None,
            Ends::Two(start, end) => {
                let first = points.len();
                let second = first.checked_add(1_usize)?;
                points.extend([start, end]);
                curves.push([first, second]);
            }
        }
    }
    Some(link(&points, &curves, tolerance).shape)
}

fn collinear(points: &[Point3], tolerance: f64) -> Option<bool> {
    let (&first, rest) = points.split_first()?;
    let far = rest
        .iter()
        .copied()
        .max_by(|a, b| first.distance(*a).total_cmp(&first.distance(*b)))?;
    if first.distance(far) <= tolerance {
        return None;
    }
    let direction = far.vector_from(first).unit()?;
    Some(
        points
            .iter()
            .all(|point| point.vector_from(first).cross(direction).norm() <= tolerance),
    )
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
            collinear(&points, tolerance)
        }
        PlanarCurve::Point(_) | PlanarCurve::Spatial(_) => None,
    }
}

fn straight_piece(piece: &BoundedCurve, tolerance: f64) -> Option<bool> {
    match &piece.carrier {
        InlineCurve::Line(_) => Some(true),
        InlineCurve::Circle(_)
        | InlineCurve::Ellipse(_)
        | InlineCurve::Parabola(_)
        | InlineCurve::Hyperbola(_) => Some(false),
        InlineCurve::Nurbs(nurbs) => {
            let points: Vec<Point3> = nurbs
                .control_points()
                .into_iter()
                .map(FinitePoint3::get)
                .collect();
            collinear(&points, tolerance)
        }
        InlineCurve::Polyline(_) | InlineCurve::Transformed { .. } => None,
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
