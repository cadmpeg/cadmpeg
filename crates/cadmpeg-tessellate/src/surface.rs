// SPDX-License-Identifier: Apache-2.0
//! The carrier surface of a face: evaluation, inversion, periods, and the
//! parameter domain of a face that has no edge boundary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::revolved::apex_height;
use cadmpeg_ir::math::portable::Portable;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::compare::floats_agree;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::edge_range::model_curve_interval;
use cadmpeg_ir::eval::foot::{other_end, surface_foot, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::swept::{SweepMotion, SweptSurface};
use cadmpeg_ir::eval::{
    analytic_surface_parameters_solved, nurbs_surface_isocurve,
    nurbs_surface_parameter_and_point_near_point, EvaluationFailure, ModelSurfaceEvaluator,
    SurfacePartials,
};
use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;
use cadmpeg_ir::geometry::nurbs::sides::side_gap;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, SurfaceParameterAxis};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::period::nearest_lift;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use crate::plane::{angle, cross, distance, length, Uv};
use crate::refusal::Refusal;

const MISS_RATIO: f64 = 1e-6;
const SEEDED_MISS_RATIO: f64 = 1e-3;
const DENSE_GRID: u8 = 64;
const PROJECTION_STEPS: usize = 32;
const PROJECTION_TRIALS: usize = 8;
const SEED_GRID: u8 = 16;
const CURVATURE_STEP: f64 = 1e-3;
const SINGULAR_RATIO: f64 = 1e-9;

pub(crate) struct VertexSample {
    pub(crate) point: Point3,
    pub(crate) normal: Option<Vector3>,
    pub(crate) scales: [f64; 2],
}

fn rigid_basis(geometry: &SolvedSurfaceGeometry) -> Option<&SolvedSurfaceGeometry> {
    match geometry {
        SolvedSurfaceGeometry::Transformed(p) if p.transform().is_proper_rigid() => {
            rigid_basis(p.basis())
        }
        SolvedSurfaceGeometry::Transformed(_) => None,
        other => Some(other),
    }
}

pub(crate) struct Carrier<'t, 'ir> {
    pub(crate) index: &'t ModelIndex<'ir>,
    pub(crate) work: &'t WorkBudget,
    pub(crate) admission: EvaluationAdmission<'t, 't>,
    evaluator: ModelSurfaceEvaluator<'t, 'ir>,
    solved: Option<&'ir SolvedSurfaceGeometry>,
    analytic: Option<&'ir SolvedSurfaceGeometry>,
    pub(crate) periods: [Option<f64>; 2],
    pub(crate) domain: Option<[[f64; 2]; 2]>,
    pub(crate) size: f64,
    pub(crate) normal_sign: f64,
    pub(crate) apex: Option<f64>,
    pub(crate) pole_circles: Vec<f64>,
    sweep: Option<(SweptSurface<'ir>, [f64; 2])>,
    vertex_blend: Option<&'ir cadmpeg_ir::geometry::surface_payloads::VertexBlendSurfacePayload>,
    points: RefCell<HashMap<[u64; 2], Option<Point3>, FastBuildHasher>>,
    partials: RefCell<HashMap<[u64; 2], Option<SurfacePartials>, FastBuildHasher>>,
}

fn foot_jet(partials: SurfacePartials) -> Option<FootJet<2>> {
    Some(FootJet {
        partials: Some([
            FiniteVector3::new(partials.du)?,
            FiniteVector3::new(partials.dv)?,
        ]),
        ..FootJet::new(FinitePoint3::new(partials.point)?)
    })
}

fn bits(uv: Uv) -> [u64; 2] {
    uv.map(f64::to_bits)
}

fn placed_parameters(geometry: &SolvedSurfaceGeometry, point: Point3) -> Option<Uv> {
    match geometry {
        SolvedSurfaceGeometry::Transformed(placed) => {
            if !placed.transform().is_proper_rigid() {
                return None;
            }
            let inverse = placed.transform().try_inverse_affine().ok()?;
            placed_parameters(placed.basis(), inverse.apply_point(point)?.get())
        }
        other => {
            analytic_surface_parameters_solved(other, point).map(|uv| [uv.get().u, uv.get().v])
        }
    }
}

fn basis(geometry: &SolvedSurfaceGeometry) -> &SolvedSurfaceGeometry {
    match geometry {
        SolvedSurfaceGeometry::Transformed(placed) => basis(placed.basis()),
        other => other,
    }
}

impl<'t, 'ir> Carrier<'t, 'ir> {
    pub(crate) fn new(
        index: &'t ModelIndex<'ir>,
        work: &'t WorkBudget,
        admission: EvaluationAdmission<'t, 't>,
        id: &'ir SurfaceId,
    ) -> Result<Self, Refusal> {
        let evaluator = ModelSurfaceEvaluator::new(index, id)
            .ok_or_else(|| Refusal::new(format!("the surface {id} is not in the model")))?;
        let surface = evaluator.surface();
        let solved = surface
            .geometry
            .solved()
            .filter(|solved| !matches!(solved, SolvedSurfaceGeometry::Unknown { .. }));
        let mut carrier = Self {
            index,
            work,
            admission,
            evaluator,
            solved,
            analytic: solved.and_then(rigid_basis).filter(|g| {
                matches!(
                    g,
                    SolvedSurfaceGeometry::Plane(_)
                        | SolvedSurfaceGeometry::Cylinder(_)
                        | SolvedSurfaceGeometry::Cone(_)
                        | SolvedSurfaceGeometry::Sphere(_)
                        | SolvedSurfaceGeometry::Torus(_)
                )
            }),
            periods: [None, None],
            domain: None,
            size: 1.0,
            normal_sign: 1.0,
            apex: None,
            pole_circles: Vec::new(),
            sweep: None,
            vertex_blend: None,
            points: RefCell::new(HashMap::default()),
            partials: RefCell::new(HashMap::default()),
        };
        if let Some(solved) = solved {
            carrier.periods = solved.parameter_periods();
        }
        match solved.map(basis) {
            Some(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                carrier.size = cylinder.radius().get();
            }
            Some(SolvedSurfaceGeometry::Cone(cone)) => {
                carrier.size = cone.radius().get().max(1.0);
                let slope = cone.half_angle().get().portable_tan();
                if slope.is_finite() {
                    carrier.apex = apex_height(cone.radius().get(), slope);
                }
            }
            Some(SolvedSurfaceGeometry::Sphere(sphere)) => {
                carrier.domain = Some([[0.0, TAU], [-FRAC_PI_2, FRAC_PI_2]]);
                carrier.size = sphere.radius().get().abs();
            }
            Some(SolvedSurfaceGeometry::Torus(torus)) => {
                carrier.domain = Some([[0.0, TAU], [0.0, TAU]]);
                carrier.size = torus.major_radius().get();
                let (major, minor) = (torus.major_radius().get(), torus.minor_radius().get());
                if major < minor.abs() {
                    let cosine = if torus.parameter_frame_reversed() {
                        major / minor
                    } else {
                        -major / minor
                    };
                    let pole = cosine.portable_acos();
                    carrier.pole_circles = vec![pole, TAU - pole];
                }
            }
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                if nurbs.normal_reversed() {
                    carrier.normal_sign = -1.0;
                }
                let u = nurbs_domain_knots(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count());
                let v = nurbs_domain_knots(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count());
                if let (Some(u), Some(v)) = (u, v) {
                    carrier.domain = Some([u, v]);
                }
                let poles = nurbs.poles();
                let mut low = [f64::INFINITY; 3];
                let mut high = [f64::NEG_INFINITY; 3];
                for pole in &poles {
                    let point = pole.get();
                    for (axis, value) in [point.x, point.y, point.z].into_iter().enumerate() {
                        low[axis] = low[axis].min(value);
                        high[axis] = high[axis].max(value);
                    }
                }
                let diagonal = (0..3)
                    .map(|axis| (high[axis] - low[axis]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                if diagonal.is_finite() && diagonal > 0.0 {
                    carrier.size = diagonal;
                }
            }
            _ => {}
        }
        if solved.is_none() {
            if let Some((base, _)) = cadmpeg_ir::eval::swept::offset_base(index, id) {
                if matches!(
                    base.geometry.solved().map(basis),
                    Some(SolvedSurfaceGeometry::Nurbs(nurbs)) if nurbs.normal_reversed()
                ) {
                    carrier.normal_sign = -1.0;
                }
            }
            match index
                .procedural_surface_for_surface(id.as_str(), StandardIndex)
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
            {
                Some(ProceduralSurfaceDefinition::Subset(subset)) => {
                    let spans = subset.parameter_ranges().map(|range| {
                        let [start, end] = range
                            .finite_endpoints()
                            .map(cadmpeg_ir::scalar::FiniteReal::get);
                        (end - start).abs()
                    });
                    carrier.domain = Some([[0.0, spans[0]], [0.0, spans[1]]]);
                }
                Some(ProceduralSurfaceDefinition::VertexBlend(blend)) => {
                    let sides = blend.construction().boundaries.len();
                    if sides >= 3 {
                        carrier.domain = Some([[0.0, 1.0], [0.0, 1.0]]);
                        carrier.vertex_blend = Some(blend);
                        if let Some(diag) =
                            cadmpeg_ir::eval::vertex_blend::bounds_diagonal(admission, index, blend)
                                .map_err(Refusal::resource)?
                        {
                            carrier.size = diag;
                        }
                    }
                }
                _ => {
                    if let Some(sweep) = SweptSurface::of(index, id) {
                        let along = sweep.directrix_axis();
                        if matches!(sweep.motion, SweepMotion::Turn { .. }) {
                            carrier.periods[usize::from(along == 0)] = Some(TAU);
                        }
                        if let Some((domain, periodic)) =
                            model_curve_interval(index, sweep.directrix)
                        {
                            let domain = domain.endpoints();
                            if periodic {
                                carrier.periods[along] = Some(domain[1] - domain[0]);
                            }
                            carrier.sweep = Some((sweep, domain));
                        }
                    }
                }
            }
        }
        if let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = solved.map(basis) {
            carrier.detect_closure(nurbs)?;
        }
        Ok(carrier)
    }

    fn detect_closure(&mut self, nurbs: &NurbsSurface) -> Result<(), Refusal> {
        let Some(domain) = self.domain else {
            return Ok(());
        };
        let tolerance = self.size * SINGULAR_RATIO.sqrt();
        for (axis, fixed) in [SurfaceParameterAxis::U, SurfaceParameterAxis::V]
            .into_iter()
            .enumerate()
        {
            let end = |at: f64| {
                crate::eval_in_slice(self.admission, self.work, |admission| {
                    nurbs_surface_isocurve(admission, nurbs, fixed, at)
                        .map_err(EvaluationFailure::<Point3>::ResourceLimit)?
                        .ok_or(EvaluationFailure::NoValue)
                })
            };
            let [low, high] = domain[axis];
            let (Some(first), Some(last)) = (end(low)?, end(high)?) else {
                continue;
            };
            if side_gap(first.weighted_poles(), last.weighted_poles())
                .is_some_and(|gap| gap <= tolerance)
            {
                self.periods[axis] = Some(high - low);
            }
        }
        Ok(())
    }

    pub(crate) fn planar(&self) -> bool {
        matches!(
            self.solved.map(basis),
            Some(SolvedSurfaceGeometry::Plane(_))
        )
    }

    fn in_domain(&self, uv: Uv) -> Uv {
        let (Some(SolvedSurfaceGeometry::Nurbs(_)), Some(domain)) =
            (self.solved.map(basis), self.domain)
        else {
            return uv;
        };
        let mut moved = uv;
        for axis in 0..2 {
            if let Some(period) = self.periods[axis] {
                let [low, high] = domain[axis];
                if moved[axis] < low || moved[axis] > high {
                    moved[axis] = low + f64::rem_euclid(moved[axis] - low, period);
                }
            }
        }
        moved
    }

    pub(crate) fn is_torus(&self) -> bool {
        matches!(self.analytic, Some(SolvedSurfaceGeometry::Torus(_)))
    }

    pub(crate) fn torus_latitude_cos(&self, v: f64) -> Option<f64> {
        match self.analytic {
            Some(SolvedSurfaceGeometry::Torus(t)) => {
                let latitude = if t.parameter_frame_reversed() {
                    std::f64::consts::PI - v
                } else {
                    v
                };
                Some(latitude.portable_cos())
            }
            _ => None,
        }
    }

    pub(crate) fn axially_symmetric(&self) -> bool {
        match self.analytic {
            Some(SolvedSurfaceGeometry::Cone(c)) => floats_agree(c.ratio().get(), 1.0),
            Some(_) => true,
            None => false,
        }
    }

    pub(crate) fn has_singularities(&self) -> bool {
        match self.analytic {
            Some(SolvedSurfaceGeometry::Plane(_) | SolvedSurfaceGeometry::Cylinder(_)) => false,
            Some(SolvedSurfaceGeometry::Torus(t)) => {
                t.major_radius().get() <= t.minor_radius().get().abs()
            }
            _ => true,
        }
    }

    pub(crate) fn point(&self, uv: Uv) -> Result<Option<Point3>, Refusal> {
        if self.analytic.is_some() {
            return self.point_uncached(uv);
        }
        if let Some(known) = self.points.borrow().get(&bits(uv)) {
            return Ok(*known);
        }
        let point = self.point_uncached(uv)?;
        self.points.borrow_mut().insert(bits(uv), point);
        Ok(point)
    }

    pub(crate) fn point_uncached(&self, uv: Uv) -> Result<Option<Point3>, Refusal> {
        crate::eval_in_slice(self.admission, self.work, |admission| {
            let [u, v] = self.in_domain(uv);
            self.evaluator.point(admission, u, v)
        })
        .map(|point| point.map(cadmpeg_ir::scalar::FinitePoint3::get))
    }

    pub(crate) fn partials(&self, uv: Uv) -> Result<Option<SurfacePartials>, Refusal> {
        if self.analytic.is_none() {
            if let Some(known) = self.partials.borrow().get(&bits(uv)) {
                return Ok(*known);
            }
        }
        let partials = crate::eval_in_slice(self.admission, self.work, |admission| {
            let [u, v] = self.in_domain(uv);
            self.evaluator.partials(admission, u, v)
        })?
        .map(SurfacePartials::into_raw);
        if self.analytic.is_none() {
            self.partials.borrow_mut().insert(bits(uv), partials);
            if let Some(p) = partials {
                self.points
                    .borrow_mut()
                    .entry(bits(uv))
                    .or_insert(Some(p.point));
            }
        }
        Ok(partials)
    }

    pub(crate) fn vertex_sample(
        &self,
        uv: Uv,
        boundary: Option<Point3>,
    ) -> Result<Option<VertexSample>, Refusal> {
        if let Some(p) = self.partials(uv)? {
            let normal = if self.apex.is_some_and(|apex| floats_agree(apex, uv[1])) {
                None
            } else {
                crate::plane::unit(cross(p.du, p.dv))
            };
            return Ok(Some(VertexSample {
                point: boundary.unwrap_or(p.point),
                normal,
                scales: scales(p),
            }));
        }
        let point = match boundary {
            Some(point) => Some(point),
            None => self.point(uv)?,
        };
        Ok(point.map(|point| VertexSample {
            point,
            normal: None,
            scales: [1.0, 1.0],
        }))
    }

    pub(crate) fn normal(&self, uv: Uv) -> Result<Option<cadmpeg_ir::math::Vector3>, Refusal> {
        if self.apex.is_some_and(|apex| floats_agree(uv[1], apex)) {
            return Ok(None);
        }
        Ok(self
            .partials(uv)?
            .map(|partials| cross(partials.du, partials.dv)))
    }

    pub(crate) fn singular(&self, uv: Uv, axis: usize) -> Result<bool, Refusal> {
        let Some(partials) = self.partials(uv)? else {
            return Ok(false);
        };
        let derivative = if axis == 0 { partials.du } else { partials.dv };
        Ok(length(derivative) <= self.size * SINGULAR_RATIO)
    }

    fn lands_on(&self, uv: Uv, point: Point3) -> Result<bool, Refusal> {
        Ok(self
            .point(uv)?
            .is_some_and(|on| distance(on, point) <= MISS_RATIO * self.size))
    }

    pub(crate) fn invert(&self, point: Point3, seed: Option<Uv>) -> Result<Option<Uv>, Refusal> {
        if let Some(payload) = self.vertex_blend {
            return self.invert_vertex_blend(payload, point, seed);
        }
        let seed = match seed {
            Some(uv) if self.at_pole(uv)? => None,
            seed => seed,
        };
        let found = match self.solved {
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => self.invert_nurbs(nurbs, point, seed)?,
            Some(solved @ SolvedSurfaceGeometry::Transformed(_)) => {
                match placed_parameters(solved, point) {
                    Some(uv) if self.lands_on(uv, point)? => Some(uv),
                    _ => None,
                }
            }
            Some(solved) => placed_parameters(solved, point),
            None => None,
        };
        match (found, seed) {
            (Some(uv), _) => Ok(Some(uv)),
            (None, Some(seed)) => self.project(point, seed),
            (None, None) if self.at_apex(point)? => Ok(self.apex.map(|apex| [0.0, apex])),
            (None, None) => match self.coarse_seed(point)? {
                Some(seed) => self.project(point, seed),
                None => Ok(None),
            },
        }
    }

    fn invert_vertex_blend(
        &self,
        payload: &cadmpeg_ir::geometry::surface_payloads::VertexBlendSurfacePayload,
        point: Point3,
        seed: Option<Uv>,
    ) -> Result<Option<Uv>, Refusal> {
        let sides = payload.construction().boundaries.len();
        let miss = MISS_RATIO * self.size;
        let gap = |uv: Uv| -> Result<f64, Refusal> {
            Ok(self
                .point(uv)?
                .map_or(f64::INFINITY, |on| distance(on, point)))
        };
        let mut best: Option<(f64, Uv)> = None;
        let consider = |best: &mut Option<(f64, Uv)>, uv: Uv, d: f64| {
            if d.is_finite() && best.is_none_or(|(nearest, _)| d < nearest) {
                *best = Some((d, uv));
            }
        };
        if let Some(seed) = seed {
            if let Some(found) = self.project(point, seed)? {
                if cadmpeg_ir::eval::vertex_blend::inside_domain(sides, found) {
                    let d = gap(found)?;
                    if d <= miss {
                        return Ok(Some(found));
                    }
                    consider(&mut best, found, d);
                }
            }
        }
        if let Some((edge_uv, edge_gap)) = cadmpeg_ir::eval::vertex_blend::boundary_seed(
            self.admission,
            self.index,
            payload,
            point,
        )
        .map_err(Refusal::resource)?
        {
            if edge_gap <= miss {
                return Ok(Some(edge_uv));
            }
            consider(&mut best, edge_uv, edge_gap);
            if let Some(proj) = self.project(point, edge_uv)? {
                if cadmpeg_ir::eval::vertex_blend::inside_domain(sides, proj) {
                    let d = gap(proj)?;
                    consider(&mut best, proj, d);
                }
            }
        }
        if best.is_none_or(|(d, _)| d > miss) {
            if let Some(grid_seed) = self.coarse_seed(point)? {
                if let Some(proj) = self.project(point, grid_seed)? {
                    if cadmpeg_ir::eval::vertex_blend::inside_domain(sides, proj) {
                        let d = gap(proj)?;
                        consider(&mut best, proj, d);
                    }
                }
            }
        }
        Ok(best.map(|(_, uv)| uv))
    }

    fn invert_nurbs(
        &self,
        nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
        point: Point3,
        seed: Option<Uv>,
    ) -> Result<Option<Uv>, Refusal> {
        let project = |seed: Option<Uv>| -> Result<Option<Uv>, Refusal> {
            Ok(nurbs_surface_parameter_and_point_near_point(
                self.admission,
                nurbs,
                point,
                seed.map(|[u, v]| Point2::new(u, v)),
            )
            .map(|found| found.map(|(uv, _)| uv))
            .map_err(Refusal::resource)?
            .map(|uv| [uv.get().u, uv.get().v]))
        };
        let Some(domain) = self.domain else {
            return project(seed);
        };
        let wrapped = seed.map(|seed| {
            let mut wrapped = seed;
            for axis in 0..2 {
                if let Some(period) = self.periods[axis] {
                    wrapped[axis] =
                        domain[axis][0] + f64::rem_euclid(seed[axis] - domain[axis][0], period);
                }
            }
            wrapped
        });
        let Some(mut found) = project(wrapped)? else {
            return Ok(None);
        };
        let gap = |uv: Uv| -> Result<f64, Refusal> {
            Ok(self
                .point(uv)?
                .map_or(f64::INFINITY, |on| distance(on, point)))
        };
        let miss = if seed.is_some() {
            SEEDED_MISS_RATIO
        } else {
            MISS_RATIO
        };
        if gap(found)? > miss * self.size {
            if let Some(start) = self.nearest_grid_point(domain, DENSE_GRID, point)? {
                if let Some(again) = project(Some(start))? {
                    if gap(again)? < gap(found)? {
                        found = again;
                    }
                }
            }
        }

        for axis in 0..2 {
            if self.periods[axis].is_none() {
                continue;
            }
            let Some(opposite) = other_end(domain[axis], found[axis]) else {
                continue;
            };
            let mut restart = found;
            restart[axis] = opposite;
            if let Some(other) = project(Some(restart))? {
                if gap(other)? < gap(found)? {
                    found = other;
                }
            }
        }
        if let Some(seed) = seed {
            for axis in 0..2 {
                found[axis] = self.nearest_branch(axis, found[axis], seed[axis]);
            }
        }
        Ok(Some(found))
    }

    fn at_pole(&self, uv: Uv) -> Result<bool, Refusal> {
        let Some(partials) = self.partials(uv)? else {
            return Ok(false);
        };
        let limit = self.size * SINGULAR_RATIO;
        Ok(length(partials.du) <= limit || length(partials.dv) <= limit)
    }

    fn at_apex(&self, point: Point3) -> Result<bool, Refusal> {
        let Some(apex) = self.apex else {
            return Ok(false);
        };
        Ok(self
            .point([0.0, apex])?
            .is_some_and(|on| distance(on, point) <= self.size * SINGULAR_RATIO.sqrt()))
    }

    fn coarse_seed(&self, point: Point3) -> Result<Option<Uv>, Refusal> {
        let Some(domain) = self.domain else {
            return match self.sweep {
                Some((sweep, _)) => crate::eval_in_slice(self.admission, self.work, |admission| {
                    sweep.seed(admission, self.index, &self.evaluator.surface().id, point)
                })
                .map(Option::flatten),
                None => Ok(None),
            };
        };
        self.nearest_grid_point(domain, SEED_GRID, point)
    }

    /// The point nearest `point` of a grid of `steps` even steps along each
    /// parameter of `domain`.
    fn nearest_grid_point(
        &self,
        domain: [[f64; 2]; 2],
        steps: u8,
        point: Point3,
    ) -> Result<Option<Uv>, Refusal> {
        let mut best: Option<(f64, Uv)> = None;
        for i in 0..=steps {
            for j in 0..=steps {
                let at = |[low, high]: [f64; 2], step: u8| {
                    low + (high - low) * f64::from(step) / f64::from(steps)
                };
                let uv = [at(domain[0], i), at(domain[1], j)];
                if let Some(blend) = self.vertex_blend {
                    if !cadmpeg_ir::eval::vertex_blend::inside_domain(
                        blend.construction().boundaries.len(),
                        uv,
                    ) {
                        continue;
                    }
                }
                if let Some(on) = self.point(uv)? {
                    let gap = distance(on, point);
                    if best.is_none_or(|(nearest, _)| gap < nearest) {
                        best = Some((gap, uv));
                    }
                }
            }
        }
        Ok(best.map(|(_, uv)| uv))
    }

    pub(crate) fn project(&self, point: Point3, seed: Uv) -> Result<Option<Uv>, Refusal> {
        let [Some(u), Some(v)] = seed.map(FiniteReal::new) else {
            return Ok(None);
        };
        let search = FootSearch {
            axes: [self.foot_axis(0), self.foot_axis(1)],
            steps: PROJECTION_STEPS,
            trials: PROJECTION_TRIALS,
            reach: 0.0,
        };
        let foot = surface_foot(&search, point, [u, v], |[u, v], _| {
            Ok::<_, Refusal>(self.partials([u.get(), v.get()])?.and_then(foot_jet))
        })?;
        Ok(foot.map(|foot| foot.parameters.map(FiniteReal::get)))
    }

    fn foot_axis(&self, axis: usize) -> FootAxis {
        if self.periods[axis].is_some() {
            return FootAxis::Free;
        }
        let bounds = match (self.domain, self.sweep) {
            (Some(domain), _) => Some(domain[axis]),
            (None, Some((sweep, domain))) if sweep.directrix_axis() == axis => Some(domain),
            _ => None,
        };
        bounds.map_or(FootAxis::Free, FootAxis::between)
    }

    pub(crate) fn deviation(&self, point: Point3, seed: Uv) -> Result<Option<(f64, Uv)>, Refusal> {
        let Some(uv) = self.project(point, seed)? else {
            return Ok(None);
        };
        Ok(self.point(uv)?.map(|on| (distance(on, point), uv)))
    }

    pub(crate) fn curvature(
        &self,
        uv: Uv,
        axis: usize,
        span: f64,
        scale: f64,
    ) -> Result<f64, Refusal> {
        if let Some(kappa) = self.analytic_curvature(axis, uv) {
            return Ok(kappa);
        }
        let step = span * CURVATURE_STEP;
        let (mut before, mut after) = (uv, uv);
        before[axis] -= step;
        after[axis] += step;
        let (Some(first), Some(second)) = (self.normal(before)?, self.normal(after)?) else {
            return Ok(0.0);
        };
        let length = 2.0 * step * scale;
        if length.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return Ok(0.0);
        }
        Ok(angle(first, second) / length)
    }

    fn analytic_curvature(&self, axis: usize, uv: Uv) -> Option<f64> {
        if axis == 1
            && self
                .sweep
                .is_some_and(|(sweep, _)| sweep.directrix_axis() == 0)
        {
            return Some(0.0);
        }
        match self.analytic {
            Some(SolvedSurfaceGeometry::Torus(t)) => {
                let minor = t.minor_radius().get();
                if axis == 1 {
                    return (minor != 0.0).then(|| 1.0 / minor.abs());
                }
                let cosine = self.torus_latitude_cos(uv[1])?;
                let r = t.major_radius().get() + minor * cosine;
                (r != 0.0).then(|| cosine.abs() / r.abs())
            }
            Some(SolvedSurfaceGeometry::Plane(_)) => Some(0.0),
            Some(SolvedSurfaceGeometry::Sphere(sphere)) => {
                let radius = sphere.radius().get().abs();
                (radius > 0.0).then_some(1.0 / radius)
            }
            Some(SolvedSurfaceGeometry::Cylinder(cylinder)) => Some(if axis == 0 {
                1.0 / cylinder.radius().get()
            } else {
                0.0
            }),
            Some(SolvedSurfaceGeometry::Cone(cone)) => {
                if !floats_agree(cone.ratio().get(), 1.0) {
                    return None;
                }
                circular_cone_normal_curvature(
                    axis,
                    uv[1],
                    cone.radius().get(),
                    cone.half_angle().get(),
                )
            }
            _ => None,
        }
    }

    pub(crate) fn nearest_branch(&self, axis: usize, value: f64, reference: f64) -> f64 {
        nearest_lift(value, reference, self.periods[axis])
    }
}

fn circular_cone_normal_curvature(
    axis: usize,
    v: f64,
    radius: f64,
    half_angle: f64,
) -> Option<f64> {
    if axis != 0 {
        return Some(0.0);
    }
    let rho = radius + v * half_angle.portable_tan();
    if !rho.is_finite() || rho == 0.0 {
        return None;
    }
    Some(half_angle.portable_cos().abs() / rho.abs())
}

pub(crate) const METRIC_FLOOR: f64 = 1e-6;

pub(crate) fn scales(partials: cadmpeg_ir::eval::SurfacePartials) -> [f64; 2] {
    let (u, v) = (
        crate::plane::length(partials.du),
        crate::plane::length(partials.dv),
    );
    let floor = u.max(v) * METRIC_FLOOR;
    if floor.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return [1.0, 1.0];
    }
    [u.max(floor), v.max(floor)]
}

#[cfg(test)]
mod tests;
