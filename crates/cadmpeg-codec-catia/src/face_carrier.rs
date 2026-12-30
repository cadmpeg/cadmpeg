// SPDX-License-Identifier: Apache-2.0
//! Distance of points from the carrier of a face.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::convert::Infallible;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::decode::nurbs_surface_point;
use cadmpeg_ir::eval::foot::{nearest_starts, surface_foot, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::pole_box::PoleBox;
use cadmpeg_ir::eval::swept::{walk_offset_lineage, OffsetStep, SweepMotion, MAX_OFFSET_DEPTH};
use cadmpeg_ir::eval::{
    finite_or_refusal, nurbs_surface_parameter_and_point_near_point,
    nurbs_surface_parameter_fit_near_point,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FiniteReal;

use crate::display_mesh::TopologyIndex;
use crate::nurbs::nurbs_surface_parameter_domain;
use crate::offset_nurbs::OffsetNurbs;
use crate::surface_distance::{on_nurbs_surface, vertex_rounding};
use crate::swept_distance::{profile_motion, SweptCarrier};

const SAMPLE_STATIONS: usize = 128;

const SAMPLE_STARTS: usize = 16;

const OFFSET_SEARCH_STEPS: usize = 24;

const OFFSET_SEARCH_TRIALS: usize = 8;

const KEPT_CARRIERS: usize = 1024;

pub(crate) struct Carriers<'t, 'a> {
    topology: &'t TopologyIndex<'a>,
    built: HashMap<&'a SurfaceId, FaceCarrier<'a>>,
}

impl<'t, 'a> Carriers<'t, 'a> {
    pub(crate) fn new(topology: &'t TopologyIndex<'a>) -> Self {
        Self {
            topology,
            built: HashMap::new(),
        }
    }

    pub(crate) fn of(
        &mut self,
        ctx: &DecodeContext<'_>,
        id: &'a SurfaceId,
        surface: &'a SurfaceGeometry,
    ) -> Result<&FaceCarrier<'a>, ResourceLimit> {
        if self.built.len() >= KEPT_CARRIERS && !self.built.contains_key(id) {
            self.built.clear();
        }
        Ok(match self.built.entry(id) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => slot.insert(FaceCarrier::new(ctx, self.topology, surface)?),
        })
    }
}

pub(crate) struct FaceCarrier<'a>(Shape<'a>);

enum Shape<'a> {
    Analytic(Cow<'a, SolvedSurfaceGeometry>),
    Nurbs(Sampled<'a>),
    Swept(SweptCarrier<'a>),
    Offset {
        support: Sampled<'a>,
        distance: f64,
        surface: OffsetNurbs<'a>,
    },
    Unknown,
}

struct Sampled<'a> {
    surface: &'a NurbsSurface,
    bounds: OnceCell<Option<PoleBox>>,
    sample: OnceCell<Sample>,
}

struct Sample {
    u_stations: Vec<f64>,
    v_stations: Vec<f64>,
    rows: Vec<Vec<Option<Point3>>>,
}

impl<'a> Sampled<'a> {
    const fn new(surface: &'a NurbsSurface) -> Self {
        Self {
            surface,
            bounds: OnceCell::new(),
            sample: OnceCell::new(),
        }
    }

    fn reaches(&self, point: Point3, reach: f64) -> bool {
        self.bounds
            .get_or_init(|| PoleBox::of_surface(self.surface))
            .is_none_or(|bounds| !bounds.excludes(point, reach))
    }

    fn sample(&self, ctx: &DecodeContext<'_>) -> Result<&Sample, ResourceLimit> {
        Ok(match self.sample.get() {
            Some(sample) => sample,
            None => {
                let sample = Sample::new(ctx, self.surface)?;
                self.sample.get_or_init(|| sample)
            }
        })
    }
}

impl<'a> Shape<'a> {
    const fn offset(support: &'a NurbsSurface, distance: f64) -> Self {
        Self::Offset {
            support: Sampled::new(support),
            distance,
            surface: OffsetNurbs::new(support, distance),
        }
    }

    fn new(
        ctx: &DecodeContext<'_>,
        topology: &TopologyIndex<'a>,
        surface: &'a SurfaceGeometry,
    ) -> Result<Self, ResourceLimit> {
        match surface.solved() {
            Some(SolvedSurfaceGeometry::Unknown { .. }) | None => {}
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                return Ok(Self::Nurbs(Sampled::new(nurbs)));
            }
            Some(solved) => return Ok(Self::Analytic(Cow::Borrowed(solved))),
        }
        let construction = surface
            .procedural_construction()
            .and_then(|id| topology.construction(id));
        if let Some(ProceduralSurfaceDefinition::Offset(offset)) = construction {
            let distance = offset.distance().get();
            return Ok(match carrier_below(topology, offset.support()) {
                Some((Below::Nurbs(support), below)) => Self::offset(support, below + distance),
                Some((Below::Analytic(solved), below)) => analytic_shape(solved, below + distance),
                Some((Below::Sweep(profile, motion), below)) => {
                    SweptCarrier::from_profile(ctx, profile, motion, below + distance)?
                        .map_or(Self::Unknown, Self::Swept)
                }
                None => Self::Unknown,
            });
        }
        Ok(SweptCarrier::new(ctx, topology, surface)?.map_or(Self::Unknown, Self::Swept))
    }
}

enum Below<'a> {
    Nurbs(&'a NurbsSurface),
    Analytic(&'a SolvedSurfaceGeometry),
    Sweep(&'a SolvedCurveGeometry, SweepMotion),
}

/// The surface below every offset of `surface`, and the distance of `surface` from it.
fn carrier_below<'a>(
    topology: &TopologyIndex<'a>,
    surface: &'a SurfaceId,
) -> Option<(Below<'a>, f64)> {
    let Ok(base) = walk_offset_lineage(surface, MAX_OFFSET_DEPTH, |current| {
        let geometry = topology.surface_by_id(current);
        if let Some(solved) = geometry.and_then(SurfaceGeometry::solved) {
            return Ok::<_, Infallible>(match solved {
                SolvedSurfaceGeometry::Nurbs(nurbs) => OffsetStep::Base(Below::Nurbs(nurbs)),
                SolvedSurfaceGeometry::Unknown { .. } => OffsetStep::Stop,
                analytic => OffsetStep::Base(Below::Analytic(analytic)),
            });
        }
        let construction = geometry
            .and_then(SurfaceGeometry::procedural_construction)
            .and_then(|id| topology.construction(id));
        Ok(match construction {
            Some(ProceduralSurfaceDefinition::Offset(offset)) => OffsetStep::Offset {
                support: offset.support(),
                distance: offset.distance().get(),
            },
            Some(definition) => match profile_motion(topology, definition) {
                Some((profile, motion)) => OffsetStep::Base(Below::Sweep(profile, motion)),
                None => OffsetStep::Stop,
            },
            None => OffsetStep::Stop,
        })
    });
    base
}

/// An analytic surface moved by `distance` along its normal. A zero distance
/// keeps the stored surface. A collapsed offset has no carrier.
fn analytic_shape(solved: &SolvedSurfaceGeometry, distance: f64) -> Shape<'_> {
    if distance == 0.0 {
        return Shape::Analytic(Cow::Borrowed(solved));
    }
    solved
        .analytic_offset(distance)
        .map_or(Shape::Unknown, |offset| Shape::Analytic(Cow::Owned(offset)))
}

impl<'a> FaceCarrier<'a> {
    pub(crate) fn new(
        ctx: &DecodeContext<'_>,
        topology: &TopologyIndex<'a>,
        surface: &'a SurfaceGeometry,
    ) -> Result<Self, ResourceLimit> {
        Ok(Self(Shape::new(ctx, topology, surface)?))
    }

    pub(crate) fn is_known(&self) -> bool {
        !matches!(self.0, Shape::Unknown)
    }

    pub(crate) fn bounds(&self) -> Option<([[f64; 2]; 3], f64)> {
        let (sampled, extra) = match &self.0 {
            Shape::Nurbs(sampled) => (sampled, 0.0),
            Shape::Offset {
                support, distance, ..
            } => (support, distance.abs()),
            Shape::Analytic(_) | Shape::Swept(_) | Shape::Unknown => return None,
        };
        let box_ = sampled
            .bounds
            .get_or_init(|| PoleBox::of_surface(sampled.surface))
            .as_ref()?;
        Some((box_.bounds(), extra))
    }

    pub(crate) fn can_hold(&self, point: Point3, allowance: f64) -> bool {
        match &self.0 {
            Shape::Nurbs(nurbs) => nurbs.reaches(point, allowance),
            Shape::Offset {
                support, distance, ..
            } => support.reaches(point, allowance + distance.abs()),
            Shape::Analytic(_) | Shape::Swept(_) | Shape::Unknown => true,
        }
    }

    pub(crate) fn is_searched(&self) -> bool {
        matches!(self.0, Shape::Nurbs(_) | Shape::Offset { .. })
    }

    pub(crate) fn holds(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        allowance: f64,
        parameters: &mut Option<Point2>,
    ) -> Result<bool, ResourceLimit> {
        if !self.can_hold(point, allowance) {
            return Ok(false);
        }
        if let Shape::Nurbs(Sampled { surface, .. }) = &self.0 {
            for from_pole in [false, true] {
                let start = if from_pole {
                    surface.nearest_pole_parameters(point)
                } else {
                    *parameters
                };
                if start.is_none() {
                    continue;
                }
                let near =
                    nurbs_surface_parameter_fit_near_point(ctx, surface, point, start, allowance);
                if let Some(near) = finite_or_refusal(near)? {
                    *parameters = Some(near.get());
                    return Ok(true);
                }
            }
        }
        self.holds_near(ctx, point, allowance, parameters)
    }

    pub(crate) fn holds_near(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        allowance: f64,
        parameters: &mut Option<Point2>,
    ) -> Result<bool, ResourceLimit> {
        if !self.can_hold(point, allowance) {
            return Ok(false);
        }
        match &self.0 {
            Shape::Analytic(solved) => Ok(solved
                .signed_distance(point)
                .is_some_and(|distance| distance.abs() <= allowance)),
            Shape::Nurbs(nurbs) => {
                on_nurbs_surface(ctx, nurbs.surface, point, allowance, parameters)
            }
            Shape::Swept(swept) => swept.holds(ctx, point, allowance),
            Shape::Offset {
                support, surface, ..
            } => Ok(
                offset_distance(ctx, (support, surface), point, allowance, parameters)?
                    .is_some_and(|distance| distance <= allowance),
            ),
            Shape::Unknown => Ok(false),
        }
    }

    pub(crate) fn distance(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        mut parameters: Option<Point2>,
    ) -> Result<Option<f64>, ResourceLimit> {
        match &self.0 {
            Shape::Analytic(solved) => Ok(solved.signed_distance(point).map(f64::abs)),
            Shape::Nurbs(nurbs) => nurbs_distance(ctx, nurbs, point, parameters),
            Shape::Swept(swept) => {
                Ok(Some(swept.distance(ctx, point)?).filter(|value| value.is_finite()))
            }
            Shape::Offset {
                support, surface, ..
            } => offset_distance(ctx, (support, surface), point, 0.0, &mut parameters),
            Shape::Unknown => Ok(None),
        }
    }
}

fn nurbs_distance(
    ctx: &DecodeContext<'_>,
    nurbs: &Sampled<'_>,
    point: Point3,
    parameters: Option<Point2>,
) -> Result<Option<f64>, ResourceLimit> {
    let mut starts = nurbs.sample(ctx)?.minima(point);
    let nurbs = nurbs.surface;
    starts.extend(parameters);
    starts.extend(nurbs.nearest_pole_parameters(point));
    let mut least = None::<f64>;
    for start in starts {
        let found = nurbs_surface_parameter_and_point_near_point(ctx, nurbs, point, Some(start))?;
        if let Some((_, on)) = found {
            let distance = on.get().distance(point);
            least = Some(least.map_or(distance, |least| least.min(distance)));
        }
    }
    Ok(least)
}

impl Sample {
    fn new(ctx: &DecodeContext<'_>, surface: &NurbsSurface) -> Result<Self, ResourceLimit> {
        let [u_stations, v_stations] = nurbs_surface_parameter_domain(surface).map_or_else(
            || [Vec::new(), Vec::new()],
            |[u_domain, v_domain]| {
                [
                    stations(surface.u_knots(), u_domain),
                    stations(surface.v_knots(), v_domain),
                ]
            },
        );
        let mut rows = Vec::new();
        for &u in &u_stations {
            let mut row = Vec::new();
            for &v in &v_stations {
                let on = finite_or_refusal(nurbs_surface_point(ctx, surface, u, v))?;
                row.push(on.map(cadmpeg_ir::scalar::FinitePoint3::get));
            }
            rows.push(row);
        }
        Ok(Self {
            u_stations,
            v_stations,
            rows,
        })
    }

    fn minima(&self, point: Point3) -> Vec<Point2> {
        let rows = self
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|on| on.map_or(f64::INFINITY, |on| on.distance(point)))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let around = |index: usize| {
            index
                .checked_sub(1)
                .into_iter()
                .chain(std::iter::once(index))
                .chain(index.checked_add(1))
        };
        let mut minima = Vec::new();
        for (i, &u) in self.u_stations.iter().enumerate() {
            for (j, &v) in self.v_stations.iter().enumerate() {
                let distance = rows[i][j];
                let least = around(i)
                    .filter_map(|i| rows.get(i))
                    .flat_map(|row| around(j).filter_map(|j| row.get(j)))
                    .all(|near| distance <= *near);
                if least && distance.is_finite() {
                    minima.push((distance, Point2::new(u, v)));
                }
            }
        }
        nearest_starts(minima, SAMPLE_STARTS)
    }
}

fn stations(knots: &[f64], [low, high]: [f64; 2]) -> Vec<f64> {
    let mut stations = vec![low];
    let mut from = low;
    for &knot in knots {
        if knot > from && knot <= high {
            stations.extend([from + (knot - from) * 0.5, knot]);
            from = knot;
        }
    }
    let Some(step) = stations
        .len()
        .checked_sub(1)
        .and_then(|last| last.checked_div(SAMPLE_STATIONS))
        .and_then(|quotient| quotient.checked_add(1))
    else {
        return stations;
    };
    stations.into_iter().step_by(step).collect()
}

fn offset_distance(
    ctx: &DecodeContext<'_>,
    (sampled, offset): (&Sampled<'_>, &OffsetNurbs<'_>),
    point: Point3,
    allowance: f64,
    parameters: &mut Option<Point2>,
) -> Result<Option<f64>, ResourceLimit> {
    let support = sampled.surface;
    let mut least = None::<f64>;
    for from_sample in [false, true] {
        let starts = if from_sample {
            sampled.sample(ctx)?.minima(point)
        } else {
            let pole = support.nearest_pole_parameters(point);
            parameters.iter().copied().chain(pole).collect()
        };
        for start in starts {
            let found = offset_search(ctx, (support, offset), point, allowance, start)?;
            let Some((at, distance)) = found else {
                continue;
            };
            least = Some(least.map_or(distance, |least| least.min(distance)));
            if distance <= allowance {
                *parameters = Some(at);
                return Ok(least);
            }
        }
    }
    Ok(least)
}

fn offset_search(
    ctx: &DecodeContext<'_>,
    (support, offset): (&NurbsSurface, &OffsetNurbs<'_>),
    point: Point3,
    allowance: f64,
    start: Point2,
) -> Result<Option<(Point2, f64)>, ResourceLimit> {
    let (Some(domain), Some(start)) = (
        nurbs_surface_parameter_domain(support),
        FinitePoint2::new(start),
    ) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes: domain.map(FootAxis::between),
        steps: OFFSET_SEARCH_STEPS,
        trials: OFFSET_SEARCH_TRIALS,
        reach: allowance,
    };
    let foot = surface_foot(&search, point, start.coordinates(), |[u, v], _| {
        let at = offset.partials(ctx, Point2::new(u.get(), v.get()))?;
        Ok::<_, ResourceLimit>(at.map(|at| FootJet {
            partials: Some([at.du, at.dv]),
            ..FootJet::new(at.point)
        }))
    })?;
    Ok(foot.map(|foot| {
        let [u, v] = foot.parameters.map(FiniteReal::get);
        (Point2::new(u, v), foot.distance)
    }))
}

pub(crate) fn points_on_carrier(
    ctx: &DecodeContext<'_>,
    carrier: &FaceCarrier<'_>,
    points: impl IntoIterator<Item = Point3>,
    sag: f64,
) -> Result<bool, ResourceLimit> {
    let mut parameters = None;
    for point in points {
        let allowance = sag + vertex_rounding(point);
        if !carrier.holds(ctx, point, allowance, &mut parameters)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{nurbs_distance, FaceCarrier, Sampled, Shape};
    use crate::display_mesh::TopologyIndex;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::eval::nurbs_surface_partials;
    use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::{
        ExtrusionSurfaceConstruction, OffsetSurfaceConstruction, RevolutionSurfaceConstruction,
    };
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
        Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, FiniteVector3, UnitVector3};

    fn surface_id(ordinal: usize) -> SurfaceId {
        SurfaceId::mint(format!("catia:test:surface#{ordinal}")).expect("surface")
    }

    fn construction_id(ordinal: usize) -> ProceduralSurfaceId {
        ProceduralSurfaceId::mint(format!("catia:test:construction#{ordinal}"))
            .expect("construction")
    }

    fn curve_id() -> CurveId {
        CurveId::mint("catia:test:curve#0").expect("curve")
    }

    fn plane() -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        )
    }

    fn cylinder(radius: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("cylinder"),
        )
    }

    fn push_solved(ir: &mut CadIr, ordinal: usize, solved: SolvedSurfaceGeometry) {
        ir.geometry.surfaces.push(Surface::new(
            surface_id(ordinal),
            SurfaceGeometry::Solved(solved),
        ));
    }

    fn push_procedural(ir: &mut CadIr, ordinal: usize, definition: ProceduralSurfaceDefinition) {
        let construction = construction_id(ordinal);
        ir.geometry.surfaces.push(Surface::new(
            surface_id(ordinal),
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            definition,
            None,
        ));
    }

    fn push_curve(ir: &mut CadIr, profile: SolvedCurveGeometry) -> CurveId {
        let id = curve_id();
        ir.geometry
            .curves
            .push(Curve::new(id.clone(), CurveGeometry::Solved(profile)));
        id
    }

    fn offset_of(support: usize, distance: f64) -> ProceduralSurfaceDefinition {
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            surface_id(support),
            FiniteReal::new(distance).expect("distance"),
        ))
    }

    fn held(ir: &CadIr, surface: usize, point: Point3) -> bool {
        let topology = TopologyIndex::new(ir);
        crate::test_support::with_service_context(|ctx| {
            let carrier = FaceCarrier::new(ctx, &topology, &ir.geometry.surfaces[surface].geometry)
                .expect("carrier");
            assert!(carrier.is_known());
            carrier
                .holds(ctx, point, 1.0e-6, &mut None)
                .expect("search")
        })
    }

    fn square() -> NurbsSurface {
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let row = |x: f64| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 10.0, 0.0)];
        NurbsSurface::new(
            axis(),
            axis(),
            NurbsPoleGrid::Polynomial {
                rows: vec![row(0.0), row(10.0)],
            },
            false,
        )
        .expect("surface")
    }

    fn assert_measures(carrier: &FaceCarrier<'_>, height: f64) {
        crate::test_support::with_service_context(|ctx| {
            assert!(carrier.is_known());
            let on = Point3::new(2.0, 3.0, height);
            let mut near = None;
            assert!(carrier.holds(ctx, on, 1.0e-6, &mut near).expect("search"));
            for lift in [0.05, 0.25] {
                let off = Point3::new(2.0, 3.0, height + lift);
                assert!(!carrier.holds(ctx, off, 1.0e-3, &mut near).expect("search"));
                let distance = carrier
                    .distance(ctx, off, near)
                    .expect("search")
                    .expect("distance");
                assert!((distance - lift).abs() <= 1.0e-9);
            }
        });
    }

    #[test]
    fn a_nurbs_carrier_states_the_distance_of_a_point_off_it() {
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(square()));
        let ir = CadIr::empty();
        let topology = TopologyIndex::new(&ir);
        let carrier = crate::test_support::with_service_context(|ctx| {
            FaceCarrier::new(ctx, &topology, &surface)
        })
        .expect("carrier");
        assert_measures(&carrier, 0.0);
    }

    #[test]
    fn the_distance_from_a_folded_surface_is_that_of_the_nearest_sheet() {
        let sheets = 40_u8;
        let knots = (0..sheets + 3)
            .map(|index| f64::from(index.clamp(1, sheets + 1) - 1))
            .collect::<Vec<_>>();
        let along = NurbsSurfaceAxis::new(1, knots, false);
        let across = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let row = |index: u8| {
            let (x, z) = (f64::from(index % 2) * 100.0, f64::from(index));
            vec![Point3::new(x, 0.0, z), Point3::new(x, 10.0, z)]
        };
        let rows = (0..=sheets).map(row).collect();
        let folded = NurbsSurface::new(along, across, NurbsPoleGrid::Polynomial { rows }, false)
            .expect("surface");
        let sampled = Sampled::new(&folded);
        crate::test_support::with_service_context(|ctx| {
            for sheet in 0..sheets {
                let u = f64::from(sheet) + 0.3;
                let on = nurbs_surface_partials(ctx, &folded, u, 0.4, None).expect("partials");
                let distance = nurbs_distance(ctx, &sampled, on.point.get(), None)
                    .expect("search")
                    .expect("distance");
                assert!(distance <= 1.0e-9, "{sheet}: {distance}");
            }
        });
    }

    #[test]
    fn an_offset_carrier_lies_along_the_normal_of_its_support() {
        let support = square();
        for distance in [2.0, -2.0] {
            let carrier = FaceCarrier(Shape::offset(&support, distance));
            assert_measures(&carrier, distance);
        }
    }

    /// The first half of `u` repeats one row of poles, so the partials there
    /// are zero until the search steps off that span.
    #[test]
    fn an_offset_carrier_holds_a_point_over_a_still_span() {
        let along = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.5, 1.0, 1.0], false);
        let across = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let row = |x: f64| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 10.0, 0.0)];
        let support = NurbsSurface::new(
            along,
            across,
            NurbsPoleGrid::Polynomial {
                rows: vec![row(0.0), row(0.0), row(10.0)],
            },
            false,
        )
        .expect("surface");
        let carrier = FaceCarrier(Shape::offset(&support, 2.0));
        crate::test_support::with_service_context(|ctx| {
            assert!(carrier.is_known());
            assert!(carrier
                .holds(ctx, Point3::new(0.0, 3.0, 2.0), 1.0e-6, &mut None)
                .expect("search"));
            assert!(!carrier
                .holds(ctx, Point3::new(0.0, 3.0, 0.0), 1.0e-6, &mut None)
                .expect("search"));
        });
    }

    #[test]
    fn an_offset_of_an_offset_lies_at_the_sum_of_the_distances() {
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
        use cadmpeg_ir::geometry::{ProceduralSurface, Surface};
        use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
        use cadmpeg_ir::scalar::FiniteReal;

        let surface = |ordinal: usize| {
            SurfaceId::mint(format!("catia:test:surface#{ordinal}")).expect("surface")
        };
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            surface(0),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(square())),
        ));
        for (ordinal, distance) in [(1, 3.0), (2, -1.0)] {
            let construction =
                ProceduralSurfaceId::mint(format!("catia:test:construction#{ordinal}"))
                    .expect("construction");
            ir.geometry.surfaces.push(Surface::new(
                surface(ordinal),
                SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ));
            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                    surface(ordinal - 1),
                    FiniteReal::new(distance).expect("distance"),
                )),
                None,
            ));
        }
        let topology = TopologyIndex::new(&ir);
        let carrier = crate::test_support::with_service_context(|ctx| {
            FaceCarrier::new(ctx, &topology, &ir.geometry.surfaces[2].geometry)
        })
        .expect("carrier");
        assert_measures(&carrier, 2.0);
    }

    #[test]
    fn a_carrier_can_hold_the_points_near_the_box_of_its_poles() {
        let support = square();
        let on = FaceCarrier(Shape::Nurbs(Sampled::new(&support)));
        let raised = FaceCarrier(Shape::offset(&support, -2.0));
        let at = |z: f64| Point3::new(2.0, 3.0, z);
        for (carrier, inside, outside) in [(&on, 0.1, 0.2), (&raised, 2.1, 2.2)] {
            for side in [-1.0, 1.0] {
                assert!(carrier.can_hold(at(side * inside), 0.1));
                assert!(!carrier.can_hold(at(side * outside), 0.1));
            }
        }
    }

    #[test]
    fn an_offset_carrier_finds_the_ridge_that_a_point_belongs_to() {
        let spans = 60_u8;
        let knots = (0..spans + 7)
            .map(|index| f64::from(index.clamp(3, spans + 3) - 3))
            .collect::<Vec<_>>();
        let along = NurbsSurfaceAxis::new(3, knots, false);
        let across = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let row = |index: u8| {
            let (x, z) = (f64::from(index) * 10.0, f64::from(index % 2) * 40.0);
            vec![Point3::new(x, 0.0, z), Point3::new(x, 10.0, z)]
        };
        let rows = (0..spans + 3).map(row).collect();
        let support = NurbsSurface::new(along, across, NurbsPoleGrid::Polynomial { rows }, false)
            .expect("surface");
        let carrier = FaceCarrier(Shape::offset(&support, 0.4));
        crate::test_support::with_service_context(|ctx| {
            for span in 0..spans {
                let u = f64::from(span) + 0.3;
                let on = nurbs_surface_partials(ctx, &support, u, 0.4, None).expect("partials");
                let normal =
                    UnitVector3::normalized_by_largest_component(on.du.get().cross(on.dv.get()))
                        .expect("normal");
                let point = on.point.get().translated(*normal.as_raw(), 0.4);
                let held = carrier.holds(ctx, point, 1.0e-6, &mut None);
                assert!(held.expect("search"), "{span}");
            }
        });
    }

    #[test]
    fn an_offset_carrier_finds_a_point_on_a_tight_bend() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [(10.0, 0.0, 1.0), (10.0, 10.0, half), (0.0, 10.0, 1.0)];
        let support = NurbsSurface::new(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::from_lanes(
                ring.iter()
                    .map(|&(x, y, _)| vec![Point3::new(x, y, 0.0), Point3::new(x, y, 5.0)])
                    .collect(),
                Some(ring.iter().map(|&(_, _, weight)| vec![weight; 2]).collect()),
            )
            .expect("poles"),
            false,
        )
        .expect("surface");
        for (distance, radius) in [(-9.0, 1.0), (30.0, 40.0)] {
            let carrier = FaceCarrier(Shape::offset(&support, distance));
            crate::test_support::with_service_context(|ctx| {
                for angle in [0.2_f64, 0.55, 1.0, 1.3] {
                    let point = Point3::new(radius * angle.cos(), radius * angle.sin(), 2.0);
                    let held = carrier.holds(ctx, point, 1.0e-6, &mut None);
                    assert!(held.expect("search"), "radius {radius}, angle {angle}");
                }
            });
        }
    }

    #[test]
    fn carrier_recognizes_an_offset_of_a_plane() {
        let mut ir = CadIr::empty();
        push_solved(&mut ir, 0, plane());
        push_procedural(&mut ir, 1, offset_of(0, 2.0));
        assert!(held(&ir, 1, Point3::new(1.0, 2.0, 2.0)));
        assert!(!held(&ir, 1, Point3::new(1.0, 2.0, 0.0)));
    }

    #[test]
    fn carrier_recognizes_an_offset_of_a_cylinder() {
        let mut ir = CadIr::empty();
        push_solved(&mut ir, 0, cylinder(5.0));
        push_procedural(&mut ir, 1, offset_of(0, 2.0));
        let at = |radius: f64| Point3::new(radius, 0.0, 3.0);
        assert!(held(&ir, 1, at(7.0)));
        assert!(!held(&ir, 1, at(5.0)));
        assert!(!held(&ir, 1, at(3.0)));
    }

    #[test]
    fn carrier_recognizes_stacked_plane_offsets() {
        let mut ir = CadIr::empty();
        push_solved(&mut ir, 0, plane());
        push_procedural(&mut ir, 1, offset_of(0, 3.0));
        push_procedural(&mut ir, 2, offset_of(1, -1.0));
        assert!(held(&ir, 2, Point3::new(1.0, 2.0, 2.0)));
        assert!(!held(&ir, 2, Point3::new(1.0, 2.0, 0.0)));
    }

    #[test]
    fn carrier_recognizes_an_extrusion() {
        let mut ir = CadIr::empty();
        let circle = CircleCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("circle");
        let directrix = push_curve(&mut ir, SolvedCurveGeometry::Circle(circle));
        let direction = FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("direction");
        push_procedural(
            &mut ir,
            0,
            ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                directrix, None, direction, None, None,
            )),
        );
        let (sine, cosine) = 1.234_f64.sin_cos();
        let at = |radius: f64| Point3::new(1.0 + radius * cosine, 2.0 + radius * sine, -40.0);
        assert!(held(&ir, 0, at(2.0)));
        assert!(!held(&ir, 0, at(2.001)));
        assert!(!held(&ir, 0, at(1.999)));
    }

    #[test]
    fn carrier_recognizes_a_revolution() {
        let profile = NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(4.0, 0.0, 1.0),
                Point3::new(2.0, 0.0, 2.0),
            ],
            None,
            false,
        )
        .expect("profile");
        let mut ir = CadIr::empty();
        let directrix = push_curve(&mut ir, SolvedCurveGeometry::Nurbs(profile));
        let revolution = RevolutionSurfaceConstruction::try_new(
            directrix,
            (FinitePoint3::ZERO, UnitVector3::Z_AXIS),
            [0.0, std::f64::consts::TAU],
            None,
            None,
            false,
            None,
        )
        .expect("revolution");
        push_procedural(
            &mut ir,
            0,
            ProceduralSurfaceDefinition::Revolution(revolution),
        );
        let t = 0.3;
        let radius = 2.0 + 4.0 * t * (1.0 - t);
        let (sine, cosine) = 2.5_f64.sin_cos();
        let at = |radius: f64| Point3::new(radius * cosine, radius * sine, 2.0 * t);
        assert!(held(&ir, 0, at(radius)));
        assert!(!held(&ir, 0, at(radius + 0.01)));
    }

    #[test]
    fn carrier_recognizes_an_offset_of_an_extrusion() {
        let line = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 10.0, 10.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("directrix");
        let mut ir = CadIr::empty();
        let directrix = push_curve(&mut ir, SolvedCurveGeometry::Nurbs(line));
        let direction = FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("direction");
        push_procedural(
            &mut ir,
            0,
            ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                directrix, None, direction, None, None,
            )),
        );
        push_procedural(&mut ir, 1, offset_of(0, 2.0));
        assert!(held(&ir, 1, Point3::new(4.0, 3.0, 2.0)));
        assert!(!held(&ir, 1, Point3::new(4.0, 3.0, 0.0)));
        assert!(!held(&ir, 1, Point3::new(4.0, 3.0, -2.0)));
    }

    #[test]
    fn carrier_recognizes_an_offset_of_a_revolution() {
        let line = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 10.0)],
            None,
            false,
        )
        .expect("directrix");
        let mut ir = CadIr::empty();
        let directrix = push_curve(&mut ir, SolvedCurveGeometry::Nurbs(line));
        let revolution = RevolutionSurfaceConstruction::try_new(
            directrix,
            (FinitePoint3::ZERO, UnitVector3::Z_AXIS),
            [0.0, std::f64::consts::TAU],
            None,
            None,
            false,
            None,
        )
        .expect("revolution");
        push_procedural(
            &mut ir,
            0,
            ProceduralSurfaceDefinition::Revolution(revolution),
        );
        push_procedural(&mut ir, 1, offset_of(0, 2.0));
        assert!(held(&ir, 1, Point3::new(7.0, 0.0, 4.0)));
        assert!(!held(&ir, 1, Point3::new(5.0, 0.0, 4.0)));
        assert!(!held(&ir, 1, Point3::new(3.0, 0.0, 4.0)));
    }
}
