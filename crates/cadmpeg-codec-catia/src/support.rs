// SPDX-License-Identifier: Apache-2.0
//! Closest points on the surfaces beside an edge.

use std::cell::OnceCell;
use std::f64::consts::TAU;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::foot::{nearest_starts, surface_foot, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::jet_section::rolling_ball_jet_section;
use cadmpeg_ir::eval::swept::{offset_base, offset_keeps_sides};
use cadmpeg_ir::eval::{finite_or_refusal, ModelSurfaceEvaluator, SurfacePartials};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

const FOOT_STEPS: usize = 40;
const FOOT_TRIALS: usize = 8;
const DIFFERENCE_STEP: f64 = 1.0e-5;
const CURVE_SEEDS: usize = 32;
const TURN_SEEDS: usize = 16;
const BALL_SEEDS: usize = 4;
const MIDDLE_SEED_SPANS: usize = 1024;
const TRIED_SEEDS: usize = 3;
const SEARCHED_MM: f64 = 0.1;
const STILL_MM: f64 = 1.0e-9;
const STILL_WEIGHT: f64 = 1.0e-11;

#[derive(Clone, Copy)]
pub(crate) struct Foot {
    pub(crate) point: Point3,
    pub(crate) normal: Vector3,
    pub(crate) uv: Point2,
    pub(crate) partials: [Vector3; 2],
}

#[derive(Clone, Copy)]
enum Lane {
    Interval([f64; 2], usize),
    Turn,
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

#[derive(Clone, Copy)]
enum Direct<'ir> {
    Offset(&'ir SolvedSurfaceGeometry, f64),
    Jet(&'ir ProceduralSurfaceDefinition),
}

enum Carrier<'index, 'ir> {
    Solved(&'ir SolvedSurfaceGeometry),
    Construction {
        evaluator: ModelSurfaceEvaluator<'index, 'ir>,
        lanes: [Lane; 2],
        direct: Option<Direct<'ir>>,
        base: Option<ModelSurfaceEvaluator<'index, 'ir>>,
    },
}

pub(crate) struct Support<'index, 'ir> {
    carrier: Carrier<'index, 'ir>,
    seeds: OnceCell<Vec<(Point2, SurfacePartials)>>,
    still: OnceCell<[Vec<Still>; 2]>,
}

/// An interval of one parameter over which a surface stays in place. The poles
/// there differ by their rounding, which gives the partials any direction.
struct Still {
    from: f64,
    to: f64,
    beside: f64,
}

impl<'index, 'ir> Support<'index, 'ir> {
    pub(crate) fn new(index: &'index ModelIndex<'ir>, surface: &'ir Surface) -> Option<Self>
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
        let (base, distance) = offset_base(index, &surface.id)?;
        let offset = base.id != surface.id;
        let stated = base
            .geometry
            .procedural_construction()
            .and_then(|id| index.procedural_surfaces(id.as_str(), StandardIndex))
            .map(ProceduralSurface::definition);
        let curve = |id: &CurveId| index.curves(id.as_str(), StandardIndex)?.geometry.solved();
        let mut direct = stated
            .filter(|stated| {
                !offset && matches!(stated, ProceduralSurfaceDefinition::RollingBallJet(_))
            })
            .map(Direct::Jet);
        let lanes =
            if let Some(solved @ SolvedSurfaceGeometry::Nurbs(nurbs)) = base.geometry.solved() {
                direct = offset.then_some(Direct::Offset(solved, distance));
                let [along, across] = nurbs_domain(nurbs);
                [
                    Lane::Interval(along?, CURVE_SEEDS),
                    Lane::Interval(across?, BALL_SEEDS),
                ]
            } else {
                match stated? {
                    ProceduralSurfaceDefinition::Extrusion(extrusion) => {
                        let along = curve_domain(curve(extrusion.directrix())?)?;
                        [Lane::Interval(along, CURVE_SEEDS), Lane::Ruling]
                    }
                    ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                        [curve_lane(curve(sweep.directrix())?)?, Lane::Ruling]
                    }
                    ProceduralSurfaceDefinition::AxisRevolution(sweep) => {
                        [Lane::Turn, curve_lane(curve(sweep.directrix())?)?]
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
                        lanes
                    }
                    ProceduralSurfaceDefinition::RollingBallJet(jet) => {
                        let (first, last) = jet.stations().first().zip(jet.stations().last())?;
                        [
                            Lane::Interval([first.knot.get(), last.knot.get()], CURVE_SEEDS),
                            Lane::Interval([0.0, 1.0], BALL_SEEDS),
                        ]
                    }
                    _ => return None,
                }
            };
        Some(of(Carrier::Construction {
            lanes,
            evaluator: ModelSurfaceEvaluator::new(index, &surface.id)?,
            direct,
            base: if offset {
                Some(ModelSurfaceEvaluator::new(index, &base.id)?)
            } else {
                None
            },
        }))
    }

    pub(crate) const fn solved(&self) -> Option<&'ir SolvedSurfaceGeometry> {
        match self.carrier {
            Carrier::Solved(solved) => Some(solved),
            Carrier::Construction { .. } => None,
        }
    }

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
                let found = cadmpeg_ir::eval::surface_partials(ctx, solved, uv.u, uv.v);
                Ok(finite_or_refusal(found)?.map(SurfacePartials::into_raw))
            }
            Carrier::Construction {
                direct: Some(Direct::Offset(base, distance)),
                ..
            } => {
                let uv = self.beside_still(base, uv);
                let second = cadmpeg_ir::eval::surface_second_partials(ctx, base, uv.u, uv.v);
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
                cadmpeg_ir::eval::decode::surface_point(ctx, solved, uv.u, uv.v)
            }
            Carrier::Construction {
                direct: Some(Direct::Offset(base, distance)),
                ..
            } => {
                let uv = self.beside_still(base, uv);
                let Some(at) =
                    finite_or_refusal(cadmpeg_ir::eval::surface_partials(ctx, base, uv.u, uv.v))?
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
                    None => evaluator
                        .partials(ctx.into(), uv.u, uv.v)
                        .map(|partials| partials.point),
                }
            }
        };
        Ok(finite_or_refusal(found)?.map(cadmpeg_ir::scalar::FinitePoint3::get))
    }

    pub(crate) fn foot(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        near: Option<Foot>,
    ) -> Result<Option<Foot>, ResourceLimit> {
        let near = near.map(|foot| foot.uv);
        let start = match &self.carrier {
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) if near.is_none() => {
                cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
                    ctx, nurbs, point, None,
                )
                .map(|found| found.map(|(uv, _)| uv))?
                .map(cadmpeg_ir::scalar::FinitePoint2::get)
            }
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(_)) | Carrier::Construction { .. } => near,
            Carrier::Solved(solved) => {
                let nearest = solved
                    .nearest_point(point)
                    .map_or(point, cadmpeg_ir::scalar::FinitePoint3::get);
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

    pub(crate) fn foot_at(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<Foot>, ResourceLimit> {
        Ok(self
            .partials(ctx, uv)?
            .and_then(|at| self.foot_from(uv, at)))
    }

    fn foot_from(&self, uv: Point2, at: SurfacePartials) -> Option<Foot> {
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

    /// `uv` moved into the parameter ranges of the carrier, and the largest move
    /// as a share of its range. A periodic range has no end.
    pub(crate) fn held(&self, uv: Point2) -> (Point2, f64) {
        let bounds = self.bounds();
        let periods = self.periods();
        let mut moved = 0.0_f64;
        let mut hold = |axis: usize, value: f64| match bounds[axis] {
            Some([low, high]) if periods[axis].is_none() && low < high => {
                let held = value.clamp(low, high);
                moved = moved.max((value - held).abs() / (high - low));
                held
            }
            _ => value,
        };
        (Point2::new(hold(0, uv.u), hold(1, uv.v)), moved)
    }

    fn axes(&self) -> [FootAxis; 2] {
        match &self.carrier {
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                FootAxis::over_nurbs(nurbs).unwrap_or([FootAxis::Free; 2])
            }
            _ => self
                .bounds()
                .map(|ends| ends.map_or(FootAxis::Free, FootAxis::between)),
        }
    }

    pub(super) fn periods(&self) -> [Option<f64>; 2] {
        const TURN: Option<f64> = Some(TAU);
        match &self.carrier {
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                let [u_bounds, v_bounds] = nurbs_domain(nurbs);
                let span = |bounds: Option<[f64; 2]>, periodic: bool| {
                    bounds.filter(|_| periodic).map(|[low, high]| high - low)
                };
                [
                    span(u_bounds, nurbs.u_periodic()),
                    span(v_bounds, nurbs.v_periodic()),
                ]
            }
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

    fn nearest_seeds(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
    ) -> Result<Vec<Point2>, ResourceLimit> {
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
        let starts = seeds.iter().map(|(uv, at)| {
            let mut arm = point.vector_from(at.point);
            if let Some(ruling) = at.dv.unit().filter(|_| ruled) {
                arm = arm - ruling.scale(arm.dot(ruling));
            }
            (arm.norm(), *uv)
        });
        Ok(nearest_starts(starts, TRIED_SEEDS))
    }

    fn descend(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        start: Point2,
    ) -> Result<Option<Foot>, ResourceLimit> {
        let Some(seed) = FiniteReal::new(start.u).zip(FiniteReal::new(start.v)) else {
            return Ok(None);
        };
        let search = FootSearch {
            axes: self.axes(),
            steps: FOOT_STEPS,
            trials: FOOT_TRIALS,
            reach: 0.0,
        };
        let foot = surface_foot(&search, point, seed.into(), |[u, v], _| {
            let at = self.partials(ctx, Point2::new(u.get(), v.get()))?;
            Ok::<_, ResourceLimit>(at.and_then(|at| {
                Some(FootJet {
                    partials: FiniteVector3::new(at.du)
                        .zip(FiniteVector3::new(at.dv))
                        .map(Into::into),
                    ..FootJet::new(FinitePoint3::new(at.point)?)
                })
            }))
        })?;
        let found = foot.filter(|foot| foot.settled).and_then(|foot| {
            let [u, v] = foot.parameters;
            let [du, dv] = foot.partials?;
            let point = foot.point.get();
            let (du, dv) = (du.get(), dv.get());
            self.foot_from(
                Point2::new(u.get(), v.get()),
                SurfacePartials { point, du, dv },
            )
        });
        let (
            Some(found),
            Carrier::Construction {
                base: Some(base), ..
            },
        ) = (&found, &self.carrier)
        else {
            return Ok(found);
        };
        let below = construction_partials(ctx, base, self.bounds(), found.uv)?;
        let kept =
            below.is_none_or(|below| offset_keeps_sides([below.du, below.dv], found.partials));
        Ok(kept.then_some(*found))
    }
}

fn nurbs_domain(nurbs: &NurbsSurface) -> [Option<[f64; 2]>; 2] {
    [
        knot_domain(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count()),
        knot_domain(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count()),
    ]
}

fn still_intervals(nurbs: &NurbsSurface) -> [Vec<Still>; 2] {
    let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
    let moves = |from: [usize; 2], to: [usize; 2]| {
        let pole = |[u, v]: [usize; 2]| nurbs.pole(u, v).map(cadmpeg_ir::scalar::FinitePoint3::get);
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
            .map(cadmpeg_ir::scalar::FinitePoint3::get))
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
                Ok(finite_or_refusal(section.point(v))?.map(cadmpeg_ir::scalar::FinitePoint3::get))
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

fn difference_steps(bounds: [Option<[f64; 2]>; 2], uv: Point2) -> Option<[[f64; 2]; 2]> {
    let interval = |value: f64, [low, high]: [f64; 2]| {
        let step = (high - low) * DIFFERENCE_STEP;
        [(value - step).max(low), (value + step).min(high)]
    };
    let [along, across] = [interval(uv.u, bounds[0]?), interval(uv.v, bounds[1]?)];
    (along[0] < along[1] && across[0] < across[1]).then_some([along, across])
}

fn grid([low, high]: [f64; 2], step: usize, steps: usize) -> f64 {
    let fraction = f64_from_index(step)
        .zip(f64_from_index(steps))
        .map_or(0.0, |(step, steps)| step / steps);
    low + (high - low) * fraction
}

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

fn with_middles(values: &[f64]) -> Vec<f64> {
    let mut all = Vec::new();
    for pair in values.windows(2) {
        all.extend([pair[0], 0.5 * (pair[0] + pair[1])]);
    }
    all.extend(values.last());
    all
}

fn knot_domain(degree: u32, knots: &[f64], poles: usize) -> Option<[f64; 2]> {
    cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(degree, knots, poles)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
}

fn curve_lane(curve: &SolvedCurveGeometry) -> Option<Lane> {
    match curve {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => Some(Lane::Turn),
        _ => Some(Lane::Interval(curve_domain(curve)?, CURVE_SEEDS)),
    }
}

fn curve_domain(curve: &SolvedCurveGeometry) -> Option<[f64; 2]> {
    match curve {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        }
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => Some([0.0, TAU]),
        _ => None,
    }
}
