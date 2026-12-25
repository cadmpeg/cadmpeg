// SPDX-License-Identifier: Apache-2.0
//! Traversal direction of a face boundary about its support normal.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::bezier::value;
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Sense;

use super::super::nurbs_controls::{bezier_blends, bezier_span_count, MAX_BEZIER_BLENDS};
use super::BoundaryItem;

/// Points sampled on each boundary curve to find the boundary's winding.
const BOUNDARY_WINDING_SAMPLES: u32 = 64;

/// A parameter-space image closes when, on each axis, its ends lie within
/// this fraction of the support's period on a periodic axis, or of the
/// image's extent on another axis. A boundary that turns around a periodic
/// axis leaves a gap of one period within this fraction of it.
/// A parameter curve approximated within the model tolerance leaves a gap
/// far below it.
const PARAMETER_RING_CLOSURE_FRACTION: f64 = 1.0e-2;

/// A boundary whose twice signed area is at most this fraction of the
/// square of its extent encloses no area at the sampling resolution and has
/// no winding.
const BOUNDARY_AREA_DEGENERATE_FRACTION: f64 = 1.0e-9;

/// Two turning boundaries whose bounds on the lowest or the highest
/// coordinate on the other axis are at most this fraction of their joint
/// extent apart bound no strip.
const RING_ORDER_TIE_FRACTION: f64 = 1.0e-9;

/// Equal steps inside a Bézier span of degree three or more at which the
/// span is evaluated for the extremes it attains.
const BRACKET_SPAN_SAMPLES: u32 = 16;

#[cfg(test)]
thread_local! {
    /// Calls of [`support_turn`] on this thread.
    pub(super) static TURN_CLOSURE_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A step between consecutive samples of an image that is longer than this
/// fraction of a turn on the turning axis is a jump across the seam. A
/// sampled parameter curve that runs once around steps far below it.
const TURN_JUMP_FRACTION: f64 = 0.5;

/// The traversal of a face boundary against the neutral loop direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::entities) enum BoundaryWinding {
    /// The source order keeps the face on the neutral side.
    Kept,
    /// The source order runs backward.
    Reversed,
    /// The boundary has no winding; the reason names why.
    Unresolved(&'static str),
}

/// Twice the signed area of a closed sample polygon with the diagonal of its
/// bounding box.
#[derive(Debug, Clone, Copy)]
struct SignedArea {
    twice: f64,
    extent: f64,
}

impl SignedArea {
    /// Whether the area is too small against the extent to give a sign.
    fn degenerate(self) -> bool {
        !(self.twice.is_finite() && self.extent.is_finite())
            || self.twice.abs() <= BOUNDARY_AREA_DEGENERATE_FRACTION * self.extent * self.extent
    }
}

fn sample_parameters([start, end]: [f64; 2]) -> impl Iterator<Item = f64> {
    (0..=BOUNDARY_WINDING_SAMPLES).map(move |step| {
        start + (end - start) * f64::from(step) / f64::from(BOUNDARY_WINDING_SAMPLES)
    })
}

/// Twice the signed area of the closed polygon through `points`.
pub(super) fn polygon_signed_area_twice(points: &[[f64; 2]]) -> f64 {
    let Some(origin) = points.first().copied() else {
        return 0.0;
    };
    let mut area = 0.0;
    for (index, point) in points.iter().enumerate() {
        let next = points[(index + 1) % points.len()];
        let (a, b) = (
            [point[0] - origin[0], point[1] - origin[1]],
            [next[0] - origin[0], next[1] - origin[1]],
        );
        area += a[0] * b[1] - a[1] * b[0];
    }
    area
}

/// The one axis on which `support` closes, with the parameter length of one
/// turn around it, or none where the support closes on no axis or on both.
/// An analytic periodic axis closes over its period. A NURBS axis closes
/// over its stated parameter range in `stated` where its two isocurves at
/// the ends of that range agree within `resolution`, the check that the
/// Type 128 closed flags meet.
fn support_turn(
    support: &SolvedSurfaceGeometry,
    stated: [Option<[f64; 2]>; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(usize, f64)>, CodecError> {
    #[cfg(test)]
    TURN_CLOSURE_CHECKS.with(|checks| checks.set(checks.get() + 1));
    let lengths = match support {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let mut lengths = [None, None];
            for (axis, fixed_axis) in [SurfaceParameterAxis::U, SurfaceParameterAxis::V]
                .into_iter()
                .enumerate()
            {
                let (Some(fixed), Some(varying)) = (stated[axis], stated[1 - axis]) else {
                    continue;
                };
                if super::super::surfaces::surface_boundary_is_closed(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                    nurbs,
                    fixed_axis,
                    fixed,
                    varying,
                    resolution,
                )? == Some(true)
                {
                    lengths[axis] = Some(fixed[1] - fixed[0]);
                }
            }
            lengths
        }
        other => other.parameter_periods(),
    };
    Ok(match lengths {
        [Some(length), None] => Some((0, length)),
        [None, Some(length)] => Some((1, length)),
        _ => None,
    })
}

/// The signed area of a closed parameter-space sample polygon, or `None`
/// when its ends do not meet under [`PARAMETER_RING_CLOSURE_FRACTION`].
fn closed_parameter_area(points: &[[f64; 2]], periods: [Option<f64>; 2]) -> Option<SignedArea> {
    let (first, last) = (*points.first()?, *points.last()?);
    let mut low = first;
    let mut high = first;
    for point in points {
        for axis in 0..2 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let extent = (high[0] - low[0]).hypot(high[1] - low[1]);
    if !extent.is_finite() {
        return None;
    }
    for axis in 0..2 {
        let reference = periods[axis].unwrap_or(extent);
        let gap = (last[axis] - first[axis]).abs();
        if !(gap.is_finite() && gap <= PARAMETER_RING_CLOSURE_FRACTION * reference) {
            return None;
        }
    }
    Some(SignedArea {
        twice: polygon_signed_area_twice(points),
        extent,
    })
}

/// The parameter-space image of a boundary traversed in source order. It is
/// absent when an item has no parameter curves or when a curve does not
/// evaluate.
fn parameter_image(
    items: &[BoundaryItem],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<[f64; 2]>>, CodecError> {
    let mut points = Vec::new();
    for item in items {
        if item.pcurves.is_empty() {
            return Ok(None);
        }
        let mut item_points = Vec::new();
        for (geometry, range) in &item.pcurves {
            for parameter in sample_parameters(*range) {
                let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, parameter),
                )?)?
                else {
                    return Ok(None);
                };
                item_points.push([point.u, point.v]);
            }
        }
        if item.pcurves_run_backward() {
            item_points.reverse();
        }
        points.extend(item_points);
    }
    Ok(Some(points))
}

/// A boundary whose parameter-space image turns once around the one closed
/// axis of its support and closes on the other axis.
#[derive(Debug, Clone, Copy)]
struct Turn {
    axis: usize,
    /// Whether the image advances along `axis`.
    forward: bool,
}

/// Closed intervals that hold the lowest and the highest coordinate of a
/// boundary on one axis.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Extremes {
    lowest: [f64; 2],
    highest: [f64; 2],
}

impl Extremes {
    /// The extremes of the single coordinate `value`.
    const fn at(value: f64) -> Self {
        Self {
            lowest: [value; 2],
            highest: [value; 2],
        }
    }

    /// The extremes of the union of the two point sets.
    fn join(self, other: Self) -> Self {
        Self {
            lowest: [
                self.lowest[0].min(other.lowest[0]),
                self.lowest[1].min(other.lowest[1]),
            ],
            highest: [
                self.highest[0].max(other.highest[0]),
                self.highest[1].max(other.highest[1]),
            ],
        }
    }
}

/// A turn of one boundary of a face, at its position among the boundaries
/// of the face, with its extremes on the other axis.
#[derive(Debug, Clone, Copy)]
struct Turning {
    position: usize,
    /// Whether the file states the boundary as the outer boundary.
    outer: bool,
    turn: Turn,
    extremes: Extremes,
}

/// The extremes on `axis` of the parameter curves of a boundary, or `None`
/// where a curve has no certain extremes.
fn boundary_extremes(items: &[BoundaryItem], axis: usize) -> Option<Extremes> {
    let mut joined: Option<Extremes> = None;
    for (geometry, range) in items.iter().flat_map(|item| &item.pcurves) {
        let extremes = pcurve_extremes(geometry, *range, axis)?;
        joined = Some(joined.map_or(extremes, |joined| joined.join(extremes)));
    }
    joined
}

/// The extremes on `axis` of a parameter curve over `range`, from the Bézier
/// net of each knot span inside `range` (see `restricted_pcurve_spans`). A
/// Bézier span with positive weights lies in the hull of its controls and
/// passes through its end controls. A span of degree one has
/// its extremes at its ends, and a span of degree two at its ends or where
/// its derivative on `axis` is zero. A span of higher degree has each
/// extreme between its control extreme and the extreme of its points at the
/// span ends and at [`BRACKET_SPAN_SAMPLES`] steps.
fn pcurve_extremes(geometry: &PcurveGeometry, range: [f64; 2], axis: usize) -> Option<Extremes> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let range = [range[0].min(range[1]), range[0].max(range[1])];
    let knots = nurbs.knots();
    if bezier_blends(bezier_span_count(knots, range), degree)
        .is_none_or(|blends| blends > MAX_BEZIER_BLENDS)
    {
        return None;
    }
    let mut joined: Option<Extremes> = None;
    for span in &super::restricted_pcurve_spans(nurbs, range)? {
        let extremes = span_extremes(&span.controls, axis)?;
        joined = Some(joined.map_or(extremes, |joined| joined.join(extremes)));
    }
    joined
}

/// The extremes on `axis` of the homogeneous Bézier span `net`.
fn span_extremes(net: &[[f64; 4]], axis: usize) -> Option<Extremes> {
    let coordinate = |control: &[f64; 4]| {
        let value = control[axis] / control[3];
        (control[3].is_finite() && control[3] > 0.0 && value.is_finite()).then_some(value)
    };
    let values = net.iter().map(coordinate).collect::<Option<Vec<_>>>()?;
    let ends = Extremes::at(*values.first()?).join(Extremes::at(*values.last()?));
    let at = |parameter: f64| coordinate(&value(net, parameter)).map(Extremes::at);
    match values.len() {
        0 | 1 => None,
        2 => Some(ends),
        3 => quadratic_stationary(net, axis)
            .into_iter()
            .flatten()
            .try_fold(ends, |joined, parameter| Some(joined.join(at(parameter)?))),
        _ => {
            let attained = (1..BRACKET_SPAN_SAMPLES).try_fold(ends, |joined, step| {
                let parameter = f64::from(step) / f64::from(BRACKET_SPAN_SAMPLES);
                Some(joined.join(at(parameter)?))
            })?;
            let hull = values
                .iter()
                .fold(ends, |joined, value| joined.join(Extremes::at(*value)));
            Some(Extremes {
                lowest: [hull.lowest[0], attained.lowest[1]],
                highest: [attained.highest[0], hull.highest[1]],
            })
        }
    }
}

/// The parameters in `(0, 1)` at which the coordinate on `axis` of the
/// homogeneous quadratic Bézier span `net` is stationary: the roots of the
/// numerator `N′W − NW′` of its derivative, a quadratic in the parameter.
fn quadratic_stationary(net: &[[f64; 4]], axis: usize) -> [Option<f64>; 2] {
    let &[first, middle, last] = net else {
        return [None, None];
    };
    let power = |bernstein: [f64; 3]| {
        [
            bernstein[0],
            2.0 * (bernstein[1] - bernstein[0]),
            2.0f64.mul_add(-bernstein[1], bernstein[0]) + bernstein[2],
        ]
    };
    let weight = power([first[3], middle[3], last[3]]);
    let value = power([first[axis], middle[axis], last[axis]]);
    let constant = value[1].mul_add(weight[0], -value[0] * weight[1]);
    let linear = 2.0 * value[2].mul_add(weight[0], -value[0] * weight[2]);
    let quadratic = value[2].mul_add(weight[1], -value[1] * weight[2]);
    let roots = if quadratic == 0.0 {
        [(linear != 0.0).then(|| -constant / linear), None]
    } else {
        let discriminant = linear.mul_add(linear, -4.0 * quadratic * constant);
        if discriminant < 0.0 {
            [None, None]
        } else {
            let q = -0.5 * (linear + discriminant.sqrt().copysign(linear));
            [Some(q / quadratic), (q != 0.0).then(|| constant / q)]
        }
    };
    roots.map(|root| root.filter(|parameter| *parameter > 0.0 && *parameter < 1.0))
}

/// The turn of an image around `axis`, whose turn is `length` long. The
/// ends of the image lie one turn apart on `axis` within
/// [`PARAMETER_RING_CLOSURE_FRACTION`] of the turn, and meet on the other
/// axis within that fraction of the image extent. No step between
/// consecutive samples is longer on `axis` than [`TURN_JUMP_FRACTION`] of
/// the turn.
fn turn_of(points: &[[f64; 2]], axis: usize, length: f64) -> Option<Turn> {
    let (first, last) = (*points.first()?, *points.last()?);
    let other = 1 - axis;
    let mut low = first;
    let mut high = first;
    for point in points {
        for axis in 0..2 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let extent = (high[0] - low[0]).hypot(high[1] - low[1]);
    let gap = last[axis] - first[axis];
    let turns = (gap / length).round();
    let turned = turns.abs() == 1.0
        && (gap - turns * length).abs() <= PARAMETER_RING_CLOSURE_FRACTION * length
        && (last[other] - first[other]).abs() <= PARAMETER_RING_CLOSURE_FRACTION * extent
        && points
            .windows(2)
            .all(|pair| (pair[1][axis] - pair[0][axis]).abs() <= TURN_JUMP_FRACTION * length);
    turned.then_some(Turn {
        axis,
        forward: turns > 0.0,
    })
}

/// The parameters of the corners of a piecewise-linear curve.
fn corner_parameters(geometry: &SolvedCurveGeometry) -> Option<Vec<f64>> {
    match geometry {
        SolvedCurveGeometry::Nurbs(nurbs) if nurbs.degree() == 1 => Some(nurbs.knots().to_vec()),
        SolvedCurveGeometry::Polyline(polyline) => {
            Some(polyline.parameters()?.map(FiniteReal::get).collect())
        }
        SolvedCurveGeometry::Transformed(placed) => corner_parameters(placed.basis()),
        _ => None,
    }
}

/// The points of a model curve over `range`: its ends and every corner
/// between them on a piecewise-linear curve, and equal steps on any other. It
/// is absent when the curve does not evaluate.
fn model_curve_points(
    geometry: &CurveGeometry,
    range: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point3>>, CodecError> {
    let parameters = match geometry.solved().and_then(corner_parameters) {
        Some(corners) => std::iter::once(range[0])
            .chain(
                corners
                    .into_iter()
                    .filter(|corner| range[0] < *corner && *corner < range[1]),
            )
            .chain([range[1]])
            .collect(),
        None => sample_parameters(range).collect::<Vec<_>>(),
    };
    let mut points = Vec::new();
    for parameter in parameters {
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter),
        )?)?
        else {
            return Ok(None);
        };
        points.push(point.get());
    }
    Ok(Some(points))
}

/// The signed area of the closed polygon through `points` about `normal`:
/// positive when it runs counterclockwise about it.
fn polygon_area_about(points: &[Point3], normal: Vector3) -> Option<SignedArea> {
    let origin = points.first().copied()?;
    let (mut low, mut high) = (origin, origin);
    let mut twice = 0.0;
    for (position, point) in points.iter().enumerate() {
        let next = points[(position + 1) % points.len()];
        twice += point
            .vector_from(origin)
            .cross(next.vector_from(origin))
            .dot(normal);
        low = Point3::new(low.x.min(point.x), low.y.min(point.y), low.z.min(point.z));
        high = Point3::new(
            high.x.max(point.x),
            high.y.max(point.y),
            high.z.max(point.z),
        );
    }
    Some(SignedArea {
        twice,
        extent: high.distance(low),
    })
}

/// The winding of one closed model curve on a plane as the outer or an inner
/// boundary of a face whose oriented normal is `normal`.
pub(in crate::entities) fn closed_curve_winding(
    (geometry, range): (&CurveGeometry, [f64; 2]),
    normal: Vector3,
    outer: bool,
    ctx: &DecodeContext<'_>,
) -> Result<BoundaryWinding, CodecError> {
    let area = model_curve_points(geometry, range, ctx)?
        .and_then(|points| polygon_area_about(&points, normal));
    Ok(winding_from_area(area, outer))
}

/// The signed model-space area of a boundary on a plane about the plane
/// normal: positive when it runs counterclockwise about that normal.
fn planar_model_boundary_signed_area(
    items: &[BoundaryItem],
    index: &ModelIndex<'_>,
    normal: Vector3,
    ctx: &DecodeContext<'_>,
) -> Result<Option<SignedArea>, CodecError> {
    let mut points = Vec::new();
    for item in items {
        let Some(model_curve) = item.model_curve.as_ref() else {
            return Ok(None);
        };
        let Some(curve) = index.curves(model_curve.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        let Some(range) = item.source_edge.param_range() else {
            return Ok(None);
        };
        let Some(mut item_points) = model_curve_points(&curve.geometry, range.get(), ctx)? else {
            return Ok(None);
        };
        if item.sense == Sense::Reversed {
            item_points.reverse();
        }
        points.extend(item_points);
    }
    Ok(polygon_area_about(&points, normal))
}

/// `twice_area` about the oriented normal of `support`: the sign is inverted
/// on a NURBS support whose oriented normal is opposite `Pu × Pv`.
fn support_oriented_area(twice_area: f64, support: &SolvedSurfaceGeometry) -> f64 {
    match support {
        SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.normal_reversed() => -twice_area,
        _ => twice_area,
    }
}

/// The winding of each Type 144 boundary of one face against the neutral
/// loop direction, from its items and whether it is the outer boundary.
/// Type 144 and Type 142 state no traversal direction, and the face keeps the
/// support normal, so each boundary must keep the face on its left about that
/// normal: the outer boundary runs counterclockwise and every inner boundary
/// clockwise. Where every boundary has a parameter-space image, a boundary
/// has no closed image, the support closes on exactly one axis over its
/// `stated` parameter ranges within `resolution`, and exactly two
/// boundaries turn once around that axis, one of them the outer boundary,
/// the two bound the strip between them.
pub(super) fn trimmed_boundary_windings<'a>(
    boundaries: impl IntoIterator<Item = (&'a [BoundaryItem], bool)>,
    index: &ModelIndex<'_>,
    support: &SurfaceGeometry,
    stated: [Option<[f64; 2]>; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<BoundaryWinding>, CodecError> {
    let solved = support.solved();
    let periods = solved.map_or([None, None], SolvedSurfaceGeometry::parameter_periods);
    let mut windings = Vec::new();
    let mut open = Vec::new();
    let mut imaged = true;
    for (items, outer) in boundaries {
        let image = parameter_image(items, ctx)?;
        imaged &= image.is_some();
        let closed = image
            .as_deref()
            .and_then(|points| closed_parameter_area(points, periods));
        let area = match (closed, solved) {
            (Some(area), Some(solved)) => Some(SignedArea {
                twice: support_oriented_area(area.twice, solved),
                ..area
            }),
            (Some(area), None) => Some(area),
            (None, Some(SolvedSurfaceGeometry::Plane(plane))) => planar_model_boundary_signed_area(
                items,
                index,
                *plane.frame().axis().as_raw(),
                ctx,
            )?,
            (None, _) => None,
        };
        if let (None, Some(points)) = (area, image) {
            open.push((windings.len(), outer, items, points));
        }
        windings.push(winding_from_area(area, outer));
    }
    let Some(solved) = solved else {
        return Ok(windings);
    };
    if !imaged || open.len() < 2 || !open.iter().any(|(_, outer, _, _)| *outer) {
        return Ok(windings);
    }
    let Some((axis, length)) = support_turn(solved, stated, resolution, ctx)? else {
        return Ok(windings);
    };
    let mut turns = Vec::new();
    for (position, outer, items, points) in open {
        let Some(turn) = turn_of(&points, axis, length) else {
            continue;
        };
        let Some(extremes) = boundary_extremes(items, 1 - axis) else {
            return Ok(windings);
        };
        turns.push(Turning {
            position,
            outer,
            turn,
            extremes,
        });
    }
    let normal_reversed = support_oriented_area(1.0, solved) < 0.0;
    for (position, winding) in strip_windings(&turns, normal_reversed) {
        windings[position] = winding;
    }
    Ok(windings)
}

/// The winding of each of two boundaries in `turns`, one of them the outer
/// boundary, which keeps the strip between them on the left of each about
/// the support normal. Of two disjoint boundaries that turn around the
/// closed axis, the lower one has both the lower lowest point and the lower
/// highest point on the other axis. One boundary is lower where both its
/// extreme intervals lie below those of the other by more than
/// [`RING_ORDER_TIE_FRACTION`] of their joint extent. Otherwise the
/// boundaries have no winding. The left of an advance along `u` lies toward greater
/// `v`, and the left of an advance along `v` toward smaller `u`; a support
/// normal opposite `Pu × Pv` exchanges the two sides.
fn strip_windings(turns: &[Turning], normal_reversed: bool) -> Vec<(usize, BoundaryWinding)> {
    let [a, b] = turns else {
        return Vec::new();
    };
    if !(a.outer || b.outer) {
        return Vec::new();
    }
    let tie = RING_ORDER_TIE_FRACTION
        * (a.extremes.highest[1].max(b.extremes.highest[1])
            - a.extremes.lowest[0].min(b.extremes.lowest[0]));
    let below = |first: &Extremes, second: &Extremes| {
        first.lowest[1] + tie < second.lowest[0] && first.highest[1] + tie < second.highest[0]
    };
    let [lower, upper] = if below(&a.extremes, &b.extremes) {
        [a, b]
    } else if below(&b.extremes, &a.extremes) {
        [b, a]
    } else {
        return Vec::new();
    };
    [(lower, true), (upper, false)]
        .into_iter()
        .map(|(&Turning { position, turn, .. }, strip_above)| {
            let left_above = (turn.forward == (turn.axis == 0)) != normal_reversed;
            let winding = if left_above == strip_above {
                BoundaryWinding::Kept
            } else {
                BoundaryWinding::Reversed
            };
            (position, winding)
        })
        .collect()
}

/// The winding a signed area gives an outer or inner boundary.
fn winding_from_area(area: Option<SignedArea>, outer: bool) -> BoundaryWinding {
    let Some(area) = area else {
        return BoundaryWinding::Unresolved(
            "it has no closed parameter-space image and no planar model-space image",
        );
    };
    if area.degenerate() {
        return BoundaryWinding::Unresolved("it encloses no area at the sampling resolution");
    }
    let backward = if outer {
        area.twice < 0.0
    } else {
        area.twice > 0.0
    };
    if backward {
        BoundaryWinding::Reversed
    } else {
        BoundaryWinding::Kept
    }
}

#[cfg(test)]
mod tests;
