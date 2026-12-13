// SPDX-License-Identifier: Apache-2.0
//! Refinement of a degree-one surface-intersection chart onto the exact
//! intersection of its two supports: analytic surfaces, the pipe surface of a
//! rolling-ball blend, or a blend side's contact track.
//!
//! The chart is a solved cache of the intersection within its chordal error
//! (`parasolid.md` §6.3). Each chart point moves to the nearest point of the
//! intersection by Newton steps on the two supports' tangent planes, and
//! takes the intersection's tangent there. One cubic Hermite piece spans as
//! many stored points as it can while its interior stays within
//! [`REFINED_CHORD_TOLERANCE_MM`] of the intersection; a stored segment that
//! one piece cannot span is split at its parameter midpoint. A node keeps
//! its stored parameter. The chart's parameter domain is unchanged.
//!
//! Where the supports touch, a chart point that lies on both supports within
//! the tolerance stays where it is stored and takes the tangent of the
//! circular arc through its neighbour.

use crate::xt::emitted::blend_fit::BlendGeometry;
use crate::xt::emitted::evaluate;
use std::cell::RefCell;

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};

/// Departure from the intersection that a refined chart admits: the linear
/// resolution (spec §7.2).
pub(crate) const REFINED_CHORD_TOLERANCE_MM: f64 =
    crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
/// Departure a piece at the split depth limit may keep; the chart's edges
/// carry it as their tolerance.
const REFINED_CHORD_LIMIT_MM: f64 = 1.0e-3;
/// Distance between successive Newton iterates at which a point has converged.
const NEWTON_STEP_TOLERANCE_MM: f64 = 1.0e-11;
/// Newton iterations allowed for one point.
// resource-cap: MAX_NEWTON_STEPS = 4
const MAX_NEWTON_STEPS: usize = 32;
/// Smallest `|n1 × n2|²` of a transversal intersection.
const MIN_TRANSVERSALITY: f64 = 1.0e-8;
/// Midpoint splits allowed below one stored chart segment.
// resource-cap: MAX_SUBDIVISION_DEPTH = 4
const MAX_SUBDIVISION_DEPTH: usize = 10;
/// Largest share of its piece's departure a half piece may keep when a
/// checked point was measured against the supports, beyond which splitting
/// no longer converges.
const SUPPORT_SPLIT_CONVERGENCE: f64 = 0.5;
/// Pieces a refined chart may hold.
// resource-cap: MAX_REFINED_PIECES = 4
const MAX_REFINED_PIECES: usize = 1 << 10;
/// Interior fractions of a piece at which its departure is checked.
const CHECK_FRACTIONS: [f64; 7] = [0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875];

/// A refined chart and the largest departure of a checked interior point
/// from the intersection.
#[derive(Clone)]
pub(crate) struct RefinedChart {
    /// The refined cubic B-spline chart.
    pub(crate) curve: NurbsCurve,
    /// The largest departure of a checked interior point, millimetres.
    pub(crate) chord_error_mm: f64,
}

/// One node of the refined chart: its parameter, its intersection point and
/// the unit tangent of the intersection, oriented along increasing parameter.
#[derive(Clone, Copy)]
struct Node {
    parameter: f64,
    point: Point3,
    tangent: Vector3,
}

/// Refine a degree-one polynomial chart onto the intersection of its
/// supports, or `None` when a point does not converge or a chart point where
/// the supports touch lies off either.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(crate) fn refine(
    chart: &CurveGeometry,
    supports: [Support<'_, '_, '_>; 2],
) -> Result<Option<RefinedChart>, CodecError> {
    let refiner = Refiner {
        supports,
        refusal: RefCell::new(None),
    };
    let refined = refine_with(&refiner, chart);
    finish(refiner, refined)
}

/// `result`, or the first refusal the refiner or a rolling-ball support met.
fn finish(
    refiner: Refiner<'_, '_>,
    result: Option<RefinedChart>,
) -> Result<Option<RefinedChart>, CodecError> {
    for support in refiner.supports {
        if let Support::Pipe(blend) | Support::Track(blend, _) = support {
            if let Some(error) = blend.take_refusal() {
                refiner.refusal.borrow_mut().get_or_insert(error);
            }
        }
    }
    match refiner.refusal.into_inner() {
        Some(error) => Err(error),
        None => Ok(result),
    }
}

/// The evaluation context and supports of one refinement, and the first
/// resource refusal an evaluation met.
struct Refiner<'a, 'ctx> {
    supports: [Support<'a, 'a, 'ctx>; 2],
    refusal: RefCell<Option<CodecError>>,
}

/// One support of a chart: an analytic surface, the pipe surface of a
/// rolling-ball blend, or the contact track a rolling ball leaves on one of
/// its supports, where the chart meets that support.
#[derive(Clone, Copy)]
pub(crate) enum Support<'a, 'g, 'ctx> {
    /// An analytic surface.
    Analytic(&'a SurfaceGeometry),
    /// An exact NURBS support evaluated with the decode budget.
    Nurbs(
        &'a cadmpeg_core::decode::DecodeContext<'ctx>,
        &'a cadmpeg_ir::geometry::nurbs::NurbsSurface,
    ),
    /// The pipe surface of a rolling ball.
    Pipe(&'a BlendGeometry<'g, 'ctx>),
    /// The contact track of a rolling ball on its support of this index.
    Track(&'a BlendGeometry<'g, 'ctx>, usize),
}

fn refine_with(refiner: &Refiner<'_, '_>, chart: &CurveGeometry) -> Option<RefinedChart> {
    let supports = refiner.supports;
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = chart else {
        return None;
    };
    if nurbs.degree() != 1 || nurbs.periodic() {
        return None;
    }
    let NurbsPoles3::Polynomial { points } = nurbs.pole_rows() else {
        return None;
    };
    if supports
        .iter()
        .any(|support| matches!(support, Support::Analytic(surface) if !analytic(surface)))
    {
        return None;
    }
    let knots = nurbs.knots().as_slice();
    if knots.len() != points.len() + 2 || points.len() < 2 {
        return None;
    }
    let mut stored = Vec::with_capacity(points.len());
    for (index, point) in points.iter().enumerate() {
        let parameter = *knots.get(index + 1)?;
        let (point, tangent) = match project(refiner, point.get()) {
            Some((point, tangent)) => (point, Some(tangent)),
            None if on_supports(refiner, point.get())? <= REFINED_CHORD_TOLERANCE_MM => {
                (point.get(), None)
            }
            None => return None,
        };
        stored.push((parameter, point, tangent));
    }
    // A closed chart stays closed: its two ends are one stored point.
    if points.first() == points.last() {
        let first = stored.first()?.1;
        stored.last_mut()?.1 = first;
    }
    let mut nodes = Vec::with_capacity(stored.len());
    for (index, &(parameter, point, tangent)) in stored.iter().enumerate() {
        let next = stored.get(index + 1);
        let previous = index.checked_sub(1).and_then(|i| stored.get(i));
        let toward = match (next, previous) {
            (Some(next), _) => next.1.vector_from(point),
            (None, Some(previous)) => point.vector_from(previous.1),
            (None, None) => return None,
        };
        let tangent = match tangent {
            Some(tangent) => tangent,
            None => {
                let neighbour = next.or(previous)?;
                arc_tangent(point, neighbour.1, neighbour.2)?
            }
        };
        let sign = if tangent.dot(toward) < 0.0 { -1.0 } else { 1.0 };
        nodes.push(Node {
            parameter,
            point,
            tangent: Vector3::new(tangent.x * sign, tangent.y * sign, tangent.z * sign),
        });
    }
    let mut refined = vec![*nodes.first()?];
    let mut chord_error_mm: f64 = 0.0;
    let last = nodes.len() - 1;
    let mut from = 0;
    while from < last {
        // The farthest stored node one piece reaches within the tolerance.
        let mut reach = None;
        for to in from + 1..=last {
            match departure(refiner, nodes[from], nodes[to]) {
                Some(Departure { error, .. }) if error <= REFINED_CHORD_TOLERANCE_MM => {
                    reach = Some((to, error));
                }
                _ => break,
            }
        }
        match reach {
            Some((to, error)) => {
                chord_error_mm = chord_error_mm.max(error);
                refined.push(nodes[to]);
                from = to;
            }
            None => {
                let (start, end) = (nodes[from], nodes[from + 1]);
                split(
                    refiner,
                    start,
                    end,
                    0,
                    None,
                    &mut refined,
                    &mut chord_error_mm,
                )?;
                from += 1;
            }
        }
        if refined.len() > MAX_REFINED_PIECES {
            return None;
        }
    }
    let curve = hermite_curve(&refined)?;
    Some(RefinedChart {
        curve,
        chord_error_mm,
    })
}

/// The Bézier control points of the cubic Hermite piece between two nodes.
/// The end derivatives have the node tangents' directions and the handle
/// length of the circular arc that turns between them.
fn piece(start: Node, end: Node) -> Option<[Point3; 4]> {
    let span = end.parameter - start.parameter;
    if !(span > 0.0 && span.is_finite()) {
        return None;
    }
    // The handle length that reproduces a circular arc between the two
    // tangents: `chord / (3·cos²(θ/4))` for turning angle `θ`.
    let turning = start.tangent.dot(end.tangent).clamp(-1.0, 1.0).acos();
    let quarter_cosine = (turning / 4.0).cos();
    let third = start.point.distance(end.point) / (3.0 * quarter_cosine * quarter_cosine);
    let offset = |point: Point3, direction: Vector3, scale: f64| {
        Point3::new(
            point.x + direction.x * scale,
            point.y + direction.y * scale,
            point.z + direction.z * scale,
        )
    };
    Some([
        start.point,
        offset(start.point, start.tangent, third),
        offset(end.point, end.tangent, -third),
        end.point,
    ])
}

fn bezier(control: &[Point3; 4], fraction: f64) -> Point3 {
    let other = 1.0 - fraction;
    let weights = [
        other * other * other,
        3.0 * other * other * fraction,
        3.0 * other * fraction * fraction,
        fraction * fraction * fraction,
    ];
    let mut point = Point3::new(0.0, 0.0, 0.0);
    for (control, weight) in control.iter().zip(weights) {
        point.x += control.x * weight;
        point.y += control.y * weight;
        point.z += control.z * weight;
    }
    point
}

/// The largest distance of a checked interior point of the piece between two
/// nodes from the intersection.
fn departure(refiner: &Refiner<'_, '_>, start: Node, end: Node) -> Option<Departure> {
    let control = piece(start, end)?;
    let mut departure: f64 = 0.0;
    let mut measured_on_supports = false;
    for fraction in CHECK_FRACTIONS {
        let sample = bezier(&control, fraction);
        let error = match project(refiner, sample) {
            Some((exact, _)) => exact.distance(sample),
            None => {
                measured_on_supports = true;
                on_supports(refiner, sample)?
            }
        };
        departure = departure.max(error);
    }
    Some(Departure {
        error: departure,
        measured_on_supports,
    })
}

/// The departure of a piece, and whether a checked point was measured
/// against the supports.
#[derive(Clone, Copy)]
struct Departure {
    error: f64,
    measured_on_supports: bool,
}

/// The larger distance of `point` from the two supports' surfaces.
fn on_supports(refiner: &Refiner<'_, '_>, point: Point3) -> Option<f64> {
    let mut distance: f64 = 0.0;
    for support in refiner.supports {
        let (foot, _) = match support {
            Support::Track(blend, _) => blend.pipe_foot(point)?,
            _ => support_foot(refiner, support, point)?,
        };
        distance = distance.max(foot.distance(point));
    }
    Some(distance)
}

/// The unit tangent at `point` of the circular arc that leaves `neighbour`
/// along `tangent`, up to sign, or the chord's direction when `tangent` is
/// absent.
fn arc_tangent(point: Point3, neighbour: Point3, tangent: Option<Vector3>) -> Option<Vector3> {
    let chord = point.vector_from(neighbour);
    let length = chord.norm();
    if !(length > 0.0 && length.is_finite()) {
        return None;
    }
    let chord = Vector3::new(chord.x / length, chord.y / length, chord.z / length);
    let Some(tangent) = tangent else {
        return Some(chord);
    };
    // The arc's end tangent is its start tangent reflected about the chord.
    let along = 2.0 * tangent.dot(chord);
    Some(Vector3::new(
        chord.x * along - tangent.x,
        chord.y * along - tangent.y,
        chord.z * along - tangent.z,
    ))
}

/// Append the nodes after `start` up to and including `end`. `parent` is the
/// departure of the piece this one halves.
fn split(
    refiner: &Refiner<'_, '_>,
    start: Node,
    end: Node,
    depth: usize,
    parent: Option<f64>,
    out: &mut Vec<Node>,
    chord_error_mm: &mut f64,
) -> Option<()> {
    let control = piece(start, end)?;
    let Departure {
        error: departure,
        measured_on_supports,
    } = departure(refiner, start, end)?;
    let stalled = measured_on_supports
        && parent.is_some_and(|parent| departure > parent * SUPPORT_SPLIT_CONVERGENCE);
    if departure <= REFINED_CHORD_TOLERANCE_MM
        || ((stalled || depth >= MAX_SUBDIVISION_DEPTH) && departure <= REFINED_CHORD_LIMIT_MM)
    {
        *chord_error_mm = chord_error_mm.max(departure);
        out.push(end);
        return Some(());
    }
    if stalled || depth >= MAX_SUBDIVISION_DEPTH || out.len() >= MAX_REFINED_PIECES {
        return None;
    }
    let (point, tangent) = match project(refiner, bezier(&control, 0.5)) {
        Some(exact) => exact,
        None => {
            let middle = bezier(&control, 0.5);
            (
                middle,
                arc_tangent(middle, start.point, Some(start.tangent))?,
            )
        }
    };
    let toward = end.point.vector_from(start.point);
    let sign = if tangent.dot(toward) < 0.0 { -1.0 } else { 1.0 };
    let middle = Node {
        parameter: start.parameter.midpoint(end.parameter),
        point,
        tangent: Vector3::new(tangent.x * sign, tangent.y * sign, tangent.z * sign),
    };
    split(
        refiner,
        start,
        middle,
        depth + 1,
        Some(departure),
        out,
        chord_error_mm,
    )?;
    split(
        refiner,
        middle,
        end,
        depth + 1,
        Some(departure),
        out,
        chord_error_mm,
    )
}

/// The cubic B-spline of consecutive Hermite pieces: each interior node is a
/// knot of multiplicity three.
fn hermite_curve(nodes: &[Node]) -> Option<NurbsCurve> {
    let first = nodes.first()?;
    let last = nodes.last()?;
    let mut knots = vec![first.parameter; 4];
    let mut poles = vec![first.point];
    for pair in nodes.windows(2) {
        let control = piece(pair[0], pair[1])?;
        poles.extend_from_slice(&control[1..]);
        if pair[1].parameter < last.parameter {
            knots.extend([pair[1].parameter; 3]);
        }
    }
    knots.extend([last.parameter; 4]);
    NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points: poles }, false).ok()
}

const fn analytic(surface: &SurfaceGeometry) -> bool {
    matches!(
        surface,
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Plane(_)
                | SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_)
        )
    )
}

/// The point of the supports' intersection nearest `point`, and the unit
/// tangent of the intersection there.
fn project(refiner: &Refiner<'_, '_>, point: Point3) -> Option<(Point3, Vector3)> {
    for support in refiner.supports {
        if let Support::Track(blend, side) = support {
            return blend.track_point(side, point);
        }
    }
    let mut current = point;
    for _ in 0..MAX_NEWTON_STEPS {
        let (a, na) = support_foot(refiner, refiner.supports[0], current)?;
        let (b, nb) = support_foot(refiner, refiner.supports[1], current)?;
        let cross = na.cross(nb);
        if cross.dot(cross) < MIN_TRANSVERSALITY {
            return None;
        }
        // The point of the tangent planes' common line nearest `current`:
        // `current + λa·na + λb·nb` with both plane equations satisfied.
        let (aa, ab, bb) = (na.dot(na), na.dot(nb), nb.dot(nb));
        let ra = na.dot(a.vector_from(current));
        let rb = nb.dot(b.vector_from(current));
        let determinant = aa * bb - ab * ab;
        let la = (ra * bb - rb * ab) / determinant;
        let lb = (rb * aa - ra * ab) / determinant;
        let next = Point3::new(
            current.x + la * na.x + lb * nb.x,
            current.y + la * na.y + lb * nb.y,
            current.z + la * na.z + lb * nb.z,
        );
        if !(next.x.is_finite() && next.y.is_finite() && next.z.is_finite()) {
            return None;
        }
        let step = next.distance(current);
        current = next;
        if step <= NEWTON_STEP_TOLERANCE_MM {
            let length = cross.norm();
            return Some((
                current,
                Vector3::new(cross.x / length, cross.y / length, cross.z / length),
            ));
        }
    }
    None
}

/// The point of `support` at or nearest `point` and its unit normal there.
fn support_foot(
    refiner: &Refiner<'_, '_>,
    support: Support<'_, '_, '_>,
    point: Point3,
) -> Option<(Point3, Vector3)> {
    match support {
        Support::Analytic(surface) => evaluate::analytic_surface_foot(surface, point),
        Support::Nurbs(ctx, surface) => {
            let result = (|| -> Result<_, CodecError> {
                let Some((uv, _)) = evaluate::nurbs_surface_parameter_and_point_near_point(
                    ctx, surface, point, None,
                )?
                else {
                    return Ok(None);
                };
                let uv = uv.get();
                let partials = cadmpeg_ir::eval::finite_or_refusal(
                    cadmpeg_ir::eval::nurbs_surface_partials(ctx, surface, uv.u, uv.v),
                )?;
                Ok(partials.and_then(|partials| {
                    let partials = partials.into_raw();
                    let normal = partials.du.cross(partials.dv);
                    let length = normal.norm();
                    (length > 0.0 && length.is_finite()).then(|| {
                        (
                            partials.point,
                            Vector3::new(normal.x / length, normal.y / length, normal.z / length),
                        )
                    })
                }))
            })();
            match result {
                Ok(value) => value,
                Err(error) => {
                    refiner.refusal.borrow_mut().get_or_insert(error);
                    None
                }
            }
        }
        Support::Pipe(blend) => blend.pipe_foot(point),
        Support::Track(..) => None,
    }
}

#[cfg(test)]
mod tests;

/// Sample each nonempty knot span against both exact supports.
pub(crate) fn support_departure(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    curve: &NurbsCurve,
    surfaces: [&SurfaceGeometry; 2],
) -> Result<Option<f64>, CodecError> {
    let supports = surfaces.map(|surface| match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => Support::Nurbs(ctx, nurbs),
        _ => Support::Analytic(surface),
    });
    let refiner = Refiner {
        supports,
        refusal: RefCell::new(None),
    };
    let mut maximum: f64 = 0.0;
    let mut resolved = true;
    for span in curve
        .knots()
        .as_slice()
        .windows(2)
        .filter(|span| span[1] > span[0])
    {
        for index in 0..=8 {
            let parameter = span[0] + (span[1] - span[0]) * f64::from(index) / 8.0;
            let Some(point) = evaluate::nurbs_curve_point(ctx, curve, parameter)? else {
                resolved = false;
                continue;
            };
            match on_supports(&refiner, point.get()) {
                Some(distance) => maximum = maximum.max(distance),
                None => resolved = false,
            }
        }
    }
    if let Some(error) = refiner.refusal.into_inner() {
        return Err(error);
    }
    Ok(resolved.then_some(maximum))
}
