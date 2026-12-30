// SPDX-License-Identifier: Apache-2.0
//! Closest points on the surfaces beside an edge.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::OnceCell;
use std::f64::consts::TAU;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::foot::{
    nearest_starts, other_end, surface_foot, FootAxis, FootJet, FootSearch,
};
use cadmpeg_ir::eval::jet_section::rolling_ball_jet_section;
use cadmpeg_ir::eval::swept::{offset_base, offset_keeps_sides};
use cadmpeg_ir::eval::{finite_or_refusal, ModelSurfaceEvaluator, SurfacePartials};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use crate::nurbs::nurbs_surface_parameter_domain;
use crate::offset_nurbs::OffsetNurbs;

const FOOT_STEPS: usize = 40;
const FOOT_TRIALS: usize = 8;
const DIFFERENCE_STEP: f64 = 1.0e-5;
const CURVE_SEEDS: usize = 32;
const TURN_SEEDS: usize = 16;
const BALL_SEEDS: usize = 4;
const MIDDLE_SEED_SPANS: usize = 1024;
const TRIED_SEEDS: usize = 3;
const SEARCHED_MM: f64 = 0.1;
/// The gap between the ends of a surface that closes on itself.
const SEAM_GAP_MM: f64 = 1.0e-6;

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

enum Carrier<'index, 'ir> {
    Solved(&'ir SolvedSurfaceGeometry),
    Construction {
        evaluator: ModelSurfaceEvaluator<'index, 'ir>,
        lanes: [Lane; 2],
        jet: Option<&'ir ProceduralSurfaceDefinition>,
        base: Option<ModelSurfaceEvaluator<'index, 'ir>>,
    },
}

pub(crate) struct Support<'index, 'ir> {
    carrier: Carrier<'index, 'ir>,
    seeds: OnceCell<Vec<(Point2, SurfacePartials)>>,
    /// The spline that the surface is, or is an offset of.
    spline: Option<OffsetNurbs<'ir>>,
}

fn miss(found: Option<Foot>, point: Point3) -> f64 {
    found.map_or(f64::INFINITY, |foot| foot.point.distance(point))
}

impl<'index, 'ir> Support<'index, 'ir> {
    pub(crate) fn new(index: &'index ModelIndex<'ir>, surface: &'ir Surface) -> Option<Self>
    where
        'ir: 'index,
    {
        let of = |carrier, spline| Self {
            carrier,
            seeds: OnceCell::new(),
            spline,
        };
        match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Unknown { .. }) | None => {}
            Some(solved) => {
                let spline = match solved {
                    SolvedSurfaceGeometry::Nurbs(nurbs) => Some(OffsetNurbs::new(nurbs, 0.0)),
                    _ => None,
                };
                return Some(of(Carrier::Solved(solved), spline));
            }
        }
        let (base, distance) = offset_base(index, &surface.id)?;
        let offset = base.id != surface.id;
        let stated = base
            .geometry
            .procedural_construction()
            .and_then(|id| index.procedural_surfaces(id.as_str(), StandardIndex))
            .map(ProceduralSurface::definition);
        let curve = |id: &CurveId| index.curves(id.as_str(), StandardIndex)?.geometry.solved();
        let mut spline = None;
        let jet = stated.filter(|stated| {
            !offset && matches!(stated, ProceduralSurfaceDefinition::RollingBallJet(_))
        });
        let lanes = if let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = base.geometry.solved() {
            spline = Some(OffsetNurbs::new(nurbs, distance));
            let [along, across] = nurbs_surface_parameter_domain(nurbs)?;
            [
                Lane::Interval(along, CURVE_SEEDS),
                Lane::Interval(across, BALL_SEEDS),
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
        Some(of(
            Carrier::Construction {
                lanes,
                evaluator: ModelSurfaceEvaluator::new(index, &surface.id)?,
                jet,
                base: if offset {
                    Some(ModelSurfaceEvaluator::new(index, &base.id)?)
                } else {
                    None
                },
            },
            spline,
        ))
    }

    pub(crate) const fn solved(&self) -> Option<&'ir SolvedSurfaceGeometry> {
        match self.carrier {
            Carrier::Solved(solved) => Some(solved),
            Carrier::Construction { .. } => None,
        }
    }

    pub(crate) fn partials(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<SurfacePartials>, ResourceLimit> {
        if let Some(spline) = &self.spline {
            let found = spline.partials(ctx, uv)?;
            return Ok(found.map(SurfacePartials::into_raw));
        }
        match &self.carrier {
            Carrier::Solved(solved) => {
                let found = cadmpeg_ir::eval::surface_partials(ctx, solved, uv.u, uv.v);
                Ok(finite_or_refusal(found)?.map(SurfacePartials::into_raw))
            }
            Carrier::Construction { jet: Some(jet), .. } => jet_partials(jet, self.bounds(), uv),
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
        if let Some(spline) = &self.spline {
            return spline.point(ctx, uv);
        }
        let found = match &self.carrier {
            Carrier::Solved(solved) => {
                cadmpeg_ir::eval::decode::surface_point(ctx, solved, uv.u, uv.v)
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
        let mut found = self.foot_beside(ctx, point, near)?;
        for axis in 0..2 {
            let Some(stopped) = found.filter(|_| miss(found, point) > SEAM_GAP_MM) else {
                break;
            };
            let Some(across) = self.across_seam(ctx, &stopped, axis)? else {
                continue;
            };
            let other = self.descend(ctx, point, across)?;
            if miss(other, point) < miss(found, point) {
                found = other;
            }
        }
        Ok(found)
    }

    /// The foot on the side of the seam where the search from `near` arrives.
    /// A curve in the parameters of the surface cannot step across a seam.
    pub(crate) fn foot_beside(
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
        if miss(found, point) > SEARCHED_MM {
            for start in self.nearest_seeds(ctx, point)? {
                let other = self.descend(ctx, point, start)?;
                if miss(other, point) < miss(found, point) {
                    found = other;
                }
            }
        }
        Ok(found)
    }

    /// The same place at the other end of a bounded parameter, for a foot at
    /// one end of it, where the surface closes on itself.
    fn across_seam(
        &self,
        ctx: &DecodeContext<'_>,
        foot: &Foot,
        axis: usize,
    ) -> Result<Option<Point2>, ResourceLimit> {
        let FootAxis::Within(domain) = self.axes()[axis] else {
            return Ok(None);
        };
        let mut across = [foot.uv.u, foot.uv.v];
        let Some(end) = other_end(domain.endpoints(), across[axis]) else {
            return Ok(None);
        };
        across[axis] = end;
        let across = Point2::new(across[0], across[1]);
        let on = self.point(ctx, across)?;
        Ok(on
            .filter(|on| on.distance(foot.point) <= SEAM_GAP_MM)
            .map(|_| across))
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
            Carrier::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                nurbs_surface_parameter_domain(nurbs).map_or([None; 2], |ends| ends.map(Some))
            }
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
                let [u_bounds, v_bounds] = self.bounds();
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
                let [u, v] = self.bounds();
                let u = distinct_knots(nurbs.u_knots(), u);
                let v = distinct_knots(nurbs.v_knots(), v);
                if u.len()
                    .checked_mul(v.len())
                    .is_none_or(|count| count > MIDDLE_SEED_SPANS)
                {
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
                let along = ruling.scale(arm.dot(ruling));
                arm = Vector3::new(arm.x - along.x, arm.y - along.y, arm.z - along.z);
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
        _ => geometry
            .closed_traversal_range()
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
    }
}
