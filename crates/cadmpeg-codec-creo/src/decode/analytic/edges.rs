// SPDX-License-Identifier: Apache-2.0
//! Edge parameter ranges for lines, NURBS, and conics.

use crate::vecmath::normalize;
use crate::vecmath::unit_length;
use cadmpeg_ir::eval::degree_one::DegreeOneSpline;
use cadmpeg_ir::eval::edge_range::{
    arc_runs_forward, canonical_periodic_range, conic_angle, conic_offsets, directed_range,
    forward_arc, seam_allowance,
};
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{parameter_fraction, reflect_parameter};
use cadmpeg_ir::topology::Sense;

use super::super::surfaces::intersection_resolve::curve_contains_points;

use super::planes::valid_positive_nurbs_curve;
use super::vertices::{finite_model_point, model_points_agree_within};
use crate::vecmath::dot;

macro_rules! require_some {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

const EPS_ON_CONIC: f64 = 1.0e-7;
const EPS_AGREE: f64 = 1.0e-9;
const EPS_NEAR_ZERO: f64 = 1.0e-12;
const STATED_PLACE_STEPS: usize = 40;

pub(in crate::decode) fn orient_line_edge_carrier(
    geometry: &mut CurveGeometry,
    points: [[f64; 3]; 2],
) -> Option<[f64; 2]> {
    if !curve_contains_points(geometry, points) {
        return None;
    }
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) = geometry else {
        return None;
    };
    let delta: [f64; 3] = std::array::from_fn(|index| points[1][index] - points[0][index]);
    let length = dot(delta, delta).sqrt();
    let oriented = normalize(delta)?;
    *line_curve = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        Point3::from(points[0]),
        Vector3::from(oriented),
    )
    .ok()?;
    Some([0.0, length])
}

pub(in crate::decode) fn line_edge_parameter_range(
    geometry: &mut CurveGeometry,
    points: [[f64; 3]; 2],
) -> Option<[f64; 2]> {
    if !curve_contains_points(geometry, points) {
        return None;
    }
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = geometry else {
        return None;
    };
    let along = |point| {
        let from_origin = Point3::from(point).vector_from(line.origin().get());
        from_origin.dot(*line.direction().as_raw())
    };
    match directed_range(points.map(along), None)? {
        (range, Sense::Forward) => Some(range),
        (_, Sense::Reversed) => orient_line_edge_carrier(geometry, points),
    }
}

/// A parameter range that the stated accuracy admits, with the distance from
/// each edge endpoint to its end of the curve.
pub(in crate::decode) struct StatedEdgeRange {
    pub(in crate::decode) range: [f64; 2],
    pub(in crate::decode) end_gaps: [f64; 2],
}

/// The parameter of the place on an open spline that is nearest to `point`,
/// where that place is within `accuracy`.
///
/// The search returns an end of the spline when that end is within its
/// tolerance, so the tolerance decreases until no place satisfies it.
fn stated_spline_parameter(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    spline: &NurbsCurve,
    point: Point3,
    accuracy: f64,
) -> Result<Option<FiniteReal>, cadmpeg_core::CodecError> {
    let [low, high] = FiniteReal::raw_array(require_some!(nurbs_intrinsic_parameter_range(spline)));
    let mut nearest: Option<FiniteReal> = None;
    let mut tolerance = accuracy;
    for _ in 0..STATED_PLACE_STEPS {
        let seed = nearest.map_or(f64::midpoint(low, high), FiniteReal::get);
        let Some(place) = cadmpeg_ir::eval::nurbs_curve_parameter_near_point(
            ctx, spline, point, tolerance, seed,
        )?
        else {
            break;
        };
        nearest = Some(place);
        tolerance *= 0.5;
    }
    Ok(nearest)
}

/// The range between the places on a line or an open spline that are nearest
/// to the edge endpoints, where both places are within `accuracy`. The curve
/// is reversed when it runs against the edge.
pub(in crate::decode) fn stated_edge_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &mut CurveGeometry,
    points: [[f64; 3]; 2],
    accuracy: cadmpeg_ir::scalar::PositiveReal,
) -> Result<Option<StatedEdgeRange>, cadmpeg_core::CodecError> {
    let accuracy = accuracy.get();
    let points = points.map(Point3::from);
    if points[0].distance(points[1]) <= accuracy {
        return Ok(None);
    }
    let gaps = |feet: [Point3; 2]| [0, 1].map(|end| points[end].distance(feet[end]));
    let admitted = |gaps: [f64; 2]| gaps.iter().all(|gap| *gap <= accuracy);
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
            let origin = line.origin().get();
            let direction = *line.direction().as_raw();
            let feet = points.map(|point| {
                origin.translated(direction, point.vector_from(origin).dot(direction))
            });
            let end_gaps = gaps(feet);
            if !admitted(end_gaps) {
                return Ok(None);
            }
            let range = require_some!(orient_line_edge_carrier(
                geometry,
                feet.map(<[f64; 3]>::from)
            ));
            Ok(Some(StatedEdgeRange { range, end_gaps }))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)) if !spline.periodic() => {
            let places = [
                require_some!(stated_spline_parameter(ctx, spline, points[0], accuracy)?),
                require_some!(stated_spline_parameter(ctx, spline, points[1], accuracy)?),
            ];
            let [start, end] = require_some!(nurbs_intrinsic_parameter_range(spline));
            let [Some(first), Some(last)] =
                curve_end_points(ctx, geometry, FiniteReal::raw_array(places))?
            else {
                return Ok(None);
            };
            let end_gaps = gaps([first.get(), last.get()]);
            if !admitted(end_gaps) || places[0] == places[1] {
                return Ok(None);
            }
            if places[0] < places[1] {
                return Ok(Some(StatedEdgeRange {
                    range: FiniteReal::raw_array(places),
                    end_gaps,
                }));
            }
            let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)) = geometry else {
                return Ok(None);
            };
            let reflected = [
                require_some!(reflect_parameter(places[0], start, end)),
                require_some!(reflect_parameter(places[1], start, end)),
            ];
            require_some!(spline.reverse_parameterization_in_range(start, end));
            Ok(Some(StatedEdgeRange {
                range: FiniteReal::raw_array(reflected),
                end_gaps,
            }))
        }
        _ => Ok(None),
    }
}

/// Turns a line that runs from an edge's end to its start, so that the edge
/// runs along its curve.
///
/// For an edge whose vertices lie too far off the line for a parameter range:
/// the line keeps its place, and only its direction changes.
pub(in crate::decode) fn direct_line_edge_carrier(
    geometry: &mut CurveGeometry,
    points: [[f64; 3]; 2],
) {
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = geometry else {
        return;
    };
    let delta: [f64; 3] = std::array::from_fn(|index| points[1][index] - points[0][index]);
    let direction = <[f64; 3]>::from(*line.direction().as_raw());
    if dot(delta, direction) < 0.0 {
        if let Ok(turned) = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            line.origin().get(),
            Vector3::from(direction.map(|component| -component)),
        ) {
            *line = turned;
        }
    }
}

pub(super) fn point_pair_alignments(
    mapped: [FinitePoint3; 2],
    target: [FinitePoint3; 2],
) -> [bool; 2] {
    let coordinates = |point: FinitePoint3| <[f64; 3]>::from(point.get());
    let (mapped, target) = (mapped.map(coordinates), target.map(coordinates));
    let mismatch = |left: [f64; 3], right: [f64; 3]| {
        dot(
            std::array::from_fn(|index| left[index] - right[index]),
            std::array::from_fn(|index| left[index] - right[index]),
        )
        .sqrt()
    };
    let scale = mapped
        .into_iter()
        .flatten()
        .chain(target.into_iter().flatten())
        .map(f64::abs)
        .fold(1.0, f64::max);
    let tolerance = EPS_AGREE * scale;
    [
        mismatch(mapped[0], target[0]).max(mismatch(mapped[1], target[1])) <= tolerance,
        mismatch(mapped[0], target[1]).max(mismatch(mapped[1], target[0])) <= tolerance,
    ]
}

pub(super) fn nurbs_control_extent(nurbs: &NurbsCurve) -> f64 {
    let bounds = nurbs_points(nurbs).fold(
        [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
        |mut bounds, point| {
            for (index, coordinate) in [point.x, point.y, point.z].into_iter().enumerate() {
                bounds[0][index] = bounds[0][index].min(coordinate);
                bounds[1][index] = bounds[1][index].max(coordinate);
            }
            bounds
        },
    );
    (0..3)
        .map(|index| bounds[1][index] - bounds[0][index])
        .fold(1.0, f64::max)
}

pub(super) fn nurbs_points(
    nurbs: &NurbsCurve,
) -> impl Iterator<Item = cadmpeg_ir::scalar::FinitePoint3> + '_ {
    (0..nurbs.pole_count()).filter_map(|index| nurbs.pole_rows().point_at(index))
}

pub(super) fn nurbs_weights_positive(nurbs: &NurbsCurve) -> bool {
    (0..nurbs.pole_count()).all(|index| {
        nurbs
            .pole_rows()
            .weight_at(index)
            .is_none_or(|weight| weight > 0.0)
    })
}

pub(in crate::decode) fn nurbs_intrinsic_parameter_range(
    nurbs: &NurbsCurve,
) -> Option<[FiniteReal; 2]> {
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let range = [
        nurbs.knots().finite_knot(degree)?,
        nurbs.knots().finite_knot(nurbs.pole_count())?,
    ];
    (range[0] < range[1]).then_some(range)
}

fn curve_end_points(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    parameters: [f64; 2],
) -> Result<[Option<FinitePoint3>; 2], cadmpeg_core::CodecError> {
    let [first, second] = parameters.map(|parameter| {
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
            ctx, geometry, parameter,
        ))
    });
    Ok([
        cadmpeg_ir::eval::finite_or_refusal(first?)?,
        cadmpeg_ir::eval::finite_or_refusal(second?)?,
    ])
}

pub(in crate::decode) fn nonperiodic_nurbs_endpoint_points(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
) -> Result<Option<[[f64; 3]; 2]>, cadmpeg_core::CodecError> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = geometry else {
        return Ok(None);
    };
    require_some!((!nurbs.periodic()).then_some(()));
    require_some!(valid_positive_nurbs_curve(nurbs));
    let range = require_some!(nurbs_intrinsic_parameter_range(nurbs));
    let points = curve_end_points(ctx, geometry, range.map(FiniteReal::get))?
        .map(|point| point.map(|point| [point.x, point.y, point.z]));
    let [Some(first), Some(second)] = points else {
        return Ok(None);
    };
    Ok(Some([first, second]))
}

fn nonperiodic_nurbs_edge_parameters(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    points: [[f64; 3]; 2],
) -> Result<Option<[FiniteReal; 2]>, cadmpeg_core::CodecError> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = geometry else {
        return Ok(None);
    };
    if nurbs.periodic() {
        return Ok(None);
    }
    let range = require_some!(nurbs_intrinsic_parameter_range(nurbs));
    if nurbs.degree() == 1 {
        let spline = require_some!(DegreeOneSpline::of(nurbs));
        let tolerance = EPS_AGREE * nurbs_control_extent(nurbs);
        let [Some(first), Some(second)] = points.map(|point| {
            FiniteReal::new(
                spline
                    .only_foot(Point3::from(point), |_| tolerance)?
                    .parameter,
            )
        }) else {
            return Ok(None);
        };
        let [low, high] = FiniteReal::raw_array(range);
        let separation = |parameter: FiniteReal| parameter_fraction(parameter.get(), low, high);
        return Ok(separation(first)
            .zip(separation(second))
            .is_some_and(|(first, second)| (second.get() - first.get()).abs() > EPS_NEAR_ZERO)
            .then_some([first, second]));
    }

    let mapped = curve_end_points(ctx, geometry, FiniteReal::raw_array(range))?;
    let ([Some(first), Some(second)], [Some(start), Some(end)]) =
        (mapped, points.map(finite_model_point))
    else {
        return Ok(None);
    };
    Ok(match point_pair_alignments([first, second], [start, end]) {
        [true, false] => Some(range),
        [false, true] => Some([range[1], range[0]]),
        _ => {
            let forward =
                model_points_agree_within(first, start, super::stored_samples::EPS_STORED_SAMPLE)
                    && model_points_agree_within(
                        second,
                        end,
                        super::stored_samples::EPS_STORED_SAMPLE,
                    );
            let reversed =
                model_points_agree_within(first, end, super::stored_samples::EPS_STORED_SAMPLE)
                    && model_points_agree_within(
                        second,
                        start,
                        super::stored_samples::EPS_STORED_SAMPLE,
                    );
            match (forward, reversed) {
                (true, false) => Some(range),
                (false, true) => Some([range[1], range[0]]),
                _ => None,
            }
        }
    })
}

pub(in crate::decode) fn orient_nonperiodic_nurbs_edge_carrier(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &mut CurveGeometry,
    points: [[f64; 3]; 2],
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let [first, second] = require_some!(nonperiodic_nurbs_edge_parameters(ctx, geometry, points)?);
    if first < second {
        return Ok(Some([first.get(), second.get()]));
    }
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = geometry else {
        return Ok(None);
    };
    let [start, end] = require_some!(nurbs_intrinsic_parameter_range(nurbs));
    require_some!(nurbs.reverse_parameterization_in_range(start, end));
    Ok(Some([
        require_some!(reflect_parameter(first, start, end)).get(),
        require_some!(reflect_parameter(second, start, end)).get(),
    ]))
}

pub(in crate::decode) fn full_periodic_nurbs_edge_parameter_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    point: [f64; 3],
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = geometry else {
        return Ok(None);
    };
    require_some!(nurbs.periodic().then_some(()));
    require_some!(nurbs_weights_positive(nurbs).then_some(()));
    let range = FiniteReal::raw_array(require_some!(nurbs_intrinsic_parameter_range(nurbs)));
    let mapped = curve_end_points(ctx, geometry, range)?
        .map(|point| point.map(|point| [point.x, point.y, point.z]));
    let [Some(first), Some(second)] = mapped else {
        return Ok(None);
    };
    let tolerance = EPS_AGREE * nurbs_control_extent(nurbs);
    Ok([first, second]
        .into_iter()
        .all(|mapped| {
            let delta: [f64; 3] = std::array::from_fn(|index| mapped[index] - point[index]);
            dot(delta, delta).sqrt() <= tolerance
        })
        .then_some(range))
}

#[derive(Clone, Copy)]
pub(in crate::decode) struct PeriodicConicFrame {
    pub(in crate::decode) center: [f64; 3],
    pub(in crate::decode) normal: [f64; 3],
    pub(in crate::decode) x_axis: [f64; 3],
    pub(in crate::decode) y_axis: [f64; 3],
    pub(in crate::decode) radii: [f64; 2],
}

#[derive(Clone, Copy)]
pub(super) struct PlanarConicEquation {
    pub(super) origin: [f64; 3],
    pub(super) normal: [f64; 3],
    pub(super) x_axis: [f64; 3],
    pub(super) y_axis: [f64; 3],
    pub(super) quadratic: [f64; 2],
    pub(super) linear: [f64; 2],
    pub(super) constant: f64,
    pub(super) scale: f64,
}

#[derive(Clone, Copy)]
enum NonperiodicConicFamily {
    Parabola,
    Hyperbola,
}

#[derive(Clone, Copy)]
struct NonperiodicConicFrame {
    origin: [f64; 3],
    normal: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    x_scale: f64,
    y_scale: f64,
    family: NonperiodicConicFamily,
}

pub(super) fn planar_conic_equation(geometry: &CurveGeometry) -> Option<PlanarConicEquation> {
    if let Some(frame) = periodic_conic_frame(geometry) {
        return Some(PlanarConicEquation {
            origin: frame.center,
            normal: frame.normal,
            x_axis: frame.x_axis,
            y_axis: frame.y_axis,
            quadratic: [1.0 / frame.radii[0].powi(2), 1.0 / frame.radii[1].powi(2)],
            linear: [0.0, 0.0],
            constant: -1.0,
            scale: frame.radii.into_iter().fold(1.0, f64::max),
        });
    }
    let NonperiodicConicFrame {
        origin,
        normal,
        x_axis,
        y_axis,
        x_scale,
        y_scale,
        family,
    } = nonperiodic_conic_frame(geometry)?;
    let (quadratic, linear, constant) = match family {
        NonperiodicConicFamily::Parabola => ([0.0, -1.0 / (2.0 * y_scale)], [1.0, 0.0], 0.0),
        NonperiodicConicFamily::Hyperbola => (
            [1.0 / x_scale.powi(2), -1.0 / y_scale.powi(2)],
            [0.0, 0.0],
            -1.0,
        ),
    };
    Some(PlanarConicEquation {
        origin,
        normal,
        x_axis,
        y_axis,
        quadratic,
        linear,
        constant,
        scale: x_scale.max(y_scale),
    })
}

fn conic_y_axis(normal: [f64; 3], x_axis: [f64; 3]) -> Option<[f64; 3]> {
    (dot(normal, x_axis).abs() <= EPS_AGREE).then_some(())?;
    normalize(<[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(normal).cross(cadmpeg_ir::math::Vector3::from(x_axis)),
    ))
}

fn nonperiodic_conic_frame(geometry: &CurveGeometry) -> Option<NonperiodicConicFrame> {
    let (origin, normal, x_axis, x_scale, y_scale, family) = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Parabola(parabola_curve)) => {
            let vertex = parabola_curve.vertex().get();
            let focal_distance = parabola_curve.focal_distance().get();
            (
                [vertex.x, vertex.y, vertex.z],
                unit_length(*parabola_curve.frame().axis()),
                unit_length(*parabola_curve.frame().reference()),
                focal_distance,
                2.0 * focal_distance,
                NonperiodicConicFamily::Parabola,
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola_curve)) => {
            let center = hyperbola_curve.center().get();
            let major_radius = hyperbola_curve.major_radius().get();
            let minor_radius = hyperbola_curve.minor_radius().get();
            (
                [center.x, center.y, center.z],
                unit_length(*hyperbola_curve.frame().axis()),
                unit_length(*hyperbola_curve.frame().reference()),
                major_radius,
                minor_radius,
                NonperiodicConicFamily::Hyperbola,
            )
        }
        _ => return None,
    };
    let y_axis = conic_y_axis(normal, x_axis)?;
    (y_scale > 0.0 && y_scale.is_finite()).then_some(())?;
    Some(NonperiodicConicFrame {
        origin,
        normal,
        x_axis,
        y_axis,
        x_scale,
        y_scale,
        family,
    })
}

pub(in crate::decode) fn periodic_conic_frame(
    geometry: &CurveGeometry,
) -> Option<PeriodicConicFrame> {
    let (center, axis, x_axis, radii) = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = circle_curve.center().get();
            let radius = circle_curve.radius().get();
            (
                [center.x, center.y, center.z],
                unit_length(*circle_curve.frame().axis()),
                unit_length(*circle_curve.frame().reference()),
                [radius, radius],
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
            let center = ellipse_curve.center().get();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            (
                [center.x, center.y, center.z],
                unit_length(*ellipse_curve.frame().axis()),
                unit_length(*ellipse_curve.frame().reference()),
                [major_radius, minor_radius],
            )
        }
        _ => return None,
    };
    let y_axis = conic_y_axis(axis, x_axis)?;
    Some(PeriodicConicFrame {
        center,
        normal: axis,
        x_axis,
        y_axis,
        radii,
    })
}

pub(in crate::decode) fn nonperiodic_conic_parameter(
    geometry: &CurveGeometry,
    point: [f64; 3],
) -> Option<f64> {
    let NonperiodicConicFrame {
        origin,
        normal,
        x_axis,
        y_axis,
        x_scale,
        y_scale,
        family,
    } = nonperiodic_conic_frame(geometry)?;
    let relative = std::array::from_fn(|index| point[index] - origin[index]);
    let scale = dot(relative, relative)
        .sqrt()
        .max(x_scale)
        .max(y_scale)
        .max(1.0);
    (dot(relative, normal).abs() <= EPS_ON_CONIC * scale).then_some(())?;
    let x = dot(relative, x_axis);
    let y = dot(relative, y_axis);
    let parameter = match family {
        NonperiodicConicFamily::Parabola => y / y_scale,
        NonperiodicConicFamily::Hyperbola => (y / y_scale).asinh(),
    };
    let expected_x = match family {
        NonperiodicConicFamily::Parabola => x_scale * parameter * parameter,
        NonperiodicConicFamily::Hyperbola => x_scale * parameter.cosh(),
    };
    (parameter.is_finite() && (x - expected_x).abs() <= EPS_ON_CONIC * scale).then_some(parameter)
}

pub(in crate::decode) fn orient_nonperiodic_conic_edge_carrier(
    geometry: &mut CurveGeometry,
    points: [[f64; 3]; 2],
) -> Option<[f64; 2]> {
    let [Some(first), Some(second)] =
        points.map(|point| nonperiodic_conic_parameter(geometry, point))
    else {
        return None;
    };
    if second - first > EPS_NEAR_ZERO {
        return Some([first, second]);
    }
    (first - second > EPS_NEAR_ZERO).then_some(())?;
    let CurveGeometry::Solved(curve) = geometry else {
        return None;
    };
    curve.reverse_parameterization()?;
    Some([-first, -second])
}

fn arc_between(first: f64, second: f64, interior: f64) -> Option<[f64; 2]> {
    let second = if (first - second).abs() <= EPS_NEAR_ZERO {
        first
    } else {
        second
    };
    let ends = if arc_runs_forward(first, second, interior, EPS_NEAR_ZERO)? {
        [first, second]
    } else {
        [second, first]
    };
    forward_arc(ends)
}

pub(in crate::decode) fn periodic_conic_edge_parameter_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    points: [[f64; 3]; 2],
    interior: [f64; 3],
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    if !curve_contains_points(geometry, points)
        || !curve_contains_points(geometry, [interior, interior])
    {
        return Ok(None);
    }
    let conic = require_some!(geometry.solved());
    let angle = |point: [f64; 3]| conic_angle(conic, Point3::from(point));
    let [Some(first), Some(second), Some(middle)] = [points[0], points[1], interior].map(angle)
    else {
        return Ok(None);
    };
    let arc = require_some!(arc_between(first, second, middle));
    let midpoint = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
            ctx,
            geometry,
            f64::midpoint(arc[0], arc[1]),
        ))?
    )?);
    let PeriodicConicFrame { radii, .. } = require_some!(periodic_conic_frame(geometry));
    let scale = radii.into_iter().fold(1.0, f64::max);
    let gap = midpoint.get().distance(Point3::from(interior));
    Ok((gap <= EPS_AGREE * scale).then_some(arc))
}

pub(in crate::decode) fn orient_periodic_conic_edge_carrier(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &mut CurveGeometry,
    range: [f64; 2],
    points: [[f64; 3]; 2],
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    orient_periodic_conic_edge_carrier_within(ctx, geometry, range, points, EPS_AGREE)
}

pub(in crate::decode) fn orient_periodic_conic_edge_carrier_within(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &mut CurveGeometry,
    range: [f64; 2],
    points: [[f64; 3]; 2],
    tolerance: f64,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let start = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
            ctx, geometry, range[0],
        ))?
    )?);
    let start = require_some!(finite_model_point([start.x, start.y, start.z]));
    let [Some(first), Some(second)] = points.map(finite_model_point) else {
        return Ok(None);
    };
    match [
        model_points_agree_within(start, first, tolerance),
        model_points_agree_within(start, second, tolerance),
    ] {
        [true, _] => Ok(Some(range)),
        [false, true] => {
            let CurveGeometry::Solved(curve) = geometry else {
                return Ok(None);
            };
            require_some!(curve.reverse_parameterization());
            let turn = IncreasingParameterInterval::TURN;
            Ok(canonical_periodic_range(
                [turn.upper() - range[1], turn.upper() - range[0]],
                turn,
                seam_allowance(turn),
            ))
        }
        _ => Ok(None),
    }
}

pub(in crate::decode) fn periodic_conic_edge_parameter_range_containing(
    geometry: &CurveGeometry,
    points: [[f64; 3]; 2],
    interior: [f64; 3],
    tolerance: f64,
) -> Option<[f64; 2]> {
    let PeriodicConicFrame {
        center,
        normal,
        radii,
        ..
    } = periodic_conic_frame(geometry)?;
    let conic = geometry.solved()?;
    let scale = radii.into_iter().fold(1.0, f64::max);
    let angle = |point: [f64; 3]| -> Option<f64> {
        let relative = std::array::from_fn(|index| point[index] - center[index]);
        let plane_distance = dot(relative, normal).abs();
        let point = Point3::from(point);
        let [x, y] = conic_offsets(conic, point)?;
        let residual = (x.mul_add(x, y * y) - 1.0).abs();
        (plane_distance <= tolerance * scale && residual <= tolerance)
            .then(|| conic_angle(conic, point))?
    };
    let [Some(first), Some(second), Some(interior)] = [points[0], points[1], interior].map(angle)
    else {
        return None;
    };
    arc_between(first, second, interior)
}

pub(in crate::decode) fn full_periodic_conic_edge_parameter_range(
    geometry: &CurveGeometry,
    point: [f64; 3],
) -> Option<[f64; 2]> {
    curve_contains_points(geometry, [point, point]).then_some(())?;
    let angle = conic_angle(geometry.solved()?, Point3::from(point))?;
    forward_arc([angle; 2])
}

#[cfg(test)]
mod native_parameter_tests;

#[cfg(test)]
mod numerical_range_tests;

#[cfg(test)]
mod evaluation_tests;

#[cfg(test)]
mod stated_range_tests;
