// SPDX-License-Identifier: Apache-2.0
//! A B-spline cache for a constant-radius rolling-ball blend that
//! `blend_surface::solve` does not solve: a support pair, a nested blend, or a
//! polyline spine chart (`parasolid.md` §6.5). Sections are exact rational arcs
//! about the solved ball centre, joined along the spine by cubic Hermite
//! pieces within [`BLEND_FIT_TOLERANCE_MM`].

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{bezier::value, NurbsSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::Point3;

use super::blend_patches::{build_surface, spline_closes, BlendPatch, SectionPoles, SpineExtent};
use super::replay_solves::{CompactInputKey, KeySink};
use crate::xt::flight::{lock, Claim, Flights, Landing};

/// Departure of a fitted section from the exact section: the linear
/// resolution, 1e-8 m.
const BLEND_FIT_TOLERANCE_MM: f64 = 1.0e-5;
/// Departure a span at [`MAX_SPLIT_DEPTH`] may keep.
const BLEND_FIT_LIMIT_MM: f64 = 1.0e-3;
/// Spans the fit starts from, shared among the pieces of a polyline chart.
const SEED_SPANS: usize = 4;
/// Midpoint splits allowed below one seed span.
// resource-cap: MAX_SPLIT_DEPTH = 4
const MAX_SPLIT_DEPTH: usize = 12;
/// Spans a fitted cache may hold.
// resource-cap: MAX_SPANS = 4
const MAX_SPANS: usize = 1 << 10;
/// Relative step of the central difference along the spine.
const DIFFERENCE_STEP_FRACTION: f64 = 1.0e-4;
/// Section parameters at which a span's departure is checked.
const CHECK_FRACTIONS: [f64; 3] = [0.25, 0.5, 0.75];
/// Allowed departure of a contact from the ball's radius, relative to it.
const CONTACT_RADIUS_RELATIVE: f64 = 1.0e-6;
/// The turn in which [`BlendGeometry::spine_parameter`] states the parameters
/// of a circular or elliptic spine.
const ANGLE_TURN: [f64; 2] = [-std::f64::consts::PI, std::f64::consts::PI];
/// Smallest `π − θ` of a section arc; a half-turn section has no minor arc.
const MIN_HALF_TURN_GAP: f64 = 1.0e-6;
/// Samples per span when a vertex is inverted onto a NURBS spine.
const SPINE_SAMPLES: usize = 64;
/// Golden-section steps when a vertex is inverted onto a NURBS spine.
const SPINE_SECTION_STEPS: usize = 40;
/// Samples of the local window around the last inverted spine parameter.
const LOCAL_SPINE_SAMPLES: usize = 16;
/// Bytes of exact spine solves one body's carriers hold for later builds.
const SOLVED_SPINE_BYTES: u64 = 16 * 1024 * 1024;

/// The fitted cache of one blend.
#[derive(Clone)]
pub(crate) struct BlendFit {
    pub(crate) surface: NurbsSurface,
    /// Largest departure from the exact sections the fit accepted, and no
    /// less than [`BLEND_FIT_TOLERANCE_MM`].
    pub(crate) fit_tolerance: f64,
}

/// Why a rolling ball has no fitted cache: the first failure of the fit.
#[derive(Clone, Copy, Debug)]
pub(crate) enum FitFailure {
    /// A side is neither an analytic or NURBS surface, an analytic support
    /// pair, nor a rolling ball.
    Unsupported,
    /// The face's vertices do not invert onto the spine.
    SpineInterval,
    /// A side has no foot near the ball centre at a spine parameter.
    Foot { side: usize, s: f64 },
    /// The ball centre does not solve at a spine parameter.
    Center { s: f64 },
    /// The ball does not touch a side at its radius.
    Contact { side: usize, s: f64 },
    /// The section is a half turn, which has no minor arc.
    HalfTurn { s: f64 },
    /// No fit within the split depth or the span count.
    SpanLimit,
    /// The fitted sections form no surface.
    Surface,
}

impl std::fmt::Display for FitFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str(
                "a support is not an analytic or NURBS surface, a support pair or a rolling ball",
            ),
            Self::SpineInterval => f.write_str("the face's vertices do not invert onto the spine"),
            Self::Foot { side, s } => write!(
                f,
                "support {side} has no foot near the ball centre at spine parameter {s}"
            ),
            Self::Center { s } => write!(f, "no ball centre solves at spine parameter {s}"),
            Self::Contact { side, s } => write!(
                f,
                "the ball at spine parameter {s} does not touch support {side} at its radius"
            ),
            Self::HalfTurn { s } => write!(f, "the section at spine parameter {s} is a half turn"),
            Self::SpanLimit => f.write_str("no fit within the span limit"),
            Self::Surface => f.write_str("the fitted sections form no surface"),
        }
    }
}

/// A fitted section: its spine parameter, its poles and their derivatives
/// along the spine.
type Node = (f64, SectionPoles, SectionPoles);

/// The points of a blend face that give the stretch of spine to fit.
#[derive(Clone, Copy)]
pub(crate) struct FacePoints<'a> {
    pub(crate) vertices: &'a [Point3],
    /// The vertices and the samples of the edges.
    pub(crate) boundary: &'a [Point3],
}

/// A solved exact spine, keyed by the indices of its side candidates.
type ExactSpineEntry = ((usize, usize), Option<Arc<ExactSpine>>);

/// A solved exact track: `(members[0], members[1], side)` and its track
/// spline.
type ExactTrackEntry = ((usize, usize, usize), Option<Arc<ExactSpine>>);

/// Seeded `(u, v)` parameter and span hint for a NURBS support surface in
/// [`BlendGeometry`].
type NurbsSeedEntry = (
    *const cadmpeg_ir::geometry::nurbs::NurbsSurface,
    cadmpeg_ir::math::Point2,
    Option<[usize; 2]>,
);

/// A constant-radius rolling ball: its spine, the candidate support
/// surfaces of each side (one surface, or the two members of a support
/// pair), and its radius.
pub(crate) struct BlendGeometry<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    spine: &'a CurveGeometry,
    sides: [Vec<Side<'a, 'ctx>>; 2],
    surface_feet: [Vec<Option<super::evaluate::HoistedFoot>>; 2],
    radius: f64,
    refusal: RefCell<Option<CodecError>>,
    /// Centre solves spent, against [`MAX_CENTER_SOLVES`].
    center_solves: Cell<usize>,
    /// Fallback centre solves spent outside cached exact spines.
    fallback_solves: Cell<usize>,
    /// The spine parameter of the last point inverted, which seeds the next.
    last_parameter: RefCell<Option<f64>>,
    /// The surface parameters of the last foot on each NURBS support surface.
    nurbs_seeds: RefCell<Vec<NurbsSeedEntry>>,
    /// The exact spine of each choice of side candidates, once solved over a
    /// stored spine chart.
    exact_spines: RefCell<Vec<ExactSpineEntry>>,
    /// The exact contact track of `(members[0], members[1], side)`.
    exact_tracks: RefCell<Vec<ExactTrackEntry>>,
    /// The exact spines every build of a blend over the same carriers shares.
    solved_spines: &'a SolvedSpines,
    /// The stored spine's points and parameters when it is a polyline.
    polyline: Option<SpinePolyline>,
    /// Whether the spine is a spline that ends where it starts.
    closed_spline: bool,
    /// The first failure of the current fit.
    failure: Cell<Option<FitFailure>>,
    /// The side whose foot the last centre solve did not find.
    foot_miss: Cell<Option<usize>>,
}

/// A stored spine chart that is a polyline: one polynomial degree-one piece
/// between each two consecutive points, at increasing parameters.
struct SpinePolyline {
    parameters: Vec<f64>,
    points: Vec<Point3>,
}

impl SpinePolyline {
    /// The polyline of a clamped, polynomial, degree-one spine chart.
    fn of(spine: &CurveGeometry) -> Option<Self> {
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = spine else {
            return None;
        };
        let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = nurbs.pole_rows()
        else {
            return None;
        };
        let knots = nurbs.knots().as_slice();
        if nurbs.degree() != 1 || nurbs.periodic() || knots.len() != points.len() + 2 {
            return None;
        }
        let parameters = knots.get(1..=points.len())?.to_vec();
        if parameters.windows(2).any(|pair| pair[0] > pair[1]) {
            return None;
        }
        Some(Self {
            parameters,
            points: points.iter().map(|point| point.get()).collect(),
        })
    }

    /// The point at `s`, or `None` outside the parameters.
    fn point(&self, s: f64) -> Option<Point3> {
        let (&lower, &upper) = (self.parameters.first()?, self.parameters.last()?);
        if !(lower..=upper).contains(&s) {
            return None;
        }
        let index = self
            .parameters
            .partition_point(|parameter| *parameter <= s)
            .clamp(1, self.parameters.len().max(2) - 1)
            - 1;
        let (from, to) = (
            *self.parameters.get(index)?,
            *self.parameters.get(index + 1)?,
        );
        let (start, end) = (*self.points.get(index)?, *self.points.get(index + 1)?);
        let span = to - from;
        if !(span > 0.0 && span.is_finite()) {
            return Some(end);
        }
        let fraction = (s - from) / span;
        Some(Point3::new(
            start.x + (end.x - start.x) * fraction,
            start.y + (end.y - start.y) * fraction,
            start.z + (end.z - start.z) * fraction,
        ))
    }

    /// Closed-form piecewise-linear projection of `point` onto the polyline
    /// (restricted to `window` when provided), using squared distance with
    /// zero binary searches or `portable_hypot`.
    fn nearest_parameter_in(&self, point: Point3, window: Option<[f64; 2]>) -> Option<(f64, f64)> {
        if self.points.len() < 2 || self.parameters.len() != self.points.len() {
            return None;
        }
        let mut best_dist_sq = f64::INFINITY;
        let mut best_param = *self.parameters.first()?;
        for index in 0..(self.points.len() - 1) {
            let from = self.parameters[index];
            let to = self.parameters[index + 1];
            let (t_lo, t_hi, span) = if let Some([w_lo, w_hi]) = window {
                if to < w_lo || from > w_hi {
                    continue;
                }
                let span = to - from;
                if span > 0.0 && span.is_finite() {
                    (
                        ((w_lo - from) / span).clamp(0.0, 1.0),
                        ((w_hi - from) / span).clamp(0.0, 1.0),
                        span,
                    )
                } else {
                    (0.0, 0.0, span)
                }
            } else {
                (0.0, 1.0, to - from)
            };
            let start = self.points[index];
            let end = self.points[index + 1];
            let dx = end.x - start.x;
            let dy = end.y - start.y;
            let dz = end.z - start.z;
            let len_sq = dx * dx + dy * dy + dz * dz;
            let frac = if span > 0.0 && span.is_finite() && len_sq > 0.0 && len_sq.is_finite() {
                let proj =
                    (point.x - start.x) * dx + (point.y - start.y) * dy + (point.z - start.z) * dz;
                (proj / len_sq).clamp(t_lo, t_hi)
            } else {
                t_lo
            };
            let cx = start.x + dx * frac - point.x;
            let cy = start.y + dy * frac - point.y;
            let cz = start.z + dz * frac - point.z;
            let dist_sq = cx * cx + cy * cy + cz * cz;
            if dist_sq < best_dist_sq {
                best_dist_sq = dist_sq;
                best_param = if span > 0.0 && span.is_finite() {
                    from + span * frac
                } else {
                    from
                };
            }
        }
        best_dist_sq
            .is_finite()
            .then_some((best_param, best_dist_sq))
    }

    fn nearest_parameter(&self, point: Point3) -> Option<f64> {
        self.nearest_parameter_in(point, None)
            .map(|(param, _)| param)
    }
}

/// One of the points at equal steps on a knot span of a spline spine.
struct SplineSample {
    parameter: f64,
    /// The parameter step to the samples beside it.
    step: f64,
    point: Point3,
}

/// The squared distance of two points in plain floating-point steps, for the
/// comparisons of a search.
fn gap_squared(first: Point3, second: Point3) -> f64 {
    let dx = first.x - second.x;
    let dy = first.y - second.y;
    let dz = first.z - second.z;
    dx * dx + dy * dy + dz * dz
}

/// One exact ball center at a spine parameter, with the derivative of the
/// centers arriving at it and leaving it. The two differ at an interior knot
/// of a degree-one spine chart, where the chart turns and the centers solved
/// from it turn with it.
type SpineNode = (f64, Point3, [cadmpeg_ir::math::Vector3; 2]);

/// An exact spine: runs of cubic Hermite pieces through exact ball centers
/// at increasing spine parameters, with the centers' derivatives. A run ends
/// where the centers stop solving, and the next starts where they solve
/// again.
enum ExactSpineSample {
    Missing,
    Uncovered,
    Point(Point3),
}

struct ExactSpine {
    runs: Vec<Vec<SpineNode>>,
}

impl ExactSpine {
    fn point(&self, s: f64) -> Option<Point3> {
        self.runs.iter().find_map(|run| hermite_spine_point(run, s))
    }
}

/// The exact spines solved over one body's carriers, by the content of the
/// stored spine, the radius and the side candidates. A blend's rolling ball is
/// built again for each chart and face it supports, and each build solves the
/// same spine of the same candidates.
///
/// A blend side's foot starts from the spine parameter its last inversion
/// left, so a spine over a blend side is shared only from blend sides that
/// no solve has used yet, and a reuse leaves in them what the solve left.
///
/// The held solves stay within [`SOLVED_SPINE_BYTES`]; a solve past it is not
/// held, and a later build solves that spine again.
#[derive(Default)]
pub(crate) struct SolvedSpines {
    held: Mutex<HeldSpines>,
}

#[derive(Default)]
struct HeldSpines {
    spines: HashMap<CompactInputKey, Arc<SolvedSpine>, FastBuildHasher>,
    running: Flights<CompactInputKey, Arc<SolvedSpine>>,
    bytes: u64,
}

impl SolvedSpines {
    /// Hold `solved` under `key` when the held solves then stay within
    /// [`SOLVED_SPINE_BYTES`].
    fn insert(&self, key: CompactInputKey, solved: &Arc<SolvedSpine>) {
        let mut held_spines = self.lock();
        if held_spines.spines.contains_key(&key) {
            return;
        }
        let Some(entry_bytes) = solved.bytes() else {
            return;
        };
        let Some(bytes) = held_spines
            .bytes
            .checked_add(entry_bytes)
            .filter(|bytes| *bytes <= SOLVED_SPINE_BYTES)
        else {
            return;
        };
        held_spines.spines.insert(key, Arc::clone(solved));
        held_spines.bytes = bytes;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HeldSpines> {
        lock(&self.held)
    }
}

/// One exact spine solve and what it left in the blend that ran it: the
/// resource operations it recorded, the centre solves it spent, the side
/// whose foot its last centre solve did not find, and the state of each
/// blend among the side candidates in the order [`side_blends`] gives.
struct SolvedSpine {
    spine: Option<Arc<ExactSpine>>,
    trace: DecodeTrace,
    center_solves: usize,
    foot_miss: Option<usize>,
    side_blends: Vec<BlendState>,
}

impl SolvedSpine {
    /// The bytes an entry holds, counting each exact spine it
    /// shares with a blend as its own.
    fn bytes(&self) -> Option<u64> {
        let mut bytes = u64_from_index(std::mem::size_of::<(CompactInputKey, Self)>())
            .checked_add(self.trace.retained_bytes_estimate())?
            .checked_add(exact_spine_bytes(self.spine.as_deref())?)?
            .checked_add(u64_from_index(
                self.side_blends
                    .capacity()
                    .checked_mul(std::mem::size_of::<BlendState>())?,
            ))?;
        for state in &self.side_blends {
            bytes = bytes.checked_add(u64_from_index(
                state
                    .exact_spines
                    .capacity()
                    .checked_mul(std::mem::size_of::<ExactSpineEntry>())?,
            ))?;
            for (_, spine) in &state.exact_spines {
                bytes = bytes.checked_add(exact_spine_bytes(spine.as_deref())?)?;
            }
        }
        Some(bytes)
    }
}

/// The heap bytes of an exact spine behind its `Rc`.
fn exact_spine_bytes(spine: Option<&ExactSpine>) -> Option<u64> {
    let Some(spine) = spine else {
        return Some(0);
    };
    let mut bytes = std::mem::size_of::<ExactSpine>().checked_add(
        spine
            .runs
            .capacity()
            .checked_mul(std::mem::size_of::<Vec<SpineNode>>())?,
    )?;
    for run in &spine.runs {
        bytes = bytes.checked_add(
            run.capacity()
                .checked_mul(std::mem::size_of::<SpineNode>())?,
        )?;
    }
    Some(u64_from_index(bytes))
}

/// What solves leave in a blend: everything [`BlendGeometry::write_key`]
/// requires unused, but the refusal, which a shared solve leaves unset.
struct BlendState {
    center_solves: usize,
    last_parameter: Option<f64>,
    exact_spines: Vec<ExactSpineEntry>,
    failure: Option<FitFailure>,
    foot_miss: Option<usize>,
}

impl BlendState {
    /// The state of `blend`, or `None` when it holds a refusal.
    fn of(blend: &BlendGeometry<'_, '_>) -> Option<Self> {
        blend.refusal.borrow().is_none().then(|| Self {
            center_solves: blend.center_solves.get(),
            last_parameter: *blend.last_parameter.borrow(),
            exact_spines: blend.exact_spines.borrow().clone(),
            failure: blend.failure.get(),
            foot_miss: blend.foot_miss.get(),
        })
    }

    fn restore(&self, blend: &BlendGeometry<'_, '_>) {
        blend.center_solves.set(self.center_solves);
        *blend.last_parameter.borrow_mut() = self.last_parameter;
        blend
            .exact_spines
            .borrow_mut()
            .clone_from(&self.exact_spines);
        blend.failure.set(self.failure);
        blend.foot_miss.set(self.foot_miss);
    }
}

/// The blends among `members` and their candidates, each once, in the order
/// [`Side::write_key`] first names them.
fn side_blends<'a, 'ctx>(members: [&Side<'a, 'ctx>; 2]) -> Vec<Rc<BlendGeometry<'a, 'ctx>>> {
    fn visit<'a, 'ctx>(side: &Side<'a, 'ctx>, blends: &mut Vec<Rc<BlendGeometry<'a, 'ctx>>>) {
        let Side::Blend(blend) = side else {
            return;
        };
        if blends.iter().any(|known| Rc::ptr_eq(known, blend)) {
            return;
        }
        blends.push(Rc::clone(blend));
        for side in blend.sides.iter().flatten() {
            visit(side, blends);
        }
    }
    let mut blends = Vec::new();
    for member in members {
        visit(member, &mut blends);
    }
    blends
}

/// The point at `s` of the Hermite pieces through `nodes`, or `None`
/// outside them.
fn hermite_spine_point(nodes: &[SpineNode], s: f64) -> Option<Point3> {
    let first = nodes.first()?;
    let last = nodes.last()?;
    if !(first.0..=last.0).contains(&s) {
        return None;
    }
    let index = nodes.partition_point(|node| node.0 <= s).checked_sub(1)?;
    let start = nodes.get(index)?;
    let end = nodes.get(index + 1).unwrap_or(start);
    let span = end.0 - start.0;
    if span <= 0.0 {
        return Some(start.1);
    }
    let f = (s - start.0) / span;
    let (h00, h10, h01, h11) = (
        2.0 * f * f * f - 3.0 * f * f + 1.0,
        f * f * f - 2.0 * f * f + f,
        -2.0 * f * f * f + 3.0 * f * f,
        f * f * f - f * f,
    );
    let lane =
        |a: f64, da: f64, b: f64, db: f64| h00 * a + h10 * span * da + h01 * b + h11 * span * db;
    Some(Point3::new(
        lane(start.1.x, start.2[1].x, end.1.x, end.2[0].x),
        lane(start.1.y, start.2[1].y, end.1.y, end.2[0].y),
        lane(start.1.z, start.2[1].z, end.1.z, end.2[0].z),
    ))
}

/// One support candidate of a blend side: an analytic surface, another
/// rolling-ball blend the ball rolls against, or a support pair's convex
/// edge.
pub(crate) enum Side<'a, 'ctx> {
    Surface(&'a SurfaceGeometry),
    Blend(std::rc::Rc<BlendGeometry<'a, 'ctx>>),
    Wedge(Box<Wedge<'a>>),
}

pub(crate) type KeyAliases<'a, 'ctx> =
    std::collections::HashMap<*const BlendGeometry<'a, 'ctx>, usize>;

impl<'a, 'ctx> Side<'a, 'ctx> {
    pub(crate) fn write_key(
        &self,
        key: &mut impl KeySink,
        aliases: &mut KeyAliases<'a, 'ctx>,
    ) -> Option<()> {
        match self {
            Self::Surface(surface) => {
                key.add([0].into_iter())?;
                key.surface_geometry(surface)
            }
            Self::Blend(blend) => {
                key.add([1].into_iter())?;
                blend.write_key(key, aliases)
            }
            Self::Wedge(wedge) => {
                key.add([2].into_iter())?;
                for member in wedge.members {
                    key.surface_geometry(member)?;
                }
                key.numbers(&wedge.outside)
            }
        }
    }
}

/// The material bounded by two analytic surfaces that meet at a convex edge
/// (`parasolid.md` §6.5). The ball touches one surface where its foot there
/// lies on the material side of the other, and their common edge elsewhere.
pub(crate) struct Wedge<'a> {
    members: [&'a SurfaceGeometry; 2],
    feet: [Option<super::evaluate::HoistedFoot>; 2],
    /// Sign of the side of each member's natural normal the ball is on.
    outside: [f64; 2],
}

impl<'a> Wedge<'a> {
    /// The wedge of `members`, its outside per member taken from the side of
    /// the spine farthest from it over the stretch of spine that the face with
    /// `points` covers. `None` when a member is not analytic or the spine
    /// touches it.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(crate) fn new(
        ctx: &DecodeContext<'_>,
        spine: &CurveGeometry,
        members: [&'a SurfaceGeometry; 2],
        points: FacePoints<'_>,
    ) -> Result<Option<Self>, CodecError> {
        if !members.iter().all(|member| analytic(member)) {
            return Ok(None);
        }
        let feet = [
            super::evaluate::HoistedFoot::new(members[0]),
            super::evaluate::HoistedFoot::new(members[1]),
        ];
        let samples = spine_samples(ctx, spine, face_interval(ctx, spine, points)?)?;
        let mut outside = [0.0; 2];
        for (slot, hoisted) in feet.iter().enumerate() {
            let mut farthest: f64 = 0.0;
            for sample in &samples {
                let Some((foot, normal)) = hoisted
                    .as_ref()
                    .and_then(|f| f.foot(members[slot], *sample))
                else {
                    continue;
                };
                let distance = sample.vector_from(foot).dot(normal);
                if distance.abs() > farthest.abs() {
                    farthest = distance;
                }
            }
            if !(farthest.is_finite() && farthest != 0.0) {
                return Ok(None);
            }
            outside[slot] = farthest.signum();
        }
        Ok(Some(Self {
            members,
            feet,
            outside,
        }))
    }
}

/// The interval of `spine` that a blend face with `points` covers, or `None`
/// when it has no points or they do not invert onto the spine.
fn face_interval(
    ctx: &DecodeContext<'_>,
    spine: &CurveGeometry,
    points: FacePoints<'_>,
) -> Result<Option<[f64; 2]>, CodecError> {
    let solved_spines = SolvedSpines::default();
    let fitter =
        BlendGeometry::with_sides(ctx, spine, [Vec::new(), Vec::new()], 0.0, &solved_spines);
    let interval = fitter.interval(points);
    fitter.finish(interval)
}

/// Stored-spine points: over `interval`, its ends, midpoint and inner knots;
/// else every knot and knot midpoint; else the point at zero.
fn spine_samples(
    ctx: &DecodeContext<'_>,
    spine: &CurveGeometry,
    interval: Option<[f64; 2]>,
) -> Result<Vec<Point3>, CodecError> {
    let knots = match spine {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let Some(domain) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs) else {
                return Ok(Vec::new());
            };
            let [lower, upper] = domain.endpoints();
            let mut knots: Vec<f64> = nurbs.knots().as_slice().to_vec();
            knots.dedup();
            knots.retain(|knot| (lower..=upper).contains(knot));
            Some(knots)
        }
        _ => None,
    };
    let parameters = match (interval, knots) {
        (Some([low, high]), knots) => {
            let mut parameters = vec![low, low.midpoint(high), high];
            parameters.extend(
                knots
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|knot| (low..=high).contains(knot)),
            );
            parameters
        }
        (None, Some(knots)) => {
            let mut parameters = knots.clone();
            parameters.extend(knots.windows(2).map(|pair| pair[0].midpoint(pair[1])));
            parameters
        }
        (None, None) => vec![0.0],
    };
    let mut points = Vec::with_capacity(parameters.len());
    for parameter in parameters {
        if let Some(point) = super::evaluate::curve_point(ctx, spine, parameter)? {
            points.push(point.get());
        }
    }
    Ok(points)
}

/// Fit the cache of a blend whose spine and supports are given, over the
/// stretch of spine that the face covers, widened when the added stations
/// solve, or the [`FitFailure`] that left it without one.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(crate) fn fit(
    ctx: &DecodeContext<'_>,
    spine: &CurveGeometry,
    supports: [Side<'_, '_>; 2],
    signed_radius: f64,
    points: FacePoints<'_>,
    solved_spines: &SolvedSpines,
) -> Result<Result<BlendFit, FitFailure>, CodecError> {
    let [first, second] = supports;
    let fitter = BlendGeometry::with_sides(
        ctx,
        spine,
        [vec![first], vec![second]],
        signed_radius.abs(),
        solved_spines,
    );
    let fitted = fitter
        .fit(points)
        .ok_or_else(|| fitter.failure.get().unwrap_or(FitFailure::Surface));
    fitter.finish(fitted)
}

/// Distance between successive center iterates at which a center has
/// converged.
const CENTER_STEP_TOLERANCE_MM: f64 = 1.0e-11;
/// Newton iterations allowed for one center.
// resource-cap: MAX_CENTER_STEPS = 4
const MAX_CENTER_STEPS: usize = 32;
/// Centre solves one use of a blend may spend.
// resource-cap: MAX_CENTER_SOLVES = 4
const MAX_CENTER_SOLVES: usize = 1 << 20;
/// Fallback centre solves allowed outside exact spine runs for non-nested
/// polyline spines.
// resource-cap: MAX_POLYLINE_FALLBACK_SOLVES = 4
const MAX_POLYLINE_FALLBACK_SOLVES: usize = 8;
/// Fallback centre solves allowed outside exact spine runs when a polyline
/// blend has a nested rolling-ball support (`Side::Blend`).
// resource-cap: MAX_NESTED_POLYLINE_FALLBACK_SOLVES = 4
const MAX_NESTED_POLYLINE_FALLBACK_SOLVES: usize = 4;
/// Fraction of the spine parameter span used to detect when local golden search
/// stops at the boundary of its clipped seed window.
const WINDOW_BOUNDARY_FRACTION: f64 = 1.0e-6;
/// Smallest `|n1 × n2|²` of two transversal support offsets.
const MIN_CENTER_TRANSVERSALITY: f64 = 1.0e-8;
/// Separation of two parallel support offsets at which they coincide, so a
/// center on one lies on both.
const COINCIDENT_OFFSETS_MM: f64 = 1.0e-7;
/// Distance between successive iterates at which a point of a wedge's edge
/// has converged.
const EDGE_STEP_TOLERANCE_MM: f64 = 1.0e-11;
/// Iterations allowed for one point of a wedge's edge.
// resource-cap: MAX_EDGE_STEPS = 4
const MAX_EDGE_STEPS: usize = 32;
/// Smallest `|n1 × n2|²` of a wedge's two members at its edge.
const MIN_EDGE_TRANSVERSALITY: f64 = 1.0e-8;

/// Share of a NURBS spine's domain searched on each side of the last
/// inverted parameter.
const LOCAL_SEARCH_FRACTION: f64 = 0.1;
/// Departure of the cached exact spine from solved centers.
const SPINE_CACHE_TOLERANCE_MM: f64 = 1.0e-7;
/// Departure an exact spine piece at [`MAX_SPINE_CACHE_DEPTH`] may keep.
const SPINE_CACHE_LIMIT_MM: f64 = 1.0e-5;
/// Midpoint splits allowed below one stored spine segment.
// resource-cap: MAX_SPINE_CACHE_DEPTH = 4
const MAX_SPINE_CACHE_DEPTH: usize = 10;
/// Spine parameter step of the central difference along a contact track.
const TRACK_DIFFERENCE_STEP: f64 = 1.0e-7;
/// Newton steps allowed when a point is inverted onto a track or the spine.
// resource-cap: MAX_NEAREST_STEPS = 4
const MAX_NEAREST_STEPS: usize = 16;
/// Secant steps allowed after [`MAX_NEAREST_STEPS`] steps that left no
/// parameter within the accuracy of the curve.
// resource-cap: MAX_NEAREST_SECANT_STEPS = 4
const MAX_NEAREST_SECANT_STEPS: usize = 16;
/// Largest share of a stored spine segment that the piece closing an exact
/// spine at the end of its chart spans.
const CLOSING_SHARE: f64 = 1.0 / 16.0;
/// Halvings of a stored spine segment to the first center tried for the piece
/// that opens an exact spine at the start of its chart.
const OPENING_HALVINGS: i32 = 10;
/// Model-space length of a final Newton step at which an inversion has
/// converged.
const NEAREST_STEP_TOLERANCE_MM: f64 = 1.0e-10;

/// Spine stations at which a support pair's members are compared.
const PAIR_STATIONS: usize = 5;

/// The member of a support pair that a blend payload names as its one
/// support: the one whose distance from the spine, at every station of the
/// stretch of spine that the face with `points` covers, is within a quarter of
/// the radius of it while the other member's is beyond half of it. `None` when
/// no member qualifies.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(crate) fn pair_member(
    ctx: &DecodeContext<'_>,
    spine: &CurveGeometry,
    members: [&SurfaceGeometry; 2],
    signed_radius: f64,
    points: FacePoints<'_>,
) -> Result<Option<usize>, CodecError> {
    let solved_spines = SolvedSpines::default();
    let fitter = BlendGeometry::with_sides(
        ctx,
        spine,
        [
            vec![Side::Surface(members[0])],
            vec![Side::Surface(members[1])],
        ],
        signed_radius.abs(),
        &solved_spines,
    );
    let member = fitter.pair_member(points);
    fitter.finish(member)
}

impl<'a, 'ctx> BlendGeometry<'a, 'ctx> {
    pub(crate) fn write_key(
        &self,
        key: &mut impl KeySink,
        aliases: &mut KeyAliases<'a, 'ctx>,
    ) -> Option<()> {
        let Self {
            ctx: _,
            spine,
            sides,
            surface_feet: _,
            radius,
            refusal,
            center_solves,
            fallback_solves: _,
            last_parameter,
            nurbs_seeds,
            exact_spines,
            exact_tracks,
            // A shared spine is the spine this blend would solve.
            solved_spines: _,
            polyline: _,
            closed_spline: _,
            failure,
            foot_miss,
        } = self;
        if center_solves.get() != 0
            || last_parameter.borrow().is_some()
            || !nurbs_seeds.borrow().is_empty()
            || !exact_spines.borrow().is_empty()
            || !exact_tracks.borrow().is_empty()
            || refusal.borrow().is_some()
            || failure.get().is_some()
            || foot_miss.get().is_some()
        {
            return None;
        }
        let next = aliases.len();
        match aliases.entry(std::ptr::from_ref(self)) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                key.add([0, cadmpeg_core::decode::u64_from_index(*entry.get())].into_iter())?;
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(next);
                key.add([1].into_iter())?;
                key.curve(spine)?;
                key.numbers(&[*radius])?;
                for sides in sides {
                    key.add([cadmpeg_core::decode::u64_from_index(sides.len())].into_iter())?;
                    for side in sides {
                        side.write_key(key, aliases)?;
                    }
                }
            }
        }
        Some(())
    }

    /// The rolling ball of `spine` between the candidate surfaces of each
    /// side, or `None` when a candidate is not analytic.
    pub(crate) fn new(
        ctx: &'a DecodeContext<'ctx>,
        spine: &'a CurveGeometry,
        sides: [Vec<Side<'a, 'ctx>>; 2],
        signed_radius: f64,
        solved_spines: &'a SolvedSpines,
    ) -> Option<Self> {
        let geometry = Self::with_sides(ctx, spine, sides, signed_radius.abs(), solved_spines);
        (geometry.supports_foot() && geometry.radius > 0.0 && geometry.radius.is_finite())
            .then_some(geometry)
    }

    fn with_sides(
        ctx: &'a DecodeContext<'ctx>,
        spine: &'a CurveGeometry,
        sides: [Vec<Side<'a, 'ctx>>; 2],
        radius: f64,
        solved_spines: &'a SolvedSpines,
    ) -> Self {
        let hoist_side = |candidates: &[Side<'a, 'ctx>]| {
            candidates
                .iter()
                .map(|candidate| match candidate {
                    Side::Surface(surface) => super::evaluate::HoistedFoot::new(surface),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let surface_feet = [hoist_side(&sides[0]), hoist_side(&sides[1])];
        let closed = match spine {
            CurveGeometry::Solved(solved @ SolvedCurveGeometry::Nurbs(nurbs)) => {
                cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                    .map(|domain| spline_closes(ctx, solved, nurbs, domain.endpoints()))
            }
            _ => None,
        };
        let (closed_spline, refusal) = match closed.transpose() {
            Ok(closed) => (closed.flatten() == Some(true), None),
            Err(error) => (false, Some(error)),
        };
        Self {
            ctx,
            spine,
            sides,
            surface_feet,
            radius,
            refusal: RefCell::new(refusal),
            center_solves: Cell::new(0),
            fallback_solves: Cell::new(0),
            last_parameter: RefCell::new(None),
            nurbs_seeds: RefCell::new(Vec::new()),
            exact_spines: RefCell::new(Vec::new()),
            exact_tracks: RefCell::new(Vec::new()),
            solved_spines,
            polyline: SpinePolyline::of(spine),
            closed_spline,
            failure: Cell::new(None),
            foot_miss: Cell::new(None),
        }
    }

    /// `value`, or the first refusal an evaluation met.
    fn finish<T>(self, value: T) -> Result<T, CodecError> {
        match self.refusal.into_inner() {
            Some(error) => Err(error),
            None => Ok(value),
        }
    }

    /// Start a new use: forget the seed of the next spine inversion and the
    /// centre solves spent.
    pub(crate) fn reset_seed(&self) {
        *self.last_parameter.borrow_mut() = None;
        self.nurbs_seeds.borrow_mut().clear();
        self.center_solves.set(0);
        self.fallback_solves.set(0);
    }

    /// The first resource refusal an evaluation met.
    pub(crate) fn take_refusal(&self) -> Option<CodecError> {
        self.refusal.borrow_mut().take()
    }

    fn supports_foot(&self) -> bool {
        self.sides.iter().all(|side| {
            !side.is_empty()
                && side.iter().all(|candidate| match candidate {
                    Side::Surface(surface) => {
                        analytic(surface)
                            || matches!(
                                surface,
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                            )
                    }
                    Side::Blend(_) | Side::Wedge(_) => true,
                })
        })
    }

    fn has_nested_blend(&self) -> bool {
        self.sides
            .iter()
            .flatten()
            .any(|candidate| matches!(candidate, Side::Blend(_)))
    }

    /// Record `failure` unless the fit already has one.
    fn fail(&self, failure: FitFailure) {
        if self.failure.get().is_none() {
            self.failure.set(Some(failure));
        }
    }

    /// The index of the candidate of side `side` the ball at the stored spine
    /// point `point` rolls on: the one whose distance from it is nearest the
    /// radius.
    fn member(&self, side: usize, point: Point3) -> Option<usize> {
        let candidates = self.sides.get(side)?;
        if candidates.len() == 1 {
            return Some(0);
        }
        let mut best: Option<(f64, usize)> = None;
        for index in 0..candidates.len() {
            let Some((foot, _)) = self.side_normal_at(side, index, point) else {
                continue;
            };
            let gap = (foot.distance(point) - self.radius).abs();
            if best.as_ref().is_none_or(|(best_gap, _)| gap < *best_gap) {
                best = Some((gap, index));
            }
        }
        if best.is_none() {
            self.foot_miss.set(Some(side));
        }
        best.map(|(_, index)| index)
    }

    /// The candidates at `members`, one index per side.
    fn candidates(&self, members: [usize; 2]) -> Option<[&Side<'a, 'ctx>; 2]> {
        Some([
            self.sides.first()?.get(members[0])?,
            self.sides.get(1)?.get(members[1])?,
        ])
    }

    /// The candidate point of side `side` nearest `point` whose distance from
    /// it is nearest the radius, and the unit natural normal there.
    fn side_foot(&self, side: usize, point: Point3) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        let mut best: Option<(f64, (Point3, cadmpeg_ir::math::Vector3))> = None;
        let len = self.sides.get(side)?.len();
        for index in 0..len {
            let Some(foot) = self.side_normal_at(side, index, point) else {
                continue;
            };
            let gap = (foot.0.distance(point) - self.radius).abs();
            if best.as_ref().is_none_or(|(best_gap, _)| gap < *best_gap) {
                best = Some((gap, foot));
            }
        }
        best.map(|(_, foot)| foot)
    }

    /// The spine parameter nearest `point`, searched near the last inverted
    /// point when there is one.
    fn nearest_spine_parameter(&self, point: Point3) -> Option<f64> {
        let seed = *self.last_parameter.borrow();
        let parameter = match (seed, self.spine) {
            (Some(seed), CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))) => {
                let [lower, upper] =
                    cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints();
                let window = (upper - lower) * LOCAL_SEARCH_FRACTION;
                let w_lo = (seed - window).max(lower);
                let w_hi = (seed + window).min(upper);
                let beyond = (seed + window - upper, lower + window - seed);
                let wrapped = if !self.closed_spline {
                    None
                } else if beyond.0 > 0.0 {
                    Some([lower, lower + beyond.0])
                } else if beyond.1 > 0.0 {
                    Some([upper - beyond.1, upper])
                } else {
                    None
                };
                let local_best = if let Some(polyline) = &self.polyline {
                    let (found, found_sq) =
                        polyline.nearest_parameter_in(point, Some([w_lo, w_hi]))?;
                    match wrapped {
                        Some(range) => {
                            let (across, across_sq) =
                                polyline.nearest_parameter_in(point, Some(range))?;
                            if across_sq < found_sq {
                                across
                            } else {
                                found
                            }
                        }
                        None => found,
                    }
                } else {
                    let found = self.golden([w_lo, w_hi], point)?;
                    match wrapped {
                        Some(range) => {
                            let across = self.golden(range, point)?;
                            if self.spine_dist_sq(across, point)?
                                < self.spine_dist_sq(found, point)?
                            {
                                across
                            } else {
                                found
                            }
                        }
                        None => found,
                    }
                };
                let wall_tol = WINDOW_BOUNDARY_FRACTION * (upper - lower).max(1.0);
                let hit_left_wall = w_lo > lower && (local_best - w_lo).abs() <= wall_tol;
                let hit_right_wall = w_hi < upper && (w_hi - local_best).abs() <= wall_tol;
                if hit_left_wall || hit_right_wall {
                    self.spine_parameter(point, None)?
                } else {
                    local_best
                }
            }
            _ => self.spine_parameter(point, seed)?,
        };
        *self.last_parameter.borrow_mut() = Some(parameter);
        Some(parameter)
    }

    /// The spine parameter in `[low, high]` nearest `point`, by sampling and
    /// then golden-section search.
    fn golden(&self, [low, high]: [f64; 2], point: Point3) -> Option<f64> {
        let step = (high - low) / f64_from_index(LOCAL_SPINE_SAMPLES)?;
        let mut best = (f64::INFINITY, low);
        for index in 0..=LOCAL_SPINE_SAMPLES {
            let param = low + step * f64_from_index(index)?;
            let gap_sq = self.spine_dist_sq(param, point)?;
            if gap_sq < best.0 {
                best = (gap_sq, param);
            }
        }
        self.refine_nearest([(best.1 - step).max(low), (best.1 + step).min(high)], point)
    }

    #[inline]
    fn spine_dist_sq(&self, param: f64, point: Point3) -> Option<f64> {
        Some(gap_squared(self.spine_point(param)?, point))
    }

    /// The spine parameter in `[low, high]` nearest `point` by golden-section
    /// search, reusing the surviving interior probe across iterations.
    fn refine_nearest(&self, [mut low, mut high]: [f64; 2], point: Point3) -> Option<f64> {
        let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
        let mut kept_left: Option<(u64, f64)> = None;
        let mut kept_right: Option<(u64, f64)> = None;
        for _ in 0..SPINE_SECTION_STEPS {
            let width = high - low;
            if width <= 1.0e-13 * (1.0 + low.abs().max(high.abs())) {
                break;
            }
            let left = high - ratio * width;
            let right = low + ratio * width;
            if left == low && right == high {
                break;
            }
            let left_bits = left.to_bits();
            let right_bits = right.to_bits();
            let left_sq = match kept_left {
                Some((bits, value)) if bits == left_bits => value,
                _ => self.spine_dist_sq(left, point)?,
            };
            let right_sq = match kept_right {
                Some((bits, value)) if bits == right_bits => value,
                _ => self.spine_dist_sq(right, point)?,
            };
            if left_sq <= right_sq {
                high = right;
                kept_right = Some((left_bits, left_sq));
                kept_left = None;
            } else {
                low = left;
                kept_left = Some((right_bits, right_sq));
                kept_right = None;
            }
        }
        Some(low.midpoint(high))
    }

    /// The parameter where `curve` is nearest `point`, by Newton steps on
    /// `t·(p − c)` with a secant once the sign changes or the steps converge
    /// linearly, inside the stored spine's domain. Steps that run out before
    /// a parameter within the curve's accuracy go on as secant steps.
    fn nearest_on(
        &self,
        point: Point3,
        curve: impl Fn(f64) -> Option<Point3>,
    ) -> Option<(f64, Point3, cadmpeg_ir::math::Vector3)> {
        let s = self.nearest_spine_parameter(point)?;
        self.nearest_on_from(s, MAX_NEAREST_STEPS, point, curve)
    }

    fn nearest_on_from(
        &self,
        mut s: f64,
        max_steps: usize,
        point: Point3,
        curve: impl Fn(f64) -> Option<Point3>,
    ) -> Option<(f64, Point3, cadmpeg_ir::math::Vector3)> {
        let [lower, upper] = match self.spine {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints()
            }
            _ => [f64::NEG_INFINITY, f64::INFINITY],
        };
        let mut previous: Option<(f64, f64)> = None;
        let step = TRACK_DIFFERENCE_STEP;
        let mut rounded = None;
        let mut within_curve: Option<(f64, (f64, Point3, cadmpeg_ir::math::Vector3))> = None;
        for step_index in 0..max_steps + MAX_NEAREST_SECANT_STEPS {
            let secant_only = step_index >= max_steps;
            if step_index == max_steps && (rounded.is_some() || within_curve.is_some()) {
                break;
            }
            let at = curve(s)?;
            let (ahead, behind) = ((s + step).min(upper), (s - step).max(lower));
            let (after, before) = (curve(ahead)?, curve(behind)?);
            let derivative = after.vector_from(before);
            let width = ahead - behind;
            if !(width > 0.0 && width.is_finite()) {
                return None;
            }
            let derivative = cadmpeg_ir::math::Vector3::new(
                derivative.x / width,
                derivative.y / width,
                derivative.z / width,
            );
            let speed = derivative.dot(derivative);
            if !(speed > 0.0 && speed.is_finite()) {
                return None;
            }
            let offset = point.vector_from(at);
            let projected = derivative.dot(offset) / speed;
            let outward = (s >= upper && projected > 0.0) || (s <= lower && projected < 0.0);
            let rounding =
                super::evaluate::rounding_scale(after) + super::evaluate::rounding_scale(before);
            let uncertainty = rounding * offset.norm() / (width * speed.sqrt());
            let tangential = (projected * speed.sqrt()).abs();
            if tangential <= uncertainty {
                rounded = Some((s, at, derivative));
            }
            if tangential <= SPINE_CACHE_TOLERANCE_MM
                && within_curve
                    .as_ref()
                    .is_none_or(|(best, _)| tangential < *best)
            {
                within_curve = Some((tangential, (s, at, derivative)));
            }
            if outward || tangential <= NEAREST_STEP_TOLERANCE_MM {
                *self.last_parameter.borrow_mut() = Some(s);
                return Some((s, at, derivative));
            }
            // A step without the curvature term never spans more than the
            // distance to `point`; no other step goes farther.
            let reach = offset.norm() / speed.sqrt();
            let delta = match previous {
                Some((last_s, last_projected))
                    if projected.is_sign_negative() != last_projected.is_sign_negative() =>
                {
                    let secant = projected * (s - last_s) / (last_projected - projected);
                    if secant.is_finite() {
                        secant
                    } else {
                        projected
                    }
                }
                // A residual that shrank without halving shows the steps
                // converging linearly, as near a centre of curvature, where
                // the secant through the last two parameters converges faster.
                // Steps that halve the residual each time also converge
                // linearly, and have run out here.
                Some((last_s, last_projected))
                    if secant_only
                        || (projected.abs() > 0.5 * last_projected.abs()
                            && projected.abs() < last_projected.abs()) =>
                {
                    let secant = projected * (s - last_s) / (last_projected - projected);
                    if secant.is_finite() {
                        secant.clamp(-reach, reach)
                    } else {
                        projected
                    }
                }
                _ => projected.clamp(-reach, reach),
            };
            previous = Some((s, projected));
            s = (s + delta).clamp(lower, upper);
        }
        // The curve's own points are held only to the cached spine's
        // departure from solved centres, so a residual within it is as near
        // as the curve can place the point.
        let found = rounded.or(within_curve.map(|(_, found)| found));
        if let Some((s, _, _)) = found {
            *self.last_parameter.borrow_mut() = Some(s);
        }
        found
    }

    /// The point of the blend's pipe surface nearest `point` and the unit
    /// normal there, pointing away from the spine.
    pub(crate) fn pipe_foot(&self, point: Point3) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        let (_, center, _) = self.nearest_on(point, |s| self.center(s))?;
        let offset = point.vector_from(center);
        let length = offset.norm();
        if !(length > 0.0 && length.is_finite()) {
            return None;
        }
        let normal =
            cadmpeg_ir::math::Vector3::new(offset.x / length, offset.y / length, offset.z / length);
        let foot = Point3::new(
            center.x + normal.x * self.radius,
            center.y + normal.y * self.radius,
            center.z + normal.z * self.radius,
        );
        Some((foot, normal))
    }

    /// The point of the contact track of side `side` nearest `point`, and the
    /// track's unit tangent there in the spine's direction.
    pub(crate) fn track_point(
        &self,
        side: usize,
        point: Point3,
    ) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        let track = |s: f64| {
            let members = self.members_at(s)?;
            let center = self.center_with(s, members)?;
            let member = *members.get(side)?;
            self.side_normal_at(side, member, center)
                .map(|(foot, _)| foot)
        };
        let seed_s = if self.sides[0].len() == 1 && self.sides[1].len() == 1 {
            self.exact_track([0, 0], side)
                .and_then(|track_cache| self.nearest_on(point, |s| track_cache.point(s)))
                .map(|(s, _, _)| s)
        } else {
            None
        };
        let (_, contact, tangent) = match seed_s {
            Some(s) => self
                .nearest_on_from(s, MAX_NEAREST_STEPS, point, track)
                .or_else(|| self.nearest_on(point, track))?,
            None => self.nearest_on(point, track)?,
        };
        let length = tangent.norm();
        (length > 0.0 && length.is_finite()).then(|| {
            (
                contact,
                cadmpeg_ir::math::Vector3::new(
                    tangent.x / length,
                    tangent.y / length,
                    tangent.z / length,
                ),
            )
        })
    }

    fn exact_track(&self, members: [usize; 2], side: usize) -> Option<Arc<ExactSpine>> {
        let key = (members[0], members[1], side);
        if let Some((_, track)) = self.exact_tracks.borrow().iter().find(|(k, _)| *k == key) {
            return track.clone();
        }
        let spine = self.exact_spine(members)?;
        let candidate = self.candidates(members)?.get(side).copied()?;
        let contact_s = |s: f64| self.side_normal(candidate, spine.point(s)?).map(|(f, _)| f);
        let mut runs = Vec::with_capacity(spine.runs.len());
        for spine_run in &spine.runs {
            if spine_run.len() < 2 {
                continue;
            }
            let first_s = spine_run.first()?.0;
            let last_s = spine_run.last()?.0;
            let step = TRACK_DIFFERENCE_STEP;
            let node = |s: f64| -> Option<SpineNode> {
                let c = contact_s(s)?;
                let (before, after) = ((s - step).max(first_s), (s + step).min(last_s));
                let span = after - before;
                if !(span > 0.0 && span.is_finite()) {
                    return None;
                }
                let diff = contact_s(after)?.vector_from(contact_s(before)?);
                let deriv =
                    cadmpeg_ir::math::Vector3::new(diff.x / span, diff.y / span, diff.z / span);
                Some((s, c, [deriv; 2]))
            };
            let mut run = Vec::with_capacity(spine_run.len());
            let Some(first_node) = node(spine_run[0].0) else {
                continue;
            };
            run.push(first_node);
            for spine_node in &spine_run[1..] {
                let Some(end_node) = node(spine_node.0) else {
                    if run.len() > 1 {
                        runs.push(std::mem::take(&mut run));
                    }
                    run.clear();
                    continue;
                };
                if run.is_empty() {
                    run.push(end_node);
                    continue;
                }
                let mut stack = vec![(end_node, 0_usize)];
                while let Some((end, depth)) = stack.pop() {
                    let start = *run.last()?;
                    let middle = start.0.midpoint(end.0);
                    let Some(exact) = contact_s(middle) else {
                        break;
                    };
                    if hermite_spine_point(&[start, end], middle)?.distance(exact)
                        <= SPINE_CACHE_TOLERANCE_MM
                        || depth >= MAX_SPINE_CACHE_DEPTH
                    {
                        run.push(end);
                    } else {
                        let Some(mid_node) = node(middle) else {
                            break;
                        };
                        stack.push((end, depth + 1));
                        stack.push((mid_node, depth + 1));
                    }
                }
            }
            if run.len() > 1 {
                runs.push(run);
            }
        }
        let solved = (!runs.is_empty()).then(|| Arc::new(ExactSpine { runs }));
        self.exact_tracks.borrow_mut().push((key, solved.clone()));
        solved
    }

    /// The candidate index of each side the ball at spine parameter `s` rolls on.
    fn members_at(&self, s: f64) -> Option<[usize; 2]> {
        let point = self.spine_point(s)?;
        Some([self.member(0, point)?, self.member(1, point)?])
    }

    fn pair_member(&self, points: FacePoints<'_>) -> Option<usize> {
        let [low, high] = self.interval(points)?;
        let mut qualifies = [true, true];
        for index in 0..PAIR_STATIONS {
            let s =
                low + (high - low) * f64_from_index(index)? / f64_from_index(PAIR_STATIONS - 1)?;
            let center = self.spine_point(s)?;
            let gaps = [
                self.side_normal(&self.sides[0][0], center)?
                    .0
                    .distance(center)
                    - self.radius,
                self.side_normal(&self.sides[1][0], center)?
                    .0
                    .distance(center)
                    - self.radius,
            ];
            for member in 0..2 {
                let other = 1 - member;
                if !(gaps[member].abs() <= self.radius / 4.0
                    && gaps[other].abs() > self.radius / 2.0)
                {
                    qualifies[member] = false;
                }
            }
        }
        match qualifies {
            [true, false] => Some(0),
            [false, true] => Some(1),
            _ => None,
        }
    }

    fn side_normal_at(
        &self,
        side: usize,
        index: usize,
        point: Point3,
    ) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        let candidate = self.sides.get(side)?.get(index)?;
        let hoisted = self
            .surface_feet
            .get(side)?
            .get(index)
            .and_then(Option::as_ref);
        match (hoisted, candidate) {
            (Some(hoisted), Side::Surface(surface)) => hoisted.foot(surface, point),
            _ => self.side_normal(candidate, point),
        }
    }

    /// The point of a side candidate nearest `point` and the unit normal
    /// there.
    fn side_normal(
        &self,
        candidate: &Side<'a, 'ctx>,
        point: Point3,
    ) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        match candidate {
            Side::Surface(surface) => super::evaluate::analytic_surface_foot(surface, point)
                .or_else(|| self.nurbs_foot(surface, point)),
            Side::Blend(blend) => {
                let foot = blend.pipe_foot(point);
                if let Some(limit) = blend.take_refusal() {
                    self.refusal.borrow_mut().get_or_insert(limit);
                }
                foot
            }
            Side::Wedge(wedge) => Self::wedge_foot(wedge, point),
        }
    }

    /// `result`'s value, with a refusal kept as the first refusal and read as
    /// no value.
    fn held<T>(&self, result: Result<Option<T>, CodecError>) -> Option<T> {
        result.unwrap_or_else(|limit| {
            self.refusal.borrow_mut().get_or_insert(limit);
            None
        })
    }

    /// The point of a B-spline side nearest `point` and the unit normal there.
    fn nurbs_foot(
        &self,
        surface: &SurfaceGeometry,
        point: Point3,
    ) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface else {
            return None;
        };
        let key = std::ptr::from_ref(nurbs);
        let (seed, mut span_hint) = self
            .nurbs_seeds
            .borrow()
            .iter()
            .find(|(ptr, _, _)| std::ptr::eq(*ptr, key))
            .map_or((None, None), |&(_, uv, hint)| (Some(uv), hint));
        let (foot, normal, uv) =
            self.held(super::evaluate::nurbs_surface_foot_seeded_hinted_mode(
                self.ctx,
                surface,
                point,
                seed,
                &mut span_hint,
                true,
            ))?;
        let mut seeds = self.nurbs_seeds.borrow_mut();
        if let Some((_, slot, hint_slot)) =
            seeds.iter_mut().find(|(ptr, _, _)| std::ptr::eq(*ptr, key))
        {
            *slot = uv;
            *hint_slot = span_hint;
        } else {
            seeds.push((key, uv, span_hint));
        }
        Some((foot, normal))
    }

    /// The point of a wedge nearest `point` and the unit normal there: a
    /// member's foot when `point` is outside that member and the foot is on
    /// the material side of the other, else the nearest point of their edge
    /// with the normal toward `point`.
    fn wedge_foot(wedge: &Wedge<'_>, point: Point3) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        let mut feet = [(point, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 0.0)); 2];
        for (slot, held) in feet.iter_mut().enumerate() {
            let (foot, normal) = wedge.feet[slot]
                .as_ref()?
                .foot(wedge.members[slot], point)?;
            *held = (foot, normal);
            if wedge.outside[slot] * point.vector_from(foot).dot(normal) <= 0.0 {
                continue;
            }
            let other = 1 - slot;
            let (other_foot, other_normal) = wedge.feet[other]
                .as_ref()?
                .foot(wedge.members[other], foot)?;
            if wedge.outside[other] * foot.vector_from(other_foot).dot(other_normal) <= 0.0 {
                return Some((foot, normal));
            }
        }
        let edge = Self::edge_point(wedge, point, feet)?;
        let offset = point.vector_from(edge);
        let length = offset.norm();
        (length > 0.0 && length.is_finite()).then(|| {
            (
                edge,
                cadmpeg_ir::math::Vector3::new(
                    offset.x / length,
                    offset.y / length,
                    offset.z / length,
                ),
            )
        })
    }

    /// The point of a wedge's edge nearest `point`: the point on both
    /// members' tangent planes nearest `point`, until it lies on both
    /// members. `feet` are the members' feet at `point`, which the first
    /// step starts from.
    fn edge_point(
        wedge: &Wedge<'_>,
        point: Point3,
        feet: [(Point3, cadmpeg_ir::math::Vector3); 2],
    ) -> Option<Point3> {
        let mut current = point;
        let mut first = Some(feet);
        for _ in 0..MAX_EDGE_STEPS {
            let [(a, na), (b, nb)] = match first.take() {
                Some(feet) => feet,
                None => [
                    wedge.feet[0].as_ref()?.foot(wedge.members[0], current)?,
                    wedge.feet[1].as_ref()?.foot(wedge.members[1], current)?,
                ],
            };
            let cross = na.cross(nb);
            if cross.dot(cross) < MIN_EDGE_TRANSVERSALITY {
                return None;
            }
            let (aa, ab, bb) = (na.dot(na), na.dot(nb), nb.dot(nb));
            let ra = na.dot(a.vector_from(point));
            let rb = nb.dot(b.vector_from(point));
            let determinant = aa * bb - ab * ab;
            let la = (ra * bb - rb * ab) / determinant;
            let lb = (rb * aa - ra * ab) / determinant;
            let next = Point3::new(
                point.x + la * na.x + lb * nb.x,
                point.y + la * na.y + lb * nb.y,
                point.z + la * na.z + lb * nb.z,
            );
            if !(next.x.is_finite() && next.y.is_finite() && next.z.is_finite()) {
                return None;
            }
            let step = next.distance(current);
            current = next;
            if step <= EDGE_STEP_TOLERANCE_MM.max(super::evaluate::rounding_scale(current)) {
                return Some(current);
            }
        }
        None
    }

    fn fit(&self, points: FacePoints<'_>) -> Option<BlendFit> {
        self.failure.set(None);
        if !(self.radius > 0.0 && self.radius.is_finite() && self.supports_foot()) {
            self.fail(FitFailure::Unsupported);
            return None;
        }
        let Some(extent) = self.extent(points) else {
            self.fail(FitFailure::SpineInterval);
            return None;
        };
        let fitted = self.fit_over(self.widened(extent));
        if fitted.is_some() || self.refusal.borrow().is_some() {
            return fitted;
        }
        let (FitFailure::Foot { s: station, .. }
        | FitFailure::Center { s: station }
        | FitFailure::Contact { s: station, .. }) = self.failure.get()?
        else {
            return None;
        };
        let [low, high] = extent.range;
        if (low..=high).contains(&station) {
            return None;
        }
        self.reset_seed();
        for blend in side_blends([self.sides[0].first()?, self.sides[1].first()?]) {
            blend.reset_seed();
        }
        self.fit_over(extent)
    }

    fn fit_over(&self, extent: SpineExtent) -> Option<BlendFit> {
        self.failure.set(None);
        let [low, high] = extent.range;
        if high.partial_cmp(&low) != Some(std::cmp::Ordering::Greater) {
            self.fail(FitFailure::SpineInterval);
            return None;
        }
        // A polyline chart's speed jumps at its knots: fit each piece alone.
        let mut breaks = vec![low];
        if let Some(polyline) = &self.polyline {
            breaks.extend(
                polyline
                    .parameters
                    .iter()
                    .copied()
                    .filter(|knot| low < *knot && *knot < high),
            );
        }
        breaks.push(high);
        let pieces = breaks.len() - 1;
        let seeds = SEED_SPANS.div_ceil(pieces).max(1);
        let mut fitted = Vec::new();
        let mut fit_tolerance = BLEND_FIT_TOLERANCE_MM;
        for piece in breaks.windows(2) {
            let [from, to] = [piece[0], piece[1]];
            let mut nodes = Vec::with_capacity(seeds + 1);
            for index in 0..=seeds {
                let s = from + (to - from) * f64_from_index(index)? / f64_from_index(seeds)?;
                // A cache of the whole period ends at its first section.
                let closes = extent.full_period && s == high;
                let section = self.section(if closes { low } else { s })?;
                nodes.push((s, section, self.derivative(s, [from, to])?));
            }
            fitted.push(nodes[0]);
            for pair in nodes.windows(2) {
                if self
                    .split(
                        pair[0],
                        pair[1],
                        [from, to],
                        0,
                        &mut fitted,
                        &mut fit_tolerance,
                    )
                    .is_none()
                    || fitted.len() > MAX_SPANS
                {
                    self.fail(FitFailure::SpanLimit);
                    return None;
                }
            }
        }
        let patches: Vec<BlendPatch> = fitted
            .windows(2)
            .filter(|pair| pair[1].0 != pair[0].0)
            .map(|pair| hermite_patch(&pair[0], &pair[1]))
            .collect();
        let Some(surface) = build_surface(&patches, extent.full_period) else {
            self.fail(FitFailure::Surface);
            return None;
        };
        Some(BlendFit {
            surface,
            fit_tolerance,
        })
    }

    /// The spine interval spanned by the face's vertices.
    fn range(&self, vertices: &[Point3]) -> Option<[f64; 2]> {
        let mut parameters = Vec::with_capacity(vertices.len());
        let mut reference = None;
        for vertex in vertices {
            let parameter = self.spine_parameter(*vertex, reference)?;
            reference.get_or_insert(parameter);
            parameters.push(parameter);
        }
        let low = parameters.iter().copied().fold(f64::INFINITY, f64::min);
        let high = parameters.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (low.is_finite() && high.is_finite()).then_some([low, high])
    }

    /// The interval of spine that the face covers, a single parameter where it
    /// lies across an open spine.
    fn interval(&self, points: FacePoints<'_>) -> Option<[f64; 2]> {
        match self.turn() {
            Some(_) => Some(self.extent(points)?.range),
            None => self.range(points.vertices),
        }
    }

    /// One turn of the parameters of a closed spine.
    fn turn(&self) -> Option<[f64; 2]> {
        match self.spine {
            CurveGeometry::Solved(
                SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_),
            ) => Some(ANGLE_TURN),
            _ if self.closed_spline => self.spline_domain(),
            _ => None,
        }
    }

    /// The stretch of spine that the face covers. Its vertices bound it on an
    /// open spine. On a closed one they do not state which side of them the
    /// face covers, so the points of the whole boundary give the stretch.
    fn extent(&self, points: FacePoints<'_>) -> Option<SpineExtent> {
        let Some(turn) = self.turn() else {
            return SpineExtent::spanned(&self.range(points.vertices)?, None);
        };
        let samples = match self.spine {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) if self.polyline.is_none() => {
                Some(self.spline_samples(nurbs, turn)?)
            }
            _ => None,
        };
        let mut parameters = Vec::with_capacity(points.boundary.len());
        for point in points.boundary {
            parameters.push(match &samples {
                Some(samples) => self.nearest_of_samples(samples, turn, *point)?,
                None => self.spine_parameter(*point, None)?,
            });
        }
        let [first, last] = turn;
        let in_turn = SpineExtent::spanned(&parameters, None)?;
        let extent = SpineExtent::spanned(&parameters, Some(last - first))?;
        if !extent.full_period && extent.range[0] > in_turn.range[1] {
            // The largest gap holds the seam.
            return Some(in_turn);
        }
        // A spline has no parameters past its seam.
        Some(if extent.full_period || self.closed_spline {
            SpineExtent {
                range: turn,
                full_period: true,
            }
        } else {
            extent
        })
    }

    /// The stretch widened at each end, inside the spine's own domain where it
    /// has one.
    fn widened(&self, extent: SpineExtent) -> SpineExtent {
        match self.spine {
            CurveGeometry::Solved(
                SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_),
            ) => extent.widened(Some(ANGLE_TURN[1] - ANGLE_TURN[0])),
            _ => {
                let widened = extent.widened(None);
                match self.spline_domain() {
                    Some(domain) => widened.within(domain),
                    None => widened,
                }
            }
        }
    }

    fn spline_domain(&self) -> Option<[f64; 2]> {
        match self.spine {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                Some(cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints())
            }
            _ => None,
        }
    }

    /// The spine parameter nearest `point`. A periodic parameter is taken on
    /// the turn nearest `reference`.
    fn spine_parameter(&self, point: Point3, reference: Option<f64>) -> Option<f64> {
        let near = |angle: f64| match reference {
            Some(reference) => nearest_turn(angle, reference, std::f64::consts::TAU),
            None => angle,
        };
        match self.spine {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                let origin = line.origin().get();
                Some(point.vector_from(origin).dot(*line.direction().as_raw()))
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                let offset = point.vector_from(circle.center().get());
                let frame = circle.frame();
                let x = offset.dot(*frame.reference().as_raw());
                let y = offset.dot(*frame.binormal().as_raw());
                Some(near(y.atan2(x)))
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => {
                let offset = point.vector_from(ellipse.center().get());
                let frame = ellipse.frame();
                let x = offset.dot(*frame.reference().as_raw()) / ellipse.major_radius().get();
                let y = offset.dot(*frame.binormal().as_raw()) / ellipse.minor_radius().get();
                Some(near(y.atan2(x)))
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                if let Some(polyline) = &self.polyline {
                    return polyline.nearest_parameter(point);
                }
                let domain = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints();
                self.nearest_of_samples(&self.spline_samples(nurbs, domain)?, domain, point)
            }
            _ => None,
        }
    }

    /// The samples of each knot span of a spline spine over its `domain`.
    fn spline_samples(
        &self,
        nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        [lower, upper]: [f64; 2],
    ) -> Option<Vec<SplineSample>> {
        let mut breaks: Vec<f64> = nurbs.knots().as_slice().to_vec();
        breaks.dedup();
        breaks.retain(|knot| (lower..=upper).contains(knot));
        let mut samples = Vec::new();
        for pair in breaks.windows(2) {
            let step = (pair[1] - pair[0]) / f64_from_index(SPINE_SAMPLES)?;
            for index in 0..=SPINE_SAMPLES {
                let parameter = pair[0] + step * f64_from_index(index)?;
                samples.push(SplineSample {
                    parameter,
                    step,
                    point: self.spine_point(parameter)?,
                });
            }
        }
        Some(samples)
    }

    /// The parameter nearest `point` on a spline spine over its `domain`,
    /// refined around the nearest of its `samples`.
    fn nearest_of_samples(
        &self,
        samples: &[SplineSample],
        [lower, upper]: [f64; 2],
        point: Point3,
    ) -> Option<f64> {
        let mut nearest = (f64::INFINITY, [lower, upper]);
        for sample in samples {
            let gap = gap_squared(sample.point, point);
            if gap < nearest.0 {
                let (before, after) = (
                    sample.parameter - sample.step,
                    sample.parameter + sample.step,
                );
                nearest = (gap, [before.max(lower), after.min(upper)]);
            }
        }
        self.refine_nearest(nearest.1, point)
    }

    /// The ball center at spine parameter `s`: the stored spine point moved
    /// onto the intersection of the two supports' offsets by the radius, on
    /// the side of each support the spine point lies.
    fn center(&self, s: f64) -> Option<Point3> {
        self.center_with(s, self.members_at(s)?)
    }

    /// The ball center at spine parameter `s` rolling on the given support of
    /// each side.
    fn center_with(&self, s: f64, members: [usize; 2]) -> Option<Point3> {
        if let ExactSpineSample::Point(point) = self.exact_spine_point(members, s) {
            return Some(point);
        }
        // When a polyline spine already tried building an exact spine, cap
        // fallback solves outside its solved runs so unsolvable or nested
        // blends do not blow up exponentially.
        if self.polyline.is_some() {
            let cap = if self.has_nested_blend() {
                MAX_NESTED_POLYLINE_FALLBACK_SOLVES
            } else {
                MAX_POLYLINE_FALLBACK_SOLVES
            };
            let fallback = self.fallback_solves.get() + 1;
            if fallback > cap {
                return None;
            }
            self.fallback_solves.set(fallback);
        }
        let hoisted = [
            self.surface_feet[0]
                .get(members[0])
                .and_then(Option::as_ref),
            self.surface_feet[1]
                .get(members[1])
                .and_then(Option::as_ref),
        ];
        self.solve_center_with_feet(s, self.candidates(members)?, hoisted)
    }

    /// Evaluates the exact spine of `members` at `s` without cloning the
    /// shared `Arc` on hits.
    fn exact_spine_point(&self, members: [usize; 2], s: f64) -> ExactSpineSample {
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = self.spine else {
            return ExactSpineSample::Missing;
        };
        if nurbs.degree() != 1 {
            return ExactSpineSample::Missing;
        }
        let key = (members[0], members[1]);
        {
            let cache = self.exact_spines.borrow();
            if let Some((_, spine)) = cache.iter().find(|(k, _)| *k == key) {
                return match spine.as_ref().and_then(|sp| sp.point(s)) {
                    Some(point) => ExactSpineSample::Point(point),
                    None => ExactSpineSample::Uncovered,
                };
            }
        }
        let Some(candidates) = self.candidates(members) else {
            return ExactSpineSample::Missing;
        };
        let solved = self.shared_spine(nurbs, candidates);
        let point = solved.as_ref().and_then(|sp| sp.point(s));
        self.exact_spines.borrow_mut().push((key, solved));
        match point {
            Some(point) => ExactSpineSample::Point(point),
            None => ExactSpineSample::Uncovered,
        }
    }

    fn exact_spine(&self, members: [usize; 2]) -> Option<Arc<ExactSpine>> {
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = self.spine else {
            return None;
        };
        if nurbs.degree() != 1 {
            return None;
        }
        let key = (members[0], members[1]);
        if let Some((_, spine)) = self.exact_spines.borrow().iter().find(|(k, _)| *k == key) {
            return spine.clone();
        }
        let solved = self.shared_spine(nurbs, self.candidates(members)?);
        self.exact_spines.borrow_mut().push((key, solved.clone()));
        solved
    }

    /// The exact spine of `members`, reused from an earlier build of this
    /// blend over the same carriers when that build solved it. A reuse
    /// replays the solve's resource operations, spends its centre solves and
    /// leaves its foot miss, so the build goes on as if it had solved the
    /// spine; a reuse whose operations or centre solves the decode would
    /// refuse solves the spine again.
    fn shared_spine(
        &self,
        nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        members: [&Side<'a, 'ctx>; 2],
    ) -> Option<Arc<ExactSpine>> {
        let Some(key) = self.spine_key(members) else {
            return self.solve_spine(nurbs, members).map(Arc::new);
        };
        let solve = || self.solve_spine(nurbs, members).map(Arc::new);
        let accept = |solved: Arc<SolvedSpine>| {
            self.take_over(&solved, members)
                .then(|| solved.spine.clone())
        };
        let claim = {
            let mut held = self.solved_spines.lock();
            match held.spines.get(&key) {
                Some(solved) => Err(Arc::clone(solved)),
                None => Ok(held.running.claim(key)),
            }
        };
        let flight = match claim {
            Err(stored) => return accept(stored).unwrap_or_else(solve),
            Ok(Claim::Direct) => return solve(),
            Ok(Claim::Wait(flight)) => {
                return flight.wait().and_then(accept).unwrap_or_else(solve);
            }
            Ok(Claim::Run(flight)) => flight,
        };
        let mut landing = Landing::new(flight, || self.solved_spines.lock().running.release(&key));
        let unrefused = || self.refusal.borrow().is_none();
        let (before, clean) = (self.center_solves.get(), unrefused());
        let (spine, trace) = self.ctx.record_trace(solve);
        let after = self.center_solves.get();
        if clean && unrefused() && self.ctx.resource_refusal().is_none() {
            let center_solves = after
                .checked_sub(before)
                .filter(|_| after <= MAX_CENTER_SOLVES);
            let side_blends = side_blends(members)
                .iter()
                .map(|blend| BlendState::of(blend))
                .collect::<Option<Vec<_>>>();
            if let (Some(center_solves), Some(side_blends)) = (center_solves, side_blends) {
                let solved = Arc::new(SolvedSpine {
                    spine: spine.clone(),
                    trace,
                    center_solves,
                    foot_miss: self.foot_miss.get(),
                    side_blends,
                });
                self.solved_spines.insert(key, &solved);
                landing.share(solved);
            }
        }
        spine
    }

    /// Admit the resource operations and centre solves of `solved` and leave
    /// the state it left, or `false` when the decode would refuse them.
    fn take_over(&self, solved: &SolvedSpine, members: [&Side<'a, 'ctx>; 2]) -> bool {
        let Some(center_solves) = self
            .center_solves
            .get()
            .checked_add(solved.center_solves)
            .filter(|spent| *spent <= MAX_CENTER_SOLVES)
        else {
            return false;
        };
        if self.refusal.borrow().is_some() || !self.ctx.accept_trace(&solved.trace) {
            return false;
        }
        self.center_solves.set(center_solves);
        // Only a centre solve sets the foot miss.
        if solved.center_solves > 0 {
            self.foot_miss.set(solved.foot_miss);
        }
        // Equal keys name side blends of one shape, and so as many.
        for (blend, state) in side_blends(members).iter().zip(&solved.side_blends) {
            state.restore(blend);
        }
        true
    }

    /// The content of what the exact spine of `members` solves from, or
    /// `None` when a content does not key or a blend among the side
    /// candidates has been used.
    fn spine_key(&self, members: [&Side<'a, 'ctx>; 2]) -> Option<CompactInputKey> {
        let mut key = CompactInputKey::default();
        key.curve(self.spine)?;
        key.numbers(&[self.radius])?;
        let mut aliases = KeyAliases::new();
        for member in members {
            member.write_key(&mut key, &mut aliases)?;
        }
        Some(key)
    }

    fn solve_spine(
        &self,
        nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        members: [&Side<'a, 'ctx>; 2],
    ) -> Option<ExactSpine> {
        let [lower, upper] = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints();
        let mut knots: Vec<f64> = nurbs.knots().as_slice().to_vec();
        knots.dedup();
        knots.retain(|knot| (lower..=upper).contains(knot));
        let step = TRACK_DIFFERENCE_STEP;
        let hoisted_storage = [
            match members[0] {
                Side::Surface(surface) => super::evaluate::HoistedFoot::new(surface),
                _ => None,
            },
            match members[1] {
                Side::Surface(surface) => super::evaluate::HoistedFoot::new(surface),
                _ => None,
            },
        ];
        let hoisted_refs = [hoisted_storage[0].as_ref(), hoisted_storage[1].as_ref()];
        // Between knots the centers are smooth: a central difference.
        let node = |s: f64| -> Option<SpineNode> {
            let (before, after) = ((s - step).max(lower), (s + step).min(upper));
            let difference = self
                .solve_center_with_feet(after, members, hoisted_refs)?
                .vector_from(self.solve_center_with_feet(before, members, hoisted_refs)?);
            let span = after - before;
            let derivative = cadmpeg_ir::math::Vector3::new(
                difference.x / span,
                difference.y / span,
                difference.z / span,
            );
            Some((
                s,
                self.solve_center_with_feet(s, members, hoisted_refs)?,
                [derivative; 2],
            ))
        };
        // At a knot, a difference across it would average the turn of the
        // chart into both derivatives, and no piece ending there would come
        // within the tolerance however short. Each side takes a second-order
        // one-sided difference; a domain end has one side.
        let knot_node = |s: f64| -> Option<SpineNode> {
            let center = self.solve_center_with_feet(s, members, hoisted_refs)?;
            let side = |toward: f64| -> Option<cadmpeg_ir::math::Vector3> {
                let (near, far) = (s + toward * step, s + toward * 2.0 * step);
                if !(lower..=upper).contains(&far) {
                    return None;
                }
                let (near, far) = (
                    self.solve_center_with_feet(near, members, hoisted_refs)?,
                    self.solve_center_with_feet(far, members, hoisted_refs)?,
                );
                let lane = |c: f64, n: f64, f: f64| (4.0 * n - 3.0 * c - f) / (toward * 2.0 * step);
                Some(cadmpeg_ir::math::Vector3::new(
                    lane(center.x, near.x, far.x),
                    lane(center.y, near.y, far.y),
                    lane(center.z, near.z, far.z),
                ))
            };
            let arriving = if s > lower { Some(side(-1.0)?) } else { None };
            let leaving = if s < upper { Some(side(1.0)?) } else { None };
            let (arriving, leaving) = match (arriving, leaving) {
                (Some(arriving), Some(leaving)) => (arriving, leaving),
                (Some(only), None) | (None, Some(only)) => (only, only),
                (None, None) => return None,
            };
            Some((s, center, [arriving, leaving]))
        };
        // Where the supports touch at an end of the chart, the contacts of the
        // last sections close to one point. Within the rounding of the supports
        // the solved centers there leave the locus sideways, away from the
        // stored end. One piece from a center further inside then reaches the
        // end, when the ball along it touches both supports.
        let closing = |end: SpineNode, inner: SpineNode| -> Option<SpineNode> {
            let span = end.0 - inner.0;
            let chord = end.1.vector_from(inner.1);
            let from = inner.2[usize::from(span > 0.0)];
            let derivative = cadmpeg_ir::math::Vector3::new(
                2.0 * chord.x / span - from.x,
                2.0 * chord.y / span - from.y,
                2.0 * chord.z / span - from.z,
            );
            let closed = (end.0, end.1, [derivative; 2]);
            let piece = if span > 0.0 {
                [inner, closed]
            } else {
                [closed, inner]
            };
            for fraction in CHECK_FRACTIONS {
                let center = hermite_spine_point(&piece, inner.0 + fraction * span)?;
                for (member, hoisted) in members.into_iter().zip(hoisted_refs) {
                    let (foot, _) = match (hoisted, member) {
                        (Some(hoisted), Side::Surface(surface)) => hoisted.foot(surface, center),
                        _ => self.side_normal(member, center),
                    }?;
                    let miss = (foot.distance(center) - self.radius).abs();
                    let touches = miss <= CONTACT_RADIUS_RELATIVE * self.radius;
                    if !touches {
                        return None;
                    }
                }
            }
            Some(closed)
        };
        let mut runs = Vec::new();
        let mut run: Vec<SpineNode> = Vec::new();
        for knot in knots {
            let Some(end) = knot_node(knot) else {
                if run.len() > 1 {
                    runs.push(std::mem::take(&mut run));
                }
                run.clear();
                continue;
            };
            let start = run.last().copied();
            let extended = start.is_some_and(|start| {
                if self
                    .extend_spine(&mut run, end, members, hoisted_refs, &node)
                    .is_some()
                {
                    return true;
                }
                let segment = end.0 - start.0;
                let reach = segment * CLOSING_SHARE;
                if end.0 >= upper {
                    let closed = run
                        .iter()
                        .enumerate()
                        .rev()
                        .take_while(|(_, inner)| end.0 - inner.0 <= reach)
                        .find_map(|(index, inner)| Some((index, closing(end, *inner)?)));
                    if let Some((index, closed)) = closed {
                        run.truncate(index + 1);
                        run.push(closed);
                        return true;
                    }
                }
                if start.0 <= lower {
                    let mut span = segment * 0.5_f64.powi(OPENING_HALVINGS);
                    while span <= reach {
                        if let Some(inner) = node(start.0 + span) {
                            if let Some(closed) = closing(start, inner) {
                                let mut opened = vec![closed, inner];
                                if self
                                    .extend_spine(&mut opened, end, members, hoisted_refs, &node)
                                    .is_some()
                                {
                                    run = opened;
                                    return true;
                                }
                            }
                        }
                        span *= 2.0;
                    }
                }
                false
            });
            if !extended {
                if run.len() > 1 {
                    runs.push(std::mem::take(&mut run));
                }
                run = vec![end];
            }
        }
        if run.len() > 1 {
            runs.push(run);
        }
        (!runs.is_empty()).then_some(ExactSpine { runs })
    }

    /// Extend `run` to `end` by Hermite pieces within
    /// [`SPINE_CACHE_TOLERANCE_MM`] of solved centers, or `None` when a
    /// center between them does not solve; the pieces already admitted stay.
    fn extend_spine(
        &self,
        run: &mut Vec<SpineNode>,
        end: SpineNode,
        members: [&Side<'a, 'ctx>; 2],
        hoisted_feet: [Option<&super::evaluate::HoistedFoot>; 2],
        node: &impl Fn(f64) -> Option<SpineNode>,
    ) -> Option<()> {
        let mut stack = vec![(end, 0_usize)];
        while let Some((end, depth)) = stack.pop() {
            let start = *run.last()?;
            let middle = start.0.midpoint(end.0);
            let exact = self.solve_center_with_feet(middle, members, hoisted_feet)?;
            let err = hermite_spine_point(&[start, end], middle)?.distance(exact);
            if err <= SPINE_CACHE_TOLERANCE_MM
                || (depth >= MAX_SPINE_CACHE_DEPTH && err <= SPINE_CACHE_LIMIT_MM)
            {
                run.push(end);
            } else if depth >= MAX_SPINE_CACHE_DEPTH {
                return None;
            } else {
                stack.push((end, depth + 1));
                stack.push((node(middle)?, depth + 1));
            }
        }
        Some(())
    }

    /// The ball center at spine parameter `s` solved from the stored spine
    /// point by Newton steps on the two offsets.
    #[cfg(test)]
    fn solve_center(&self, s: f64, members: [&Side<'a, 'ctx>; 2]) -> Option<Point3> {
        let hoisted_feet = [
            match members[0] {
                Side::Surface(surface) => super::evaluate::HoistedFoot::new(surface),
                _ => None,
            },
            match members[1] {
                Side::Surface(surface) => super::evaluate::HoistedFoot::new(surface),
                _ => None,
            },
        ];
        self.solve_center_with_feet(
            s,
            members,
            [hoisted_feet[0].as_ref(), hoisted_feet[1].as_ref()],
        )
    }

    fn solve_center_with_feet(
        &self,
        s: f64,
        members: [&Side<'a, 'ctx>; 2],
        hoisted_feet: [Option<&super::evaluate::HoistedFoot>; 2],
    ) -> Option<Point3> {
        self.foot_miss.set(None);
        let solves = self.center_solves.get() + 1;
        self.center_solves.set(solves);
        if solves > MAX_CENTER_SOLVES {
            return None;
        }
        let mut current = self.spine_point(s)?;
        let mut last_step = f64::INFINITY;
        for _ in 0..MAX_CENTER_STEPS {
            let mut planes = [(current, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 0.0)); 2];
            for slot in 0..2 {
                let foot_res = match (hoisted_feet[slot], members[slot]) {
                    (Some(hoisted), Side::Surface(surface)) => hoisted.foot(surface, current),
                    _ => self.side_normal(members[slot], current),
                };
                let Some((foot, normal)) = foot_res else {
                    self.foot_miss.set(Some(slot));
                    return None;
                };
                let side = if current.vector_from(foot).dot(normal) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                let offset = Point3::new(
                    foot.x + normal.x * side * self.radius,
                    foot.y + normal.y * side * self.radius,
                    foot.z + normal.z * side * self.radius,
                );
                planes[slot] = (offset, normal);
            }
            let [(a, na), (b, nb)] = planes;
            let cross = na.cross(nb);
            let (aa, ab, bb) = (na.dot(na), na.dot(nb), nb.dot(nb));
            let ra = na.dot(a.vector_from(current));
            let rb = nb.dot(b.vector_from(current));
            let next = if cross.dot(cross) < MIN_CENTER_TRANSVERSALITY {
                // Where the supports touch, their offsets are one plane: the
                // center moves onto it along its normal and keeps its
                // position along the spine.
                let (ua, ub) = (ra / aa.sqrt(), rb / bb.sqrt());
                let flip = if ab < 0.0 { -1.0 } else { 1.0 };
                let gap = ua - flip * ub;
                if !(gap.abs() <= COINCIDENT_OFFSETS_MM && gap.is_finite()) {
                    return None;
                }
                if ua.abs().max(ub.abs()) <= COINCIDENT_OFFSETS_MM {
                    return Some(current);
                }
                let along = ua.midpoint(flip * ub) / aa.sqrt();
                Point3::new(
                    current.x + along * na.x,
                    current.y + along * na.y,
                    current.z + along * na.z,
                )
            } else {
                let determinant = aa * bb - ab * ab;
                let la = (ra * bb - rb * ab) / determinant;
                let lb = (rb * aa - ra * ab) / determinant;
                Point3::new(
                    current.x + la * na.x + lb * nb.x,
                    current.y + la * na.y + lb * nb.y,
                    current.z + la * na.z + lb * nb.z,
                )
            };
            if !(next.x.is_finite() && next.y.is_finite() && next.z.is_finite()) {
                return None;
            }
            let step = next.distance(current);
            current = next;
            if step <= CENTER_STEP_TOLERANCE_MM.max(super::evaluate::rounding_scale(current)) {
                return Some(current);
            }
            last_step = step;
        }
        // A side that is itself a blend places its feet only to the
        // accuracy of its own centre curve, so the steps stop shrinking above
        // the tolerance. Once they run out, a final step within that accuracy
        // has converged.
        let nested = members.iter().any(|side| matches!(side, Side::Blend(_)));
        (nested && last_step <= SPINE_CACHE_TOLERANCE_MM).then_some(current)
    }

    fn spine_point(&self, s: f64) -> Option<Point3> {
        if let Some(polyline) = &self.polyline {
            return polyline.point(s);
        }
        match super::evaluate::curve_point(self.ctx, self.spine, s) {
            Ok(point) => point.map(cadmpeg_ir::units::FinitePoint3::get),
            Err(error) => {
                self.refusal.borrow_mut().get_or_insert(error);
                None
            }
        }
    }

    /// The exact homogeneous section at spine parameter `s`.
    fn section(&self, s: f64) -> Option<SectionPoles> {
        self.foot_miss.set(None);
        let Some(center) = self.center(s) else {
            self.fail(match self.foot_miss.get() {
                Some(side) => FitFailure::Foot { side, s },
                None => FitFailure::Center { s },
            });
            return None;
        };
        let mut contacts = [center; 2];
        for (side, contact) in contacts.iter_mut().enumerate() {
            let Some(found) = self.contact(side, center) else {
                self.fail(FitFailure::Contact { side, s });
                return None;
            };
            *contact = found;
        }
        let [first, second] = contacts;
        let a = first.vector_from(center);
        let b = second.vector_from(center);
        let cosine = (a.dot(b) / (self.radius * self.radius)).clamp(-1.0, 1.0);
        let angle = cosine.acos();
        if std::f64::consts::PI - angle < MIN_HALF_TURN_GAP {
            self.fail(FitFailure::HalfTurn { s });
            return None;
        }
        let middle = Point3::new(
            center.x + (a.x + b.x) / (1.0 + cosine),
            center.y + (a.y + b.y) / (1.0 + cosine),
            center.z + (a.z + b.z) / (1.0 + cosine),
        );
        let weight = (angle / 2.0).cos();
        Some([
            [first.x, first.y, first.z, 1.0],
            [
                middle.x * weight,
                middle.y * weight,
                middle.z * weight,
                weight,
            ],
            [second.x, second.y, second.z, 1.0],
        ])
    }

    /// The point of side `side` nearest the ball center, which lies one
    /// radius from it.
    fn contact(&self, side: usize, center: Point3) -> Option<Point3> {
        let (contact, _) = self.side_foot(side, center)?;
        ((contact.distance(center) - self.radius).abs() <= CONTACT_RADIUS_RELATIVE * self.radius)
            .then_some(contact)
    }

    /// The derivative of the homogeneous section along the spine, by central
    /// difference inside `domain`.
    fn derivative(&self, s: f64, [low, high]: [f64; 2]) -> Option<SectionPoles> {
        let step = (high - low) * DIFFERENCE_STEP_FRACTION;
        let (before, after) = ((s - step).max(low), (s + step).min(high));
        let (a, b) = (self.section(before)?, self.section(after)?);
        let span = after - before;
        let mut derivative = [[0.0; 4]; 3];
        for row in 0..3 {
            for lane in 0..4 {
                derivative[row][lane] = (b[row][lane] - a[row][lane]) / span;
            }
        }
        Some(derivative)
    }

    /// Append the fitted nodes after `start` up to and including `end`, and
    /// raise `largest` to each departure accepted.
    fn split(
        &self,
        start: Node,
        end: Node,
        domain: [f64; 2],
        depth: usize,
        out: &mut Vec<Node>,
        largest: &mut f64,
    ) -> Option<()> {
        let s = start.0.midpoint(end.0);
        let exact = self.section(s)?;
        let patch = hermite_patch(&start, &end);
        let mut departure: f64 = 0.0;
        for t in CHECK_FRACTIONS {
            let fitted = Point3::from(patch.point(0.5, t)?);
            departure = departure.max(fitted.distance(arc_point(&exact, t)));
        }
        if departure <= BLEND_FIT_TOLERANCE_MM
            || (depth >= MAX_SPLIT_DEPTH && departure <= BLEND_FIT_LIMIT_MM)
        {
            *largest = largest.max(departure);
            out.push(end);
            return Some(());
        }
        if depth >= MAX_SPLIT_DEPTH || out.len() >= MAX_SPANS {
            return None;
        }
        let middle = (s, exact, self.derivative(s, domain)?);
        self.split(start, middle, domain, depth + 1, out, largest)?;
        self.split(middle, end, domain, depth + 1, out, largest)
    }
}

/// The cubic Hermite patch between two nodes.
fn hermite_patch(start: &Node, end: &Node) -> BlendPatch {
    let span = end.0 - start.0;
    let mut ahead = start.1;
    let mut behind = end.1;
    for row in 0..3 {
        for lane in 0..4 {
            ahead[row][lane] += start.2[row][lane] * span / 3.0;
            behind[row][lane] -= end.2[row][lane] * span / 3.0;
        }
    }
    BlendPatch {
        range: [start.0, end.0],
        poles: [start.1, ahead, behind, end.1],
    }
}

/// The point of a homogeneous rational quadratic section at `t`.
fn arc_point(section: &SectionPoles, t: f64) -> Point3 {
    let [x, y, z, weight] = value(section, t);
    Point3::new(x / weight, y / weight, z / weight)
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

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::units::UnitVector3;

    use std::rc::Rc;

    use super::Side;

    const EPS_PARAMETER_E9: f64 = 1.0e-9;
    const EPS_PARAMETER_E6: f64 = 1.0e-6;
    const EPS_SAME_POINT_E12: f64 = 1.0e-12;
    const EPS_SAME_POINT_E9: f64 = 1.0e-9;
    const EPS_ORTHO: f64 = 1.0e-9;
    const EPS_COORD_E12: f64 = 1.0e-12;

    fn plane(origin: Point3, normal: Vector3, reference: Vector3) -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(origin, normal, reference).unwrap(),
        ))
    }

    /// The points of a face whose edges give no sample beside their ends.
    fn ends(vertices: &[Point3]) -> super::FacePoints<'_> {
        super::FacePoints {
            vertices,
            boundary: vertices,
        }
    }

    /// The plane z = 0.
    fn floor_plane() -> SurfaceGeometry {
        plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
    }

    /// The plane x = 0.
    fn wall_plane() -> SurfaceGeometry {
        plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
    }

    /// The spine parameter nearest (2, 0, 0) from a seed just below the end of
    /// a square path whose last pole is `last`.
    fn parameter_past_the_seam(last: Point3) -> f64 {
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            last,
        ];
        let spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 10.0, 20.0, 30.0, 40.0, 40.0],
                points.to_vec(),
                None,
                false,
            )
            .unwrap(),
        ));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let ball = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [Vec::new(), Vec::new()],
            1.0,
            &solved_spines,
        );
        *ball.last_parameter.borrow_mut() = Some(39.9);
        ball.nearest_spine_parameter(Point3::new(2.0, 0.0, 0.0))
            .unwrap()
    }

    #[test]
    fn nearest_on_a_translated_circle_allows_difference_rounding() {
        let floor = floor_plane();
        let spine = polyline(
            &[0.0, 2.0],
            &[Point3::new(70.0, 50.0, 0.0), Point3::new(30.0, 70.0, 0.0)],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&floor)]],
            1.0,
            &solved_spines,
        );
        for angle in [0.123_456_789_f64, 0.734_567_891, 1.345_678_912] {
            let point = Point3::new(50.0 + 23.0 * angle.cos(), 50.0 + 23.0 * angle.sin(), 0.0);
            let (_, foot, _) = geometry
                .nearest_on(point, |s| {
                    Some(Point3::new(
                        50.0 + 20.0 * s.cos(),
                        50.0 + 20.0 * s.sin(),
                        0.0,
                    ))
                })
                .unwrap();
            let expected = Point3::new(50.0 + 20.0 * angle.cos(), 50.0 + 20.0 * angle.sin(), 0.0);
            assert!(foot.distance(expected) < 1.0e-6);
        }
    }

    #[test]
    fn nearest_on_a_curve_with_a_step_below_its_accuracy_converges() {
        // The curve steps along itself by less than the cached spine's
        // departure at the nearest parameter, so no parameter reaches the
        // convergence tolerance.
        let floor = floor_plane();
        let spine = line(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&floor)]],
            1.0,
            &solved_spines,
        );
        let nearest = 0.0123;
        let jump = 0.5 * super::SPINE_CACHE_TOLERANCE_MM;
        let (_, foot, _) = geometry
            .nearest_on(Point3::new(1000.0 * nearest, 3.0, 0.0), |s| {
                let x = 1000.0 * s + if s < nearest { -jump } else { jump };
                Some(Point3::new(x, 0.0, 0.0))
            })
            .unwrap();
        let expected = Point3::new(1000.0 * nearest, 0.0, 0.0);
        assert!(
            foot.distance(expected) <= super::SPINE_CACHE_TOLERANCE_MM,
            "{foot:?}"
        );
    }

    #[test]
    fn a_spine_inversion_crosses_the_seam_of_a_closed_spine() {
        let parameter = parameter_past_the_seam(Point3::new(0.0, 0.0, 0.0));
        assert!((parameter - 2.0).abs() < EPS_PARAMETER_E6, "{parameter}");
    }

    #[test]
    fn a_spine_inversion_stays_in_its_window_on_an_open_spine() {
        let parameter = parameter_past_the_seam(Point3::new(0.0, 1.0, 0.0));
        assert!(parameter > 35.0, "{parameter}");
    }

    /// A line spine through `origin` along `direction`.
    fn line(origin: Point3, direction: Vector3) -> CurveGeometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(origin).unwrap(),
            UnitVector3::normalized(direction).unwrap(),
        )))
    }

    #[test]
    fn a_pair_member_is_the_one_the_stored_spine_lies_at_the_radius_from() {
        // A unit ball rolls along y on the floor z = 0 with its center on
        // x = 1, z = 1. The pair's other member, the wall x = 1.05, passes
        // through the ball: a ball solved against both members would touch
        // each at the radius, so only the stored spine tells them apart.
        let floor = floor_plane();
        let wall = plane(
            Point3::new(1.05, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        );
        let spine = line(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
        let vertices = [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0)];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let first =
            super::pair_member(&ctx, &spine, [&floor, &wall], 1.0, ends(&vertices)).unwrap();
        let second =
            super::pair_member(&ctx, &spine, [&wall, &floor], 1.0, ends(&vertices)).unwrap();
        assert_eq!((first, second), (Some(0), Some(1)));
    }

    /// The boundary of the face covers a circular spine from 60 to 300
    /// degrees. The short way between its two vertices is the other part of
    /// the spine, which is on the other side of the plane x = 0 and touches
    /// the plane x = 10.
    #[test]
    fn a_support_pair_on_a_closed_spine_is_tested_where_the_face_lies() {
        let spine = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                10.0,
            )
            .unwrap(),
        ));
        let boundary: Vec<Point3> = (60..=300)
            .step_by(5)
            .map(|degrees| {
                let (sine, cosine) = f64::from(degrees).to_radians().sin_cos();
                Point3::new(10.0 * cosine, 10.0 * sine, 0.0)
            })
            .collect();
        let vertices = [boundary[0], boundary[boundary.len() - 1]];
        let points = super::FacePoints {
            vertices: &vertices,
            boundary: &boundary,
        };
        let across = |x: f64| {
            plane(
                Point3::new(x, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
        };
        let (floor, middle, wall) = (floor_plane(), across(0.0), across(10.0));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let member = super::pair_member(&ctx, &spine, [&floor, &wall], 1.0, points).unwrap();
        assert_eq!(member, Some(0));
        let wedge = super::Wedge::new(&ctx, &spine, [&floor, &middle], points)
            .unwrap()
            .expect("wedge");
        assert_eq!(wedge.outside, [1.0, -1.0]);
    }

    #[test]
    fn a_fitted_blend_on_a_nurbs_support_covers_its_boundary() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

        let floor = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(-4.0, -4.0, 0.0), Point3::new(-4.0, 4.0, 0.0)],
                        vec![Point3::new(4.0, -4.0, 0.0), Point3::new(4.0, 4.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .unwrap(),
        ));
        let wall = wall_plane();
        let spine = line(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
        let vertices = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 1.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        for supports in [[&floor, &wall], [&wall, &floor]] {
            let solved_spines = super::SolvedSpines::default();
            let fit = super::fit(
                &ctx,
                &spine,
                supports.map(Side::Surface),
                1.0,
                ends(&vertices),
                &solved_spines,
            )
            .unwrap()
            .unwrap();
            let surface = SolvedSurfaceGeometry::Nurbs(fit.surface);
            for station in 0..=16 {
                let u = f64::from(station) / 8.0;
                for (v, expected) in [
                    (0.0, Point3::new(1.0, u, 0.0)),
                    (1.0, Point3::new(0.0, u, 1.0)),
                ] {
                    let v = if std::ptr::eq(supports[0], std::ptr::from_ref(&floor)) {
                        v
                    } else {
                        1.0 - v
                    };
                    let point = cadmpeg_ir::eval::surface_partials_solved(&ctx, &surface, u, v)
                        .unwrap()
                        .into_raw()
                        .point;
                    assert!(point.distance(expected) <= super::BLEND_FIT_TOLERANCE_MM);
                }
            }
            for u in [0.0, 2.0] {
                for sample in 0..=16 {
                    let v = f64::from(sample) / 16.0;
                    let point = cadmpeg_ir::eval::surface_partials_solved(&ctx, &surface, u, v)
                        .unwrap()
                        .into_raw()
                        .point;
                    let radial = (point.x - 1.0).hypot(point.z - 1.0);
                    assert!((radial - 1.0).abs() <= super::BLEND_FIT_TOLERANCE_MM);
                    assert!((point.y - u).abs() <= super::BLEND_FIT_TOLERANCE_MM);
                    assert!(point.x <= 1.0 && point.z <= 1.0);
                }
            }
        }
        let outside = vertices.map(|point| Point3::new(point.x, point.y + 20.0, point.z));
        let solved_spines = super::SolvedSpines::default();
        assert!(super::fit(
            &ctx,
            &spine,
            [&floor, &wall].map(Side::Surface),
            1.0,
            ends(&outside),
            &solved_spines,
        )
        .unwrap()
        .is_err());
    }

    #[test]
    fn a_blend_fit_stops_at_the_face_when_the_margin_has_no_contact() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

        let floor = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(-4.0, 0.0, 0.0), Point3::new(-4.0, 2.0, 0.0)],
                        vec![Point3::new(4.0, 0.0, 0.0), Point3::new(4.0, 2.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .unwrap(),
        ));
        let wall = wall_plane();
        let spine = line(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
        let vertices = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 1.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        );
        let widened = super::SpineExtent {
            range: [-0.1, 2.1],
            full_period: false,
        };
        assert!(geometry.fit_over(widened).is_none());
        let station = match geometry.failure.get().unwrap() {
            super::FitFailure::Foot { s, .. }
            | super::FitFailure::Center { s }
            | super::FitFailure::Contact { s, .. } => s,
            failure => panic!("unexpected failure: {failure}"),
        };
        assert!(!(0.0..=2.0).contains(&station));
        geometry.reset_seed();
        let fit = geometry.fit(ends(&vertices)).unwrap();
        let surface = SolvedSurfaceGeometry::Nurbs(fit.surface);
        for u in [0.0, 0.5, 1.0, 1.5, 2.0] {
            for (v, expected) in [
                (0.0, Point3::new(1.0, u, 0.0)),
                (1.0, Point3::new(0.0, u, 1.0)),
            ] {
                let point = cadmpeg_ir::eval::surface_partials_solved(&ctx, &surface, u, v)
                    .unwrap()
                    .into_raw()
                    .point;
                assert!(point.distance(expected) <= super::BLEND_FIT_TOLERANCE_MM);
            }
        }
        let outside = vertices.map(|p| Point3::new(p.x, p.y + 4.0, p.z));
        assert!(geometry.fit(ends(&outside)).is_none());
    }

    #[test]
    fn a_fitted_blend_normal_points_away_from_the_ball_center() {
        // A unit ball between the floor z = 0 and the wall x = 0 has its
        // center on x = 1, z = 1. Neither the spine's direction nor the
        // order of the supports changes the blend's normal.
        let floor = floor_plane();
        let wall = wall_plane();
        let vertices = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 1.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        for direction in [1.0, -1.0] {
            let spine = line(
                Point3::new(1.0, 0.0, 1.0),
                Vector3::new(0.0, direction, 0.0),
            );
            for supports in [[&floor, &wall], [&wall, &floor]] {
                let solved_spines = super::SolvedSpines::default();
                let fitted = super::fit(
                    &ctx,
                    &spine,
                    supports.map(Side::Surface),
                    1.0,
                    ends(&vertices),
                    &solved_spines,
                )
                .unwrap()
                .unwrap()
                .surface;
                let u = fitted.u_knots().as_slice();
                let middle = u[0].midpoint(u[u.len() - 1]);
                let geometry = SolvedSurfaceGeometry::Nurbs(fitted.clone());
                let partials =
                    cadmpeg_ir::eval::surface_partials_solved(&ctx, &geometry, middle, 0.5)
                        .unwrap()
                        .into_raw();
                let mut normal = partials.du.cross(partials.dv);
                if fitted.normal_reversed() {
                    normal = Vector3::new(-normal.x, -normal.y, -normal.z);
                }
                let point = partials.point;
                let center = Point3::new(1.0, point.y, 1.0);
                assert!(normal.dot(point.vector_from(center)) > 0.0);
            }
        }
    }

    #[test]
    fn a_wedge_is_touched_on_a_face_or_on_its_convex_edge() {
        // The material is x <= 0, z <= 0, with the convex edge along y. A
        // ball above the floor and over the material touches the floor, one
        // beside the wall touches the wall, and one beyond both touches the
        // edge.
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = line(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        )
        .unwrap();
        let wedge = Side::Wedge(Box::new(
            super::Wedge::new(&ctx, &spine, [&floor, &wall], ends(&[]))
                .unwrap()
                .unwrap(),
        ));
        for (point, foot) in [
            (Point3::new(-0.5, 2.0, 2.0), Point3::new(-0.5, 2.0, 0.0)),
            (Point3::new(2.0, 2.0, -0.5), Point3::new(0.0, 2.0, -0.5)),
            (Point3::new(1.0, 2.0, 1.0), Point3::new(0.0, 2.0, 0.0)),
        ] {
            let (got, normal) = geometry.side_normal(&wedge, point).unwrap();
            assert!(got.distance(foot) < EPS_SAME_POINT_E9, "{got:?} {foot:?}");
            let toward = point.vector_from(foot);
            let alignment = normal.cross(toward).norm();
            assert!(alignment < EPS_ORTHO * toward.norm(), "{normal:?}");
        }
    }

    /// A polyline spine through `points` at `parameters`.
    fn polyline(parameters: &[f64], points: &[Point3]) -> CurveGeometry {
        let mut knots = vec![parameters[0]];
        knots.extend_from_slice(parameters);
        knots.push(parameters[parameters.len() - 1]);
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                1,
                knots,
                cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                    points: points.to_vec(),
                },
                false,
            )
            .unwrap(),
        ))
    }

    #[test]
    fn a_polyline_spine_reads_as_its_stored_chart() {
        let spine = polyline(
            &[0.0, 1.0, 3.0],
            &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 2.0, 0.0),
                Point3::new(1.0, 2.0, 4.0),
            ],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let chart = super::SpinePolyline::of(&spine).unwrap();
        for s in [0.0, 0.25, 1.0, 2.0, 3.0] {
            let stored = super::super::evaluate::curve_point(&ctx, &spine, s)
                .unwrap()
                .unwrap()
                .get();
            assert!(
                chart.point(s).unwrap().distance(stored) < EPS_SAME_POINT_E12,
                "{s}"
            );
        }
        for s in [-0.5, 3.5] {
            assert!(chart.point(s).is_none());
        }
    }

    #[test]
    fn a_ball_where_its_supports_touch_rests_on_both() {
        // The floor z = 0 and the plane through it facing down touch
        // everywhere: a unit ball on both has its center on z = 1, where the
        // stored spine puts it along the floor. Two parallel planes apart
        // hold no ball of the radius.
        let floor = floor_plane();
        let under = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let above = plane(
            Point3::new(0.0, 0.0, 0.5),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let spine = line(Point3::new(0.3, 0.0, 1.2), Vector3::new(0.0, 1.0, 0.0));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        for other in [&floor, &under] {
            let solved_spines = super::SolvedSpines::default();
            let geometry = super::BlendGeometry::new(
                &ctx,
                &spine,
                [vec![Side::Surface(&floor)], vec![Side::Surface(other)]],
                1.0,
                &solved_spines,
            )
            .unwrap();
            let [first, second] = [&geometry.sides[0][0], &geometry.sides[1][0]];
            let center = geometry.solve_center(2.0, [first, second]).unwrap();
            assert!(
                center.distance(Point3::new(0.3, 2.0, 1.0)) < EPS_SAME_POINT_E9,
                "{center:?}"
            );
        }
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&above)]],
            1.0,
            &solved_spines,
        )
        .unwrap();
        let [first, second] = [&geometry.sides[0][0], &geometry.sides[1][0]];
        assert!(geometry.solve_center(2.0, [first, second]).is_none());
    }

    #[test]
    fn a_point_beyond_a_spine_end_is_nearest_that_end() {
        // A unit ball between the floor z = 0 and the wall x = 0 rolls along
        // y from 0 to 2. The pipe point nearest a point past y = 2 lies on
        // the end section's sphere.
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = polyline(
            &[0.0, 2.0],
            &[Point3::new(1.0, 0.0, 1.0), Point3::new(1.0, 2.0, 1.0)],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        )
        .unwrap();
        let (foot, _) = geometry.pipe_foot(Point3::new(1.0, 2.5, 3.0)).unwrap();
        let end = Point3::new(1.0, 2.0, 1.0);
        let toward = Vector3::new(0.0, 0.5, 2.0);
        let length = toward.norm();
        let expected = Point3::new(
            end.x + toward.x / length,
            end.y + toward.y / length,
            end.z + toward.z / length,
        );
        assert!(foot.distance(expected) < EPS_SAME_POINT_E9, "{foot:?}");
    }

    #[test]
    fn a_fitted_blend_runs_along_its_spine_parameter_from_its_first_support() {
        // A unit ball between the floor z = 0 and the wall x = 0 rolls along
        // y, on a spine chart whose parameter advances 0.0005 per millimetre
        // from y = -1. The face spans y from 0 to 2, parameters 0.0005 to
        // 0.0015, and its surface a twentieth more on each side. At spine
        // parameter t the rail v = 0 is the contact (1, y, 0) on the floor
        // and the rail v = 1 the contact (0, y, 1) on the wall.
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = polyline(
            &[0.0, 0.002],
            &[Point3::new(1.0, -1.0, 1.0), Point3::new(1.0, 3.0, 1.0)],
        );
        let vertices = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 1.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let fitted = super::fit(
            &ctx,
            &spine,
            [Side::Surface(&floor), Side::Surface(&wall)],
            1.0,
            ends(&vertices),
            &solved_spines,
        )
        .unwrap()
        .unwrap();
        // Every section of a ball between two planes is exact on the first
        // spans, so the fit tolerance stays at its floor.
        assert_eq!(fitted.fit_tolerance, super::BLEND_FIT_TOLERANCE_MM);
        let u = fitted.surface.u_knots().as_slice();
        assert!((u[0] - 0.00045).abs() < EPS_PARAMETER_E9, "{u:?}");
        assert!((u[u.len() - 1] - 0.00155).abs() < EPS_PARAMETER_E9, "{u:?}");
        let geometry = SolvedSurfaceGeometry::Nurbs(fitted.surface.clone());
        for t in [0.0005, 0.0008, 0.0015] {
            let y = -1.0 + t / 0.0005;
            for (v, rail) in [
                (0.0, Point3::new(1.0, y, 0.0)),
                (1.0, Point3::new(0.0, y, 1.0)),
            ] {
                let point = cadmpeg_ir::eval::surface_partials_solved(&ctx, &geometry, t, v)
                    .unwrap()
                    .into_raw()
                    .point;
                assert!(
                    point.distance(rail) <= fitted.fit_tolerance,
                    "{t} {v} {point:?}"
                );
            }
        }
    }

    #[test]
    fn a_fitted_blend_breaks_where_its_spine_chart_turns() {
        // A unit ball between the floor z = 0 and the wall x = 0 rolls along
        // y. The stored spine runs on the ball's center line but advances
        // 2000 mm per unit of its parameter before its middle knot and 1000
        // after it, so the sections are linear in the parameter on each side
        // of the knot and a cubic piece through either side is exact. With a
        // node at the knot the fit keeps its seed spans: two on each side.
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = polyline(
            &[0.0, 0.001, 0.003],
            &[
                Point3::new(1.0, -1.0, 1.0),
                Point3::new(1.0, 1.0, 1.0),
                Point3::new(1.0, 3.0, 1.0),
            ],
        );
        let vertices = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 1.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let fitted = super::fit(
            &ctx,
            &spine,
            [Side::Surface(&floor), Side::Surface(&wall)],
            1.0,
            ends(&vertices),
            &solved_spines,
        )
        .unwrap()
        .unwrap()
        .surface;
        let mut knots = fitted.u_knots().as_slice().to_vec();
        knots.dedup();
        assert_eq!(knots.len(), 5, "{knots:?}");
    }

    #[test]
    fn a_wedge_takes_its_outside_from_the_spine_over_its_face() {
        // The floor z = 0 and the wall x = 0 meet along y. Over the face,
        // from y = 0 to 2, the stored spine runs at x = 0.3, z = 0.95, outside
        // both. Its chart runs on 60 mm beyond the face to x = -1.15, behind
        // the wall, farther from it than anywhere over the face.
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = polyline(
            &[0.0, 0.06, 0.063],
            &[
                Point3::new(-1.15, -60.0, 0.95),
                Point3::new(0.3, 0.0, 0.95),
                Point3::new(0.3, 3.0, 0.95),
            ],
        );
        let vertices = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 2.0, 0.0)];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let wedge = super::Wedge::new(&ctx, &spine, [&floor, &wall], ends(&vertices))
            .unwrap()
            .unwrap();
        assert_eq!(wedge.outside, [1.0, 1.0]);
    }

    #[test]
    fn a_point_far_off_a_curved_pipe_finds_its_nearest_section() {
        // A unit ball rolls on the floor z = 0 around the outside of the
        // cylinder of radius 5 about z, so its center runs on the circle of
        // radius 6 at z = 1. From a point 5 inside that circle, which curves
        // toward the point, the pipe's nearest point lies at radius 5 on the
        // point's own bearing.
        let floor = floor_plane();
        let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        ));
        let steps = 9;
        let (parameters, points): (Vec<f64>, Vec<Point3>) = (0..=steps)
            .map(|index| {
                let angle = std::f64::consts::FRAC_PI_2 * f64::from(index) / f64::from(steps);
                (
                    angle * 1.0e-3,
                    Point3::new(6.0 * angle.cos(), 6.0 * angle.sin(), 1.0),
                )
            })
            .unzip();
        let spine = polyline(&parameters, &points);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        )
        .unwrap();
        let bearing = 0.7_f64;
        let point = Point3::new(bearing.cos(), bearing.sin(), 1.0);
        let (foot, _) = geometry.pipe_foot(point).unwrap();
        // The solved spine interpolates the centers within
        // `SPINE_CACHE_TOLERANCE_MM`. Near the circle's center of curvature
        // the distance to the pipe changes with the square of a shift along
        // it, so the foot is held to its distance and to the pipe.
        let radial = foot.x.hypot(foot.y);
        assert!((radial - 5.0).abs() < 1.0e-6, "{foot:?}");
        assert!((foot.z - 1.0).abs() < 1.0e-6, "{foot:?}");
        assert!((foot.distance(point) - 4.0).abs() < 1.0e-6, "{foot:?}");
        let shift = (foot.y.atan2(foot.x) - bearing).abs();
        assert!(shift < 1.0e-3, "{foot:?}");
    }

    #[test]
    fn a_ball_over_a_shared_spine_answers_as_one_that_solves_it() {
        // A unit ball rolls on the floor around the cylinder of radius 5; a
        // ball of radius 0.5 rolls on the floor around that ball's pipe, so
        // its center runs at radius 6 + √2 at z = 0.5.
        let floor = floor_plane();
        let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        ));
        let arc = |radius: f64, height: f64| {
            let (parameters, points): (Vec<f64>, Vec<Point3>) = (0..=9)
                .map(|index| {
                    let angle = std::f64::consts::FRAC_PI_2 * f64::from(index) / 9.0;
                    (
                        angle * 1.0e-3,
                        Point3::new(radius * angle.cos(), radius * angle.sin(), height),
                    )
                })
                .unzip();
            polyline(&parameters, &points)
        };
        let (inner_spine, outer_spine) = (arc(6.0, 1.0), arc(6.0 + 2.0_f64.sqrt(), 0.5));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let bearing = 0.7_f64;
        let point = Point3::new(8.0 * bearing.cos(), 8.0 * bearing.sin(), 0.2);
        let answer = |solved_spines: &super::SolvedSpines| {
            let inner = Rc::new(
                super::BlendGeometry::new(
                    &ctx,
                    &inner_spine,
                    [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
                    1.0,
                    solved_spines,
                )
                .unwrap(),
            );
            let outer = super::BlendGeometry::new(
                &ctx,
                &outer_spine,
                [
                    vec![Side::Surface(&floor)],
                    vec![Side::Blend(Rc::clone(&inner))],
                ],
                0.5,
                solved_spines,
            )
            .unwrap();
            let foot = outer.pipe_foot(point);
            format!(
                "{foot:?} {} {:?} {} {:?}",
                inner.center_solves.get(),
                inner.last_parameter.borrow(),
                outer.center_solves.get(),
                outer.last_parameter.borrow(),
            )
        };
        let shared = super::SolvedSpines::default();
        let solved = answer(&shared);
        assert_eq!(shared.lock().spines.len(), 2, "{solved}");
        assert!(solved.starts_with("Some("), "{solved}");
        assert_eq!(answer(&shared), solved);
        assert_eq!(answer(&super::SolvedSpines::default()), solved);

        let full = super::SolvedSpines::default();
        full.lock().bytes = super::SOLVED_SPINE_BYTES;
        assert_eq!(answer(&full), solved);
        assert!(full.lock().spines.is_empty());
        assert_eq!(full.lock().bytes, super::SOLVED_SPINE_BYTES);
        assert_eq!(answer(&full), solved);
    }

    #[test]
    fn an_exact_spine_answers_only_inside_its_runs() {
        let node = |s: f64| {
            (
                s,
                Point3::new(s, 0.0, 0.0),
                [Vector3::new(1.0, 0.0, 0.0); 2],
            )
        };
        let spine = super::ExactSpine {
            runs: vec![vec![node(0.0), node(1.0)], vec![node(2.0), node(3.0)]],
        };
        assert!((spine.point(0.5).unwrap().x - 0.5).abs() < EPS_COORD_E12);
        assert!((spine.point(2.5).unwrap().x - 2.5).abs() < EPS_COORD_E12);
        assert!(spine.point(1.5).is_none());
        assert!(spine.point(3.5).is_none());
    }

    #[test]
    fn an_exact_spine_runs_through_a_knot_where_its_chart_changes_speed() {
        // A unit ball between the floor z = 0 and the wall x = 0 has its
        // centers on x = 1, z = 1. The chart runs along that line at speed
        // 1 up to its knot at 1 and at speed 2 beyond it, so the centers
        // turn in speed there.
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = polyline(
            &[0.0, 1.0, 2.0],
            &[
                Point3::new(1.0, 0.0, 1.0),
                Point3::new(1.0, 1.0, 1.0),
                Point3::new(1.0, 3.0, 1.0),
            ],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        )
        .unwrap();
        let exact = geometry.exact_spine([0, 0]).unwrap();
        assert_eq!(exact.runs.len(), 1);
        for (s, y) in [(0.5, 0.5), (1.0, 1.0), (1.5, 2.0), (2.0, 3.0)] {
            let center = exact.point(s).unwrap();
            assert!(
                center.distance(Point3::new(1.0, y, 1.0)) < EPS_SAME_POINT_E9,
                "{s}: {center:?}"
            );
        }
    }

    #[test]
    fn a_ball_between_parallel_supports_names_the_centre_it_cannot_solve() {
        // A unit ball rolling along y cannot touch both z = 0 and z = 5.
        let floor = floor_plane();
        let ceiling = plane(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let spine = line(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
        let vertices = [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0)];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let failure = super::fit(
            &ctx,
            &spine,
            [Side::Surface(&floor), Side::Surface(&ceiling)],
            1.0,
            ends(&vertices),
            &solved_spines,
        )
        .unwrap()
        .map(|_| ())
        .unwrap_err();
        assert!(
            matches!(failure, super::FitFailure::Center { .. }),
            "{failure:?}"
        );
    }

    /// A ball of radius 2 in the corner of the floor `z = 0` and the wall
    /// `x = 0`: its centres lie on the line `x = z = 2`, which the stored
    /// spine charts 0.01 above.
    fn corner_feet(point: Point3, side: Option<usize>) -> (Point3, Vector3) {
        let floor = floor_plane();
        let wall = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        );
        let spine = polyline(
            &[0.0, 10.0],
            &[Point3::new(2.0, 0.0, 2.01), Point3::new(2.0, 10.0, 2.01)],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
            2.0,
            &solved_spines,
        )
        .unwrap();
        let found = match side {
            Some(side) => geometry.track_point(side, point),
            None => geometry.pipe_foot(point),
        };
        assert!(geometry.take_refusal().is_none());
        found.unwrap()
    }

    #[test]
    fn a_pipe_foot_lies_at_the_radius_from_the_exact_centre() {
        let (foot, normal) = corner_feet(Point3::new(7.0, 3.0, 3.0), None);
        let length = 26.0_f64.sqrt();
        let expected = Point3::new(2.0 + 10.0 / length, 3.0, 2.0 + 2.0 / length);
        assert!(foot.distance(expected) <= EPS_SAME_POINT_E9, "{foot:?}");
        assert!((normal.x - 5.0 / length).abs() <= EPS_ORTHO, "{normal:?}");
    }

    #[test]
    fn a_track_point_is_the_contact_on_its_support() {
        let (contact, tangent) = corner_feet(Point3::new(2.2, 4.0, 0.3), Some(0));
        assert!(
            contact.distance(Point3::new(2.0, 4.0, 0.0)) <= EPS_SAME_POINT_E9,
            "{contact:?}"
        );
        assert!((tangent.y - 1.0).abs() <= EPS_ORTHO, "{tangent:?}");
    }

    #[test]
    fn nearest_on_a_curve_converges_where_each_step_halves_the_residual() {
        // Inside a circle of radius 20, at 11 from its center, each step
        // leaves 9/20 of the residual: less than half, so the steps take no
        // secant, and sixteen of them stop above the accuracy of the curve.
        let floor = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let spine = polyline(
            &[0.0, 2.0],
            &[Point3::new(70.0, 50.0, 0.0), Point3::new(30.0, 70.0, 0.0)],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&floor)]],
            1.0,
            &solved_spines,
        );
        let circle = |s: f64| {
            Some(Point3::new(
                50.0 + 20.0 * s.cos(),
                50.0 + 20.0 * s.sin(),
                0.0,
            ))
        };
        let angle = 0.8_f64;
        let inside = Point3::new(50.0 + 11.0 * angle.cos(), 50.0 + 11.0 * angle.sin(), 0.0);
        let (s, foot, _) = geometry
            .nearest_on_from(0.4, super::MAX_NEAREST_STEPS, inside, circle)
            .unwrap();
        assert!((s - angle).abs() < EPS_PARAMETER_E6, "{s}");
        assert!(foot.distance(circle(angle).unwrap()) <= super::SPINE_CACHE_TOLERANCE_MM);

        // Near the circle the steps reach the accuracy of the curve before they
        // run out, and no secant step follows. Each step evaluates the curve
        // at its parameter and on both sides of it.
        let near = Point3::new(50.0 + 19.0 * angle.cos(), 50.0 + 19.0 * angle.sin(), 0.0);
        let evaluations = std::cell::Cell::new(0);
        let counted = |s: f64| {
            evaluations.set(evaluations.get() + 1);
            circle(s)
        };
        let (s, _, _) = geometry
            .nearest_on_from(0.79, super::MAX_NEAREST_STEPS, near, counted)
            .unwrap();
        assert!((s - angle).abs() < EPS_PARAMETER_E6, "{s}");
        assert!(evaluations.get() <= 3 * super::MAX_NEAREST_STEPS);
    }

    #[test]
    fn a_ball_rolls_inside_the_bend_of_another_blend() {
        // A unit ball rolls on the floor around the cylinder of radius 5, its
        // center at radius 6. A ball of radius 2.2 between the floor and that
        // ball's pipe has its center at radius 6 - 2·√2.2, about half way to
        // the axis, where each step of a foot on the pipe about halves the
        // residual. The pipe's stored chart has three points.
        let floor = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        ));
        let arc = |radius: f64, height: f64, pieces: u32| {
            let (parameters, points): (Vec<f64>, Vec<Point3>) = (0..=pieces)
                .map(|index| {
                    let angle = std::f64::consts::FRAC_PI_2 * f64::from(index) / f64::from(pieces);
                    (
                        angle * 1.0e-3,
                        Point3::new(radius * angle.cos(), radius * angle.sin(), height),
                    )
                })
                .unzip();
            polyline(&parameters, &points)
        };
        let ball = 2.2_f64;
        let ring = 6.0 - 2.0 * ball.sqrt();
        let (inner_spine, outer_spine) = (arc(6.0, 1.0, 2), arc(ring, ball, 3));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let inner = Rc::new(
            super::BlendGeometry::new(
                &ctx,
                &inner_spine,
                [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
                1.0,
                &solved_spines,
            )
            .unwrap(),
        );
        // The two balls touch on the line of their centers.
        let share = ball / (1.0 + ball);
        let pipe_radius = ring + (6.0 - ring) * share;
        let pipe_height = ball + (1.0 - ball) * share;
        let vertices = [
            Point3::new(ring, 0.0, 0.0),
            Point3::new(pipe_radius, 0.0, pipe_height),
            Point3::new(0.0, ring, 0.0),
            Point3::new(0.0, pipe_radius, pipe_height),
        ];
        let fitted = super::fit(
            &ctx,
            &outer_spine,
            [Side::Surface(&floor), Side::Blend(inner)],
            ball,
            ends(&vertices),
            &solved_spines,
        )
        .unwrap()
        .unwrap();
        let surface = SolvedSurfaceGeometry::Nurbs(fitted.surface);
        for station in 0..=12 {
            let u = std::f64::consts::FRAC_PI_2 * 1.0e-3 * f64::from(station) / 12.0;
            for (v, radius, height) in [(0.0, ring, 0.0), (1.0, pipe_radius, pipe_height)] {
                let point = cadmpeg_ir::eval::surface_partials_solved(&ctx, &surface, u, v)
                    .unwrap()
                    .into_raw()
                    .point;
                let miss = (point.x.hypot(point.y) - radius).hypot(point.z - height);
                assert!(miss <= 2.0 * fitted.fit_tolerance, "{u} {v} {point:?}");
            }
        }
    }

    /// A ball of radius 0.5 between a torus of radii 5 and 1 about z and the
    /// plane `x = 4 + gap`, which touches the torus at (4, 0, 0) when `gap`
    /// is zero. The centers run to (3.5, 0, 0), where both contacts are that
    /// point. The chart runs toward the tip, or from it when `from_tip`.
    fn fit_to_a_tip(gap: f64, from_tip: bool) -> Result<super::BlendFit, super::FitFailure> {
        let wall = plane(
            Point3::new(4.0 + gap, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        );
        let torus = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
                1.0,
            )
            .unwrap(),
        ));
        // Centers 1.5 from the ring of radius 5, in the plane x = 3.5.
        let center = |y: f64| {
            let across = 3.5_f64.hypot(y) - 5.0;
            Point3::new(3.5, y, (2.25 - across * across).max(0.0).sqrt())
        };
        let mut points = [1.0, 0.6, 0.25, 0.0].map(center);
        if from_tip {
            points.reverse();
        }
        let mut parameters = vec![0.0];
        for pair in points.windows(2) {
            parameters.push(parameters[parameters.len() - 1] + 1.0e-3 * pair[0].distance(pair[1]));
        }
        let spine = polyline(&parameters, &points);
        let wide = center(1.0);
        let ring = Point3::new(
            5.0 * 3.5 / 3.5_f64.hypot(1.0),
            5.0 / 3.5_f64.hypot(1.0),
            0.0,
        );
        let on_torus = Point3::new(
            wide.x + (ring.x - wide.x) / 3.0,
            wide.y + (ring.y - wide.y) / 3.0,
            wide.z + (ring.z - wide.z) / 3.0,
        );
        let vertices = [
            Point3::new(4.0, wide.y, wide.z),
            on_torus,
            Point3::new(4.0, 0.0, 0.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        super::fit(
            &ctx,
            &spine,
            [Side::Surface(&wall), Side::Surface(&torus)],
            0.5,
            ends(&vertices),
            &solved_spines,
        )
        .unwrap()
    }

    #[test]
    fn a_blend_runs_to_the_tip_where_its_supports_touch() {
        // A gap of 3e-8 is within the distance at which two offsets coincide,
        // but it turns the solved centers sideways before the tip.
        for gap in [0.0, 3.0e-8, -3.0e-8] {
            for from_tip in [false, true] {
                let fitted = fit_to_a_tip(gap, from_tip)
                    .unwrap_or_else(|failure| panic!("{gap} {from_tip}: {failure}"));
                let u = fitted.surface.u_knots().as_slice();
                let tip = if from_tip { u[0] } else { u[u.len() - 1] };
                let surface = SolvedSurfaceGeometry::Nurbs(fitted.surface.clone());
                let arena = DecodeArena::new();
                let policy = DecodePolicy::service();
                let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
                for v in [0.0, 0.5, 1.0] {
                    let point = cadmpeg_ir::eval::surface_partials_solved(&ctx, &surface, tip, v)
                        .unwrap()
                        .into_raw()
                        .point;
                    assert!(
                        point.distance(Point3::new(4.0, 0.0, 0.0)) <= super::BLEND_FIT_TOLERANCE_MM,
                        "{gap} {from_tip} {point:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_blend_stays_refused_where_no_ball_reaches_the_tip() {
        // 0.01 apart, the supports hold no ball of the radius at the tip.
        for gap in [0.01, -0.01] {
            for from_tip in [false, true] {
                assert!(fit_to_a_tip(gap, from_tip).is_err(), "{gap} {from_tip}");
            }
        }
    }

    #[test]
    fn a_spine_chart_longer_than_the_face_leaves_the_fit_on_the_face() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

        // The floor z = 0 ends at y = 0 and y = 2, where the face ends too.
        // The chart runs on beyond the floor at one end, or at both.
        let floor = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(-4.0, 0.0, 0.0), Point3::new(-4.0, 2.0, 0.0)],
                        vec![Point3::new(4.0, 0.0, 0.0), Point3::new(4.0, 2.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .unwrap(),
        ));
        let wall = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        );
        let vertices = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(0.0, 2.0, 1.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        for [from, to] in [[0.0, 5.0], [-3.0, 2.0], [-3.0, 5.0]] {
            let spine = polyline(
                &[from * 1.0e-3, 1.0e-3, to * 1.0e-3],
                &[
                    Point3::new(1.0, from, 1.0),
                    Point3::new(1.0, 1.0, 1.0),
                    Point3::new(1.0, to, 1.0),
                ],
            );
            let solved_spines = super::SolvedSpines::default();
            let fitted = super::fit(
                &ctx,
                &spine,
                [Side::Surface(&floor), Side::Surface(&wall)],
                1.0,
                ends(&vertices),
                &solved_spines,
            )
            .unwrap()
            .unwrap_or_else(|failure| panic!("{from} {to}: {failure}"));
            let u = fitted.surface.u_knots().as_slice();
            assert!(u[0].abs() < EPS_PARAMETER_E9, "{u:?}");
            assert!((u[u.len() - 1] - 0.002).abs() < EPS_PARAMETER_E9, "{u:?}");
        }
    }

    /// A ball of radius 2 between the floor and a boss of radius 10 about z
    /// covers the boundary from angle 0 to `sweep`, on a circular spine, on its
    /// polyline charts whose ends meet exactly and within rounding, and on its
    /// rational spline. The vertices are the ends of that boundary.
    #[test]
    fn a_blend_on_a_closed_spine_covers_the_side_of_its_boundary() {
        use std::f64::consts::TAU;

        let floor = floor_plane();
        let boss = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                10.0,
            )
            .unwrap(),
        ));
        let at = |radius: f64, angle: f64, z: f64| {
            Point3::new(radius * angle.cos(), radius * angle.sin(), z)
        };
        let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 2.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                12.0,
            )
            .unwrap(),
        ));
        // The seam of the chart lies half a turn from that of the circle.
        let angles: Vec<f64> = (0..=48).map(|step| f64::from(step) * TAU / 48.0).collect();
        let mut points: Vec<Point3> = angles.iter().map(|&angle| at(12.0, angle, 2.0)).collect();
        assert_ne!(points[48], points[0]);
        let rounded_chart = polyline(&angles, &points);
        points[48] = points[0];
        let chart = polyline(&angles, &points);
        let (degree, knots, poles, _) =
            cadmpeg_ir::geometry::nurbs::arc::RationalArc::circular([0.0, TAU], [0.0, TAU])
                .unwrap()
                .curve(
                    Point3::new(0.0, 0.0, 2.0),
                    Vector3::new(12.0, 0.0, 0.0),
                    Vector3::new(0.0, 12.0, 0.0),
                )
                .unwrap()
                .into_parts();
        let rational = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(degree, knots, poles, false).unwrap(),
        ));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        for spine in [&circle, &chart, &rounded_chart, &rational] {
            for sweep in [0.75 * TAU, TAU] {
                let rails = |angle: f64| [at(12.0, angle, 0.0), at(10.0, angle, 2.0)];
                let boundary: Vec<Point3> = (0..=36)
                    .flat_map(|step| rails(f64::from(step) * sweep / 36.0))
                    .collect();
                let vertices: Vec<Point3> = if sweep == TAU {
                    vec![rails(0.0)[0]]
                } else {
                    [0.0, sweep].into_iter().flat_map(rails).collect()
                };
                let solved_spines = super::SolvedSpines::default();
                let fitted = super::fit(
                    &ctx,
                    spine,
                    [Side::Surface(&floor), Side::Surface(&boss)],
                    2.0,
                    super::FacePoints {
                        vertices: &vertices,
                        boundary: &boundary,
                    },
                    &solved_spines,
                )
                .unwrap()
                .unwrap_or_else(|failure| panic!("{sweep}: {failure}"));
                assert_eq!(fitted.surface.u_periodic(), sweep == TAU);
                let knots = fitted.surface.u_knots().as_slice();
                let [low, high] = [knots[0], knots[knots.len() - 1]];
                assert!(
                    high - low >= sweep - EPS_PARAMETER_E9 && high - low <= 1.1 * sweep,
                    "{low} {high}"
                );
                let surface = SolvedSurfaceGeometry::Nurbs(fitted.surface.clone());
                for step in 0..=20 {
                    let u = low + (high - low) * f64::from(step) / 20.0;
                    for v in [0.0, 0.4, 1.0] {
                        let on = cadmpeg_ir::eval::surface_partials_solved(&ctx, &surface, u, v)
                            .unwrap()
                            .into_raw()
                            .point;
                        let miss = (on.x.hypot(on.y) - 12.0).hypot(on.z - 2.0) - 2.0;
                        assert!(miss.abs() <= 2.0 * fitted.fit_tolerance, "{u} {v} {on:?}");
                    }
                }
                // The middle of the boundary lies on the cache.
                let [middle, _] = rails(0.5 * sweep);
                let nearest = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
                    &ctx,
                    &fitted.surface,
                    middle,
                    None,
                    2.0 * fitted.fit_tolerance,
                )
                .unwrap();
                assert!(nearest.is_some(), "{sweep}");
            }
        }
    }
}
