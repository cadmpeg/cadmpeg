// SPDX-License-Identifier: Apache-2.0
//! A B-spline cache for a constant-radius rolling-ball blend that
//! `blend_surface::solve` does not solve: a support pair, a nested blend, or a
//! polyline spine chart (`parasolid.md` §6.5). Sections are exact rational arcs
//! about the solved ball centre, joined along the spine by cubic Hermite
//! pieces within [`BLEND_FIT_TOLERANCE_MM`].

use cadmpeg_ir::eval::decode;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::normal_pair::NormalPair;
use cadmpeg_ir::geometry::nurbs::{bezier::value, NurbsSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::numeric::minimum;
use cadmpeg_ir::numeric::minimum::Minimum;

use super::blend_patches::{
    build_surface, section_arc, spline_closes, BlendPatch, Contacts, SectionPoles, SpineExtent,
    CONTACT_RADIUS_RELATIVE,
};
use super::replay_solves::{Budget, CompactInputKey, KeySink, Memo};
use super::spine_samples::{closed_form_parameter, gap_squared, SpineSamples, SPINE_SECTION_STEPS};

const BLEND_FIT_TOLERANCE_MM: f64 = 1.0e-5;
const BLEND_FIT_LIMIT_MM: f64 = 1.0e-3;
/// How far the distance of a ball's center from an edge can be from the radius
/// where the ball rolls on that edge.
const ROLLED_EDGE_TOLERANCE_MM: f64 = 1.0e-3;
const SEED_SPANS: usize = 4;
// resource-cap: MAX_SPLIT_DEPTH = 4
const MAX_SPLIT_DEPTH: usize = 12;
// resource-cap: MAX_SPANS = 4
const MAX_SPANS: usize = 1 << 10;
const DIFFERENCE_STEP_FRACTION: f64 = 1.0e-4;
const CHECK_FRACTIONS: [f64; 3] = [0.25, 0.5, 0.75];
const ANGLE_TURN: [f64; 2] = [-std::f64::consts::PI, std::f64::consts::PI];
/// Equal steps over the local window around the last inverted spine parameter.
const LOCAL_SPINE_STEPS: u32 = 16;
const SOLVED_SPINE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct BlendFit {
    pub(crate) surface: NurbsSurface,
    pub(crate) fit_tolerance: f64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FitFailure {
    Unsupported,
    SpineInterval,
    Foot { side: usize, s: f64 },
    Center { s: f64 },
    Contact { side: usize, s: f64 },
    HalfTurn { s: f64 },
    SpanLimit,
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

type Node = (f64, SectionPoles, SectionPoles);

#[derive(Clone, Copy)]
pub(crate) struct FacePoints<'a> {
    pub(crate) vertices: &'a [Point3],
    pub(crate) boundary: &'a [Point3],
}

type ExactSpineEntry = ((usize, usize), Option<Arc<ExactSpine>>);

type ExactTrackEntry = ((usize, usize, usize), Option<Arc<ExactSpine>>);

type NurbsSeedEntry = (
    *const cadmpeg_ir::geometry::nurbs::NurbsSurface,
    cadmpeg_ir::math::Point2,
    Option<[usize; 2]>,
);

/// The side and the index of a member, and the sign of its normal that the ball lies on.
type MemberSideEntry = ((usize, usize), Option<f64>);

type SavedNurbsSeed = (usize, usize, cadmpeg_ir::math::Point2, Option<[usize; 2]>);

pub(crate) struct BlendGeometry<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    spine: &'a CurveGeometry,
    sides: [Vec<Side<'a, 'ctx>>; 2],
    surface_feet: [Vec<Option<super::evaluate::HoistedFoot>>; 2],
    radius: f64,
    refusal: RefCell<Option<CodecError>>,
    center_solves: Cell<usize>,
    fallback_solves: Cell<usize>,
    last_parameter: RefCell<Option<f64>>,
    nurbs_seeds: RefCell<Vec<NurbsSeedEntry>>,
    exact_spines: RefCell<Vec<ExactSpineEntry>>,
    exact_tracks: RefCell<Vec<ExactTrackEntry>>,
    member_sides: RefCell<Vec<MemberSideEntry>>,
    solved_spines: &'a SolvedSpines,
    /// The samples of a spine without a closed form, once a point is inverted.
    /// `None` inside where the spine has no samples.
    spine_samples: OnceCell<Option<SpineSamples>>,
    polyline: Option<SpinePolyline>,
    closed_spline: bool,
    failure: Cell<Option<FitFailure>>,
    foot_miss: Cell<Option<usize>>,
}

struct SpinePolyline {
    parameters: Vec<f64>,
    points: Vec<Point3>,
}

impl SpinePolyline {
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

/// One exact ball center at a spine parameter, with the derivative of the
/// centers arriving at it and leaving it. The two differ at an interior knot
/// of a degree-one spine chart, where the chart turns and the centers solved
/// from it turn with it.
type SpineNode = (f64, Point3, [cadmpeg_ir::math::Vector3; 2]);

enum ExactSpineSample {
    Missing,
    Uncovered,
    Point(Point3),
}

struct ExactSpineRun {
    knots: Vec<f64>,
    nodes: Vec<SpineNode>,
}

impl ExactSpineRun {
    fn from_nodes(nodes: Vec<SpineNode>) -> Self {
        let knots = nodes.iter().map(|node| node.0).collect();
        Self { knots, nodes }
    }

    fn point(&self, s: f64) -> Option<Point3> {
        hermite_spine_point_by(&self.knots, |&knot| knot, &self.nodes, s)
    }
}

struct ExactSpine {
    runs: Vec<ExactSpineRun>,
}

impl ExactSpine {
    fn from_runs(runs: Vec<Vec<SpineNode>>) -> Self {
        Self {
            runs: runs.into_iter().map(ExactSpineRun::from_nodes).collect(),
        }
    }

    fn point(&self, s: f64) -> Option<Point3> {
        self.runs.iter().find_map(|run| run.point(s))
    }
}

pub(crate) struct SolvedSpines {
    memo: RwLock<Memo<Arc<SolvedSpine>>>,
    budget: Budget,
}

impl Default for SolvedSpines {
    fn default() -> Self {
        Self {
            memo: RwLock::default(),
            budget: Budget::with_caps(SOLVED_SPINE_BYTES, usize::MAX),
        }
    }
}

struct SolvedSpine {
    spine: Option<Arc<ExactSpine>>,
    center_solves: usize,
    foot_miss: Option<usize>,
    member_nurbs_seeds: [Option<(cadmpeg_ir::math::Point2, Option<[usize; 2]>)>; 2],
    side_blends: Vec<BlendState>,
}

impl SolvedSpine {
    fn bytes(&self) -> Option<u64> {
        let mut bytes = u64_from_index(std::mem::size_of::<(CompactInputKey, Self)>())
            .checked_add(exact_spine_bytes(self.spine.as_deref())?)?
            .checked_add(u64_from_index(
                self.side_blends
                    .capacity()
                    .checked_mul(std::mem::size_of::<BlendState>())?,
            ))?;
        for state in &self.side_blends {
            bytes = bytes.checked_add(u64_from_index(
                state
                    .nurbs_seeds
                    .capacity()
                    .checked_mul(std::mem::size_of::<SavedNurbsSeed>())?,
            ))?;
            bytes = bytes.checked_add(u64_from_index(
                state
                    .exact_spines
                    .capacity()
                    .checked_mul(std::mem::size_of::<ExactSpineEntry>())?,
            ))?;
            for (_, spine) in &state.exact_spines {
                bytes = bytes.checked_add(exact_spine_bytes(spine.as_deref())?)?;
            }
            bytes = bytes.checked_add(u64_from_index(
                state
                    .exact_tracks
                    .capacity()
                    .checked_mul(std::mem::size_of::<ExactTrackEntry>())?,
            ))?;
            for (_, track) in &state.exact_tracks {
                bytes = bytes.checked_add(exact_spine_bytes(track.as_deref())?)?;
            }
            bytes = bytes.checked_add(u64_from_index(
                state
                    .member_sides
                    .capacity()
                    .checked_mul(std::mem::size_of::<MemberSideEntry>())?,
            ))?;
        }
        Some(bytes)
    }
}

fn exact_spine_bytes(spine: Option<&ExactSpine>) -> Option<u64> {
    let Some(spine) = spine else {
        return Some(0);
    };
    let mut bytes = std::mem::size_of::<ExactSpine>().checked_add(
        spine
            .runs
            .capacity()
            .checked_mul(std::mem::size_of::<ExactSpineRun>())?,
    )?;
    for run in &spine.runs {
        bytes = bytes
            .checked_add(
                run.knots
                    .capacity()
                    .checked_mul(std::mem::size_of::<f64>())?,
            )?
            .checked_add(
                run.nodes
                    .capacity()
                    .checked_mul(std::mem::size_of::<SpineNode>())?,
            )?;
    }
    Some(u64_from_index(bytes))
}

struct BlendState {
    center_solves: usize,
    fallback_solves: usize,
    last_parameter: Option<f64>,
    nurbs_seeds: Vec<SavedNurbsSeed>,
    exact_spines: Vec<ExactSpineEntry>,
    exact_tracks: Vec<ExactTrackEntry>,
    member_sides: Vec<MemberSideEntry>,
    failure: Option<FitFailure>,
    foot_miss: Option<usize>,
}

impl BlendState {
    fn of(blend: &BlendGeometry<'_, '_>) -> Option<Self> {
        if blend.refusal.borrow().is_some() {
            return None;
        }
        let nurbs_seeds = blend
            .nurbs_seeds
            .borrow()
            .iter()
            .map(|&(ptr, uv, hint)| {
                let (side_idx, cand_idx) = blend.nurbs_side_slot(ptr)?;
                Some((side_idx, cand_idx, uv, hint))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            center_solves: blend.center_solves.get(),
            fallback_solves: blend.fallback_solves.get(),
            last_parameter: *blend.last_parameter.borrow(),
            nurbs_seeds,
            exact_spines: blend.exact_spines.borrow().clone(),
            exact_tracks: blend.exact_tracks.borrow().clone(),
            member_sides: blend.member_sides.borrow().clone(),
            failure: blend.failure.get(),
            foot_miss: blend.foot_miss.get(),
        })
    }

    fn resolve_seeds(&self, blend: &BlendGeometry<'_, '_>) -> Option<Vec<NurbsSeedEntry>> {
        self.nurbs_seeds
            .iter()
            .map(|&(side_idx, cand_idx, uv, hint)| {
                let ptr = blend.nurbs_side_ptr(side_idx, cand_idx)?;
                Some((ptr, uv, hint))
            })
            .collect()
    }

    fn restore(&self, blend: &BlendGeometry<'_, '_>, nurbs_seeds: Vec<NurbsSeedEntry>) {
        blend.center_solves.set(self.center_solves);
        blend.fallback_solves.set(self.fallback_solves);
        *blend.last_parameter.borrow_mut() = self.last_parameter;
        *blend.nurbs_seeds.borrow_mut() = nurbs_seeds;
        blend
            .exact_spines
            .borrow_mut()
            .clone_from(&self.exact_spines);
        blend
            .exact_tracks
            .borrow_mut()
            .clone_from(&self.exact_tracks);
        blend
            .member_sides
            .borrow_mut()
            .clone_from(&self.member_sides);
        blend.failure.set(self.failure);
        blend.foot_miss.set(self.foot_miss);
    }
}

fn member_nurbs_ptr(
    member: &Side<'_, '_>,
) -> Option<*const cadmpeg_ir::geometry::nurbs::NurbsSurface> {
    let surface = match member {
        Side::Surface(surface) | Side::Offset { base: surface, .. } => surface,
        Side::Blend(_) | Side::Wedge(_) | Side::Edge(_) => return None,
    };
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            Some(std::ptr::from_ref(nurbs))
        }
        _ => None,
    }
}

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

#[inline]
fn hermite_segment_point(start: SpineNode, end: SpineNode, s: f64) -> Point3 {
    let span = end.0 - start.0;
    if span <= 0.0 {
        return start.1;
    }
    let f = (s - start.0) / span;
    let f2 = f * f;
    let f3 = f2 * f;
    let two_f3 = 2.0 * f3;
    let three_f2 = 3.0 * f * f;
    let h00 = two_f3 - three_f2 + 1.0;
    let h10_span = (f3 - 2.0 * f2 + f) * span;
    let h01 = -two_f3 + three_f2;
    let h11_span = (f3 - f2) * span;
    let lane = |a: f64, da: f64, b: f64, db: f64| h00 * a + h10_span * da + h01 * b + h11_span * db;
    Point3::new(
        lane(start.1.x, start.2[1].x, end.1.x, end.2[0].x),
        lane(start.1.y, start.2[1].y, end.1.y, end.2[0].y),
        lane(start.1.z, start.2[1].z, end.1.z, end.2[0].z),
    )
}

fn hermite_spine_point_by<K>(
    keys: &[K],
    key_of: impl Fn(&K) -> f64,
    nodes: &[SpineNode],
    s: f64,
) -> Option<Point3> {
    let first = key_of(keys.first()?);
    let last = key_of(keys.last()?);
    if !(first..=last).contains(&s) {
        return None;
    }
    let index = keys
        .partition_point(|key| key_of(key) <= s)
        .checked_sub(1)?;
    let start = nodes.get(index)?;
    let end = nodes.get(index + 1).unwrap_or(start);
    Some(hermite_segment_point(*start, *end, s))
}

fn hermite_spine_point(nodes: &[SpineNode], s: f64) -> Option<Point3> {
    hermite_spine_point_by(nodes, |node| node.0, nodes, s)
}

pub(crate) enum Side<'a, 'ctx> {
    Surface(&'a SurfaceGeometry),
    Offset {
        base: &'a SurfaceGeometry,
        distance: f64,
    },
    Blend(std::rc::Rc<BlendGeometry<'a, 'ctx>>),
    Wedge(Box<Wedge<'a>>),
    /// A curve that the ball rolls on, held as the spine of a ball of radius zero.
    Edge(Box<BlendGeometry<'a, 'ctx>>),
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
            Self::Offset { base, distance } => {
                key.add([3].into_iter())?;
                key.surface_geometry(base)?;
                key.numbers(&[*distance])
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
            Self::Edge(edge) => {
                key.add([4].into_iter())?;
                key.curve(edge.spine)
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
    outside: [f64; 2],
}

impl<'a> Wedge<'a> {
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

/// The curve `edge` as the support of a ball of radius `radius`, where the
/// centers on `spine` lie at that distance from it (`parasolid.md` §6.5).
pub(crate) fn rolled_edge<'a, 'ctx>(
    ctx: &'a DecodeContext<'ctx>,
    spine: &CurveGeometry,
    edge: &'a CurveGeometry,
    radius: f64,
    points: FacePoints<'_>,
    solved_spines: &'a SolvedSpines,
) -> Result<Option<Side<'a, 'ctx>>, CodecError> {
    let centers = spine_samples(ctx, spine, face_interval(ctx, spine, points)?)?;
    let edge = BlendGeometry::with_sides(ctx, edge, [Vec::new(), Vec::new()], 0.0, solved_spines);
    let rolls = !centers.is_empty()
        && centers.iter().all(|center| {
            edge.edge_foot(*center).is_some_and(|(foot, _)| {
                (center.distance(foot) - radius).abs() <= ROLLED_EDGE_TOLERANCE_MM
            })
        });
    if let Some(limit) = edge.take_refusal() {
        return Err(limit);
    }
    Ok(rolls.then(|| {
        edge.reset_seed();
        Side::Edge(Box::new(edge))
    }))
}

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

fn spine_samples(
    ctx: &DecodeContext<'_>,
    spine: &CurveGeometry,
    interval: Option<[f64; 2]>,
) -> Result<Vec<Point3>, CodecError> {
    let knots = match spine {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
            else {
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
        if let Some(point) = super::evaluate::finite(decode::curve_point(ctx, spine, parameter))? {
            points.push(point.get());
        }
    }
    Ok(points)
}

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

fn closed_spline(ctx: &DecodeContext<'_>, spine: &CurveGeometry) -> Result<bool, CodecError> {
    let CurveGeometry::Solved(solved @ SolvedCurveGeometry::Nurbs(nurbs)) = spine else {
        return Ok(false);
    };
    let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs) else {
        return Ok(false);
    };
    Ok(spline_closes(ctx, solved, nurbs, domain.endpoints())? == Some(true))
}

/// Whether [`fit`] reads the boundary samples: the vertices alone do not tell
/// which part of a closed spine a blend covers.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(crate) fn reads_boundary(
    ctx: &DecodeContext<'_>,
    spine: &CurveGeometry,
) -> Result<bool, CodecError> {
    Ok(matches!(
        spine,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))
    ) || closed_spline(ctx, spine)?)
}

const CENTER_STEP_TOLERANCE_MM: f64 = 1.0e-11;
// resource-cap: MAX_CENTER_STEPS = 4
const MAX_CENTER_STEPS: usize = 32;
// resource-cap: MAX_CENTER_SOLVES = 4
const MAX_CENTER_SOLVES: usize = 1 << 20;
/// Center solves outside the exact stretches of a polyline spine. One search for
/// a nearest point on a contact track takes up to three per step.
// resource-cap: MAX_POLYLINE_FALLBACK_SOLVES = 4
const MAX_POLYLINE_FALLBACK_SOLVES: usize = 1 << 10;
/// The same for a ball that rolls on another blend, whose own ball is solved
/// again at each of those steps.
// resource-cap: MAX_NESTED_POLYLINE_FALLBACK_SOLVES = 4
const MAX_NESTED_POLYLINE_FALLBACK_SOLVES: usize = 16;
const WINDOW_BOUNDARY_FRACTION: f64 = 1.0e-6;
const MIN_CENTER_TRANSVERSALITY: f64 = 1.0e-8;
const COINCIDENT_OFFSETS_MM: f64 = 1.0e-7;
const EDGE_STEP_TOLERANCE_MM: f64 = 1.0e-11;
// resource-cap: MAX_EDGE_STEPS = 4
const MAX_EDGE_STEPS: usize = 32;
const MIN_EDGE_TRANSVERSALITY: f64 = 1.0e-8;

const LOCAL_SEARCH_FRACTION: f64 = 0.1;
const SPINE_CACHE_TOLERANCE_MM: f64 = 1.0e-7;
const SPINE_CACHE_LIMIT_MM: f64 = 1.0e-5;
// resource-cap: MAX_SPINE_CACHE_DEPTH = 4
const MAX_SPINE_CACHE_DEPTH: usize = 10;
const TRACK_DIFFERENCE_STEP: f64 = 1.0e-7;
// resource-cap: MAX_NEAREST_STEPS = 4
const MAX_NEAREST_STEPS: usize = 16;
// resource-cap: MAX_NEAREST_SECANT_STEPS = 4
const MAX_NEAREST_SECANT_STEPS: usize = 16;
const CLOSING_SHARE: f64 = 1.0 / 16.0;
const OPENING_HALVINGS: i32 = 10;
const NEAREST_STEP_TOLERANCE_MM: f64 = 1.0e-10;

const PAIR_STATIONS: usize = 5;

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
            fallback_solves,
            last_parameter,
            nurbs_seeds,
            exact_spines,
            exact_tracks,
            // They follow from the spine and the sides, which the key holds.
            member_sides: _,
            solved_spines: _,
            spine_samples: _,
            polyline: _,
            closed_spline: _,
            failure,
            foot_miss,
        } = self;
        if center_solves.get() != 0
            || fallback_solves.get() != 0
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
                    Side::Surface(surface) | Side::Offset { base: surface, .. } => {
                        super::evaluate::HoistedFoot::new(surface)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let surface_feet = [hoist_side(&sides[0]), hoist_side(&sides[1])];
        let (closed_spline, refusal) = match closed_spline(ctx, spine) {
            Ok(closed) => (closed, None),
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
            member_sides: RefCell::new(Vec::new()),
            solved_spines,
            spine_samples: OnceCell::new(),
            polyline: SpinePolyline::of(spine),
            closed_spline,
            failure: Cell::new(None),
            foot_miss: Cell::new(None),
        }
    }

    fn finish<T>(self, value: T) -> Result<T, CodecError> {
        match self.refusal.into_inner() {
            Some(error) => Err(error),
            None => Ok(value),
        }
    }

    pub(crate) fn reset_seed(&self) {
        *self.last_parameter.borrow_mut() = None;
        self.nurbs_seeds.borrow_mut().clear();
        self.center_solves.set(0);
        self.fallback_solves.set(0);
    }

    /// The spine parameter that the next nearest-point search starts from.
    pub(crate) fn spine_seed(&self) -> Option<f64> {
        *self.last_parameter.borrow()
    }

    pub(crate) fn start_from(&self, spine_seed: Option<f64>) {
        *self.last_parameter.borrow_mut() = spine_seed;
    }

    /// Allows the fallback solves of one fit to the next station, for this
    /// ball and each ball that it rolls on.
    pub(crate) fn allow_station(&self) {
        self.fallback_solves.set(0);
        for side in self.sides.iter().flatten() {
            if let Side::Blend(blend) = side {
                blend.allow_station();
            }
        }
    }

    fn reset_seeds(&self, blends: &[Rc<Self>]) {
        self.reset_seed();
        for blend in blends {
            blend.reset_seed();
        }
    }

    fn fallback_cap(&self) -> usize {
        if self.has_nested_blend() {
            MAX_NESTED_POLYLINE_FALLBACK_SOLVES
        } else {
            MAX_POLYLINE_FALLBACK_SOLVES
        }
    }

    /// Whether a center was refused for the number of solves before it.
    fn solves_exhausted(&self) -> bool {
        self.fallback_solves.get() > self.fallback_cap()
            || self.center_solves.get() > MAX_CENTER_SOLVES
    }

    /// The contacts at `s`, for a check beside the fit. The fallback solves
    /// that a fit may spend are allowed to each station.
    fn probed_contacts(&self, s: f64, blends: &[Rc<Self>]) -> Contacts {
        self.fallback_solves.set(0);
        for blend in blends {
            blend.fallback_solves.set(0);
        }
        match self.section(s) {
            Some(section) => Contacts::At([arc_point(&section, 0.0), arc_point(&section, 1.0)]),
            None if self.solves_exhausted()
                || blends.iter().any(|blend| blend.solves_exhausted()) =>
            {
                Contacts::Unsolved
            }
            None => Contacts::Missing,
        }
    }

    pub(crate) fn take_refusal(&self) -> Option<CodecError> {
        self.refusal.borrow_mut().take()
    }

    fn supports_foot(&self) -> bool {
        self.sides.iter().all(|side| {
            !side.is_empty()
                && side.iter().all(|candidate| match candidate {
                    Side::Surface(surface) | Side::Offset { base: surface, .. } => {
                        analytic(surface)
                            || matches!(
                                surface,
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                            )
                    }
                    Side::Blend(_) | Side::Wedge(_) | Side::Edge(_) => true,
                })
        })
    }

    fn has_nested_blend(&self) -> bool {
        self.sides
            .iter()
            .flatten()
            .any(|candidate| matches!(candidate, Side::Blend(_)))
    }

    fn fail(&self, failure: FitFailure) {
        if self.failure.get().is_none() {
            self.failure.set(Some(failure));
        }
    }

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

    fn candidates(&self, members: [usize; 2]) -> Option<[&Side<'a, 'ctx>; 2]> {
        Some([
            self.sides.first()?.get(members[0])?,
            self.sides.get(1)?.get(members[1])?,
        ])
    }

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

    fn nearest_spine_parameter(&self, point: Point3) -> Option<f64> {
        let seed = *self.last_parameter.borrow();
        let parameter = match (seed, self.spine) {
            (Some(seed), CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))) => {
                let [lower, upper] =
                    cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?.endpoints();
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
                    let found = self.nearest_within([w_lo, w_hi], point)?;
                    let across = match wrapped {
                        Some(range) => Some(self.nearest_within(range, point)?),
                        None => None,
                    };
                    across
                        .filter(|across| across.value < found.value)
                        .unwrap_or(found)
                        .parameter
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

    /// The least squared distance of `point` from the spine over `range`.
    fn nearest_within(&self, range: [f64; 2], point: Point3) -> Option<Minimum> {
        let Ok(found) = minimum::sampled(
            range,
            LOCAL_SPINE_STEPS,
            SPINE_SECTION_STEPS,
            0.0,
            |parameter| {
                Ok::<_, std::convert::Infallible>(
                    self.spine_point(parameter)
                        .map_or(f64::INFINITY, |at| gap_squared(at, point)),
                )
            },
        );
        found
    }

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
                cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?.endpoints()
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
        let found = rounded.or(within_curve.map(|(_, found)| found));
        if let Some((s, _, _)) = found {
            *self.last_parameter.borrow_mut() = Some(s);
        }
        found
    }

    /// The nearest point of the spine itself and the direction from it to
    /// `point`. The whole spine is searched each time.
    fn edge_foot(&self, point: Point3) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        self.reset_seed();
        let (_, foot, _) = self.nearest_on(point, |s| self.spine_point(s))?;
        let offset = point.vector_from(foot);
        let length = offset.norm();
        (length > 0.0 && length.is_finite()).then(|| (foot, offset.scale(1.0 / length)))
    }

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
            let spine_nodes = &spine_run.nodes;
            if spine_nodes.len() < 2 {
                continue;
            }
            let first_s = spine_nodes.first()?.0;
            let last_s = spine_nodes.last()?.0;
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
            let mut run = Vec::with_capacity(spine_nodes.len());
            let Some(first_node) = node(spine_nodes[0].0) else {
                continue;
            };
            run.push(first_node);
            for spine_node in &spine_nodes[1..] {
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
                    let rejected = (|| {
                        let exact = contact_s(middle)?;
                        let err = hermite_spine_point(&[start, end], middle)?.distance(exact);
                        if err <= SPINE_CACHE_TOLERANCE_MM
                            || (depth >= MAX_SPINE_CACHE_DEPTH && err <= SPINE_CACHE_LIMIT_MM)
                        {
                            run.push(end);
                        } else if depth >= MAX_SPINE_CACHE_DEPTH {
                            return None;
                        } else {
                            let mid_node = node(middle)?;
                            stack.push((end, depth + 1));
                            stack.push((mid_node, depth + 1));
                        }
                        Some(())
                    })()
                    .is_none();
                    if rejected {
                        if run.len() > 1 {
                            runs.push(std::mem::take(&mut run));
                        }
                        run.clear();
                        break;
                    }
                }
            }
            if run.len() > 1 {
                runs.push(run);
            }
        }
        let solved = (!runs.is_empty()).then(|| Arc::new(ExactSpine::from_runs(runs)));
        self.exact_tracks.borrow_mut().push((key, solved.clone()));
        solved
    }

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
            (Some(hoisted), Side::Offset { base, distance }) => {
                offset_foot(base, hoisted.foot(base, point), *distance)
            }
            _ => self.side_normal(candidate, point),
        }
    }

    fn side_normal(
        &self,
        candidate: &Side<'a, 'ctx>,
        point: Point3,
    ) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
        match candidate {
            Side::Surface(surface) => super::evaluate::analytic_surface_foot(surface, point)
                .or_else(|| self.nurbs_foot(surface, point)),
            Side::Offset { base, distance } => {
                let foot = super::evaluate::analytic_surface_foot(base, point)
                    .or_else(|| self.nurbs_foot(base, point));
                offset_foot(base, foot, *distance)
            }
            Side::Blend(blend) => {
                let foot = blend.pipe_foot(point);
                if let Some(limit) = blend.take_refusal() {
                    self.refusal.borrow_mut().get_or_insert(limit);
                }
                foot
            }
            Side::Wedge(wedge) => Self::wedge_foot(wedge, point),
            Side::Edge(edge) => {
                let foot = edge.edge_foot(point);
                if let Some(limit) = edge.take_refusal() {
                    self.refusal.borrow_mut().get_or_insert(limit);
                }
                foot
            }
        }
    }

    fn held<T>(&self, result: Result<Option<T>, CodecError>) -> Option<T> {
        result.unwrap_or_else(|limit| {
            self.refusal.borrow_mut().get_or_insert(limit);
            None
        })
    }

    fn nurbs_side_slot(
        &self,
        ptr: *const cadmpeg_ir::geometry::nurbs::NurbsSurface,
    ) -> Option<(usize, usize)> {
        for (side_idx, candidates) in self.sides.iter().enumerate() {
            for (cand_idx, candidate) in candidates.iter().enumerate() {
                if member_nurbs_ptr(candidate).is_some_and(|known| std::ptr::eq(known, ptr)) {
                    return Some((side_idx, cand_idx));
                }
            }
        }
        None
    }

    fn nurbs_side_ptr(
        &self,
        side_idx: usize,
        cand_idx: usize,
    ) -> Option<*const cadmpeg_ir::geometry::nurbs::NurbsSurface> {
        member_nurbs_ptr(self.sides.get(side_idx)?.get(cand_idx)?)
    }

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
                super::evaluate::CollapsedNormal::Shared,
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
            let ways = [na.dot(a.vector_from(point)), nb.dot(b.vector_from(point))];
            let way = NormalPair::new([na, nb]).least_step(ways, MIN_EDGE_TRANSVERSALITY)?;
            let next = point.translated(way, 1.0);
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
        let widened = self.widened(extent);
        let mut fitted = self.fit_over(widened);
        if self.refusal.borrow().is_some() {
            return fitted;
        }
        let mut face_extent = extent;
        if self.turn().is_none() {
            if let Some(boundary) = self.range(points.boundary) {
                face_extent.range = [
                    extent.range[0].min(boundary[0]),
                    extent.range[1].max(boundary[1]),
                ];
            }
        }
        let blends = side_blends([self.sides[0].first()?, self.sides[1].first()?]);
        self.reset_seeds(&blends);
        let guarded = face_extent
            .contact_margin(widened, |s| {
                Ok::<_, std::convert::Infallible>(self.probed_contacts(s, &blends))
            })
            .ok()?;
        if guarded != widened {
            self.reset_seeds(&blends);
            fitted = self.fit_over(guarded);
        }
        if fitted.is_some() || self.refusal.borrow().is_some() {
            return fitted;
        }
        let (FitFailure::Foot { s: station, .. }
        | FitFailure::Center { s: station }
        | FitFailure::Contact { s: station, .. }) = self.failure.get()?
        else {
            return None;
        };
        let [low, high] = face_extent.range;
        if (low..=high).contains(&station) {
            return None;
        }
        self.reset_seeds(&blends);
        self.fit_over(face_extent)
    }

    fn fit_over(&self, extent: SpineExtent) -> Option<BlendFit> {
        self.failure.set(None);
        let [low, high] = extent.range;
        if high.partial_cmp(&low) != Some(std::cmp::Ordering::Greater) {
            self.fail(FitFailure::SpineInterval);
            return None;
        }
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

    fn interval(&self, points: FacePoints<'_>) -> Option<[f64; 2]> {
        match self.turn() {
            Some(_) => Some(self.extent(points)?.range),
            None => self.range(points.vertices),
        }
    }

    fn turn(&self) -> Option<[f64; 2]> {
        match self.spine {
            CurveGeometry::Solved(
                SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_),
            ) => Some(ANGLE_TURN),
            _ if self.closed_spline => self.spline_domain(),
            _ => None,
        }
    }

    fn extent(&self, points: FacePoints<'_>) -> Option<SpineExtent> {
        let Some(turn) = self.turn() else {
            return SpineExtent::spanned(&self.range(points.vertices)?, None);
        };
        let mut parameters = Vec::with_capacity(points.boundary.len());
        for point in points.boundary {
            parameters.push(self.spine_parameter(*point, None)?);
        }
        let [first, last] = turn;
        let in_turn = SpineExtent::spanned(&parameters, None)?;
        let extent = SpineExtent::spanned(&parameters, Some(last - first))?;
        if !extent.full_period && extent.range[0] > in_turn.range[1] {
            return Some(in_turn);
        }
        Some(if extent.full_period || self.closed_spline {
            SpineExtent {
                range: turn,
                full_period: true,
            }
        } else {
            extent
        })
    }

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
                Some(cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?.endpoints())
            }
            _ => None,
        }
    }

    fn spine_parameter(&self, point: Point3, reference: Option<f64>) -> Option<f64> {
        if let Some(polyline) = &self.polyline {
            return polyline.nearest_parameter(point);
        }
        let parameter = match closed_form_parameter(self.spine, point) {
            Some(parameter) => parameter,
            None => self
                .spine_samples
                .get_or_init(|| self.sampled_spine())
                .as_ref()?
                .nearest(point, |parameter| self.sampled_point(parameter))
                .ok()??,
        };
        let reference = match (self.spine, reference) {
            (CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_)), None) => 0.0,
            (
                CurveGeometry::Solved(
                    SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_),
                ),
                Some(reference),
            ) => reference,
            _ => return Some(parameter),
        };
        Some(nearest_turn(parameter, reference, std::f64::consts::TAU))
    }

    /// The samples of an elliptic or spline spine. A spline has no parameters past
    /// its seam.
    fn sampled_spine(&self) -> Option<SpineSamples> {
        let CurveGeometry::Solved(spine) = self.spine else {
            return None;
        };
        let (breaks, degree, wraps) = match spine {
            SolvedCurveGeometry::Ellipse(_) => (ANGLE_TURN.to_vec(), 1, true),
            SolvedCurveGeometry::Nurbs(nurbs) => {
                let [lower, upper] = self.spline_domain()?;
                let mut breaks = nurbs.knots().as_slice().to_vec();
                breaks.dedup();
                breaks.retain(|knot| (lower..=upper).contains(knot));
                (breaks, nurbs.degree(), false)
            }
            _ => return None,
        };
        SpineSamples::new(&breaks, degree, wraps, |parameter| {
            self.sampled_point(parameter)
        })
        .ok()?
    }

    /// The spine point at `parameter`. An error ends a search over a spine without
    /// a point there.
    fn sampled_point(&self, parameter: f64) -> Result<Option<Point3>, ()> {
        self.spine_point(parameter).map(Some).ok_or(())
    }

    fn center(&self, s: f64) -> Option<Point3> {
        self.center_with(s, self.members_at(s)?)
    }

    fn center_with(&self, s: f64, members: [usize; 2]) -> Option<Point3> {
        if let ExactSpineSample::Point(point) = self.exact_spine_point(members, s) {
            return Some(point);
        }
        if self.polyline.is_some() {
            let fallback = self.fallback_solves.get() + 1;
            self.fallback_solves.set(fallback);
            if fallback > self.fallback_cap() {
                return None;
            }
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
        let sides = self.candidates(members)?;
        for (slot, member) in sides.into_iter().enumerate() {
            self.member_side(slot, member);
        }
        let solved = self.shared_spine(nurbs, sides);
        self.exact_spines.borrow_mut().push((key, solved.clone()));
        solved
    }

    fn has_member_nurbs_seed(&self, members: [&Side<'a, 'ctx>; 2]) -> bool {
        let seeds = self.nurbs_seeds.borrow();
        members.into_iter().any(|member| {
            member_nurbs_ptr(member)
                .is_some_and(|ptr| seeds.iter().any(|(known, _, _)| std::ptr::eq(*known, ptr)))
        })
    }

    fn shared_spine(
        &self,
        nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        members: [&Side<'a, 'ctx>; 2],
    ) -> Option<Arc<ExactSpine>> {
        if self.has_member_nurbs_seed(members) {
            return self.solve_spine(nurbs, members).map(Arc::new);
        }
        let Some(key) = self.spine_key(members) else {
            return self.solve_spine(nurbs, members).map(Arc::new);
        };
        let unrefused = || self.refusal.borrow().is_none();
        let (before, clean) = (self.center_solves.get(), unrefused());
        let run = || -> Result<Arc<SolvedSpine>, Option<Arc<ExactSpine>>> {
            let spine = self.solve_spine(nurbs, members).map(Arc::new);
            let after = self.center_solves.get();
            if !(clean && unrefused() && self.ctx.resource_refusal().is_none()) {
                return Err(spine);
            }
            let Some(center_solves) = after
                .checked_sub(before)
                .filter(|_| after <= MAX_CENTER_SOLVES)
            else {
                return Err(spine);
            };
            let Some(side_blends) = side_blends(members)
                .iter()
                .map(|blend| BlendState::of(blend))
                .collect::<Option<Vec<_>>>()
            else {
                return Err(spine);
            };
            let mut member_nurbs_seeds = [None; 2];
            let seeds = self.nurbs_seeds.borrow();
            for (slot, member) in members.into_iter().enumerate() {
                let Some(ptr) = member_nurbs_ptr(member) else {
                    continue;
                };
                member_nurbs_seeds[slot] = seeds
                    .iter()
                    .find(|(known, _, _)| std::ptr::eq(*known, ptr))
                    .map(|&(_, uv, hint)| (uv, hint));
            }
            drop(seeds);
            Ok(Arc::new(SolvedSpine {
                spine,
                center_solves,
                foot_miss: self.foot_miss.get(),
                member_nurbs_seeds,
                side_blends,
            }))
        };
        match self.solved_spines.budget.solve_guarded(
            (self.ctx, None),
            (&[&self.solved_spines.memo], &self.solved_spines.memo),
            Some(key),
            |solved, trace| self.take_over(solved, trace, members),
            run,
            |solved| solved.bytes(),
        ) {
            Ok(solved) => solved.spine.clone(),
            Err(spine) => spine,
        }
    }

    fn take_over(
        &self,
        solved: &SolvedSpine,
        trace: &DecodeTrace,
        members: [&Side<'a, 'ctx>; 2],
    ) -> bool {
        if self.has_member_nurbs_seed(members) {
            return false;
        }
        for (slot, seed) in solved.member_nurbs_seeds.iter().enumerate() {
            if seed.is_some() && member_nurbs_ptr(members[slot]).is_none() {
                return false;
            }
        }
        let Some(center_solves) = self
            .center_solves
            .get()
            .checked_add(solved.center_solves)
            .filter(|spent| *spent <= MAX_CENTER_SOLVES)
        else {
            return false;
        };
        let blends = side_blends(members);
        if blends.len() != solved.side_blends.len() {
            return false;
        }
        let Some(resolved_seeds) = blends
            .iter()
            .zip(&solved.side_blends)
            .map(|(blend, state)| state.resolve_seeds(blend))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        if self.refusal.borrow().is_some() || !self.ctx.accept_trace(trace) {
            return false;
        }
        self.center_solves.set(center_solves);
        if solved.center_solves > 0 {
            self.foot_miss.set(solved.foot_miss);
        }
        let mut seeds = self.nurbs_seeds.borrow_mut();
        for (slot, seed) in solved.member_nurbs_seeds.iter().enumerate() {
            let Some((uv, hint)) = *seed else {
                continue;
            };
            let Some(ptr) = member_nurbs_ptr(members[slot]) else {
                continue;
            };
            if let Some((_, uv_slot, hint_slot)) = seeds
                .iter_mut()
                .find(|(known, _, _)| std::ptr::eq(*known, ptr))
            {
                *uv_slot = uv;
                *hint_slot = hint;
            } else {
                seeds.push((ptr, uv, hint));
            }
        }
        drop(seeds);
        for ((blend, state), seeds) in blends.iter().zip(&solved.side_blends).zip(resolved_seeds) {
            state.restore(blend, seeds);
        }
        true
    }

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
        let [lower, upper] =
            cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?.endpoints();
        let mut knots: Vec<f64> = nurbs.knots().as_slice().to_vec();
        knots.dedup();
        knots.retain(|knot| (lower..=upper).contains(knot));
        let step = TRACK_DIFFERENCE_STEP;
        let hoisted_storage = [
            match members[0] {
                Side::Surface(surface) | Side::Offset { base: surface, .. } => {
                    super::evaluate::HoistedFoot::new(surface)
                }
                _ => None,
            },
            match members[1] {
                Side::Surface(surface) | Side::Offset { base: surface, .. } => {
                    super::evaluate::HoistedFoot::new(surface)
                }
                _ => None,
            },
        ];
        let hoisted_refs = [hoisted_storage[0].as_ref(), hoisted_storage[1].as_ref()];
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
                        (Some(hoisted), Side::Offset { base, distance }) => {
                            offset_foot(base, hoisted.foot(base, center), *distance)
                        }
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
        (!runs.is_empty()).then(|| ExactSpine::from_runs(runs))
    }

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
            let mut err = 0.0_f64;
            for fraction in CHECK_FRACTIONS {
                let parameter = start.0 + (end.0 - start.0) * fraction;
                let exact = self.solve_center_with_feet(parameter, members, hoisted_feet)?;
                err = err.max(hermite_spine_point(&[start, end], parameter)?.distance(exact));
            }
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

    /// The sign of the normal of the surface `member` that the ball lies on, read
    /// at the points of a polyline spine, which are stored centers. A chord between
    /// them can run past the surface to its other side.
    fn member_side(&self, slot: usize, member: &Side<'a, 'ctx>) -> Option<f64> {
        let polyline = self.polyline.as_ref()?;
        if !matches!(member, Side::Surface(_) | Side::Offset { .. }) {
            return None;
        }
        let index = self.sides[slot]
            .iter()
            .position(|candidate| std::ptr::eq(candidate, member))?;
        let key = (slot, index);
        if let Some((_, side)) = self
            .member_sides
            .borrow()
            .iter()
            .find(|(known, _)| *known == key)
        {
            return *side;
        }
        let seeds = self.nurbs_seeds.take();
        let mut side = None;
        let mut turns = false;
        for &center in &polyline.points {
            let Some((foot, normal)) = self.side_normal(member, center) else {
                continue;
            };
            let gap = center.vector_from(foot);
            if (gap.norm() - self.radius).abs() > self.radius / 4.0 {
                continue;
            }
            let at = normal_side(gap, normal);
            turns |= side.is_some_and(|known: f64| known != at);
            side = Some(at);
        }
        self.nurbs_seeds.replace(seeds);
        let side = side.filter(|_| !turns);
        self.member_sides.borrow_mut().push((key, side));
        side
    }

    #[cfg(test)]
    fn solve_center(&self, s: f64, members: [&Side<'a, 'ctx>; 2]) -> Option<Point3> {
        let hoisted_feet = [
            match members[0] {
                Side::Surface(surface) | Side::Offset { base: surface, .. } => {
                    super::evaluate::HoistedFoot::new(surface)
                }
                _ => None,
            },
            match members[1] {
                Side::Surface(surface) | Side::Offset { base: surface, .. } => {
                    super::evaluate::HoistedFoot::new(surface)
                }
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
        let stored_sides = [0, 1].map(|slot| self.member_side(slot, members[slot]));
        let mut current = self.spine_point(s)?;
        let mut last_step = f64::INFINITY;
        for _ in 0..MAX_CENTER_STEPS {
            let mut planes = [(current, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 0.0)); 2];
            for slot in 0..2 {
                let foot_res = match (hoisted_feet[slot], members[slot]) {
                    (Some(hoisted), Side::Surface(surface)) => hoisted.foot(surface, current),
                    (Some(hoisted), Side::Offset { base, distance }) => {
                        offset_foot(base, hoisted.foot(base, current), *distance)
                    }
                    _ => self.side_normal(members[slot], current),
                };
                let Some((foot, normal)) = foot_res else {
                    self.foot_miss.set(Some(slot));
                    return None;
                };
                let side = stored_sides[slot]
                    .unwrap_or_else(|| normal_side(current.vector_from(foot), normal));
                let offset = Point3::new(
                    foot.x + normal.x * side * self.radius,
                    foot.y + normal.y * side * self.radius,
                    foot.z + normal.z * side * self.radius,
                );
                planes[slot] = (offset, normal);
            }
            let [(a, na), (b, nb)] = planes;
            let ra = na.dot(a.vector_from(current));
            let rb = nb.dot(b.vector_from(current));
            let next = if let Some(step) =
                NormalPair::new([na, nb]).least_step([ra, rb], MIN_CENTER_TRANSVERSALITY)
            {
                current.translated(step, 1.0)
            } else {
                let (la, lb) = (na.norm(), nb.norm());
                let (ua, ub) = (ra / la, rb / lb);
                let flip = if na.dot(nb) < 0.0 { -1.0 } else { 1.0 };
                let gap = ua - flip * ub;
                if !(gap.abs() <= COINCIDENT_OFFSETS_MM && gap.is_finite()) {
                    return None;
                }
                if ua.abs().max(ub.abs()) <= COINCIDENT_OFFSETS_MM {
                    return Some(current);
                }
                current.translated(na, ua.midpoint(flip * ub) / la)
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
        let nested = members.iter().any(|side| matches!(side, Side::Blend(_)));
        (nested && last_step <= SPINE_CACHE_TOLERANCE_MM).then_some(current)
    }

    fn spine_point(&self, s: f64) -> Option<Point3> {
        if let Some(polyline) = &self.polyline {
            return polyline.point(s);
        }
        match super::evaluate::finite(decode::curve_point(self.ctx, self.spine, s)) {
            Ok(point) => point.map(cadmpeg_ir::scalar::FinitePoint3::get),
            Err(error) => {
                self.refusal.borrow_mut().get_or_insert(error);
                None
            }
        }
    }

    /// The section at `s`. Each station allows the fallback solves anew to the
    /// balls that this ball rolls on, because one fit has many stations.
    fn section(&self, s: f64) -> Option<SectionPoles> {
        self.foot_miss.set(None);
        for side in self.sides.iter().flatten() {
            if let Side::Blend(blend) = side {
                blend.allow_station();
            }
        }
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
        let arc = section_arc(center, contacts);
        if arc.is_none() {
            self.fail(FitFailure::HalfTurn { s });
        }
        arc
    }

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
        for along in CHECK_FRACTIONS {
            let section = if along == 0.5 {
                exact
            } else {
                self.section(start.0 + (end.0 - start.0) * along)?
            };
            for across in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let fitted = Point3::from(patch.point(along, across)?);
                departure = departure.max(fitted.distance(arc_point(&section, across)));
            }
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

/// The sign of `normal` that `gap`, from a foot to a ball center, runs along.
fn normal_side(gap: cadmpeg_ir::math::Vector3, normal: cadmpeg_ir::math::Vector3) -> f64 {
    if gap.dot(normal) < 0.0 {
        -1.0
    } else {
        1.0
    }
}

fn arc_point(section: &SectionPoles, t: f64) -> Point3 {
    let [x, y, z, weight] = value(section, t);
    Point3::new(x / weight, y / weight, z / weight)
}

pub(super) fn offset_foot(
    base: &SurfaceGeometry,
    foot: Option<(Point3, cadmpeg_ir::math::Vector3)>,
    distance: f64,
) -> Option<(Point3, cadmpeg_ir::math::Vector3)> {
    let (point, normal) = foot?;
    if !distance.is_finite() {
        return None;
    }
    let shifted = point.translated(normal, distance);
    let shifted = cadmpeg_ir::scalar::FinitePoint3::new(shifted)?.get();
    offset_stays_on_sheet(base, point, shifted, normal).then_some((shifted, normal))
}

fn same_nonzero_sign(before: f64, after: f64) -> bool {
    before.is_finite()
        && after.is_finite()
        && before != 0.0
        && after != 0.0
        && before.is_sign_positive() == after.is_sign_positive()
}

fn same_side_of_axis(
    origin: Point3,
    axis: cadmpeg_ir::math::Vector3,
    point: Point3,
    shifted: Point3,
    normal: cadmpeg_ir::math::Vector3,
) -> bool {
    let radial = |p: Point3| {
        let rel = p.vector_from(origin);
        let axial = rel.dot(axis);
        cadmpeg_ir::math::Vector3::new(
            rel.x - axial * axis.x,
            rel.y - axial * axis.y,
            rel.z - axial * axis.z,
        )
    };
    same_nonzero_sign(radial(point).dot(normal), radial(shifted).dot(normal))
}

fn same_side_of_center(
    center: Point3,
    point: Point3,
    shifted: Point3,
    normal: cadmpeg_ir::math::Vector3,
) -> bool {
    same_nonzero_sign(
        point.vector_from(center).dot(normal),
        shifted.vector_from(center).dot(normal),
    )
}

fn offset_stays_on_sheet(
    base: &SurfaceGeometry,
    point: Point3,
    shifted: Point3,
    normal: cadmpeg_ir::math::Vector3,
) -> bool {
    match base {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => same_side_of_axis(
            cylinder.origin().get(),
            *cylinder.frame().axis().as_raw(),
            point,
            shifted,
            normal,
        ),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => same_side_of_axis(
            cone.origin().get(),
            *cone.frame().axis().as_raw(),
            point,
            shifted,
            normal,
        ),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) => {
            same_side_of_center(sphere.center().get(), point, shifted, normal)
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) => {
            let center = torus.center().get();
            let axis = *torus.frame().axis().as_raw();
            let rel = point.vector_from(center);
            let axial = rel.dot(axis);
            let radial = cadmpeg_ir::math::Vector3::new(
                rel.x - axial * axis.x,
                rel.y - axial * axis.y,
                rel.z - axial * axis.z,
            );
            let radial_len = radial.norm();
            if !(radial_len > 0.0 && radial_len.is_finite()) {
                return false;
            }
            let e_r = cadmpeg_ir::math::Vector3::new(
                radial.x / radial_len,
                radial.y / radial_len,
                radial.z / radial_len,
            );
            let tube_center = center.translated(e_r, torus.major_radius().get());
            same_side_of_center(tube_center, point, shifted, normal)
                && same_nonzero_sign(radial_len, shifted.vector_from(center).dot(e_r))
        }
        _ => true,
    }
}

pub(crate) const fn analytic(surface: &SurfaceGeometry) -> bool {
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
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::UnitVector3;

    use std::rc::Rc;

    use super::Side;

    mod rolled_edge;

    const EPS_PARAMETER_E9: f64 = 1.0e-9;
    const EPS_PARAMETER_E6: f64 = 1.0e-6;
    const EPS_SAME_POINT_E9: f64 = 1.0e-9;
    const EPS_ORTHO: f64 = 1.0e-9;

    fn plane(origin: Point3, normal: Vector3, reference: Vector3) -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(origin, normal, reference).unwrap(),
        ))
    }

    fn ends(vertices: &[Point3]) -> super::FacePoints<'_> {
        super::FacePoints {
            vertices,
            boundary: vertices,
        }
    }

    fn floor_plane() -> SurfaceGeometry {
        plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
    }

    fn wall_plane() -> SurfaceGeometry {
        plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
    }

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

    fn line(origin: Point3, direction: Vector3) -> CurveGeometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(origin).unwrap(),
            UnitVector3::normalized(direction).unwrap(),
        )))
    }

    #[test]
    fn a_pair_member_is_the_one_the_stored_spine_lies_at_the_radius_from() {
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
                    let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, u, v)
                        .unwrap()
                        .into_raw()
                        .point;
                    assert!(point.distance(expected) <= super::BLEND_FIT_TOLERANCE_MM);
                }
            }
            for u in [0.0, 2.0] {
                for sample in 0..=16 {
                    let v = f64::from(sample) / 16.0;
                    let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, u, v)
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
                let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, u, v)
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
    fn a_blend_margin_stops_at_a_fixed_corner_contact() {
        let floor = floor_plane();
        let wall = wall_plane();
        let end_wall = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let vertices = [
            Point3::new(1.0, -2.0, 0.0),
            Point3::new(0.0, -2.0, 1.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        for direction in [1.0, -1.0] {
            let spine = line(
                Point3::new(1.0, 0.0, 1.0),
                Vector3::new(0.0, direction, 0.0),
            );
            for corner_side in [0, 1] {
                let solved_spines = super::SolvedSpines::default();
                let corner = Side::Wedge(Box::new(super::Wedge {
                    members: [&wall, &end_wall],
                    feet: [&wall, &end_wall].map(super::super::evaluate::HoistedFoot::new),
                    outside: [1.0, 1.0],
                }));
                let mut sides = [vec![Side::Surface(&floor)], vec![corner]];
                if corner_side == 0 {
                    sides.swap(0, 1);
                }
                let geometry =
                    super::BlendGeometry::with_sides(&ctx, &spine, sides, 1.0, &solved_spines);
                let extent = geometry.extent(ends(&vertices)).unwrap();
                let prior = geometry.fit_over(geometry.widened(extent)).unwrap();
                let rail = corner_side * 2;
                let collapsed = prior.surface.control_grid().windows(2).any(|rows| {
                    let (a, b) = (rows[0][rail].get(), rows[1][rail].get());
                    a.distance(Point3::new(0.0, 0.0, 1.0)) < EPS_SAME_POINT_E9
                        && a.distance(b) < EPS_SAME_POINT_E9
                });
                assert!(collapsed);
                geometry.reset_seed();
                let fitted = geometry.fit(ends(&vertices)).unwrap();
                let knots = fitted.surface.u_knots().as_slice();
                let expected = if direction > 0.0 {
                    [-2.1, 0.0]
                } else {
                    [0.0, 2.1]
                };
                assert!((knots[0] - expected[0]).abs() < EPS_PARAMETER_E9);
                assert!((knots[knots.len() - 1] - expected[1]).abs() < EPS_PARAMETER_E9);
                for rows in fitted.surface.control_grid().windows(2) {
                    for column in [0, 2] {
                        let motion = rows[1][column].get().y - rows[0][column].get().y;
                        assert!(direction * motion > 0.0);
                    }
                }
                let surface = SolvedSurfaceGeometry::Nurbs(fitted.surface);
                for along in 0..=16 {
                    let y = -2.0 + f64::from(along) / 8.0;
                    for across in 0..=16 {
                        if along != 0 && along != 16 && across != 0 && across != 16 {
                            continue;
                        }
                        let v = f64::from(across) / 16.0;
                        let point =
                            cadmpeg_ir::eval::surface_partials(&ctx, &surface, direction * y, v)
                                .unwrap()
                                .into_raw()
                                .point;
                        assert!((point.y - y).abs() <= super::BLEND_FIT_TOLERANCE_MM);
                        assert!(
                            ((point.x - 1.0).hypot(point.z - 1.0) - 1.0).abs()
                                <= super::BLEND_FIT_TOLERANCE_MM
                        );
                        if across == 0 || across == 16 {
                            let expected = if (across == 0) == (corner_side == 0) {
                                Point3::new(0.0, y, 1.0)
                            } else {
                                Point3::new(1.0, y, 0.0)
                            };
                            assert!(point.distance(expected) <= super::BLEND_FIT_TOLERANCE_MM);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moving_blend_contacts_keep_the_same_margin_control_points() {
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = line(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
        let vertices = [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0)];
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
        let extent = geometry.extent(ends(&vertices)).unwrap();
        let prior = geometry.fit_over(geometry.widened(extent)).unwrap();
        geometry.reset_seed();
        let fitted = geometry.fit(ends(&vertices)).unwrap();
        assert_eq!(fitted.surface.pole_grid(), prior.surface.pole_grid());
        assert_eq!(fitted.surface.u_knots(), prior.surface.u_knots());
        assert_eq!(fitted.fit_tolerance, prior.fit_tolerance);
    }

    #[test]
    fn a_margin_past_a_polyline_bend_outlasts_the_fallback_solves_of_the_fit() {
        let floor = floor_plane();
        let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        ));
        // The last span leaves the center locus, so its centers are solved.
        let mut points = [0.0, 2.0, 4.0, 6.0, 8.0, 10.0]
            .map(|y| Point3::new(2.0, y, 1.0))
            .to_vec();
        points.push(Point3::new(0.0, 11.0, 3.0));
        let spine = polyline(&[0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 11.0], &points);
        let vertices = [
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 1.0),
            Point3::new(2.0, 10.0, 0.0),
            Point3::new(1.0, 10.0, 1.0),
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
        let extent = geometry.extent(ends(&vertices)).unwrap();
        let widened = geometry.widened(extent);
        assert!(extent.range[1] < widened.range[1]);
        let prior = geometry.fit_over(widened).unwrap();
        assert!(geometry.fallback_solves.get() > 0);
        geometry.reset_seed();
        let fitted = geometry.fit(ends(&vertices)).unwrap();
        assert_eq!(fitted.surface.pole_grid(), prior.surface.pole_grid());
        assert_eq!(fitted.surface.u_knots(), prior.surface.u_knots());
    }

    #[test]
    fn a_ball_stays_on_its_side_of_a_wall_that_a_spine_chord_crosses() {
        let floor = floor_plane();
        let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                10.0,
            )
            .unwrap(),
        ));
        let (sin, cos) = std::f64::consts::FRAC_PI_6.sin_cos();
        // The middle of the chord lies inside the cylinder, the ball outside it.
        assert!(11.0 * cos < 10.0);
        let spine = polyline(
            &[0.0, 1.0],
            &[
                Point3::new(11.0 * cos, -11.0 * sin, 1.0),
                Point3::new(11.0 * cos, 11.0 * sin, 1.0),
            ],
        );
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
        let center = geometry.center(0.5).unwrap();
        assert!(center.distance(Point3::new(11.0, 0.0, 1.0)) < 1.0e-9);
    }

    #[test]
    fn a_station_solves_after_the_ball_it_rolls_on_spent_its_fallback_solves() {
        let floor = floor_plane();
        let wall = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        // The last span leaves the center locus, so its centers are solved.
        let inner_spine = polyline(
            &[0.0, 10.0, 12.0],
            &[
                Point3::new(0.0, 1.0, 1.0),
                Point3::new(10.0, 1.0, 1.0),
                Point3::new(12.0, 1.0, 2.0),
            ],
        );
        let outer_spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 12.0, 12.0, 12.0, 12.0],
                cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                    points: [0.0, 4.0, 8.0, 12.0]
                        .map(|x| Point3::new(x, 1.0, 3.0))
                        .to_vec(),
                },
                false,
            )
            .unwrap(),
        ));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();
        let inner = std::rc::Rc::new(super::BlendGeometry::with_sides(
            &ctx,
            &inner_spine,
            [vec![Side::Surface(&floor)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        ));
        let outer = super::BlendGeometry::with_sides(
            &ctx,
            &outer_spine,
            [
                vec![Side::Blend(std::rc::Rc::clone(&inner))],
                vec![Side::Surface(&wall)],
            ],
            1.0,
            &solved_spines,
        );
        inner
            .fallback_solves
            .set(super::MAX_POLYLINE_FALLBACK_SOLVES);
        let section = outer.section(11.0).unwrap();
        assert!(inner.fallback_solves.get() > 0);
        assert!(super::arc_point(&section, 0.0).distance(Point3::new(11.0, 1.0, 2.0)) < 1.0e-9);
        assert!(super::arc_point(&section, 1.0).distance(Point3::new(11.0, 0.0, 3.0)) < 1.0e-9);
    }

    #[test]
    fn blend_margins_start_outside_the_edge_stations() {
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = line(Point3::new(1.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0));
        let vertices = [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0)];
        let boundary = [Point3::new(1.0, -0.05, 0.0), Point3::new(1.0, 2.05, 0.0)];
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
        let points = super::FacePoints {
            vertices: &vertices,
            boundary: &boundary,
        };
        let prior = geometry
            .fit_over(geometry.widened(geometry.extent(points).unwrap()))
            .unwrap();
        geometry.reset_seed();
        let fitted = geometry.fit(points).unwrap();
        assert_eq!(fitted.surface.pole_grid(), prior.surface.pole_grid());
        assert_eq!(fitted.surface.u_knots(), prior.surface.u_knots());
        let surface = SolvedSurfaceGeometry::Nurbs(fitted.surface);
        for expected in boundary {
            let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, expected.y, 0.0)
                .unwrap()
                .into_raw()
                .point;
            assert!(point.distance(expected) <= super::BLEND_FIT_TOLERANCE_MM);
        }
    }

    #[test]
    fn a_fitted_blend_normal_points_away_from_the_ball_center() {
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
                let partials = cadmpeg_ir::eval::surface_partials(&ctx, &geometry, middle, 0.5)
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
    fn a_ball_where_its_supports_touch_rests_on_both() {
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
                let point = cadmpeg_ir::eval::surface_partials(&ctx, &geometry, t, v)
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
    fn a_wedge_takes_its_outside_from_the_spine_over_its_face() {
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
        let radial = foot.x.hypot(foot.y);
        assert!((radial - 5.0).abs() < 1.0e-6, "{foot:?}");
        assert!((foot.z - 1.0).abs() < 1.0e-6, "{foot:?}");
        assert!((foot.distance(point) - 4.0).abs() < 1.0e-6, "{foot:?}");
        let shift = (foot.y.atan2(foot.x) - bearing).abs();
        assert!(shift < 1.0e-3, "{foot:?}");
    }

    #[test]
    fn a_ball_between_parallel_supports_names_the_centre_it_cannot_solve() {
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
    fn a_ball_rolls_inside_the_bend_of_another_blend() {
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
                let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, u, v)
                    .unwrap()
                    .into_raw()
                    .point;
                let miss = (point.x.hypot(point.y) - radius).hypot(point.z - height);
                assert!(miss <= 2.0 * fitted.fit_tolerance, "{u} {v} {point:?}");
            }
        }
    }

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
    fn a_blend_rolls_on_an_offset_surface_side() {
        let floor = floor_plane();
        let wall = plane(
            Point3::new(-2.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        );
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
        let fit = super::fit(
            &ctx,
            &spine,
            [
                Side::Surface(&floor),
                Side::Offset {
                    base: &wall,
                    distance: 2.0,
                },
            ],
            1.0,
            ends(&vertices),
            &solved_spines,
        )
        .unwrap()
        .unwrap();
        let surface = SolvedSurfaceGeometry::Nurbs(fit.surface);
        for u in [0.0, 0.5, 1.0, 1.5, 2.0] {
            for (v, expected) in [
                (0.0, Point3::new(1.0, u, 0.0)),
                (1.0, Point3::new(0.0, u, 1.0)),
            ] {
                let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, u, v)
                    .unwrap()
                    .into_raw()
                    .point;
                assert!(point.distance(expected) <= super::BLEND_FIT_TOLERANCE_MM);
            }
        }
    }

    #[test]
    fn offset_foot_rejects_offsets_crossing_the_axis_or_center() {
        use cadmpeg_ir::geometry::analytic::{
            ConeSurface, CylinderSurface, SphereSurface, TorusSurface,
        };
        use cadmpeg_ir::scalar::{Angle, PositiveLength};

        let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        ));
        let cyl_foot = Some((Point3::new(5.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)));
        assert!(super::offset_foot(&cylinder, cyl_foot, -3.0).is_some());
        assert!(super::offset_foot(&cylinder, cyl_foot, 2.0).is_some());
        assert!(super::offset_foot(&cylinder, cyl_foot, -5.0).is_none());
        assert!(super::offset_foot(&cylinder, cyl_foot, -6.0).is_none());
        assert!(super::offset_foot(&cylinder, cyl_foot, f64::NAN).is_none());
        let cyl_inward = Some((Point3::new(5.0, 0.0, 1.0), Vector3::new(-1.0, 0.0, 0.0)));
        assert!(super::offset_foot(&cylinder, cyl_inward, 3.0).is_some());
        assert!(super::offset_foot(&cylinder, cyl_inward, 5.0).is_none());

        let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        ));
        let sph_foot = Some((Point3::new(5.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)));
        assert!(super::offset_foot(&sphere, sph_foot, -4.0).is_some());
        assert!(super::offset_foot(&sphere, sph_foot, 2.0).is_some());
        assert!(super::offset_foot(&sphere, sph_foot, -5.0).is_none());
        assert!(super::offset_foot(&sphere, sph_foot, -6.0).is_none());

        let half_angle = Angle::new(std::f64::consts::FRAC_PI_4).unwrap();
        let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                PositiveLength::new(5.0).unwrap().get(),
                1.0,
                half_angle.get(),
            )
            .unwrap(),
        ));
        let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
        let cone_foot = Some((
            Point3::new(5.0, 0.0, 0.0),
            Vector3::new(inv_s2, 0.0, -inv_s2),
        ));
        assert!(super::offset_foot(&cone, cone_foot, 2.0).is_some());
        assert!(super::offset_foot(&cone, cone_foot, -3.0).is_some());
        assert!(super::offset_foot(&cone, cone_foot, -5.0 / inv_s2 - 1.0e-6).is_none());
        assert!(super::offset_foot(&cone, cone_foot, -10.0).is_none());

        let torus = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                10.0,
                2.0,
            )
            .unwrap(),
        ));
        let outer = Some((Point3::new(12.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)));
        assert!(super::offset_foot(&torus, outer, -1.0).is_some());
        assert!(super::offset_foot(&torus, outer, -2.0).is_none());
        assert!(super::offset_foot(&torus, outer, -3.0).is_none());
        let inner = Some((Point3::new(8.0, 0.0, 0.0), Vector3::new(-1.0, 0.0, 0.0)));
        assert!(super::offset_foot(&torus, inner, 5.0).is_some());
        assert!(super::offset_foot(&torus, inner, 8.0).is_none());
        assert!(super::offset_foot(&torus, inner, 9.0).is_none());

        let floor = floor_plane();
        let plane_foot = Some((Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)));
        assert!(super::offset_foot(&floor, plane_foot, -1000.0).is_some());
        assert!(super::offset_foot(&floor, plane_foot, 1000.0).is_some());
        assert!(super::offset_foot(&floor, plane_foot, f64::INFINITY).is_none());
    }

    #[test]
    fn a_blend_runs_to_the_tip_where_its_supports_touch() {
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
                    let point = cadmpeg_ir::eval::surface_partials(&ctx, &surface, tip, v)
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
    fn a_spine_chart_longer_than_the_face_leaves_the_fit_on_the_face() {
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
                        let on = cadmpeg_ir::eval::surface_partials(&ctx, &surface, u, v)
                            .unwrap()
                            .into_raw()
                            .point;
                        let miss = (on.x.hypot(on.y) - 12.0).hypot(on.z - 2.0) - 2.0;
                        assert!(miss.abs() <= 2.0 * fitted.fit_tolerance, "{u} {v} {on:?}");
                    }
                }
                let [middle, _] = rails(0.5 * sweep);
                let nearest = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
                    &ctx,
                    &fitted.surface,
                    middle,
                    None,
                    2.0 * fitted.fit_tolerance,
                    None,
                )
                .unwrap();
                assert!(nearest.is_some(), "{sweep}");
            }
        }
    }

    #[test]
    fn shared_spine_restores_nested_nurbs_seeds_tracks_and_fallbacks_on_hit() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

        let make_nurbs_plane = |z: f64| {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(-10.0, -10.0, z), Point3::new(-10.0, 20.0, z)],
                            vec![Point3::new(20.0, -10.0, z), Point3::new(20.0, 20.0, z)],
                        ],
                        None,
                    ),
                    false,
                )
                .unwrap(),
            ))
        };
        let wall = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let inner_spine = polyline(
            &[0.0, 10.0],
            &[Point3::new(0.0, 1.0, 1.0), Point3::new(10.0, 1.0, 1.0)],
        );
        let outer_z = 1.0 + 3.0_f64.sqrt();
        let outer_spine = polyline(
            &[0.0, 10.0],
            &[
                Point3::new(0.0, 1.0, outer_z),
                Point3::new(10.0, 1.0, outer_z),
            ],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();

        let floor_miss = make_nurbs_plane(0.0);
        let floor_hit = make_nurbs_plane(0.0);
        let nested_miss = std::rc::Rc::new(super::BlendGeometry::with_sides(
            &ctx,
            &inner_spine,
            [vec![Side::Surface(&floor_miss)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        ));
        let outer_miss = super::BlendGeometry::with_sides(
            &ctx,
            &outer_spine,
            [
                vec![Side::Blend(std::rc::Rc::clone(&nested_miss))],
                vec![Side::Surface(&wall)],
            ],
            1.0,
            &solved_spines,
        );
        let nested_hit = std::rc::Rc::new(super::BlendGeometry::with_sides(
            &ctx,
            &inner_spine,
            [vec![Side::Surface(&floor_hit)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        ));
        let outer_hit = super::BlendGeometry::with_sides(
            &ctx,
            &outer_spine,
            [
                vec![Side::Blend(std::rc::Rc::clone(&nested_hit))],
                vec![Side::Surface(&wall)],
            ],
            1.0,
            &solved_spines,
        );
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_miss)) = &floor_miss else {
            panic!("expected nurbs surface");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_hit)) = &floor_hit else {
            panic!("expected nurbs surface");
        };

        // Guard: fallback_solves > 0 must block caching via write_key.
        nested_miss.fallback_solves.set(1);
        let mut guard_key = super::CompactInputKey::default();
        let mut guard_aliases = super::KeyAliases::new();
        assert!(nested_miss
            .write_key(&mut guard_key, &mut guard_aliases)
            .is_none());
        nested_miss.fallback_solves.set(0);

        // Cold miss: solves spine and populates nested mutable state including nurbs_seeds.
        let members_miss = outer_miss.candidates([0, 0]).unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve_miss)) = outer_miss.spine else {
            panic!("expected polyline spine");
        };
        let _ = outer_miss.shared_spine(curve_miss, members_miss);
        assert!(
            !nested_miss.nurbs_seeds.borrow().is_empty(),
            "expected nested nurbs_seeds to be populated on cold miss"
        );
        // Also verify BlendState round-trips fallback_solves and exact_tracks explicitly.
        nested_miss.fallback_solves.set(3);
        nested_miss
            .exact_tracks
            .borrow_mut()
            .push(((0, 0, 0), None));
        let snap = super::BlendState::of(&nested_miss).unwrap();
        nested_miss.fallback_solves.set(0);
        nested_miss.exact_tracks.borrow_mut().clear();
        let seeds = snap.resolve_seeds(&nested_hit).unwrap();
        snap.restore(&nested_hit, seeds);
        assert_eq!(nested_hit.fallback_solves.get(), 3);
        assert_eq!(nested_hit.exact_tracks.borrow().len(), 1);
        assert_eq!(nested_hit.nurbs_seeds.borrow().len(), 1);
        assert!(std::ptr::eq(
            nested_hit.nurbs_seeds.borrow()[0].0,
            std::ptr::from_ref(nurbs_hit)
        ));
        nested_hit.fallback_solves.set(0);
        nested_hit.exact_tracks.borrow_mut().clear();
        nested_hit.nurbs_seeds.borrow_mut().clear();
        nested_hit.center_solves.set(0);
        *nested_hit.last_parameter.borrow_mut() = None;
        nested_hit.exact_spines.borrow_mut().clear();
        nested_hit.failure.set(None);
        nested_hit.foot_miss.set(None);

        // Fresh outer/nested pair hits SolvedSpines and must inherit identical remapped seeds.
        let members_hit = outer_hit.candidates([0, 0]).unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve_hit)) = outer_hit.spine else {
            panic!("expected polyline spine");
        };
        let _ = outer_hit.shared_spine(curve_hit, members_hit);
        assert_eq!(
            nested_hit.center_solves.get(),
            nested_miss.center_solves.get()
        );
        assert_eq!(nested_hit.foot_miss.get(), nested_miss.foot_miss.get());
        assert_eq!(
            format!("{:?}", nested_hit.failure.get()),
            format!("{:?}", nested_miss.failure.get())
        );
        assert_eq!(
            nested_hit.last_parameter.borrow().map(f64::to_bits),
            nested_miss.last_parameter.borrow().map(f64::to_bits)
        );
        let miss_seeds = nested_miss.nurbs_seeds.borrow();
        let hit_seeds = nested_hit.nurbs_seeds.borrow();
        assert_eq!(hit_seeds.len(), miss_seeds.len());
        assert!(std::ptr::eq(
            miss_seeds[0].0,
            std::ptr::from_ref(nurbs_miss)
        ));
        assert!(std::ptr::eq(hit_seeds[0].0, std::ptr::from_ref(nurbs_hit)));
        assert_eq!(
            [hit_seeds[0].1.u.to_bits(), hit_seeds[0].1.v.to_bits()],
            [miss_seeds[0].1.u.to_bits(), miss_seeds[0].1.v.to_bits()]
        );
        assert_eq!(hit_seeds[0].2, miss_seeds[0].2);
    }

    #[test]
    fn shared_spine_restores_self_nurbs_seeds_and_preserves_other_members() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

        let make_nurbs_plane = |z: f64| {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(-10.0, -10.0, z), Point3::new(-10.0, 20.0, z)],
                            vec![Point3::new(20.0, -10.0, z), Point3::new(20.0, 20.0, z)],
                        ],
                        None,
                    ),
                    false,
                )
                .unwrap(),
            ))
        };
        let wall = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let spine = polyline(
            &[0.0, 10.0],
            &[Point3::new(0.0, 1.0, 1.0), Point3::new(10.0, 1.0, 1.0)],
        );
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spine_nurbs)) = &spine else {
            panic!("expected polyline spine");
        };
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let solved_spines = super::SolvedSpines::default();

        let floor_miss = make_nurbs_plane(0.0);
        let floor_hit = make_nurbs_plane(0.0);
        let other_surface = make_nurbs_plane(5.0);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_miss)) = &floor_miss else {
            panic!("expected nurbs surface");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_hit)) = &floor_hit else {
            panic!("expected nurbs surface");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_other)) = &other_surface
        else {
            panic!("expected nurbs surface");
        };

        let miss = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor_miss)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        );
        let _ = miss.shared_spine(spine_nurbs, miss.candidates([0, 0]).unwrap());
        let miss_seeds = miss.nurbs_seeds.borrow();
        assert_eq!(miss_seeds.len(), 1);
        assert!(std::ptr::eq(
            miss_seeds[0].0,
            std::ptr::from_ref(nurbs_miss)
        ));

        let hit = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor_hit)], vec![Side::Surface(&wall)]],
            1.0,
            &solved_spines,
        );
        let _ = hit.shared_spine(spine_nurbs, hit.candidates([0, 0]).unwrap());
        let hit_seeds = hit.nurbs_seeds.borrow();
        assert_eq!(hit_seeds.len(), 1);
        assert!(std::ptr::eq(hit_seeds[0].0, std::ptr::from_ref(nurbs_hit)));
        assert_eq!(
            [hit_seeds[0].1.u.to_bits(), hit_seeds[0].1.v.to_bits()],
            [miss_seeds[0].1.u.to_bits(), miss_seeds[0].1.v.to_bits()]
        );
        assert_eq!(hit_seeds[0].2, miss_seeds[0].2);
        assert_eq!(hit.center_solves.get(), miss.center_solves.get());
        drop(hit_seeds);

        // An unrelated pre-existing seed must still hit the cache and stay intact.
        let other_uv = cadmpeg_ir::math::Point2::new(0.25, 0.75);
        let other_hint = Some([0, 0]);
        let with_other = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [
                vec![Side::Surface(&floor_hit), Side::Surface(&other_surface)],
                vec![Side::Surface(&wall)],
            ],
            1.0,
            &solved_spines,
        );
        with_other.nurbs_seeds.borrow_mut().push((
            std::ptr::from_ref(nurbs_other),
            other_uv,
            other_hint,
        ));
        let _ = with_other.shared_spine(spine_nurbs, with_other.candidates([0, 0]).unwrap());
        let with_other_seeds = with_other.nurbs_seeds.borrow();
        assert_eq!(with_other_seeds.len(), 2);
        assert!(std::ptr::eq(
            with_other_seeds[0].0,
            std::ptr::from_ref(nurbs_other)
        ));
        assert_eq!(with_other_seeds[0].1, other_uv);
        assert_eq!(with_other_seeds[0].2, other_hint);
        assert!(std::ptr::eq(
            with_other_seeds[1].0,
            std::ptr::from_ref(nurbs_hit)
        ));
        assert_eq!(
            [
                with_other_seeds[1].1.u.to_bits(),
                with_other_seeds[1].1.v.to_bits()
            ],
            [miss_seeds[0].1.u.to_bits(), miss_seeds[0].1.v.to_bits()]
        );
        assert_eq!(with_other_seeds[1].2, miss_seeds[0].2);
        drop(with_other_seeds);

        // A pre-existing seed for one of the members must bypass a cached cold-start entry.
        let sentinel_spines = super::SolvedSpines::default();
        let preseeded = super::BlendGeometry::with_sides(
            &ctx,
            &spine,
            [vec![Side::Surface(&floor_hit)], vec![Side::Surface(&wall)]],
            1.0,
            &sentinel_spines,
        );
        let key = preseeded
            .spine_key(preseeded.candidates([0, 0]).unwrap())
            .unwrap();
        let sentinel = std::sync::Arc::new(super::SolvedSpine {
            spine: None,
            center_solves: 777,
            foot_miss: None,
            member_nurbs_seeds: [None; 2],
            side_blends: Vec::new(),
        });
        assert!(sentinel_spines
            .budget
            .solve_guarded(
                (&ctx, None),
                (&[&sentinel_spines.memo], &sentinel_spines.memo),
                Some(key),
                |_, _| false,
                || Ok::<_, ()>(sentinel),
                |solved| solved.bytes(),
            )
            .is_ok());
        preseeded.nurbs_seeds.borrow_mut().push((
            std::ptr::from_ref(nurbs_hit),
            other_uv,
            other_hint,
        ));
        let solved = preseeded.shared_spine(spine_nurbs, preseeded.candidates([0, 0]).unwrap());
        assert!(solved.is_some());
        assert_ne!(preseeded.center_solves.get(), 777);
    }

    #[test]
    fn exact_spine_hermite_matches_unfactored_cubic_bit_for_bit() {
        use cadmpeg_ir::math::Vector3;
        let run1: Vec<super::SpineNode> = vec![
            (
                0.0,
                Point3::new(1.0, -2.0, 0.5),
                [Vector3::new(0.2, 0.3, -0.4), Vector3::new(0.5, -0.1, 0.8)],
            ),
            (
                0.37,
                Point3::new(1.4, -1.7, 1.1),
                [Vector3::new(0.6, 0.4, 0.7), Vector3::new(0.6, 0.4, 0.7)],
            ),
            (
                1.0,
                Point3::new(2.2, -1.0, 1.9),
                [Vector3::new(0.9, 0.8, 0.5), Vector3::new(0.9, 0.8, 0.5)],
            ),
        ];
        let run2: Vec<super::SpineNode> = vec![
            (
                2.0,
                Point3::new(3.0, 0.0, 2.0),
                [Vector3::new(1.0, 0.0, 0.0), Vector3::new(1.0, 0.2, -0.3)],
            ),
            (
                3.25,
                Point3::new(4.5, 0.4, 1.6),
                [Vector3::new(1.2, 0.5, -0.2), Vector3::new(1.2, 0.5, -0.2)],
            ),
        ];
        let reference = |nodes: &[super::SpineNode], s: f64| -> Option<Point3> {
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
            let lane = |a: f64, da: f64, b: f64, db: f64| {
                h00 * a + h10 * span * da + h01 * b + h11 * span * db
            };
            Some(Point3::new(
                lane(start.1.x, start.2[1].x, end.1.x, end.2[0].x),
                lane(start.1.y, start.2[1].y, end.1.y, end.2[0].y),
                lane(start.1.z, start.2[1].z, end.1.z, end.2[0].z),
            ))
        };
        let spine = super::ExactSpine::from_runs(vec![run1.clone(), run2.clone()]);
        for step in -2..=70 {
            let s = f64::from(step) * 0.05;
            let got = spine.point(s);
            let want = reference(&run1, s).or_else(|| reference(&run2, s));
            assert_eq!(
                got.map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]),
                want.map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]),
                "hermite bit mismatch at s={s}"
            );
        }
    }

    #[test]
    fn exact_track_rejects_piece_exceeding_spine_cache_limit_at_max_depth() {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        // A ball of radius 2.0 rolling inside a cylinder of radius 2.0 + 1e-8
        // keeps every center within 1e-8 mm of the cylinder axis (under
        // SPINE_CACHE_TOLERANCE_MM = 1e-7 mm), so exact_spine stays one run
        // with no subdivision at knots [0.0, 0.5, 0.75, 1.0]. As the straight
        // spine sweeps past x = 0 (at non-dyadic s = 0.3) at y = 1e-5, the
        // contact point swings across the cylinder, so exact_track hits
        // MAX_SPINE_CACHE_DEPTH in [0.0, 0.5] with error > 1e-5 mm, flushes
        // the run before s = 0.3, and starts a new run on [0.75, 1.0].
        let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                2.0 + 1.0e-8,
            )
            .unwrap(),
        ));
        let floor = floor_plane();
        let spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 0.5, 0.75, 1.0, 1.0],
                vec![
                    Point3::new(-0.3, 1.0e-5, 2.0),
                    Point3::new(0.2, 1.0e-5, 2.0),
                    Point3::new(0.45, 1.0e-5, 2.0),
                    Point3::new(0.7, 1.0e-5, 2.0),
                ],
                None,
                false,
            )
            .unwrap(),
        ));
        let solved_spines = super::SolvedSpines::default();
        let geometry = super::BlendGeometry::new(
            &ctx,
            &spine,
            [vec![Side::Surface(&cylinder)], vec![Side::Surface(&floor)]],
            2.0,
            &solved_spines,
        )
        .unwrap();
        let spine_cache = geometry.exact_spine([0, 0]).expect("exact spine");
        assert_eq!(spine_cache.runs.len(), 1, "exact_spine should stay intact");
        let track = geometry.exact_track([0, 0], 0).expect("exact track");
        assert!(
            track.runs.len() >= 2,
            "exact_track must split and flush the run when rejecting a piece at MAX_SPINE_CACHE_DEPTH"
        );
        assert!(
            track.runs[0].nodes.last().unwrap().0 < 0.3,
            "first run must flush before the rejected interval near s=0.3"
        );
        assert!(
            track.runs[1].nodes.first().unwrap().0 >= 0.5,
            "second run must start after the rejected interval"
        );
        let mut max_err = 0.0_f64;
        for run in &track.runs {
            for pair in run.nodes.windows(2) {
                let mid = pair[0].0.midpoint(pair[1].0);
                let (Some(approx), Some(center)) = (
                    super::hermite_spine_point(pair, mid),
                    spine_cache.point(mid),
                ) else {
                    continue;
                };
                if let Some((exact, _)) = geometry.side_normal(&geometry.sides[0][0], center) {
                    max_err = max_err.max(approx.distance(exact));
                }
            }
        }
        assert!(
            max_err <= super::SPINE_CACHE_LIMIT_MM,
            "exact_track accepted piece with error {max_err} mm > SPINE_CACHE_LIMIT_MM ({})",
            super::SPINE_CACHE_LIMIT_MM
        );
    }

    #[test]
    fn a_blend_fit_checks_sections_between_the_midpoint_and_the_ends() {
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
        let floor = floor_plane();
        let wall = wall_plane();
        let spine = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                5,
                [vec![0.0; 6], vec![1.0; 6]].concat(),
                NurbsPoles3::Polynomial {
                    points: [0.0, 0.2, 0.35, 0.65, 0.8, 1.0]
                        .map(|along| Point3::new(1.0, along, 1.0))
                        .to_vec(),
                },
                false,
            )
            .unwrap(),
        ));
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
        let node = |parameter| {
            (
                parameter,
                geometry.section(parameter).unwrap(),
                geometry.derivative(parameter, [0.0, 1.0]).unwrap(),
            )
        };
        let (start, end) = (node(0.0), node(1.0));
        let mut nodes = vec![start];
        let mut error = 0.0;
        geometry
            .split(start, end, [0.0, 1.0], 0, &mut nodes, &mut error)
            .unwrap();
        assert!(nodes.len() > 2);
        for fraction in [0.25_f64, 0.5, 0.75] {
            let pair = nodes
                .windows(2)
                .find(|pair| pair[0].0 <= fraction && fraction <= pair[1].0)
                .unwrap();
            let patch = super::hermite_patch(&pair[0], &pair[1]);
            let along = (fraction - pair[0].0) / (pair[1].0 - pair[0].0);
            let point = Point3::from(patch.point(along, 0.0).unwrap());
            let exact = fraction + fraction.powi(2) * (1.0 - fraction).powi(2) * (fraction - 0.5);
            assert!((point.y - exact).abs() <= super::BLEND_FIT_TOLERANCE_MM);
        }
    }
}
