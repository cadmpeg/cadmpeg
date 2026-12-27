// SPDX-License-Identifier: Apache-2.0
//! Converts IR geometry carriers into STEP DATA instances.
//!
//! Conversion appends supporting points, directions, and placements before
//! returning the top-level carrier reference. Analytic carriers use their STEP
//! counterparts. NURBS carriers use `*_WITH_KNOTS`, with complex instances for
//! rational geometry.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::design::regions::linear_form::Side;
use cadmpeg_ir::geometry::{
    analytic::{unsigned::UnsignedChart, ConeSurface},
    nurbs::{arc::RationalArc, NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface},
    pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles},
    placement,
    revolved::RevolvedForm,
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::units::{DirectionAboveEpsilon, FinitePoint2, UnitVector3, COINCIDENCE_TOLERANCE};

use self::joined_knots::{Direction, Joined};
use self::parabola::WrittenParabola;
use crate::writer::{push_ref, push_refs, Emitter, Ref, StepEmit};

const EPS_OPERATOR_SIMILARITY: f64 = 2.0e-10;
const EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E10: f64 = 1.0e-10;

pub(crate) fn surface_is_supported(surface: &SolvedSurfaceGeometry) -> bool {
    surface.placements().all(states_similarity)
        && match surface.unplaced() {
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_) => true,
            SolvedSurfaceGeometry::Cone(cone) => cone_is_writable(cone),
            SolvedSurfaceGeometry::Nurbs(n) => joined_surface(n).is_some(),
            SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Unknown { .. } => false,
        }
}

fn cone_is_writable(cone: &ConeSurface) -> bool {
    let angle = cone.principal_half_angle();
    if angle == 0.0 {
        let radius = cone.radius().get();
        return radius > 0.0 && radius * cone.ratio().get() > 0.0;
    }
    angle.abs() < FRAC_PI_2
}

/// The parameter of a spline in the plane has no unit of length.
const EPS_PCURVE_JOIN: f64 = 1.0e-9;

fn curve_direction(n: &NurbsCurve) -> Direction<'_, impl Fn(usize, usize) -> (Point3, f64) + '_> {
    Direction {
        knots: n.knots(),
        degree: index_from_u32(n.degree()),
        periodic: n.periodic(),
        rows: n.pole_count(),
        across: 1,
        tolerance: COINCIDENCE_TOLERANCE,
        pole: |row: usize, _: usize| match n.pole_rows() {
            NurbsPoles3::Polynomial { points } => (points[row].get(), 1.0),
            NurbsPoles3::Rational { points } => (points[row].point.get(), points[row].weight.get()),
        },
    }
}

fn pcurve_direction(n: &PcurveNurbs) -> Direction<'_, impl Fn(usize, usize) -> (Point3, f64) + '_> {
    Direction {
        knots: n.knots(),
        degree: index_from_u32(n.degree()),
        periodic: n.periodic(),
        rows: n.pole_rows().count(),
        across: 1,
        tolerance: EPS_PCURVE_JOIN,
        pole: |row: usize, _: usize| {
            let (at, weight) = match n.pole_rows() {
                PcurveNurbsPoles::Polynomial { points } => (points[row], 1.0),
                PcurveNurbsPoles::Rational { points } => {
                    (points[row].point, points[row].weight.get())
                }
            };
            (Point3::new(at.get().u, at.get().v, 0.0), weight)
        },
    }
}

/// The `u` direction of `n`, or its `v` direction.
fn surface_direction(
    n: &NurbsSurface,
    along_u: bool,
) -> Direction<'_, impl Fn(usize, usize) -> (Point3, f64) + '_> {
    let (knots, degree, periodic, rows, across) = if along_u {
        let (rows, across) = (n.u_count(), n.v_count());
        (n.u_knots(), n.u_degree(), n.u_periodic(), rows, across)
    } else {
        let (rows, across) = (n.v_count(), n.u_count());
        (n.v_knots(), n.v_degree(), n.v_periodic(), rows, across)
    };
    Direction {
        knots,
        degree: index_from_u32(degree),
        periodic,
        rows,
        across,
        tolerance: COINCIDENCE_TOLERANCE,
        pole: move |row: usize, across: usize| {
            if along_u {
                weighted_pole(n, row, across)
            } else {
                weighted_pole(n, across, row)
            }
        },
    }
}

fn joined_surface(n: &NurbsSurface) -> Option<[Joined; 2]> {
    Some([
        surface_direction(n, true).joined()?,
        surface_direction(n, false).joined()?,
    ])
}

/// The parameter ranges of the pieces of `n`. `None` where they all meet.
pub(crate) fn curve_pieces(n: &NurbsCurve) -> Option<Vec<[f64; 2]>> {
    Some(curve_direction(n).pieces()).filter(|pieces| pieces.len() > 1)
}

/// As [`curve_pieces`], for a parameter-space curve.
pub(crate) fn pcurve_pieces(n: &PcurveNurbs) -> Option<Vec<[f64; 2]>> {
    Some(pcurve_direction(n).pieces()).filter(|pieces| pieces.len() > 1)
}

/// As [`curve_pieces`], in each direction of a surface.
pub(crate) fn surface_pieces(n: &NurbsSurface) -> Option<[Vec<[f64; 2]>; 2]> {
    let pieces = [true, false].map(|along_u| surface_direction(n, along_u).pieces());
    pieces
        .iter()
        .any(|pieces| pieces.len() > 1)
        .then_some(pieces)
}

fn weighted_pole(n: &NurbsSurface, u: usize, v: usize) -> (Point3, f64) {
    match n.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => (rows[u][v].get(), 1.0),
        NurbsPoleGrid::Rational { rows } => (rows[u][v].point.get(), rows[u][v].weight.get()),
    }
}

pub(crate) fn is_elliptical_cone(cone: &ConeSurface) -> bool {
    cone.ratio().get() != 1.0 && cone.principal_half_angle() != 0.0
}

pub(crate) fn unplaced_elliptical_cone(surface: &SolvedSurfaceGeometry) -> Option<&ConeSurface> {
    match surface {
        SolvedSurfaceGeometry::Cone(cone) if is_elliptical_cone(cone) => Some(cone),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ConeNetExtent {
    pub(crate) heights: [f64; 2],
    pub(crate) start: f64,
}

/// The section angles that a trim keeps, run in its direction.
#[derive(Clone, Copy)]
pub(crate) struct SectionArc {
    low: f64,
    width: f64,
    forward: bool,
}

impl SectionArc {
    const ROUNDING: f64 = 1.0e-12;

    /// The arc from the first angle to the second in the direction `forward`.
    pub(crate) fn between(angles: [f64; 2], forward: bool) -> Self {
        let [low, high] = if forward {
            angles
        } else {
            [angles[1], angles[0]]
        };
        let turn = (angles[1] - angles[0]).abs() >= TAU - Self::ROUNDING;
        let width = if turn {
            TAU
        } else {
            (high - low).rem_euclid(TAU)
        };
        Self {
            low,
            width,
            forward,
        }
    }

    /// The angle in the middle of what the arc leaves of the turn.
    pub(crate) fn opposite(&self) -> f64 {
        self.low + 0.5 * (self.width + TAU)
    }

    /// The angles from `start`, in the turn after it, to the ends of the arc.
    /// `None` where `start` lies inside the arc.
    fn from_start(&self, start: f64) -> Option<[f64; 2]> {
        if self.width == TAU {
            return Some([0.0, TAU]);
        }
        let low = (self.low - start).rem_euclid(TAU);
        let high = low + self.width;
        (high <= TAU + Self::ROUNDING).then_some([low, high.min(TAU)])
    }

    pub(crate) fn admits_start(&self, start: f64) -> bool {
        self.from_start(start).is_some()
    }
}

impl ConeNetExtent {
    /// The parameters of the net at the ends of a trim, and the directions that
    /// they run in. `None` where the trim passes over the start of the net,
    /// which ISO 10303-42 admits for no spline, or keeps no height of it.
    pub(crate) fn net_trim(
        &self,
        [angles, heights]: [[f64; 2]; 2],
        forward: bool,
    ) -> Option<([[f64; 2]; 2], [bool; 2])> {
        let [low, high] = self.heights;
        let heights = heights.map(|height| height.clamp(low, high));
        if heights[0] == heights[1] {
            return None;
        }
        let ends = SectionArc::between(angles, forward).from_start(self.start)?;
        let mut angles = ends.map(|angle| {
            let quarters = angle / FRAC_PI_2;
            let arc = quarters.floor().min(3.0);
            // A rational quarter arc divides its angle as the half chords do.
            let half = (quarters - arc) * FRAC_PI_4;
            let (before, after) = (half.portable_sin(), (FRAC_PI_4 - half).portable_sin());
            self.start + (arc + before / (before + after)) * FRAC_PI_2
        });
        if !forward {
            angles.reverse();
        }
        Some(([angles, heights], [forward, heights[1] > heights[0]]))
    }
}

pub(crate) fn elliptical_cone_net(
    cone: &ConeSurface,
    extent: &ConeNetExtent,
) -> Option<NurbsSurface> {
    const APEX_RADIUS_ROUNDING: f64 = 1.0e-9;
    let form = RevolvedForm::from(cone);
    let radii = extent.heights.map(|height| form.radius_at(height));
    let side = Side::of_values(radii, APEX_RADIUS_ROUNDING);
    if side == Side::Both {
        return None;
    }
    let turn = [extent.start, extent.start + TAU];
    let turn = RationalArc::circular(turn, turn)?;
    let normal_reversed = side == Side::Negative;
    let patch = form
        .patch(turn, true, extent.heights, normal_reversed)
        .ok()?;
    Some(patch.surface)
}

pub(crate) fn curve_is_supported(curve: &CurveGeometry) -> bool {
    matches!(
        curve,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    ) || curve.solved().is_some_and(leaf_curve_is_supported)
}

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
            | SolvedCurveGeometry::Polyline(_) => true,
            SolvedCurveGeometry::Nurbs(n) => curve_direction(n).joined().is_some(),
            SolvedCurveGeometry::Transformed(_)
            | SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Unknown { .. } => false,
        }
}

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

pub(crate) fn placement2(e: &mut impl StepEmit, origin: Point2, x_axis: Option<Point2>) -> Ref {
    let origin = point2(e, origin);
    let x_axis = x_axis
        .and_then(|axis| direction2(e, axis))
        .map_or_else(|| "$".to_owned(), |axis| axis.to_string());
    e.emit_interned("AXIS2_PLACEMENT_2D", &format!("'',{origin},{x_axis}"))
}

fn similarity_transform_2d(transform: &Transform2) -> bool {
    transform
        .similarity(EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E10)
        .is_some()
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
    let scale = transform
        .similarity(EPS_GEOMETRY_SIMILARITY_TRANSFORM_2D_E10)?
        .scale
        .get();
    let origin = point2(
        e,
        Point2::new(transform.rows()[0][2], transform.rows()[1][2]),
    );
    let x = Point2::new(transform.rows()[0][0], transform.rows()[1][0]);
    let y = Point2::new(transform.rows()[0][1], transform.rows()[1][1]);
    let x = direction2(e, x)?;
    let y = direction2(e, y)?;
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

fn is_step_frame(x: &FinitePoint2, y: &FinitePoint2) -> bool {
    Transform2::affine([[x.u, y.u, 0.0], [x.v, y.v, 0.0]]).is_some_and(Transform2::is_proper_rigid)
}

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
        PcurveGeometry::Parabola(parabola) => {
            let written = WrittenParabola::of(parabola)?;
            let placement = axis2_placement_2d(e, written.vertex, written.x_axis)?;
            e.emit_entity("PARABOLA", |out| {
                out.push_str("'',");
                push_ref(out, placement);
                out.push(',');
                Emitter::push_real(out, written.focal_distance);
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
            let weights = nurbs.pole_rows().weights();
            let poles: Vec<_> = nurbs
                .control_points()
                .iter()
                .enumerate()
                .map(|(index, pole)| {
                    let weight = weights.as_ref().map_or(1.0, |weights| weights[index]);
                    (Point3::new(pole.get().u, pole.get().v, 0.0), weight)
                })
                .collect();
            let joined = pcurve_direction(nurbs).joined()?;
            let points: Vec<_> = joined
                .poles
                .iter()
                .map(|&(pole, _)| point2(e, Point2::new(poles[pole].0.x, poles[pole].0.y)))
                .collect();
            let weights = weights.map(|_| stated_weights(&poles, &joined));
            spline_curve(
                e,
                &joined,
                &points,
                weights.as_deref(),
                nurbs.degree(),
                nurbs.periodic(),
            )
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
            let basis = trimmed_pcurve.basis();
            let (mut trims, reversed) =
                written_range(basis, trimmed_pcurve.parameter_range().endpoints());
            if !trimmed_pcurve.same_sense() {
                trims.reverse();
            }
            let [start, end] = trims;
            let same_sense = trimmed_pcurve.same_sense() != reversed;
            let basis = pcurve(e, basis)?;
            let sense = if same_sense { ".T." } else { ".F." };
            e.emit_entity("TRIMMED_CURVE", |out| {
                out.push_str("'',");
                push_ref(out, basis);
                out.push_str(",(");
                Emitter::push_real(out, start);
                out.push_str("),(");
                Emitter::push_real(out, end);
                out.push_str("),");
                out.push_str(sense);
                out.push_str(",.PARAMETER.");
            })
        }
        PcurveGeometry::Offset(offset_pcurve) => {
            let distance = offset_pcurve.distance().get();
            let basis = offset_pcurve.basis();
            let distance = if pcurve_record_runs_back(basis) {
                -distance
            } else {
                distance
            };
            let basis = pcurve(e, basis)?;
            e.emit_entity("OFFSET_CURVE_2D", |out| {
                out.push_str("'',");
                push_ref(out, basis);
                out.push(',');
                Emitter::push_real(out, distance);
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

fn written_range(geometry: &PcurveGeometry, range: [f64; 2]) -> ([f64; 2], bool) {
    match geometry {
        PcurveGeometry::Parabola(parabola) => {
            WrittenParabola::of(parabola).map_or((range, false), |written| written.range(range))
        }
        PcurveGeometry::Offset(offset) => written_range(offset.basis(), range),
        PcurveGeometry::Transformed(placed) => written_range(placed.basis(), range),
        // The parameter of a `TRIMMED_CURVE` starts at zero at its first trim
        // and increases to its second.
        PcurveGeometry::Trimmed(trimmed) => {
            let ([low, high], against) =
                written_range(trimmed.basis(), trimmed.parameter_range().endpoints());
            let (range, _) = written_range(trimmed.basis(), range);
            let first = if trimmed.same_sense() { low } else { high };
            let range = if trimmed.same_sense() == against {
                range.map(|parameter| first - parameter)
            } else {
                range.map(|parameter| parameter - first)
            };
            (range, !trimmed.same_sense())
        }
        _ => (range, false),
    }
}

pub(crate) fn pcurve_record_runs_back(geometry: &PcurveGeometry) -> bool {
    written_range(geometry, [0.0; 2]).1
}

pub(crate) fn is_conic_without_record(geometry: &PcurveGeometry) -> bool {
    match geometry {
        PcurveGeometry::Circle(circle) => !is_step_frame(circle.x_axis(), circle.y_axis()),
        PcurveGeometry::Ellipse(ellipse) => !is_step_frame(ellipse.x_axis(), ellipse.y_axis()),
        PcurveGeometry::Hyperbola(hyperbola) => {
            !is_step_frame(hyperbola.x_axis(), hyperbola.y_axis())
        }
        PcurveGeometry::Parabola(parabola) => {
            !WrittenParabola::of(parabola).is_some_and(WrittenParabola::keeps_parameter)
        }
        PcurveGeometry::Harmonic(_) | PcurveGeometry::Hyperbolic(_) => true,
        PcurveGeometry::Trimmed(trimmed) => match trimmed.basis() {
            PcurveGeometry::Parabola(parabola) => WrittenParabola::of(parabola).is_none(),
            basis => is_conic_without_record(basis),
        },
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

pub(crate) fn pcurve_in_chart(
    e: &mut impl StepEmit,
    chart: UnsignedChart,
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

pub(crate) fn direction(e: &mut impl StepEmit, v: DirectionAboveEpsilon) -> Ref {
    let normalized = v.normalized();
    let u = normalized.as_raw();
    e.coordinates(true, &[u.x, u.y, u.z])
}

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

pub(crate) fn states_similarity(transform: &Transform) -> bool {
    operator_axes(transform).is_some()
}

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

pub(crate) fn surface(e: &mut impl StepEmit, g: &SolvedSurfaceGeometry) -> Option<Ref> {
    if let Some(flattened) = g.flattened() {
        return basis_surface(e, &flattened);
    }
    let reference = basis_surface(e, g.unplaced())?;
    emit_replicas(e, reference, g.placements(), "SURFACE_REPLICA")
}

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
///
/// The record states the [unsigned](SolvedSurfaceGeometry::unsigned) form:
/// ISO 10303-42 holds positive radii and the `semi_angle` of a
/// `conical_surface` in `(0, pi/2)`.
fn basis_surface(e: &mut impl StepEmit, g: &SolvedSurfaceGeometry) -> Option<Ref> {
    Some(match g.unsigned().0.as_ref() {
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
        SolvedSurfaceGeometry::Cone(cone_surface) if cone_surface.half_angle().get() == 0.0 => {
            zero_angle_cone(e, cone_surface)
        }
        SolvedSurfaceGeometry::Cone(cone_surface) => {
            let origin = cone_surface.origin().get();
            let axis = *cone_surface.frame().axis();
            let ref_direction = *cone_surface.frame().reference();
            let radius = cone_surface.radius().get();
            let half_angle = cone_surface.half_angle().get();
            let pl = placement(e, origin, axis, ref_direction);
            e.emit_entity("CONICAL_SURFACE", |out| {
                out.push_str("'',");
                push_ref(out, pl);
                out.push(',');
                Emitter::push_real(out, radius);
                out.push(',');
                Emitter::push_real(out, half_angle);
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
                Emitter::push_real(out, radius);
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
                Emitter::push_real(out, minor_radius);
            })
        }
        SolvedSurfaceGeometry::Nurbs(n) => nurbs_surface(e, n)?,
        SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => return None,
    })
}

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

pub(crate) fn curve(e: &mut impl StepEmit, g: &SolvedCurveGeometry) -> Option<Ref> {
    if let Some(flattened) = g.flattened() {
        return basis_curve(e, &flattened);
    }
    let reference = basis_curve(e, g.unplaced())?;
    emit_replicas(e, reference, g.placements(), "CURVE_REPLICA")
}

fn basis_curve(e: &mut impl StepEmit, g: &SolvedCurveGeometry) -> Option<Ref> {
    Some(match g {
        SolvedCurveGeometry::Line(line_curve) => {
            let origin = line_curve.origin().get();
            let d = line_curve.direction();
            let p = point(e, origin);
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
        SolvedCurveGeometry::Nurbs(n) => nurbs_curve(e, n)?,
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
        SolvedCurveGeometry::Transformed(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. } => return None,
    })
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

fn push_grid<T>(out: &mut String, rows: &[Vec<T>], push: impl Fn(&mut String, &T)) {
    for (i, row) in rows.iter().enumerate() {
        out.push_str(if i > 0 { ",(" } else { "(" });
        for (j, item) in row.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            push(out, item);
        }
        out.push(')');
    }
}

fn closed_flag(periodic: bool) -> &'static str {
    if periodic {
        ".T."
    } else {
        ".F."
    }
}

fn stated_weights(poles: &[(Point3, f64)], joined: &Joined) -> Vec<f64> {
    let stated = joined.poles.iter();
    stated
        .map(|&(pole, factor)| poles[pole].1 * factor)
        .collect()
}

fn nurbs_curve(e: &mut impl StepEmit, n: &NurbsCurve) -> Option<Ref> {
    let joined = curve_direction(n).joined()?;
    let poles: Vec<_> = n.weighted_poles().collect();
    let points: Vec<_> = joined
        .poles
        .iter()
        .map(|&(pole, _)| point(e, poles[pole].0))
        .collect();
    let rational = n.pole_rows().weights().is_some();
    let weights = rational.then(|| stated_weights(&poles, &joined));
    let weights = weights.as_deref();
    Some(spline_curve(
        e,
        &joined,
        &points,
        weights,
        n.degree(),
        n.periodic(),
    ))
}

fn spline_curve(
    e: &mut impl StepEmit,
    joined: &Joined,
    points: &[Ref],
    weights: Option<&[f64]>,
    degree: u32,
    periodic: bool,
) -> Ref {
    e.emit_with("B_SPLINE_CURVE_WITH_KNOTS", |out| {
        out.push_str(if weights.is_some() {
            "( BOUNDED_CURVE() B_SPLINE_CURVE("
        } else {
            "B_SPLINE_CURVE_WITH_KNOTS('',"
        });
        out.push_str(itoa::Buffer::new().format(degree));
        out.push(',');
        push_refs(out, points);
        out.push_str(",.UNSPECIFIED.,");
        out.push_str(closed_flag(periodic));
        out.push_str(",.U.");
        out.push_str(if weights.is_some() {
            ") B_SPLINE_CURVE_WITH_KNOTS("
        } else {
            ","
        });
        push_int_list(out, &joined.multiplicities);
        out.push(',');
        push_real_list(out, &joined.knots);
        out.push_str(",.UNSPECIFIED.)");
        if let Some(w) = weights {
            out.push_str(" CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE(");
            push_real_list(out, w);
            out.push_str(") REPRESENTATION_ITEM('') )");
        }
    })
}

pub(crate) fn nurbs_surface(e: &mut impl StepEmit, n: &NurbsSurface) -> Option<Ref> {
    let [u_joined, v_joined] = joined_surface(n)?;
    let mut grid = Vec::with_capacity(u_joined.poles.len());
    for &(u, u_factor) in &u_joined.poles {
        let mut row = Vec::with_capacity(v_joined.poles.len());
        for &(v, v_factor) in &v_joined.poles {
            let (at, weight) = weighted_pole(n, u, v);
            row.push((point(e, at), weight * u_factor * v_factor));
        }
        grid.push(row);
    }
    let rational = matches!(n.pole_grid(), NurbsPoleGrid::Rational { .. });
    Some(e.emit_with("B_SPLINE_SURFACE_WITH_KNOTS", |out| {
        out.push_str(if rational {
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
        push_grid(out, &grid, |out, (pole, _)| push_ref(out, *pole));
        out.push_str("),.UNSPECIFIED.,");
        out.push_str(closed_flag(n.u_periodic()));
        out.push(',');
        out.push_str(closed_flag(n.v_periodic()));
        out.push_str(",.U.");
        out.push_str(if rational {
            ") B_SPLINE_SURFACE_WITH_KNOTS("
        } else {
            ","
        });
        push_int_list(out, &u_joined.multiplicities);
        out.push(',');
        push_int_list(out, &v_joined.multiplicities);
        out.push(',');
        push_real_list(out, &u_joined.knots);
        out.push(',');
        push_real_list(out, &v_joined.knots);
        out.push_str(",.UNSPECIFIED.)");
        if rational {
            out.push_str(" GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE((");
            push_grid(out, &grid, |out, (_, weight)| {
                Emitter::push_real(out, *weight);
            });
            out.push_str(")) REPRESENTATION_ITEM('') SURFACE() )");
        }
    }))
}

#[cfg(test)]
mod elliptical_cone_tests;
mod joined_knots;
mod parabola;
#[cfg(test)]
mod replica_tests;
#[cfg(test)]
mod support_tests;
