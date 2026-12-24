// SPDX-License-Identifier: Apache-2.0
//! Converts IR geometry carriers into STEP DATA instances.
//!
//! Conversion appends supporting points, directions, and placements before
//! returning the top-level carrier reference. Analytic carriers use their STEP
//! counterparts. NURBS carriers use `*_WITH_KNOTS`, with complex instances for
//! rational geometry.

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::{
    analytic::ConeSurface,
    nurbs::{
        arc::RationalArc, NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
    },
    pcurve::{ParabolaPcurve, PcurveGeometry},
    placement, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::units::{DirectionAboveEpsilon, FinitePoint2, UnitVector3};

use crate::writer::{push_ref, push_refs, Emitter, Ref, StepEmit};

/// The largest deviation from a similarity of a transform that an operator
/// states. An error `e` in the length of an axis is a deviation of `2e`.
const EPS_OPERATOR_SIMILARITY: f64 = 2.0e-10;
const EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E10: f64 = 1.0e-10;
const EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E12: f64 = 1.0e-12;
/// The largest relative deviation from the frame that a placement record gives.
const EPS_CONIC_FRAME: f64 = 1.0e-9;

pub(crate) fn surface_is_supported(surface: &SolvedSurfaceGeometry) -> bool {
    surface.placements().all(states_similarity)
        && match surface.unplaced() {
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_) => true,
            SolvedSurfaceGeometry::Cone(cone) => cone_is_writable(cone),
            SolvedSurfaceGeometry::Nurbs(n) => valid_nurbs_surface(n),
            SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Unknown { .. } => false,
        }
}

/// Whether a STEP surface record holds `cone`. `conical_surface` holds a
/// semi-angle in `(0, pi/2)`, and a negative one by reversing the axis; a
/// semi-angle 0 cone is a cylinder over its origin section
/// ([`zero_angle_cone`]), which a zero section radius makes a line. The
/// written angle is [`written_half_angle`]; one of magnitude `pi/2` has no
/// record.
fn cone_is_writable(cone: &ConeSurface) -> bool {
    let angle = written_half_angle(cone);
    if angle == 0.0 {
        let radius = cone.radius().get();
        return radius > 0.0 && radius * cone.ratio().get() > 0.0;
    }
    angle.abs() < std::f64::consts::FRAC_PI_2
}

/// The half-angle in `[-pi/2, pi/2]` that states the surface of `cone` in
/// the same `(u, v)` chart. The section radius `radius + v tan(angle)` repeats
/// with period `pi` in the angle, so a magnitude above `pi/2` is written as
/// the angle less a multiple of `pi`.
pub(crate) fn written_half_angle(cone: &ConeSurface) -> f64 {
    let angle = cone.half_angle().get();
    angle - PI * (angle / PI).round()
}

fn valid_nurbs_surface(n: &NurbsSurface) -> bool {
    match n.pole_grid() {
        NurbsPoleGrid::Polynomial { .. } => true,
        NurbsPoleGrid::Rational { rows } => {
            rows.iter().flatten().all(|pole| pole.weight.get() > 0.0)
        }
    }
}

/// Whether `cone` is an elliptical cone: a section with two different radii
/// that widens or narrows along its axis.
pub(crate) fn is_elliptical_cone(cone: &ConeSurface) -> bool {
    cone.ratio().get() != 1.0 && written_half_angle(cone) != 0.0
}

/// `surface` itself when it is an elliptical cone under no placement.
///
/// A placed cone states its heights in the outer frame, which the written
/// basis does not hold, so a placed chain keeps the circular reduction.
pub(crate) fn unplaced_elliptical_cone(surface: &SolvedSurfaceGeometry) -> Option<&ConeSurface> {
    match surface {
        SolvedSurfaceGeometry::Cone(cone) if is_elliptical_cone(cone) => Some(cone),
        _ => None,
    }
}

/// The stretch of an elliptical cone that a net writes: its two heights over
/// the axis and the section angle its closed direction starts at.
pub(crate) struct ConeNetExtent {
    /// The lowest and highest height over the axis, in the cone's own frame.
    pub(crate) heights: [f64; 2],
    /// The section angle of the net's first pole, in radians.
    pub(crate) start: f64,
}

/// The rational B-spline surface that is exactly `cone` over `extent` as a
/// point set. Its `v` parameter is the height over the axis, as the cone's
/// chart states, but its `u` parameter runs over four quarter arcs and is
/// not the section angle, so the pcurves a face stores in the cone's chart
/// are not written for it.
///
/// The cross-section at a height is the section ellipse scaled about the axis
/// by `(radius + v tan(angle)) / radius`, which is affine in `v`, so the
/// homogeneous poles of a degree-1 net in `v` are exact. The closed `u`
/// direction is four quarter arcs of that ellipse with the weights of a
/// conic: 1 at the arc ends and `1/sqrt(2)` at the corner poles between them.
///
/// The net exists only where the section radius keeps one sign: a face that
/// reaches the apex is a band end there, and a band that crosses the apex has
/// no normal of one sense.
pub(crate) fn elliptical_cone_net(
    cone: &ConeSurface,
    extent: &ConeNetExtent,
) -> Option<NurbsSurface> {
    /// A section radius within rounding of zero states the apex, not a side.
    const APEX_RADIUS_ROUNDING: f64 = 1.0e-9;
    let [low, high] = extent.heights;
    if !low.is_finite() || !high.is_finite() || low >= high || !extent.start.is_finite() {
        return None;
    }
    let origin = cone.origin().get();
    let radius = cone.radius().get();
    let ratio = cone.ratio().get();
    // The stored half-angle is an angle; a section radius grows by its
    // tangent with the height.
    let slope = cone.half_angle().get().portable_tan();
    if !slope.is_finite() {
        return None;
    }
    let axis = *cone.frame().axis().as_raw();
    let reference = *cone.frame().reference().as_raw();
    let transverse = axis.cross(reference);
    let section_radius = |height: f64| slope.mul_add(height, radius);
    let low_radius = section_radius(low);
    let high_radius = section_radius(high);
    // A section radius within rounding of zero states the apex and keeps no
    // side; only two ends of strictly opposite signs cross it.
    let side = |radius: f64| {
        i32::from(radius > APEX_RADIUS_ROUNDING) - i32::from(radius < -APEX_RADIUS_ROUNDING)
    };
    let low_side = side(low_radius);
    let high_side = side(high_radius);
    if low_side * high_side < 0 {
        return None;
    }
    let turn = [extent.start, extent.start + TAU];
    let turn = RationalArc::circular(turn, turn)?;
    let sections = extent.heights.map(|height| {
        let radius = section_radius(height);
        let center = origin.translated(axis, height);
        (
            [center.x, center.y, center.z],
            <[f64; 3]>::from(reference.scale(radius)),
            <[f64; 3]>::from(transverse.scale(ratio * radius)),
        )
    });
    let rows = turn
        .poles()
        .map(|pole| {
            sections
                .map(|(center, x, y)| WeightedPole3 {
                    point: Point3::from(pole.on(center, x, y)),
                    weight: pole.weight,
                })
                .to_vec()
        })
        .collect();
    NurbsSurface::new(
        NurbsSurfaceAxis::new(2, turn.knots(), true),
        // One degree-1 span needs both end knots twice.
        NurbsSurfaceAxis::new(1, vec![low, low, high, high], false),
        NurbsPoleGrid::Rational { rows },
        // The band lies on the negative side when either end states it.
        low_side + high_side < 0,
    )
    .ok()
}

pub(crate) fn curve_is_supported(curve: &CurveGeometry) -> bool {
    // A composite carrier is emitted from its child graph by the exporter, so it
    // is supported only in the outermost position.
    matches!(
        curve,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    ) || curve.solved().is_some_and(leaf_curve_is_supported)
}

/// The parameter interval `[knots[degree], knots[count]]` of a B-spline axis.
pub(crate) fn knot_domain(degree: u32, knots: &[f64], count: usize) -> Option<[f64; 2]> {
    let degree = usize::try_from(degree).ok()?;
    let start = *knots.get(degree)?;
    let end = *knots.get(count)?;
    (start < end).then_some([start, end])
}

fn leaf_curve_is_supported(curve: &SolvedCurveGeometry) -> bool {
    curve.placements().all(states_similarity)
        && match curve.unplaced() {
            SolvedCurveGeometry::Line(_)
            | SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
            | SolvedCurveGeometry::Degenerate(_)
            | SolvedCurveGeometry::Nurbs(_)
            | SolvedCurveGeometry::Polyline(_) => true,
            SolvedCurveGeometry::Transformed(_)
            | SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Unknown { .. } => false,
        }
}

/// Emit or reuse a `CARTESIAN_POINT`.
pub(crate) fn point(e: &mut impl StepEmit, p: Point3) -> Ref {
    e.coordinates(false, &[p.x, p.y, p.z])
}

pub(crate) fn point2(e: &mut impl StepEmit, p: Point2) -> Ref {
    e.coordinates(false, &[p.u, p.v])
}

fn direction2(e: &mut impl StepEmit, v: Point2) -> Option<Ref> {
    let unit =
        cadmpeg_ir::units::FiniteVector3::new(Vector3::new(v.u, v.v, 0.0))?.unit_nonzero()?;
    Some(e.coordinates(true, &[unit.x, unit.y]))
}

/// Emit an `AXIS2_PLACEMENT_2D`. With no x axis it states none.
pub(crate) fn placement2(e: &mut impl StepEmit, origin: Point2, x_axis: Option<Point2>) -> Ref {
    let origin = point2(e, origin);
    let x_axis = x_axis
        .and_then(|axis| direction2(e, axis))
        .map_or_else(|| "$".to_owned(), |axis| axis.to_string());
    e.emit_interned("AXIS2_PLACEMENT_2D", &format!("'',{origin},{x_axis}"))
}

fn similarity_transform_2d(transform: &Transform2) -> bool {
    let first = Point2::new(transform.rows()[0][0], transform.rows()[1][0]);
    let second = Point2::new(transform.rows()[0][1], transform.rows()[1][1]);
    let scale = first.u.hypot(first.v);
    if !scale.is_finite() || scale <= EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E12 {
        return false;
    }
    let first = Point2::new(first.u / scale, first.v / scale);
    let second = Point2::new(second.u / scale, second.v / scale);
    (second.u.hypot(second.v) - 1.0).abs() <= EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E10
        && (first.u * second.u + first.v * second.v).abs()
            <= EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E10
}

fn axis2_placement_2d(e: &mut impl StepEmit, location: Point2, x_axis: Point2) -> Option<Ref> {
    let location = point2(e, location);
    let direction = direction2(e, x_axis)?;
    Some(e.emit_entity("AXIS2_PLACEMENT_2D", |out| {
        out.push_str("'',");
        push_ref(out, location);
        out.push(',');
        push_ref(out, direction);
    }))
}

fn transformation_operator_2d(e: &mut impl StepEmit, transform: Transform2) -> Option<Ref> {
    let origin = point2(
        e,
        Point2::new(transform.rows()[0][2], transform.rows()[1][2]),
    );
    let x = Point2::new(transform.rows()[0][0], transform.rows()[1][0]);
    let y = Point2::new(transform.rows()[0][1], transform.rows()[1][1]);
    let scale = x.u.hypot(x.v);
    let x = direction2(e, x)?;
    let y = direction2(e, y)?;
    if !scale.is_finite() {
        return None;
    }
    Some(e.emit_entity(e.operator_2d_entity(), |out| {
        out.push_str("'','','',");
        push_ref(out, x);
        out.push(',');
        push_ref(out, y);
        out.push(',');
        push_ref(out, origin);
        out.push(',');
        Emitter::push_real(out, scale);
    }))
}

/// Whether the record of a conic with the axes `x` and `y` has its points at
/// the same parameters. The record states `x` alone, by its direction, and `y`
/// is a quarter turn counterclockwise from it.
fn is_step_frame(x: &FinitePoint2, y: &FinitePoint2) -> bool {
    let gap = (y.u + x.v).hypot(y.v - x.u);
    gap <= EPS_CONIC_FRAME && (x.u.hypot(x.v) - 1.0).abs() <= EPS_CONIC_FRAME
}

/// The focal distance of the `PARABOLA` record that has the points of
/// `parabola` at the same parameters. The record has `F(u²x + 2uy)` with `y` a
/// quarter turn from `x`. `None` for a parabola with another parameter.
fn step_focal_distance(parabola: &ParabolaPcurve) -> Option<f64> {
    let (x, y) = (parabola.x_axis(), parabola.y_axis());
    let half = 0.5 / parabola.focal_distance().get();
    let gap = (y.u + half * x.v).hypot(y.v - half * x.u);
    (gap <= EPS_CONIC_FRAME * y.u.hypot(y.v)).then(|| 0.5 * half * x.u.hypot(x.v))
}

/// Emit a two-dimensional curve for use inside a `PCURVE` representation.
///
/// `Transformed`, `Trimmed` and `Offset` each hold their basis inline in a
/// `Box`, and each constructor refuses a chain past
/// [`MAX_GEOMETRY_NESTING`](cadmpeg_ir::geometry::MAX_GEOMETRY_NESTING)
/// carriers over one leaf, so the recursion here is bounded by the carrier.
/// Each nesting arm emits its own record after the basis record it references,
/// so the chain is written from the leaf outwards.
pub(crate) fn pcurve(e: &mut impl StepEmit, geometry: &PcurveGeometry) -> Option<Ref> {
    Some(match geometry {
        PcurveGeometry::Line(line_pcurve) => {
            let origin = line_pcurve.origin().as_raw();
            let direction = line_pcurve.direction().as_raw();
            let point = point2(e, *origin);
            let magnitude = direction.u.hypot(direction.v);
            if !magnitude.is_finite() {
                return None;
            }
            let direction = direction2(e, *direction)?;
            let vector = e.emit_entity("VECTOR", |out| {
                out.push_str("'',");
                push_ref(out, direction);
                out.push(',');
                Emitter::push_real(out, magnitude);
            });
            e.emit_entity("LINE", |out| {
                out.push_str("'',");
                push_ref(out, point);
                out.push(',');
                push_ref(out, vector);
            })
        }
        PcurveGeometry::Circle(circle_pcurve) => {
            let center = circle_pcurve.center();
            let x_axis = circle_pcurve.x_axis();
            if !is_step_frame(x_axis, circle_pcurve.y_axis()) {
                return None;
            }
            let radius = circle_pcurve.radius();
            let placement = axis2_placement_2d(e, center.get(), x_axis.get())?;
            e.emit_entity("CIRCLE", |out| {
                out.push_str("'',");
                push_ref(out, placement);
                out.push(',');
                Emitter::push_real(out, radius.get());
            })
        }
        PcurveGeometry::Ellipse(ellipse_pcurve) => {
            let center = ellipse_pcurve.center();
            let x_axis = ellipse_pcurve.x_axis();
            if !is_step_frame(x_axis, ellipse_pcurve.y_axis()) {
                return None;
            }
            let major_radius = ellipse_pcurve.major_radius();
            let minor_radius = ellipse_pcurve.minor_radius();
            let placement = axis2_placement_2d(e, center.get(), x_axis.get())?;
            e.emit_entity("ELLIPSE", |out| {
                out.push_str("'',");
                push_ref(out, placement);
                out.push(',');
                Emitter::push_real(out, major_radius.get());
                out.push(',');
                Emitter::push_real(out, minor_radius.get());
            })
        }
        PcurveGeometry::Parabola(parabola_pcurve) => {
            let vertex = parabola_pcurve.vertex();
            let x_axis = parabola_pcurve.x_axis();
            let focal_distance = step_focal_distance(parabola_pcurve)?;
            let placement = axis2_placement_2d(e, vertex.get(), x_axis.get())?;
            e.emit_entity("PARABOLA", |out| {
                out.push_str("'',");
                push_ref(out, placement);
                out.push(',');
                Emitter::push_real(out, focal_distance);
            })
        }
        PcurveGeometry::Hyperbola(hyperbola_pcurve) => {
            let center = hyperbola_pcurve.center();
            let x_axis = hyperbola_pcurve.x_axis();
            if !is_step_frame(x_axis, hyperbola_pcurve.y_axis()) {
                return None;
            }
            let major_radius = hyperbola_pcurve.major_radius();
            let minor_radius = hyperbola_pcurve.minor_radius();
            let placement = axis2_placement_2d(e, center.get(), x_axis.get())?;
            e.emit_entity("HYPERBOLA", |out| {
                out.push_str("'',");
                push_ref(out, placement);
                out.push(',');
                Emitter::push_real(out, major_radius.get());
                out.push(',');
                Emitter::push_real(out, minor_radius.get());
            })
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let mut points = nurbs
                .control_points()
                .iter()
                .map(|point| point2(e, point.get()))
                .collect::<Vec<_>>();
            let mut weights = nurbs.pole_rows().weights();
            let (knots, multiplicities) = curve_knots::continuous_curve_knots(
                &mut points,
                &mut weights,
                nurbs.knots(),
                nurbs.degree(),
                nurbs.periodic(),
            );
            e.emit_with("B_SPLINE_CURVE_WITH_KNOTS", |out| {
                out.push_str(if weights.is_some() {
                    "( BOUNDED_CURVE() B_SPLINE_CURVE("
                } else {
                    "B_SPLINE_CURVE_WITH_KNOTS('',"
                });
                out.push_str(itoa::Buffer::new().format(nurbs.degree()));
                out.push(',');
                push_refs(out, &points);
                out.push_str(",.UNSPECIFIED.,");
                out.push_str(closed_flag(nurbs.periodic()));
                out.push_str(",.U.");
                out.push_str(if weights.is_some() {
                    ") B_SPLINE_CURVE_WITH_KNOTS("
                } else {
                    ","
                });
                push_int_list(out, &multiplicities);
                out.push(',');
                push_real_list(out, &knots);
                out.push_str(",.UNSPECIFIED.)");
                if let Some(w) = weights {
                    out.push_str(
                        " CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE(",
                    );
                    push_real_list(out, &w);
                    out.push_str(") REPRESENTATION_ITEM('') )");
                }
            })
        }
        PcurveGeometry::Transformed(placed) => {
            let transform = placed.transform();
            if let Some(placed) = placement::placed_pcurve(*transform, placed.basis()) {
                return pcurve(e, &placed);
            }
            if !similarity_transform_2d(transform) {
                return None;
            }
            let basis = pcurve(e, placed.basis())?;
            let operator = transformation_operator_2d(e, *transform)?;
            e.emit_entity("CURVE_REPLICA", |out| {
                out.push_str("'',");
                push_ref(out, basis);
                out.push(',');
                push_ref(out, operator);
            })
        }
        PcurveGeometry::Trimmed(trimmed_pcurve) => {
            let parameter_range = trimmed_pcurve.parameter_range();
            let same_sense = trimmed_pcurve.same_sense();
            let basis = trimmed_pcurve.basis();
            let basis = pcurve(e, basis)?;
            let sense = if same_sense { ".T." } else { ".F." };
            e.emit_entity("TRIMMED_CURVE", |out| {
                out.push_str("'',");
                push_ref(out, basis);
                out.push_str(",(");
                Emitter::push_real(out, parameter_range.endpoints()[0]);
                out.push_str("),(");
                Emitter::push_real(out, parameter_range.endpoints()[1]);
                out.push_str("),");
                out.push_str(sense);
                out.push_str(",.PARAMETER.");
            })
        }
        PcurveGeometry::Offset(offset_pcurve) => {
            let distance = offset_pcurve.distance();
            let basis = offset_pcurve.basis();
            let basis = pcurve(e, basis)?;
            e.emit_entity("OFFSET_CURVE_2D", |out| {
                out.push_str("'',");
                push_ref(out, basis);
                out.push(',');
                Emitter::push_real(out, distance.get());
                out.push_str(",.F.");
            })
        }
        PcurveGeometry::Harmonic(_)
        | PcurveGeometry::Hyperbolic(_)
        | PcurveGeometry::PolarHarmonic(_)
        | PcurveGeometry::PolarNurbs { .. }
        | PcurveGeometry::SphericalGreatCircle(_) => return None,
    })
}

/// Whether `geometry` is a conic that no conic record states at the same
/// parameters: one with another frame than the record gives, such as a circle
/// that runs clockwise, one with skew axes, or one under a placement that is no
/// proper rigid motion.
pub(crate) fn is_conic_without_record(geometry: &PcurveGeometry) -> bool {
    match geometry {
        PcurveGeometry::Circle(circle) => !is_step_frame(circle.x_axis(), circle.y_axis()),
        PcurveGeometry::Ellipse(ellipse) => !is_step_frame(ellipse.x_axis(), ellipse.y_axis()),
        PcurveGeometry::Hyperbola(hyperbola) => {
            !is_step_frame(hyperbola.x_axis(), hyperbola.y_axis())
        }
        PcurveGeometry::Parabola(parabola) => step_focal_distance(parabola).is_none(),
        PcurveGeometry::Harmonic(_) | PcurveGeometry::Hyperbolic(_) => true,
        PcurveGeometry::Trimmed(trimmed) => is_conic_without_record(trimmed.basis()),
        PcurveGeometry::Transformed(_) => {
            match placement::placed_pcurve(Transform2::identity(), geometry) {
                Some(placed) => is_conic_without_record(&placed),
                None => is_conic(geometry),
            }
        }
        PcurveGeometry::Line(_)
        | PcurveGeometry::Nurbs { .. }
        | PcurveGeometry::Offset(_)
        | PcurveGeometry::PolarHarmonic(_)
        | PcurveGeometry::PolarNurbs { .. }
        | PcurveGeometry::SphericalGreatCircle(_) => false,
    }
}

/// Whether `geometry` is a conic below its trims and placements.
fn is_conic(geometry: &PcurveGeometry) -> bool {
    match geometry {
        PcurveGeometry::Trimmed(trimmed) => is_conic(trimmed.basis()),
        PcurveGeometry::Transformed(placed) => is_conic(placed.basis()),
        PcurveGeometry::Circle(_)
        | PcurveGeometry::Ellipse(_)
        | PcurveGeometry::Harmonic(_)
        | PcurveGeometry::Parabola(_)
        | PcurveGeometry::Hyperbola(_)
        | PcurveGeometry::Hyperbolic(_) => true,
        PcurveGeometry::Line(_)
        | PcurveGeometry::Nurbs { .. }
        | PcurveGeometry::Offset(_)
        | PcurveGeometry::PolarHarmonic(_)
        | PcurveGeometry::PolarNurbs { .. }
        | PcurveGeometry::SphericalGreatCircle(_) => false,
    }
}

/// The map from a signed carrier's parameters to those of the STEP record
/// [`surface`] writes for it. Each coordinate maps to `sign * value + offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WrittenChart {
    sign: [f64; 2],
    offset: [f64; 2],
}

impl WrittenChart {
    /// The chart of the record written for `basis`, when the record states a
    /// radius or angle of `basis` by its magnitude.
    ///
    /// A negative-angle cone is written with its axis reversed, at `(-u, -v)`.
    /// A negative-radius sphere is written with the magnitude, at `(u + π, -v)`.
    /// A negative-minor torus is written with the magnitude, at `(u, v + π)`.
    /// A torus with a reversed parameter frame is written in the standard
    /// frame, at `(u + π, π − v)`, and then at `(u + π, 2π − v)` when its
    /// minor radius is negative.
    pub(crate) fn of(basis: &SolvedSurfaceGeometry) -> Option<Self> {
        let (sign, offset) = match basis {
            SolvedSurfaceGeometry::Cone(cone) if written_half_angle(cone) < 0.0 => {
                ([-1.0, -1.0], [0.0, 0.0])
            }
            SolvedSurfaceGeometry::Sphere(sphere) if sphere.radius().get() < 0.0 => {
                ([1.0, -1.0], [PI, 0.0])
            }
            SolvedSurfaceGeometry::Torus(torus) if torus.parameter_frame_reversed() => {
                let v_offset = if torus.minor_radius().get() < 0.0 {
                    TAU
                } else {
                    PI
                };
                ([1.0, -1.0], [PI, v_offset])
            }
            SolvedSurfaceGeometry::Torus(torus) if torus.minor_radius().get() < 0.0 => {
                ([1.0, 1.0], [0.0, PI])
            }
            _ => return None,
        };
        Some(Self { sign, offset })
    }

    /// Whether the map reverses the parameter plane, so that the written
    /// record's `Su × Sv` opposes the carrier's.
    pub(crate) fn reverses_normal(self) -> bool {
        self.sign[0] * self.sign[1] < 0.0
    }

    /// The parameter interval of `axis` in the written chart, and whether its
    /// direction is reversed.
    pub(crate) fn range(self, axis: usize, range: [f64; 2]) -> ([f64; 2], bool) {
        (
            range.map(|value| self.sign[axis] * value + self.offset[axis]),
            self.sign[axis] < 0.0,
        )
    }

    fn transform(self) -> Option<Transform2> {
        Transform2::affine([
            [self.sign[0], 0.0, self.offset[0]],
            [0.0, self.sign[1], self.offset[1]],
        ])
    }
}

/// Emit a pcurve in the written chart of its surface, without changing the
/// curve's own parameter or sense.
pub(crate) fn pcurve_in_chart(
    e: &mut impl StepEmit,
    chart: WrittenChart,
    geometry: &PcurveGeometry,
) -> Option<Ref> {
    let map = chart.transform()?;
    if let Some(placed) = placement::placed_pcurve(map, geometry) {
        return pcurve(e, &placed);
    }
    let basis = pcurve(e, geometry)?;
    let operator = transformation_operator_2d(e, map)?;
    Some(e.emit_entity("CURVE_REPLICA", |out| {
        out.push_str("'',");
        push_ref(out, basis);
        out.push(',');
        push_ref(out, operator);
    }))
}

/// Emit or reuse a unit-length `DIRECTION` from an admitted nonzero vector.
pub(crate) fn direction(e: &mut impl StepEmit, v: DirectionAboveEpsilon) -> Ref {
    let normalized = v.normalized();
    let u = normalized.as_raw();
    e.coordinates(true, &[u.x, u.y, u.z])
}

/// Emit an `AXIS2_PLACEMENT_3D` with the given origin, local +Z axis, and local
/// +X reference direction.
///
/// STEP projects the reference direction onto the plane normal to the axis.
pub(crate) fn placement(
    e: &mut impl StepEmit,
    origin: Point3,
    axis: UnitVector3,
    ref_dir: UnitVector3,
) -> Ref {
    let o = point(e, origin);
    let a = direction(e, axis.into());
    let r = direction(e, ref_dir.into());
    e.emit_entity("AXIS2_PLACEMENT_3D", |out| {
        out.push_str("'',");
        push_ref(out, o);
        out.push(',');
        push_ref(out, a);
        out.push(',');
        push_ref(out, r);
    })
}

/// Whether `transform` is a similarity, the only transform a
/// `CARTESIAN_TRANSFORMATION_OPERATOR_3D` states.
pub(crate) fn states_similarity(transform: &Transform) -> bool {
    operator_axes(transform).is_some()
}

/// The axis directions and the scale of the operator that states `transform`.
fn operator_axes(transform: &Transform) -> Option<([DirectionAboveEpsilon; 3], PositiveReal)> {
    let scale = transform.similarity(EPS_OPERATOR_SIMILARITY)?.scale;
    let [Some(x), Some(y), Some(z)] = transform
        .linear_columns()
        .map(|column| DirectionAboveEpsilon::new(column.get()))
    else {
        return None;
    };
    Some(([x, y, z], scale))
}

/// Emit a `CARTESIAN_TRANSFORMATION_OPERATOR_3D`, which states three axis
/// directions, an origin and one scale: a similarity. Any other transform,
/// including one with a zero column, has no operator, and nothing is
/// emitted for it.
pub(crate) fn transformation_operator(e: &mut impl StepEmit, transform: Transform) -> Option<Ref> {
    if !e.supports_operator_3d() {
        return None;
    }
    let ([x, y, z], scale) = operator_axes(&transform)?;
    let origin = transform.translation().get();
    let origin = point(e, Point3::new(origin.x, origin.y, origin.z));
    let x = direction(e, x);
    let y = direction(e, y);
    let z = direction(e, z);
    Some(
        e.emit_entity("CARTESIAN_TRANSFORMATION_OPERATOR_3D", |out| {
            out.push_str("'','','',");
            push_ref(out, x);
            out.push(',');
            push_ref(out, y);
            out.push(',');
            push_ref(out, origin);
            out.push(',');
            Emitter::push_real(out, scale.get());
            out.push(',');
            push_ref(out, z);
        }),
    )
}

/// Emit an analytic or NURBS surface carrier.
///
/// A placed carrier is written in its own placed record when
/// [`SolvedSurfaceGeometry::flattened`] can place it, and otherwise as
/// `SURFACE_REPLICA` records over its basis.
pub(crate) fn surface(e: &mut impl StepEmit, g: &SolvedSurfaceGeometry) -> Option<Ref> {
    if let Some(flattened) = g.flattened() {
        return basis_surface(e, &flattened);
    }
    let reference = basis_surface(e, g.unplaced())?;
    emit_replicas(e, reference, g.placements(), "SURFACE_REPLICA")
}

/// Wraps `reference` in one `replica` record for each placement, from the basis
/// outwards, so each record references the one written for the placement inside
/// it.
fn emit_replicas<'a>(
    e: &mut impl StepEmit,
    mut reference: Ref,
    placements: impl Iterator<Item = &'a Transform>,
    replica: &'static str,
) -> Option<Ref> {
    let placements: Vec<_> = placements.collect();
    for transform in placements.into_iter().rev() {
        let operator = transformation_operator(e, *transform)?;
        let inner = reference;
        reference = e.emit_entity(replica, |out| {
            out.push_str("'',");
            push_ref(out, inner);
            out.push(',');
            push_ref(out, operator);
        });
    }
    Some(reference)
}

/// Emit a surface carrier that is not placed.
fn basis_surface(e: &mut impl StepEmit, g: &SolvedSurfaceGeometry) -> Option<Ref> {
    Some(match g {
        SolvedSurfaceGeometry::Plane(plane_surface) => {
            let origin = plane_surface.origin().get();
            let normal = *plane_surface.frame().axis();
            let u_axis = *plane_surface.frame().reference();
            let pl = placement(e, origin, normal, u_axis);
            e.emit_entity("PLANE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
            })
        }
        SolvedSurfaceGeometry::Cylinder(cylinder_surface) => {
            let origin = cylinder_surface.origin().get();
            let axis = *cylinder_surface.frame().axis();
            let ref_direction = *cylinder_surface.frame().reference();
            let radius = cylinder_surface.radius().get();
            let pl = placement(e, origin, axis, ref_direction);
            e.emit_entity("CYLINDRICAL_SURFACE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, radius);
            })
        }
        SolvedSurfaceGeometry::Cone(cone_surface) if !cone_is_writable(cone_surface) => {
            return None;
        }
        SolvedSurfaceGeometry::Cone(cone_surface) if written_half_angle(cone_surface) == 0.0 => {
            zero_angle_cone(e, cone_surface)
        }
        // ISO 10303-42 `conical_surface` holds `semi_angle` in `(0, pi/2)`.
        // Reversing the axis and angle maps a negative written angle exactly
        // under the parameter change `(u, v) -> (-u, -v)`.
        SolvedSurfaceGeometry::Cone(cone_surface) => {
            let origin = cone_surface.origin().get();
            let axis = *cone_surface.frame().axis();
            let ref_direction = *cone_surface.frame().reference();
            let radius = cone_surface.radius().get();
            let half_angle = written_half_angle(cone_surface);
            let written_axis = if half_angle < 0.0 {
                axis.reversed()
            } else {
                axis
            };
            let pl = placement(e, origin, written_axis, ref_direction);
            e.emit_entity("CONICAL_SURFACE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, radius);
                out.push(',');
                Emitter::push_real(out, half_angle.abs());
            })
        }
        SolvedSurfaceGeometry::Sphere(sphere_surface) => {
            let center = sphere_surface.center().get();
            let axis = *sphere_surface.frame().axis();
            let ref_direction = *sphere_surface.frame().reference();
            let radius = sphere_surface.radius().get();
            let pl = placement(e, center, axis, ref_direction);
            e.emit_entity("SPHERICAL_SURFACE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, radius.abs());
            })
        }
        SolvedSurfaceGeometry::Torus(torus_surface) => {
            let center = torus_surface.center().get();
            let axis = *torus_surface.frame().axis();
            let ref_direction = *torus_surface.frame().reference();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let pl = placement(e, center, axis, ref_direction);
            e.emit_entity("TOROIDAL_SURFACE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, major_radius);
                out.push(',');
                Emitter::push_real(out, minor_radius.abs());
            })
        }
        SolvedSurfaceGeometry::Nurbs(n) => nurbs_surface(e, n)?,
        // These carrier families have no direct STEP representation; callers
        // report the omitted carrier instead of fabricating a placeholder.
        // `placed_surface` ends the walk at the first carrier that is not a
        // placement, so `Transformed` does not reach this function.
        SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => return None,
    })
}

/// Emit a cone of semi-angle 0, which `conical_surface` cannot hold.
///
/// The cone is a cylinder over its origin section, in the same `(u, v)` chart:
/// a circular section is a `CYLINDRICAL_SURFACE`, and an elliptical one the
/// `SURFACE_OF_LINEAR_EXTRUSION` of its `ELLIPSE` along the unit axis vector.
/// [`cone_is_writable`] holds: both section radii are positive.
fn zero_angle_cone(e: &mut impl StepEmit, cone: &ConeSurface) -> Ref {
    let origin = cone.origin().get();
    let axis = *cone.frame().axis();
    let ref_direction = *cone.frame().reference();
    let radius = cone.radius().get();
    let minor_radius = radius * cone.ratio().get();
    let pl = placement(e, origin, axis, ref_direction);
    if cone.ratio().get() == 1.0 {
        return e.emit_entity("CYLINDRICAL_SURFACE", |out| {
            out.push_str("'',");
            push_ref(out, pl);
            out.push(',');
            Emitter::push_real(out, radius);
        });
    }
    let section = e.emit_entity("ELLIPSE", |out| {
        out.push_str("'',");
        push_ref(out, pl);
        out.push(',');
        Emitter::push_real(out, radius);
        out.push(',');
        Emitter::push_real(out, minor_radius);
    });
    let extrusion = direction(e, axis.into());
    let vector = e.emit_entity("VECTOR", |out| {
        out.push_str("'',");
        push_ref(out, extrusion);
        out.push(',');
        Emitter::push_real(out, 1.0);
    });
    e.emit_entity("SURFACE_OF_LINEAR_EXTRUSION", |out| {
        out.push_str("'',");
        push_ref(out, section);
        out.push(',');
        push_ref(out, vector);
    })
}

/// Emit an analytic or NURBS 3D curve carrier.
///
/// A placed carrier is written in its own placed record when
/// [`SolvedCurveGeometry::flattened`] can place it, and otherwise as
/// `CURVE_REPLICA` records over its basis.
pub(crate) fn curve(e: &mut impl StepEmit, g: &SolvedCurveGeometry) -> Option<Ref> {
    if let Some(flattened) = g.flattened() {
        return basis_curve(e, &flattened);
    }
    let reference = basis_curve(e, g.unplaced())?;
    emit_replicas(e, reference, g.placements(), "CURVE_REPLICA")
}

/// Emit a curve carrier that is not placed.
fn basis_curve(e: &mut impl StepEmit, g: &SolvedCurveGeometry) -> Option<Ref> {
    Some(match g {
        SolvedCurveGeometry::Line(line_curve) => {
            let origin = line_curve.origin().get();
            let d = line_curve.direction();
            let p = point(e, origin);
            // A LINE's VECTOR carries the direction; unit magnitude is conventional.
            let dir = direction(e, d.into());
            let vec = e.emit_entity("VECTOR", |out| {
                out.push_str("'',");
                push_ref(out, dir);
                out.push(',');
                Emitter::push_real(out, 1.0);
            });
            e.emit_entity("LINE", |out| {
                out.push_str("'',");
                push_ref(out, p);
                out.push(',');
                push_ref(out, vec);
            })
        }
        SolvedCurveGeometry::Circle(circle_curve) => {
            let center = circle_curve.center().get();
            let axis = *circle_curve.frame().axis();
            let ref_direction = *circle_curve.frame().reference();
            let radius = circle_curve.radius().get();
            let pl = placement(e, center, axis, ref_direction);
            e.emit_entity("CIRCLE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, radius);
            })
        }
        SolvedCurveGeometry::Ellipse(ellipse_curve) => {
            let center = ellipse_curve.center().get();
            let axis = *ellipse_curve.frame().axis();
            let major_direction = *ellipse_curve.frame().reference();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            let pl = placement(e, center, axis, major_direction);
            e.emit_entity("ELLIPSE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, major_radius);
                out.push(',');
                Emitter::push_real(out, minor_radius);
            })
        }
        SolvedCurveGeometry::Parabola(parabola_curve) => {
            let vertex = parabola_curve.vertex().get();
            let axis = *parabola_curve.frame().axis();
            let major_direction = *parabola_curve.frame().reference();
            let focal_distance = parabola_curve.focal_distance().get();
            let pl = placement(e, vertex, axis, major_direction);
            e.emit_entity("PARABOLA", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, focal_distance);
            })
        }
        SolvedCurveGeometry::Hyperbola(hyperbola_curve) => {
            let center = hyperbola_curve.center().get();
            let axis = *hyperbola_curve.frame().axis();
            let major_direction = *hyperbola_curve.frame().reference();
            let major_radius = hyperbola_curve.major_radius().get();
            let minor_radius = hyperbola_curve.minor_radius().get();
            let pl = placement(e, center, axis, major_direction);
            e.emit_entity("HYPERBOLA", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, major_radius);
                out.push(',');
                Emitter::push_real(out, minor_radius);
            })
        }
        SolvedCurveGeometry::Degenerate(degenerate_curve) => {
            let collapsed = degenerate_curve.point().get();
            let point = point(e, collapsed);
            e.emit_entity("POLYLINE", |out| {
                out.push_str("'',(");
                push_ref(out, point);
                out.push(',');
                push_ref(out, point);
                out.push(')');
            })
        }
        SolvedCurveGeometry::Nurbs(n) => nurbs_curve(e, n),
        SolvedCurveGeometry::Polyline(polyline) => {
            let points: Vec<Ref> = polyline
                .points()
                .map(|position| point(e, position.get()))
                .collect();
            e.emit_entity("POLYLINE", |out| {
                out.push_str("'',");
                push_refs(out, &points);
            })
        }
        // `placed_curve` ends the walk at the first carrier that is not a
        // placement, so `Transformed` does not reach this function. A composite
        // carrier is emitted from its child graph by the exporter, and an
        // unknown carrier has no STEP record.
        SolvedCurveGeometry::Transformed(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. } => return None,
    })
}

/// Convert a repeated knot vector into ordered values and multiplicities.
fn compress_knots(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut runs: Vec<(f64, usize)> = Vec::new();
    for &k in knots {
        match runs.last_mut() {
            Some((value, multiplicity)) if *value == k => *multiplicity += 1,
            _ => runs.push((k, 1)),
        }
    }
    runs.into_iter().unzip()
}

fn push_int_list(out: &mut String, xs: &[usize]) {
    let mut itoa_buf = itoa::Buffer::new();
    out.push('(');
    for (i, x) in xs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(itoa_buf.format(*x));
    }
    out.push(')');
}

fn push_real_list(out: &mut String, xs: &[f64]) {
    out.push('(');
    for (i, x) in xs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        Emitter::push_real(out, *x);
    }
    out.push(')');
}

fn closed_flag(periodic: bool) -> &'static str {
    if periodic {
        ".T."
    } else {
        ".F."
    }
}

fn nurbs_curve(e: &mut impl StepEmit, n: &NurbsCurve) -> Ref {
    let mut pts: Vec<Ref> = n
        .control_points()
        .iter()
        .map(|p| point(e, p.get()))
        .collect();
    let mut weights = n.pole_rows().weights();
    let (knots, mults) = curve_knots::continuous_curve_knots(
        &mut pts,
        &mut weights,
        n.knots(),
        n.degree(),
        n.periodic(),
    );
    e.emit_with("B_SPLINE_CURVE_WITH_KNOTS", |out| {
        out.push_str(if weights.is_some() {
            "( BOUNDED_CURVE() B_SPLINE_CURVE("
        } else {
            "B_SPLINE_CURVE_WITH_KNOTS('',"
        });
        out.push_str(itoa::Buffer::new().format(n.degree()));
        out.push(',');
        crate::writer::push_refs(out, &pts);
        out.push_str(",.UNSPECIFIED.,");
        out.push_str(closed_flag(n.periodic()));
        out.push_str(",.U.");
        out.push_str(if weights.is_some() {
            ") B_SPLINE_CURVE_WITH_KNOTS("
        } else {
            ","
        });
        push_int_list(out, &mults);
        out.push(',');
        push_real_list(out, &knots);
        out.push_str(",.UNSPECIFIED.)");
        if let Some(w) = weights {
            out.push_str(" CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE(");
            push_real_list(out, &w);
            out.push_str(") REPRESENTATION_ITEM('') )");
        }
    })
}

pub(crate) fn nurbs_surface(e: &mut impl StepEmit, n: &NurbsSurface) -> Option<Ref> {
    if !valid_nurbs_surface(n) {
        return None;
    }
    let mut grid = Vec::new();
    let weights = match n.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            grid.extend(rows.iter().flatten().map(|p| point(e, p.get())));
            None
        }
        NurbsPoleGrid::Rational { rows } => {
            grid.extend(rows.iter().flatten().map(|p| point(e, p.point.get())));
            Some(rows)
        }
    };
    let (u_knots, u_mults) = compress_knots(n.u_knots());
    let (v_knots, v_mults) = compress_knots(n.v_knots());
    Some(e.emit_with("B_SPLINE_SURFACE_WITH_KNOTS", |out| {
        out.push_str(if weights.is_some() {
            "( BOUNDED_SURFACE() B_SPLINE_SURFACE("
        } else {
            "B_SPLINE_SURFACE_WITH_KNOTS('',"
        });
        let mut itoa_buf = itoa::Buffer::new();
        for degree in [n.u_degree(), n.v_degree()] {
            out.push_str(itoa_buf.format(degree));
            out.push(',');
        }
        out.push('(');
        for (i, row) in grid.chunks(n.v_count()).enumerate() {
            if i > 0 {
                out.push(',');
            }
            crate::writer::push_refs(out, row);
        }
        out.push_str("),.UNSPECIFIED.,");
        out.push_str(closed_flag(n.u_periodic()));
        out.push(',');
        out.push_str(closed_flag(n.v_periodic()));
        out.push_str(",.U.");
        out.push_str(if weights.is_some() {
            ") B_SPLINE_SURFACE_WITH_KNOTS("
        } else {
            ","
        });
        push_int_list(out, &u_mults);
        out.push(',');
        push_int_list(out, &v_mults);
        out.push(',');
        push_real_list(out, &u_knots);
        out.push(',');
        push_real_list(out, &v_knots);
        out.push_str(",.UNSPECIFIED.)");
        if let Some(w) = weights {
            out.push_str(" GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE((");
            for (i, row) in w.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('(');
                for (j, pole) in row.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    Emitter::push_real(out, pole.weight.get());
                }
                out.push(')');
            }
            out.push_str(")) REPRESENTATION_ITEM('') SURFACE() )");
        }
    }))
}

mod curve_knots;
#[cfg(test)]
mod elliptical_cone_tests;
#[cfg(test)]
mod replica_tests;
#[cfg(test)]
mod support_tests;
