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
//! A support can end: past the boundary of a B-spline surface, Newton steps on
//! the tangent plane at the boundary converge on a point that lies off the
//! surface. Such a point is no point of the intersection.
//!
//! The search for a foot with no nearby start samples a B-spline support
//! coarsely. On a ribbon that winds round an axis many times it can start on
//! another turn. A stored chart point whose foot misses it starts instead from
//! parameters of a place of the support that holds the point, found over the
//! whole surface.
//!
//! Where the supports touch, a chart point that lies on both supports within
//! the tolerance stays where it is stored and takes the tangent of the
//! circular arc through its neighbour.

use crate::xt::emitted::blend_fit::BlendGeometry;
use crate::xt::emitted::evaluate;
use std::cell::RefCell;

use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::helix_nurbs::bezier_point;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// Departure from the intersection that a refined chart admits: the linear
/// resolution (spec §7.2).
pub(crate) const REFINED_CHORD_TOLERANCE_MM: f64 =
    crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
/// Departure a piece at the split depth limit may keep; the chart's edges
/// carry it as their tolerance.
pub(crate) const REFINED_CHORD_LIMIT_MM: f64 = 1.0e-3;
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
/// Interior check fractions excluding the midpoint (evaluated first for early bailout).
const NON_MIDPOINT_CHECK_FRACTIONS: [f64; 6] = [0.125, 0.25, 0.375, 0.625, 0.75, 0.875];

/// A refined chart and the largest departure of a checked interior point
/// from the intersection.
#[derive(Clone)]
pub(crate) struct RefinedChart {
    /// The refined cubic B-spline chart.
    pub(crate) curve: NurbsCurve,
    /// The largest departure of a checked interior point, millimetres.
    pub(crate) chord_error_mm: f64,
    /// The parameter of each stored point that lies off the intersection by
    /// more than [`REFINED_CHORD_TOLERANCE_MM`], and its distance from the
    /// refined chart, millimetres.
    pub(crate) left_points: Vec<(f64, f64)>,
}

impl RefinedChart {
    /// The largest distance of a stored point with a parameter in `range` from
    /// the refined chart. It is zero where each lies on the intersection.
    ///
    /// The stored points are on the native curve, so a larger distance shows
    /// that a decoded support is not the native one there.
    pub(crate) fn departure_from_stored(&self, range: [f64; 2]) -> f64 {
        let [low, high] = [range[0].min(range[1]), range[0].max(range[1])];
        self.left_points
            .iter()
            .filter(|(parameter, _)| (low..=high).contains(parameter))
            .fold(0.0, |largest, (_, distance)| largest.max(*distance))
    }
}

/// One node of the refined chart: its parameter, its intersection point and
/// the unit tangent of the intersection, oriented along increasing parameter.
#[derive(Clone, Copy)]
struct Node {
    parameter: f64,
    point: Point3,
    tangent: Vector3,
}

/// Cached support-foot evaluation at `points[0]` captured while checking
/// [`stored_on_supports_with_feet`], allowing [`refine_with_feet`] to skip
/// repeating global surface-foot searches at `(points[0], iter = 0)`.
#[derive(Clone, Copy, Default)]
pub(crate) struct InitialSupportFeet {
    slots: [Option<InitialFoot>; 2],
}

#[derive(Clone, Copy)]
struct InitialFoot {
    foot: Point3,
    normal: Vector3,
    seed: Option<Point2>,
    span_hint: Option<[usize; 2]>,
}

/// Refine a degree-one polynomial chart onto the intersection of its
/// supports, or `None` when a point does not converge or a chart point where
/// the supports touch lies off either.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
#[cfg(test)]
pub(crate) fn refine(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    chart: &CurveGeometry,
    supports: [Support<'_, '_, '_>; 2],
) -> Result<Option<RefinedChart>, CodecError> {
    refine_with_feet(ctx, chart, supports, InitialSupportFeet::default())
}

/// Refine a degree-one polynomial chart reusing any `points[0]` analytic
/// support-foot evaluations captured by [`stored_on_supports_with_feet`].
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(crate) fn refine_with_feet(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    chart: &CurveGeometry,
    supports: [Support<'_, '_, '_>; 2],
    first_feet: InitialSupportFeet,
) -> Result<Option<RefinedChart>, CodecError> {
    let refiner = Refiner {
        ctx,
        supports,
        hoisted_feet: hoist_feet(supports),
        seeds: RefCell::new([None, None]),
        span_hints: RefCell::new([None, None]),
        refusal: RefCell::new(None),
    };
    let refined = refine_with(&refiner, chart, first_feet);
    finish(refiner, refined)
}

/// Whether every stored point and chord sample of a degree-one `chart` already
/// lies within [`REFINED_CHORD_TOLERANCE_MM`] of both `supports`.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
/// Whether every stored point and chord sample of a degree-one `chart` already
/// lies within [`REFINED_CHORD_TOLERANCE_MM`] of both `supports`, returning
/// any analytic support-foot state resolved at `points[0]` for reuse by
/// [`refine_with_feet`].
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(crate) fn stored_on_supports_with_feet(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    nurbs: &NurbsCurve,
    supports: [Support<'_, '_, '_>; 2],
) -> Result<(bool, InitialSupportFeet), CodecError> {
    if nurbs.degree() != 1 || nurbs.periodic() {
        return Ok((false, InitialSupportFeet::default()));
    }
    let NurbsPoles3::Polynomial { points } = nurbs.pole_rows() else {
        return Ok((false, InitialSupportFeet::default()));
    };
    if points.len() < 2
        || supports
            .iter()
            .any(|support| matches!(support, Support::Analytic(surface) if !supported(surface)))
    {
        return Ok((false, InitialSupportFeet::default()));
    }
    let refiner = Refiner {
        ctx,
        supports,
        hoisted_feet: hoist_feet(supports),
        seeds: RefCell::new([None, None]),
        span_hints: RefCell::new([None, None]),
        refusal: RefCell::new(None),
    };
    let mut first_feet = InitialSupportFeet::default();
    let within = (|| -> Option<bool> {
        if !first_point_within_supports(&refiner, points[0].get(), &mut first_feet)? {
            return Some(false);
        }
        // Check segment midpoints first: any curved segment rejects immediately
        // without evaluating the remaining points and interior samples.
        for pair in points.windows(2) {
            let (a, b) = (pair[0].get(), pair[1].get());
            let midpoint = Point3::new(
                a.x + (b.x - a.x) * 0.5,
                a.y + (b.y - a.y) * 0.5,
                a.z + (b.z - a.z) * 0.5,
            );
            if !point_within_supports(&refiner, midpoint, REFINED_CHORD_TOLERANCE_MM)? {
                return Some(false);
            }
            for fraction in NON_MIDPOINT_CHECK_FRACTIONS {
                let sample = Point3::new(
                    a.x + (b.x - a.x) * fraction,
                    a.y + (b.y - a.y) * fraction,
                    a.z + (b.z - a.z) * fraction,
                );
                if !point_within_supports(&refiner, sample, REFINED_CHORD_TOLERANCE_MM)? {
                    return Some(false);
                }
            }
            if !point_within_supports(&refiner, b, REFINED_CHORD_TOLERANCE_MM)? {
                return Some(false);
            }
        }
        Some(true)
    })();
    Ok((finish(refiner, within)?.unwrap_or(false), first_feet))
}

/// `result`, or the first refusal the refiner or a rolling-ball support met.
fn finish<T>(refiner: Refiner<'_, '_>, result: Option<T>) -> Result<Option<T>, CodecError> {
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
    ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
    supports: [Support<'a, 'a, 'ctx>; 2],
    hoisted_feet: [Option<evaluate::HoistedFoot>; 2],
    seeds: RefCell<[Option<Point2>; 2]>,
    span_hints: RefCell<[Option<[usize; 2]>; 2]>,
    refusal: RefCell<Option<CodecError>>,
}

fn hoist_feet(supports: [Support<'_, '_, '_>; 2]) -> [Option<evaluate::HoistedFoot>; 2] {
    supports.map(|support| match support {
        Support::Analytic(surface) => evaluate::HoistedFoot::new(surface),
        Support::Pipe(_) | Support::Track(..) => None,
    })
}

/// One support of a chart: an analytic surface, the pipe surface of a
/// rolling-ball blend, or the contact track a rolling ball leaves on one of
/// its supports, where the chart meets that support.
#[derive(Clone, Copy)]
pub(crate) enum Support<'a, 'g, 'ctx> {
    /// An analytic surface.
    Analytic(&'a SurfaceGeometry),
    /// The pipe surface of a rolling ball.
    Pipe(&'a BlendGeometry<'g, 'ctx>),
    /// The contact track of a rolling ball on its support of this index.
    Track(&'a BlendGeometry<'g, 'ctx>, usize),
}

fn refine_with(
    refiner: &Refiner<'_, '_>,
    chart: &CurveGeometry,
    first_feet: InitialSupportFeet,
) -> Option<RefinedChart> {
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
        .any(|support| matches!(support, Support::Analytic(surface) if !supported(surface)))
    {
        return None;
    }
    let knots = nurbs.knots().as_slice();
    if knots.len() != points.len() + 2 || points.len() < 2 {
        return None;
    }
    let mut stored = Vec::with_capacity(points.len());
    let mut stored_seeds = Vec::with_capacity(points.len());
    let mut left_points = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let parameter = *knots.get(index + 1)?;
        let before = (*refiner.seeds.borrow(), *refiner.span_hints.borrow());
        let mut projected = if index == 0 {
            project_with_initial_feet(refiner, point.get(), first_feet)
        } else {
            project(refiner, point.get())
        };
        // A foot on another turn of a support leaves the steps without a
        // point, or takes them away from the stored point.
        if projected
            .is_none_or(|(found, _)| found.distance(point.get()) > REFINED_CHORD_TOLERANCE_MM)
        {
            let after = (*refiner.seeds.borrow(), *refiner.span_hints.borrow());
            *refiner.seeds.borrow_mut() = before.0;
            *refiner.span_hints.borrow_mut() = before.1;
            if seed_on_supports(refiner, point.get()) {
                projected = project(refiner, point.get());
            } else {
                *refiner.seeds.borrow_mut() = after.0;
                *refiner.span_hints.borrow_mut() = after.1;
            }
        }
        let stored_point = point.get();
        let (point, tangent) = match projected {
            Some((point, tangent)) => (point, Some(tangent)),
            None if point_within_supports(refiner, point.get(), REFINED_CHORD_TOLERANCE_MM)? => {
                (point.get(), None)
            }
            None => return None,
        };
        let distance = stored_point.distance(point);
        if distance > REFINED_CHORD_TOLERANCE_MM {
            left_points.push((parameter, distance));
        }
        stored.push((parameter, point, tangent));
        stored_seeds.push(*refiner.seeds.borrow());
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
        let mut first_departure = None;
        for to in from + 1..=last {
            *refiner.seeds.borrow_mut() = stored_seeds[from];
            if to == from + 1 {
                let Some(dep) = departure(refiner, nodes[from], nodes[to], None) else {
                    break;
                };
                if dep.error <= REFINED_CHORD_TOLERANCE_MM {
                    reach = Some((to, dep.error));
                } else {
                    first_departure = Some(dep);
                    break;
                }
            } else {
                match departure(
                    refiner,
                    nodes[from],
                    nodes[to],
                    Some(REFINED_CHORD_TOLERANCE_MM),
                ) {
                    Some(Departure { error, .. }) if error <= REFINED_CHORD_TOLERANCE_MM => {
                        reach = Some((to, error));
                    }
                    _ => break,
                }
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
                    &SplitSpan {
                        start,
                        start_seed: stored_seeds[from],
                        end,
                        depth: 0,
                        parent: None,
                        known: first_departure,
                    },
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
        left_points,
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

/// The largest distance of a checked interior point of the piece between two
/// nodes from the intersection. When `abort_above` is `Some(limit)`, returns
/// early as soon as any checked point exceeds `limit`.
fn departure(
    refiner: &Refiner<'_, '_>,
    start: Node,
    end: Node,
    abort_above: Option<f64>,
) -> Option<Departure> {
    let control = piece(start, end)?;
    let mut departure: f64 = 0.0;
    let mut measured_on_supports = false;
    let mut midpoint = None;
    let mut midpoint_seed = None;
    for fraction in CHECK_FRACTIONS {
        let sample = bezier_point(&control, fraction);
        let error = match project(refiner, sample) {
            Some(exact) => {
                if fraction == 0.5 {
                    midpoint = Some(exact);
                    midpoint_seed = Some(*refiner.seeds.borrow());
                }
                exact.0.distance(sample)
            }
            None => {
                measured_on_supports = true;
                on_supports(refiner, sample)?
            }
        };
        departure = departure.max(error);
        if abort_above.is_some_and(|limit| departure > limit) {
            return Some(Departure {
                error: departure,
                measured_on_supports,
                midpoint,
                midpoint_seed,
            });
        }
    }
    Some(Departure {
        error: departure,
        measured_on_supports,
        midpoint,
        midpoint_seed,
    })
}

/// The departure of a piece, whether a checked point was measured against
/// the supports, and the projected midpoint if computed.
#[derive(Clone, Copy)]
struct Departure {
    error: f64,
    measured_on_supports: bool,
    midpoint: Option<(Point3, Vector3)>,
    midpoint_seed: Option<[Option<Point2>; 2]>,
}

/// Whether `points[0]` lies within [`REFINED_CHORD_TOLERANCE_MM`] of both
/// supports, capturing any analytic NURBS support feet for reuse.
fn first_point_within_supports(
    refiner: &Refiner<'_, '_>,
    point: Point3,
    first_feet: &mut InitialSupportFeet,
) -> Option<bool> {
    seed_on_supports(refiner, point);
    for (slot, support) in refiner.supports.into_iter().enumerate() {
        let (foot, normal) = match support {
            Support::Analytic(_) | Support::Pipe(_) => support_foot(refiner, slot, support, point)?,
            Support::Track(blend, _) => blend.pipe_foot(point)?,
        };
        if matches!(
            support,
            Support::Analytic(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)))
        ) {
            first_feet.slots[slot] = Some(InitialFoot {
                foot,
                normal,
                seed: refiner.seeds.borrow()[slot],
                span_hint: refiner.span_hints.borrow()[slot],
            });
        }
        if foot.distance(point) > REFINED_CHORD_TOLERANCE_MM {
            return Some(false);
        }
    }
    Some(true)
}

/// Start each B-spline support whose foot of `point` misses it from the
/// parameters of a place of that surface within the linear resolution of
/// `point`, and report whether any support got such a start. A support with no
/// such place, and a support whose foot already holds `point`, keep their
/// starts.
fn seed_on_supports(refiner: &Refiner<'_, '_>, point: Point3) -> bool {
    let mut seeded = false;
    for (slot, support) in refiner.supports.into_iter().enumerate() {
        let Support::Analytic(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))) =
            support
        else {
            continue;
        };
        let seed = refiner.seeds.borrow()[slot];
        let span_hint = refiner.span_hints.borrow()[slot];
        let holds = support_foot(refiner, slot, support, point)
            .is_some_and(|(foot, _)| foot.distance(point) <= REFINED_CHORD_TOLERANCE_MM);
        refiner.seeds.borrow_mut()[slot] = seed;
        refiner.span_hints.borrow_mut()[slot] = span_hint;
        if holds {
            continue;
        }
        match cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
            refiner.ctx,
            nurbs,
            point,
            seed,
            REFINED_CHORD_TOLERANCE_MM,
        ) {
            Ok(Some(uv)) => {
                refiner.seeds.borrow_mut()[slot] = Some(uv.get());
                refiner.span_hints.borrow_mut()[slot] = None;
                seeded = true;
            }
            Ok(None) => {}
            Err(limit) => {
                refiner
                    .refusal
                    .borrow_mut()
                    .get_or_insert_with(|| limit.into());
            }
        }
    }
    seeded
}

/// Whether `point` lies within `tolerance` of both supports.
fn point_within_supports(refiner: &Refiner<'_, '_>, point: Point3, tolerance: f64) -> Option<bool> {
    for (slot, support) in refiner.supports.into_iter().enumerate() {
        let (foot, _) = match support {
            Support::Analytic(_) | Support::Pipe(_) => support_foot(refiner, slot, support, point)?,
            Support::Track(blend, _) => blend.pipe_foot(point)?,
        };
        if foot.distance(point) > tolerance {
            return Some(false);
        }
    }
    Some(true)
}

/// The larger distance of `point` from the two supports' surfaces.
fn on_supports(refiner: &Refiner<'_, '_>, point: Point3) -> Option<f64> {
    let mut distance: f64 = 0.0;
    for (slot, support) in refiner.supports.into_iter().enumerate() {
        let (foot, _) = match support {
            Support::Analytic(_) | Support::Pipe(_) => support_foot(refiner, slot, support, point)?,
            Support::Track(blend, _) => blend.pipe_foot(point)?,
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

/// Inputs describing one span to subdivide in `split`.
#[derive(Clone, Copy)]
struct SplitSpan {
    start: Node,
    start_seed: [Option<Point2>; 2],
    end: Node,
    depth: usize,
    parent: Option<f64>,
    known: Option<Departure>,
}

/// Append the nodes after `span.start` up to and including `span.end`.
fn split(
    refiner: &Refiner<'_, '_>,
    span: &SplitSpan,
    out: &mut Vec<Node>,
    chord_error_mm: &mut f64,
) -> Option<()> {
    let SplitSpan {
        start,
        start_seed,
        end,
        depth,
        parent,
        known,
    } = *span;
    let control = piece(start, end)?;
    let Departure {
        error: departure,
        measured_on_supports,
        midpoint,
        midpoint_seed,
    } = match known {
        Some(known) => known,
        None => {
            *refiner.seeds.borrow_mut() = start_seed;
            departure(refiner, start, end, None)?
        }
    };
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
    let (point, tangent, mid_seed) = match midpoint {
        Some((point, tangent)) => (point, tangent, midpoint_seed.unwrap_or(start_seed)),
        None => {
            *refiner.seeds.borrow_mut() = start_seed;
            let (point, tangent) = match project(refiner, bezier_point(&control, 0.5)) {
                Some(exact) => exact,
                None => {
                    let middle = bezier_point(&control, 0.5);
                    (
                        middle,
                        arc_tangent(middle, start.point, Some(start.tangent))?,
                    )
                }
            };
            (point, tangent, *refiner.seeds.borrow())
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
        &SplitSpan {
            start,
            start_seed,
            end: middle,
            depth: depth + 1,
            parent: Some(departure),
            known: None,
        },
        out,
        chord_error_mm,
    )?;
    split(
        refiner,
        &SplitSpan {
            start: middle,
            start_seed: mid_seed,
            end,
            depth: depth + 1,
            parent: Some(departure),
            known: None,
        },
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

const fn supported(surface: &SurfaceGeometry) -> bool {
    matches!(
        surface,
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Plane(_)
                | SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_)
                | SolvedSurfaceGeometry::Nurbs(_)
        )
    )
}

/// The point of the supports' intersection nearest `point`, and the unit
/// tangent of the intersection there, or `None` when the steps do not converge
/// or converge farther than [`REFINED_CHORD_TOLERANCE_MM`] from a support.
fn project(refiner: &Refiner<'_, '_>, point: Point3) -> Option<(Point3, Vector3)> {
    project_with_initial_feet(refiner, point, InitialSupportFeet::default())
}

fn project_with_initial_feet(
    refiner: &Refiner<'_, '_>,
    point: Point3,
    first_feet: InitialSupportFeet,
) -> Option<(Point3, Vector3)> {
    for support in refiner.supports {
        if let Support::Track(blend, side) = support {
            return blend.track_point(side, point);
        }
    }
    let mut current = point;
    for iter in 0..MAX_NEWTON_STEPS {
        let foot_for = |slot: usize| {
            if iter == 0 {
                if let Some(initial) = first_feet.slots[slot] {
                    refiner.seeds.borrow_mut()[slot] = initial.seed;
                    refiner.span_hints.borrow_mut()[slot] = initial.span_hint;
                    return Some((initial.foot, initial.normal));
                }
            }
            support_foot(refiner, slot, refiner.supports[slot], current)
        };
        let (a, na) = foot_for(0)?;
        let (b, nb) = foot_for(1)?;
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
            // Both tangent planes hold `current`, but a support that ends short
            // of it does not.
            if [a, b]
                .iter()
                .any(|foot| foot.distance(current) > REFINED_CHORD_TOLERANCE_MM)
            {
                return None;
            }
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
    slot: usize,
    support: Support<'_, '_, '_>,
    point: Point3,
) -> Option<(Point3, Vector3)> {
    match support {
        Support::Analytic(surface) => {
            if let Some(foot) = refiner.hoisted_feet[slot]
                .as_ref()
                .and_then(|hoisted| hoisted.foot(surface, point))
            {
                return Some(foot);
            }
            let seed = refiner.seeds.borrow()[slot];
            let mut span_hint = refiner.span_hints.borrow()[slot];
            let outcome = evaluate::nurbs_surface_foot_seeded_hinted(
                refiner.ctx,
                surface,
                point,
                seed,
                &mut span_hint,
            );
            refiner.span_hints.borrow_mut()[slot] = span_hint;
            match outcome {
                Ok(Some((foot, normal, uv))) => {
                    refiner.seeds.borrow_mut()[slot] = Some(uv);
                    Some((foot, normal))
                }
                Ok(None) => None,
                Err(limit) => {
                    refiner.refusal.borrow_mut().get_or_insert(limit);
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
