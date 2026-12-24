// SPDX-License-Identifier: Apache-2.0
//! Closest points on the surfaces beside an edge.

use std::cell::OnceCell;
use std::f64::consts::TAU;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::jet_section::rolling_ball_jet_section;
use cadmpeg_ir::eval::{finite_or_refusal, ModelSurfaceEvaluator, SurfacePartials};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// Newton steps of a closest-point search.
const FOOT_STEPS: usize = 24;
/// Largest move, in millimetres, of a settled closest-point search.
const FOOT_SETTLED_MM: f64 = 1.0e-9;
/// Offset supports between a construction and the surface that gives its
/// parameters.
// resource-cap: MAX_OFFSET_SUPPORTS = 2
const MAX_OFFSET_SUPPORTS: usize = 64;
/// Step of a difference quotient as a part of the parameter interval.
const DIFFERENCE_STEP: f64 = 1.0e-5;
/// Seed intervals along a curve or a part of a turn.
const CURVE_SEEDS: usize = 32;
/// Seed intervals over a full turn.
const TURN_SEEDS: usize = 16;
/// Seed intervals across the section of a rolling ball.
const BALL_SEEDS: usize = 4;
/// Knot spans of a NURBS surface up to which each span has a middle seed.
const MIDDLE_SEED_SPANS: usize = 1024;
/// Seeds from which a search without a near foot starts.
const TRIED_SEEDS: usize = 3;
/// Distance, in millimetres, beyond which a foot is searched from the seeds. A
/// point that is not farther from its surface has its foot.
const SEARCHED_MM: f64 = 0.1;
/// Largest distance, in millimetres, between the poles of a span over which a
/// surface stays in place.
const STILL_MM: f64 = 1.0e-9;
/// Largest change of a weight over such a span, as a part of the weight.
const STILL_WEIGHT: f64 = 1.0e-11;

/// The closest point of a surface with the unit normal and the partials there.
#[derive(Clone, Copy)]
pub(crate) struct Foot {
    pub(crate) point: Point3,
    pub(crate) normal: Vector3,
    pub(crate) uv: Point2,
    pub(crate) partials: [Vector3; 2],
}

impl Foot {
    const fn surface_partials(&self) -> SurfacePartials {
        let [du, dv] = self.partials;
        SurfacePartials {
            point: self.point,
            du,
            dv,
        }
    }
}

/// The values of one parameter of a construction.
#[derive(Clone, Copy)]
enum Lane {
    /// An interval with its count of seed intervals.
    Interval([f64; 2], usize),
    /// The angle of a full turn, which has no end.
    Turn,
    /// The length along a straight ruling, which has no end.
    Ruling,
}

impl Lane {
    const fn bounds(self) -> Option<[f64; 2]> {
        match self {
            Self::Interval(ends, _) => Some(ends),
            Self::Turn | Self::Ruling => None,
        }
    }

    const fn period(self) -> Option<f64> {
        match self {
            Self::Turn => Some(TAU),
            Self::Interval(..) | Self::Ruling => None,
        }
    }

    /// One seed stands for a ruling.
    fn seeds(self) -> Vec<f64> {
        let (interval, steps) = match self {
            Self::Interval(interval, steps) => (interval, steps),
            Self::Turn => ([0.0, TAU], TURN_SEEDS),
            Self::Ruling => return vec![0.0],
        };
        (0..=steps)
            .map(|step| grid(interval, step, steps))
            .collect()
    }
}

/// A construction that is evaluated without the model evaluator.
#[derive(Clone, Copy)]
enum Direct<'ir> {
    /// One offset of a NURBS surface with its signed distance.
    Offset(&'ir SolvedSurfaceGeometry, f64),
    /// A rolling-ball jet.
    Jet(&'ir ProceduralSurfaceDefinition),
}

enum Carrier<'index, 'ir> {
    Solved(&'ir SolvedSurfaceGeometry),
    /// A construction without a solved cache.
    Construction {
        evaluator: ModelSurfaceEvaluator<'index, 'ir>,
        lanes: [Lane; 2],
        direct: Option<Direct<'ir>>,
    },
}

pub(crate) struct Support<'index, 'ir> {
    carrier: Carrier<'index, 'ir>,
    /// Points of the surface over its parameter box, from the first search
    /// that needs them.
    seeds: OnceCell<Vec<(Point2, SurfacePartials)>>,
    /// The still intervals of each parameter of the NURBS surface that the
    /// carrier evaluates.
    still: OnceCell<[Vec<Still>; 2]>,
}

/// An interval of one parameter over which a surface stays in place. The poles
/// there differ by their rounding, which gives the partials any direction.
struct Still {
    from: f64,
    /// The first parameter after the interval.
    to: f64,
    /// The nearest parameter at which the surface moves.
    beside: f64,
}

impl<'index, 'ir> Support<'index, 'ir> {
    /// The support of `surface`, absent when no carrier evaluates it.
    pub(crate) fn new(
        index: &'index ModelIndex<'ir>,
        surface: &'ir Surface,
        construction: impl Fn(&Surface) -> Option<&'ir ProceduralSurface>,
        resolve: impl Fn(&cadmpeg_ir::ids::SurfaceId) -> Option<&'ir Surface>,
        curve: impl Fn(&cadmpeg_ir::ids::CurveId) -> Option<&'ir SolvedCurveGeometry>,
    ) -> Option<Self>
    where
        'ir: 'index,
    {
        let of = |carrier| Self {
            carrier,
            seeds: OnceCell::new(),
            still: OnceCell::new(),
        };
        match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Unknown { .. }) | None => {}
            Some(solved) => return Some(of(Carrier::Solved(solved))),
        }
        let mut direct = construction(surface)
            .map(ProceduralSurface::definition)
            .filter(|stated| matches!(stated, ProceduralSurfaceDefinition::RollingBallJet(_)))
            .map(Direct::Jet);
        // An offset keeps the parameters of its support.
        let mut charted = surface;
        let mut offset_layers = 0usize;
        let mut first_offset_distance = 0.0_f64;
        let lanes = loop {
            let definition = construction(charted)?.definition();
            match definition {
                ProceduralSurfaceDefinition::Offset(offset) => {
                    if offset_layers == 0 {
                        first_offset_distance = offset.distance().get();
                    }
                    offset_layers += 1;
                    if offset_layers > MAX_OFFSET_SUPPORTS {
                        return None;
                    }
                    charted =
                        resolve(offset.support()).filter(|support| support.id != charted.id)?;
                }
                ProceduralSurfaceDefinition::Extrusion(extrusion) => {
                    let along = curve_domain(curve(extrusion.directrix())?)?;
                    break [Lane::Interval(along, CURVE_SEEDS), Lane::Ruling];
                }
                ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                    break [curve_lane(curve(sweep.directrix())?)?, Lane::Ruling];
                }
                ProceduralSurfaceDefinition::AxisRevolution(sweep) => {
                    break [Lane::Turn, curve_lane(curve(sweep.directrix())?)?];
                }
                ProceduralSurfaceDefinition::Revolution(sweep) => {
                    let along = match sweep.parameter_interval() {
                        Some(interval) => Lane::Interval(interval.endpoints(), CURVE_SEEDS),
                        None => curve_lane(curve(sweep.directrix())?)?,
                    };
                    let turn = sweep
                        .angular_parameter_interval()
                        .unwrap_or(sweep.angular_interval());
                    let mut lanes = [along, Lane::Interval(turn.endpoints(), CURVE_SEEDS)];
                    if *sweep.transposed() {
                        lanes.reverse();
                    }
                    break lanes;
                }
                ProceduralSurfaceDefinition::RollingBallJet(jet) => {
                    let (first, last) = jet.stations().first().zip(jet.stations().last())?;
                    break [
                        Lane::Interval([first.knot.get(), last.knot.get()], CURVE_SEEDS),
                        Lane::Interval([0.0, 1.0], BALL_SEEDS),
                    ];
                }
                _ => return None,
            }
            if let Some(solved @ SolvedSurfaceGeometry::Nurbs(nurbs)) = charted.geometry.solved() {
                if offset_layers == 1 {
                    direct = Some(Direct::Offset(solved, first_offset_distance));
                }
                let [along, across] = nurbs_domain(nurbs);
                break [
                    Lane::Interval(along?, CURVE_SEEDS),
                    Lane::Interval(across?, BALL_SEEDS),
                ];
            }
        };
        Some(of(Carrier::Construction {
            lanes,
            evaluator: ModelSurfaceEvaluator::new(index, &surface.id)?,
            direct,
        }))
    }

    pub(crate) const fn solved(&self) -> Option<&'ir SolvedSurfaceGeometry> {
        match self.carrier {
            Carrier::Solved(solved) => Some(solved),
            Carrier::Construction { .. } => None,
        }
    }

    /// `uv` on `solved`, the NURBS surface of the carrier, outside the still
    /// intervals.
    fn beside_still(&self, solved: &SolvedSurfaceGeometry, uv: Point2) -> Point2 {
        let SolvedSurfaceGeometry::Nurbs(nurbs) = solved else {
            return uv;
        };
        let [u, v] = self.still.get_or_init(|| still_intervals(nurbs));
        let beside = |value: f64, still: &[Still]| {
            still
                .iter()
                .find(|still| still.from <= value && value < still.to)
                .map_or(value, |still| still.beside)
        };
        Point2::new(beside(uv.u, u), beside(uv.v, v))
    }

    pub(crate) fn partials(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<SurfacePartials>, ResourceLimit> {
        match &self.carrier {
            Carrier::Solved(solved) => {
                let uv = self.beside_still(solved, uv);
                let found = cadmpeg_ir::eval::surface_partials_solved(ctx, solved, uv.u, uv.v);
                Ok(finite_or_refusal(found)?.map(SurfacePartials::into_raw))
            }
            Carrier::Construction {
                direct: Some(Direct::Offset(base, distance)),
                ..
            } => {
                let uv = self.beside_still(base, uv);
                let second =
                    cadmpeg_ir::eval::surface_second_partials_solved(ctx, base, uv.u, uv.v);
                let Some(second) = finite_or_refusal(second)? else {
                    return Ok(None);
                };
                let found = cadmpeg_ir::eval::offset_surface_partials(second, *distance);
                Ok(finite_or_refusal(found)?.map(SurfacePartials::into_raw))
            }
            Carrier::Construction {
                direct: Some(Direct::Jet(jet)),
                ..
            } => jet_partials(jet, self.bounds(), uv),
            Carrier::Construction { evaluator, .. } => {
                construction_partials(ctx, evaluator, self.bounds(), uv)
            }
        }
    }

    pub(crate) fn point(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<Point3>, ResourceLimit> {
        let found = match &self.carrier {
            Carrier::Solved(solved) => {
                cadmpeg_ir::eval::decode::surface_point_solved(ctx, solved, uv.u, uv.v)
            }
            Carrier::Construction {
                direct: Some(Direct::Offset(base, distance)),
                ..
            } => {
                let uv = self.beside_still(base, uv);
                let Some(at) = finite_or_refusal(cadmpeg_ir::eval::surface_partials_solved(
                    ctx, base, uv.u, uv.v,
                ))?
                else {
                    return Ok(None);
                };
                let raw = at.into_raw();
                let Some(normal) = raw.du.cross(raw.dv).unit() else {
                    return Ok(None);
                };
                return Ok(Some(raw.point.translated(normal, *distance)));
            }
            Carrier::Construction { evaluator, .. } => {
                match finite_or_refusal(evaluator.point(ctx.into(), uv.u, uv.v))? {
                    Some(point) => Ok(point),
                    // The partials form the normal that an offset takes from
                    // its support.
                    None => evaluator
                        .partials(ctx.into(), uv.u, uv.v)
                        .map(|partials| partials.point),
                }
            }
        };
        Ok(finite_or_refusal(found)?.map(cadmpeg_ir::units::FinitePoint3::get))
    }

    /// The closest point near `near`, or anywhere without it.
    pub(crate) fn foot(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        near: Option<Foot>,
    ) -> Result<Option<Foot>, ResourceLimit> {
        let near = near.map(|foot| (foot.uv, foot.surface_partials()));
        let start = match &self.carrier {
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) if near.is_none() => {
                match cadmpeg_ir::eval::nurbs_surface_parameter_near_point(ctx, nurbs, point, None)?
                {
                    Some(uv) => self.partials(ctx, uv.get())?.map(|at| (uv.get(), at)),
                    None => None,
                }
            }
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(_)) | Carrier::Construction { .. } => near,
            Carrier::Solved(solved) => {
                let nearest = solved
                    .nearest_point(point)
                    .map_or(point, cadmpeg_ir::units::FinitePoint3::get);
                let uv = cadmpeg_ir::eval::analytic_surface_parameters_solved(solved, nearest);
                return match uv {
                    Some(uv) => self.foot_at(ctx, uv.get()),
                    None => Ok(None),
                };
            }
        };
        let mut found = match start {
            Some(start) => self.descend(ctx, point, start)?,
            None => None,
        };
        let miss = |found: &Option<Foot>| {
            found
                .as_ref()
                .map_or(f64::INFINITY, |foot| foot.point.distance(point))
        };
        if miss(&found) > SEARCHED_MM {
            for start in self.nearest_seeds(ctx, point)? {
                let other = self.descend(ctx, point, start)?;
                if miss(&other) < miss(&found) {
                    found = other;
                }
            }
        }
        Ok(found)
    }

    /// The foot at `uv`.
    pub(super) fn foot_at(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<Foot>, ResourceLimit> {
        Ok(self
            .partials(ctx, uv)?
            .and_then(|at| self.foot_from(uv, at)))
    }

    /// The foot at `uv`, where the surface has the point and partials `at`.
    fn foot_from(&self, uv: Point2, at: SurfacePartials) -> Option<Foot> {
        // The partials vanish at the pole of a sphere, where the radius still
        // gives the normal.
        let normal = match (&self.carrier, at.du.cross(at.dv).unit()) {
            (Carrier::Solved(SolvedSurfaceGeometry::Sphere(sphere)), None) => {
                at.point.vector_from(sphere.center().get()).unit()
            }
            (_, normal) => normal,
        };
        normal.map(|normal| Foot {
            point: at.point,
            normal,
            uv,
            partials: [at.du, at.dv],
        })
    }

    fn bounds(&self) -> [Option<[f64; 2]>; 2] {
        match &self.carrier {
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => nurbs_domain(nurbs),
            Carrier::Solved(_) => [None, None],
            Carrier::Construction { lanes, .. } => lanes.map(Lane::bounds),
        }
    }

    /// The parameter periods of the surface.
    pub(super) fn periods(&self) -> [Option<f64>; 2] {
        const TURN: Option<f64> = Some(TAU);
        match &self.carrier {
            Carrier::Solved(
                SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_),
            ) => [TURN, None],
            Carrier::Solved(SolvedSurfaceGeometry::Torus(_)) => [TURN, TURN],
            Carrier::Solved(_) => [None, None],
            Carrier::Construction { lanes, .. } => lanes.map(Lane::period),
        }
    }

    /// The parameters of the seeds along each lane.
    fn seed_lanes(&self) -> [Vec<f64>; 2] {
        match &self.carrier {
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                let [u, v] = nurbs_domain(nurbs);
                let u = distinct_knots(nurbs.u_knots(), u);
                let v = distinct_knots(nurbs.v_knots(), v);
                if u.len() * v.len() > MIDDLE_SEED_SPANS {
                    [u, v]
                } else {
                    [with_middles(&u), with_middles(&v)]
                }
            }
            Carrier::Solved(_) => [Vec::new(), Vec::new()],
            Carrier::Construction { lanes, .. } => lanes.map(Lane::seeds),
        }
    }

    /// The seeds nearest to `point`.
    fn nearest_seeds(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
    ) -> Result<Vec<(Point2, SurfacePartials)>, ResourceLimit> {
        let seeds = match self.seeds.get() {
            Some(seeds) => seeds,
            None => {
                let [along, across] = self.seed_lanes();
                let mut seeds = Vec::new();
                for &u in &along {
                    for &v in &across {
                        let uv = Point2::new(u, v);
                        seeds.extend(self.partials(ctx, uv)?.map(|at| (uv, at)));
                    }
                }
                self.seeds.get_or_init(|| seeds)
            }
        };
        let ruled = matches!(
            self.carrier,
            Carrier::Construction {
                lanes: [_, Lane::Ruling],
                ..
            }
        );
        let mut nearest = Vec::<(f64, (Point2, SurfacePartials))>::new();
        for (uv, at) in seeds {
            let mut arm = point.vector_from(at.point);
            if let Some(ruling) = at.dv.unit().filter(|_| ruled) {
                arm = arm - ruling.scale(arm.dot(ruling));
            }
            let distance = arm.norm();
            let place = nearest.partition_point(|(known, _)| *known <= distance);
            if place < TRIED_SEEDS {
                nearest.insert(place, (distance, (*uv, *at)));
                nearest.truncate(TRIED_SEEDS);
            }
        }
        Ok(nearest.into_iter().map(|(_, seed)| seed).collect())
    }

    fn descend(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        (mut uv, mut at): (Point2, SurfacePartials),
    ) -> Result<Option<Foot>, ResourceLimit> {
        let bounds = self.bounds();
        for _ in 0..FOOT_STEPS {
            let Some(next) = bounded_step(uv, [at.du, at.dv], point.vector_from(at.point), bounds)
            else {
                return Ok(None);
            };
            let moved = at.du.scale(next.u - uv.u) + at.dv.scale(next.v - uv.v);
            uv = next;
            if moved.norm() <= FOOT_SETTLED_MM {
                // The tangent plane holds the surface over so short a move.
                let point = at.point.translated(moved, 1.0);
                return Ok(self.foot_from(uv, SurfacePartials { point, ..at }));
            }
            let Some(reached) = self.partials(ctx, uv)? else {
                return Ok(None);
            };
            at = reached;
        }
        Ok(None)
    }
}

/// The parameters in `bounds` whose image on the tangent plane is closest to
/// `arm`. A lane that leaves its interval stays at the end, and the other lane
/// is closest for that end. Where the lanes give no tangent plane, as at a border
/// that shrinks to a point, the step is along the longer partial.
fn bounded_step(
    uv: Point2,
    [du, dv]: [Vector3; 2],
    arm: Vector3,
    bounds: [Option<[f64; 2]>; 2],
) -> Option<Point2> {
    let [step_u, step_v] = match tangent_components([du, dv], arm) {
        Some(steps) => steps,
        None if du.norm() > dv.norm() => [along(arm, du)?, 0.0],
        None => [0.0, along(arm, dv)?],
    };
    let free = Point2::new(uv.u + step_u, uv.v + step_v);
    let u = clamped(free.u, bounds[0]);
    if u != free.u {
        let rest = arm - du.scale(u - uv.u);
        let v = uv.v + along(rest, dv).unwrap_or(0.0);
        return Some(Point2::new(u, clamped(v, bounds[1])));
    }
    let v = clamped(free.v, bounds[1]);
    if v != free.v {
        let rest = arm - dv.scale(v - uv.v);
        let u = uv.u + along(rest, du).unwrap_or(0.0);
        return Some(Point2::new(clamped(u, bounds[0]), v));
    }
    Some(free)
}

/// The multiple of `partial` nearest to `arm`.
fn along(arm: Vector3, partial: Vector3) -> Option<f64> {
    let squared = partial.dot(partial);
    (squared > 0.0).then(|| arm.dot(partial) / squared)
}

fn nurbs_domain(nurbs: &NurbsSurface) -> [Option<[f64; 2]>; 2] {
    [
        knot_domain(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count()),
        knot_domain(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count()),
    ]
}

/// The still intervals of the parameters of `nurbs`.
fn still_intervals(nurbs: &NurbsSurface) -> [Vec<Still>; 2] {
    let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
    let moves = |from: [usize; 2], to: [usize; 2]| {
        let pole = |[u, v]: [usize; 2]| nurbs.pole(u, v).map(cadmpeg_ir::units::FinitePoint3::get);
        let weight = |[u, v]: [usize; 2]| {
            nurbs
                .weight(u, v)
                .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get)
        };
        let (before, after) = (weight(from), weight(to));
        pole(from)
            .zip(pole(to))
            .is_none_or(|(from, to)| from.distance(to) > STILL_MM)
            || (after - before).abs() > STILL_WEIGHT * before.abs()
    };
    let [u_domain, v_domain] = nurbs_domain(nurbs);
    [
        still_lane(nurbs.u_degree(), nurbs.u_knots(), u_domain, |u| {
            (0..v_count).any(|v| moves([u, v], [u + 1, v]))
        }),
        still_lane(nurbs.v_degree(), nurbs.v_knots(), v_domain, |v| {
            (0..u_count).any(|u| moves([u, v], [u, v + 1]))
        }),
    ]
}

/// The still intervals of one parameter, whose pole `index` differs from the
/// next one where `moves(index)`. A surface that stays in place over its whole
/// `domain` has none.
fn still_lane(
    degree: u32,
    knots: &[f64],
    domain: Option<[f64; 2]>,
    moves: impl Fn(usize) -> bool,
) -> Vec<Still> {
    let (Some([start, end]), Ok(degree)) = (domain, usize::try_from(degree)) else {
        return Vec::new();
    };
    let mut intervals = Vec::<[f64; 2]>::new();
    for (index, pair) in knots.windows(2).enumerate().skip(degree) {
        let [low, high] = [pair[0], pair[1]];
        if low >= end {
            break;
        }
        if low >= high || (index - degree..index).any(&moves) {
            continue;
        }
        match intervals.last_mut() {
            Some(last) if last[1] >= low => last[1] = high,
            _ => intervals.push([low, high]),
        }
    }
    intervals
        .into_iter()
        .filter_map(|[from, high]| {
            // A knot belongs to the span after it, and the end to the last span.
            let to = if high < end { high } else { high.next_up() };
            let beside = if from > start {
                from.next_down()
            } else if high < end {
                high
            } else {
                return None;
            };
            Some(Still { from, to, beside })
        })
        .collect()
}

/// The partials of a construction, from its points where it states none.
fn construction_partials(
    ctx: &DecodeContext<'_>,
    evaluator: &ModelSurfaceEvaluator<'_, '_>,
    bounds: [Option<[f64; 2]>; 2],
    uv: Point2,
) -> Result<Option<SurfacePartials>, ResourceLimit> {
    if let Some(found) = finite_or_refusal(evaluator.partials(ctx.into(), uv.u, uv.v))? {
        return Ok(Some(found.into_raw()));
    }
    let at = |u: f64, v: f64| -> Result<Option<Point3>, ResourceLimit> {
        Ok(finite_or_refusal(evaluator.point(ctx.into(), u, v))?
            .map(cadmpeg_ir::units::FinitePoint3::get))
    };
    let Some([[u0, u1], [v0, v1]]) = difference_steps(bounds, uv) else {
        return Ok(None);
    };
    let (Some(point), Some(u_low), Some(u_high), Some(v_low), Some(v_high)) = (
        at(uv.u, uv.v)?,
        at(u0, uv.v)?,
        at(u1, uv.v)?,
        at(uv.u, v0)?,
        at(uv.u, v1)?,
    ) else {
        return Ok(None);
    };
    Ok(Some(SurfacePartials {
        point,
        du: u_high.vector_from(u_low).scale(1.0 / (u1 - u0)),
        dv: v_high.vector_from(v_low).scale(1.0 / (v1 - v0)),
    }))
}

/// The partials of a rolling-ball jet. Points of equal `u` share a section,
/// which costs more than the points.
fn jet_partials(
    jet: &ProceduralSurfaceDefinition,
    bounds: [Option<[f64; 2]>; 2],
    uv: Point2,
) -> Result<Option<SurfacePartials>, ResourceLimit> {
    let Some([[u0, u1], [v0, v1]]) = difference_steps(bounds, uv) else {
        return Ok(None);
    };
    let at = |u: f64, stations: &[f64]| -> Result<Option<Vec<Point3>>, ResourceLimit> {
        let Some(section) = finite_or_refusal(rolling_ball_jet_section(jet, u, false))? else {
            return Ok(None);
        };
        stations
            .iter()
            .map(|&v| {
                Ok(finite_or_refusal(section.point(v))?.map(cadmpeg_ir::units::FinitePoint3::get))
            })
            .collect()
    };
    let (Some(middle), Some(low), Some(high)) = (
        at(uv.u, &[uv.v, v0, v1])?,
        at(u0, &[uv.v])?,
        at(u1, &[uv.v])?,
    ) else {
        return Ok(None);
    };
    Ok(Some(SurfacePartials {
        point: middle[0],
        du: high[0].vector_from(low[0]).scale(1.0 / (u1 - u0)),
        dv: middle[2].vector_from(middle[1]).scale(1.0 / (v1 - v0)),
    }))
}

/// The parameters beside `uv` between which a difference quotient is taken.
fn difference_steps(bounds: [Option<[f64; 2]>; 2], uv: Point2) -> Option<[[f64; 2]; 2]> {
    let interval = |value: f64, [low, high]: [f64; 2]| {
        let step = (high - low) * DIFFERENCE_STEP;
        [(value - step).max(low), (value + step).min(high)]
    };
    let [along, across] = [interval(uv.u, bounds[0]?), interval(uv.v, bounds[1]?)];
    (along[0] < along[1] && across[0] < across[1]).then_some([along, across])
}

/// The parameter step whose image under `partials` is closest to `vector`.
pub(crate) fn tangent_components([du, dv]: [Vector3; 2], vector: Vector3) -> Option<[f64; 2]> {
    let (uu, uv, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let determinant = uu * vv - uv * uv;
    if determinant <= f64::EPSILON * uu * vv {
        return None;
    }
    let (along_u, along_v) = (vector.dot(du), vector.dot(dv));
    Some([
        (along_u * vv - along_v * uv) / determinant,
        (along_v * uu - along_u * uv) / determinant,
    ])
}

fn clamped(value: f64, bounds: Option<[f64; 2]>) -> f64 {
    bounds.map_or(value, |[low, high]| value.clamp(low, high))
}

fn grid([low, high]: [f64; 2], step: usize, steps: usize) -> f64 {
    let fraction = f64_from_index(step)
        .zip(f64_from_index(steps))
        .map_or(0.0, |(step, steps)| step / steps);
    low + (high - low) * fraction
}

/// The knots of `domain` without repetition.
fn distinct_knots(knots: &[f64], domain: Option<[f64; 2]>) -> Vec<f64> {
    let Some([low, high]) = domain else {
        return Vec::new();
    };
    let mut distinct = knots
        .iter()
        .copied()
        .filter(|knot| (low..=high).contains(knot))
        .collect::<Vec<_>>();
    distinct.dedup();
    distinct
}

/// `values` with the middle of each interval.
fn with_middles(values: &[f64]) -> Vec<f64> {
    let mut all = Vec::new();
    for pair in values.windows(2) {
        all.extend([pair[0], 0.5 * (pair[0] + pair[1])]);
    }
    all.extend(values.last());
    all
}

fn knot_domain(degree: u32, knots: &[f64], poles: usize) -> Option<[f64; 2]> {
    cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(degree, knots, poles)
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
}

/// The parameters of a directrix that its construction does not limit.
fn curve_lane(curve: &SolvedCurveGeometry) -> Option<Lane> {
    match curve {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => Some(Lane::Turn),
        _ => Some(Lane::Interval(curve_domain(curve)?, CURVE_SEEDS)),
    }
}

fn curve_domain(curve: &SolvedCurveGeometry) -> Option<[f64; 2]> {
    match curve {
        SolvedCurveGeometry::Nurbs(nurbs) => cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints),
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => Some([0.0, TAU]),
        _ => None,
    }
}
