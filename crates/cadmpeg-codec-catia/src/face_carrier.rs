// SPDX-License-Identifier: Apache-2.0
//! Distance of points from the carrier of a face.

use std::cell::OnceCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::decode::nurbs_surface_point;
use cadmpeg_ir::eval::{
    finite_or_refusal, nurbs_surface_parameter_and_point_near_point,
    nurbs_surface_parameter_fit_near_point, nurbs_surface_partials,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::solve::least_squares_step;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::UnitVector3;

use crate::display_mesh::TopologyIndex;
use crate::nurbs::{nearest_pole_parameters, nurbs_surface_parameter_domain};
use crate::surface_distance::{box_reaches, on_nurbs_surface, pole_box};
use crate::surfacic_mesh::analytic_distance;
use crate::swept_distance::SweptCarrier;

/// Stations of a surface sample on one parameter axis, at most.
const SAMPLE_STATIONS: usize = 128;

/// Local searches that one surface sample starts, at most.
const SAMPLE_STARTS: usize = 16;

/// Points of an offset surface that one search may visit.
const OFFSET_SEARCH_POINTS: usize = 24;

/// Carriers that one [`Carriers`] keeps, at most.
const KEPT_CARRIERS: usize = 1024;

/// The carriers of the surfaces of a model, each built at its first use.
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

    /// The carrier of `surface`, which `id` names.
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

/// The carrier of a face.
pub(crate) struct FaceCarrier<'a>(Shape<'a>);

enum Shape<'a> {
    Analytic(&'a SolvedSurfaceGeometry),
    Nurbs(Sampled<'a>),
    Swept(SweptCarrier<'a>),
    /// The points at one signed distance along the normal of a support.
    Offset {
        support: Sampled<'a>,
        distance: f64,
    },
    Unknown,
}

/// A NURBS surface with what the searches on it share.
struct Sampled<'a> {
    surface: &'a NurbsSurface,
    bounds: OnceCell<Option<[f64; 6]>>,
    sample: OnceCell<Sample>,
}

/// The points of a surface at the ends and the middle of each knot span.
struct Sample {
    u_stations: Vec<f64>,
    v_stations: Vec<f64>,
    /// A row of points along v for each station of u.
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

    /// Whether the surface can pass within `reach` of `point`.
    fn reaches(&self, point: Point3, reach: f64) -> bool {
        self.bounds
            .get_or_init(|| pole_box(self.surface))
            .is_none_or(|bounds| box_reaches(bounds, point, reach))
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
            Some(solved) => return Ok(Self::Analytic(solved)),
        }
        let construction = surface
            .procedural_construction()
            .and_then(|id| topology.construction(id));
        if let Some(ProceduralSurfaceDefinition::Offset(offset)) = construction {
            let support = topology.surface_by_id(offset.support());
            return Ok(match support.and_then(SurfaceGeometry::solved) {
                Some(SolvedSurfaceGeometry::Nurbs(support)) => Self::Offset {
                    support: Sampled::new(support),
                    distance: offset.distance().get(),
                },
                _ => Self::Unknown,
            });
        }
        Ok(SweptCarrier::new(ctx, topology, surface)?.map_or(Self::Unknown, Self::Swept))
    }
}

impl<'a> FaceCarrier<'a> {
    pub(crate) fn new(
        ctx: &DecodeContext<'_>,
        topology: &TopologyIndex<'a>,
        surface: &'a SurfaceGeometry,
    ) -> Result<Self, ResourceLimit> {
        Ok(Self(Shape::new(ctx, topology, surface)?))
    }

    /// Whether the carrier states a surface that a point can be measured from.
    pub(crate) fn is_known(&self) -> bool {
        !matches!(self.0, Shape::Unknown)
    }

    /// Whether `point` can lie on the carrier within `allowance`. A carrier
    /// without a box of its poles can hold each point.
    pub(crate) fn can_hold(&self, point: Point3, allowance: f64) -> bool {
        match &self.0 {
            Shape::Nurbs(nurbs) => nurbs.reaches(point, allowance),
            Shape::Offset { support, distance } => {
                support.reaches(point, allowance + distance.abs())
            }
            Shape::Analytic(_) | Shape::Swept(_) | Shape::Unknown => true,
        }
    }

    /// Whether a search finds the point of the carrier nearest to a given point.
    pub(crate) fn is_searched(&self) -> bool {
        matches!(self.0, Shape::Nurbs(_) | Shape::Offset { .. })
    }

    /// Whether `point` lies on the carrier within `allowance`. The local
    /// searches from `parameters`, which are those of the last point found and
    /// receive those of this point, and from the nearest pole precede the
    /// complete search.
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
                    nearest_pole_parameters(surface, point)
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

    /// Whether `point` lies on the carrier within `allowance`. The search
    /// starts at `parameters`, which receives those of the point.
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
            Shape::Analytic(solved) => Ok(analytic_distance(ctx, solved, point)?
                .is_some_and(|distance| distance <= allowance)),
            Shape::Nurbs(nurbs) => {
                on_nurbs_surface(ctx, nurbs.surface, point, allowance, parameters)
            }
            Shape::Swept(swept) => swept.holds(ctx, point, allowance),
            Shape::Offset { support, distance } => {
                Ok(
                    offset_distance(ctx, (support, *distance), point, allowance, parameters)?
                        .is_some_and(|distance| distance <= allowance),
                )
            }
            Shape::Unknown => Ok(false),
        }
    }

    /// Distance of `point` from the carrier, or `None` when it is not known.
    /// The distance from a NURBS surface, or from an offset of one, is that of
    /// the nearest point which local searches find, of which one starts at
    /// `parameters`.
    pub(crate) fn distance(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        mut parameters: Option<Point2>,
    ) -> Result<Option<f64>, ResourceLimit> {
        match &self.0 {
            Shape::Analytic(solved) => analytic_distance(ctx, solved, point),
            Shape::Nurbs(nurbs) => nurbs_distance(ctx, nurbs, point, parameters),
            Shape::Swept(swept) => {
                Ok(Some(swept.distance(ctx, point)?).filter(|value| value.is_finite()))
            }
            Shape::Offset { support, distance } => {
                offset_distance(ctx, (support, *distance), point, 0.0, &mut parameters)
            }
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
    starts.extend(nearest_pole_parameters(nurbs, point));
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
                row.push(on.map(cadmpeg_ir::units::FinitePoint3::get));
            }
            rows.push(row);
        }
        Ok(Self {
            u_stations,
            v_stations,
            rows,
        })
    }

    /// Parameters of the sample points that lie nearer to `point` than their
    /// neighbours, nearest first. The sample has the ends and the middle of
    /// each knot span, so each sheet of a folded surface has its own start.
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
        let around = |index: usize| index.checked_sub(1).into_iter().chain([index, index + 1]);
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
        minima.sort_by(|(left, _), (right, _)| left.total_cmp(right));
        minima.truncate(SAMPLE_STARTS);
        minima.into_iter().map(|(_, at)| at).collect()
    }
}

/// The ends and the middle of each span of `knots` inside the domain.
fn stations(knots: &[f64], [low, high]: [f64; 2]) -> Vec<f64> {
    let mut stations = vec![low];
    let mut from = low;
    for &knot in knots {
        if knot > from && knot <= high {
            stations.extend([from + (knot - from) * 0.5, knot]);
            from = knot;
        }
    }
    let step = stations.len().div_ceil(SAMPLE_STATIONS);
    stations.into_iter().step_by(step).collect()
}

/// Least distance of `point` from the offset surface that the searches from
/// `parameters` and from the nearest pole find, then those from a sample of the
/// support. A distance within `allowance` ends the search, and `parameters`
/// receives its parameters.
fn offset_distance(
    ctx: &DecodeContext<'_>,
    (sampled, offset): (&Sampled<'_>, f64),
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
            let pole = nearest_pole_parameters(support, point);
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

/// The parameters and the distance of the offset point nearest to `point` that
/// least-squares steps from `start` reach. A step that comes no closer is
/// halved.
fn offset_search(
    ctx: &DecodeContext<'_>,
    (support, offset): (&NurbsSurface, f64),
    point: Point3,
    allowance: f64,
    start: Point2,
) -> Result<Option<(Point2, f64)>, ResourceLimit> {
    let Some([[u_low, u_high], [v_low, v_high]]) = nurbs_surface_parameter_domain(support) else {
        return Ok(None);
    };
    let inside = |u: f64, v: f64| Point2::new(u.max(u_low).min(u_high), v.max(v_low).min(v_high));
    let mut best = None::<(Point2, f64)>;
    let mut step = [0.0; 2];
    let mut at = inside(start.u, start.v);
    for _ in 0..OFFSET_SEARCH_POINTS {
        let partials = finite_or_refusal(nurbs_surface_partials(ctx, support, at.u, at.v))?;
        let measured = partials.and_then(|partials| {
            let normal = UnitVector3::normalized_by_largest_component(
                partials.du.get().cross(partials.dv.get()),
            )?;
            let on = partials.point.get().translated(*normal.as_raw(), offset);
            Some((partials, on))
        });
        let closer = measured
            .filter(|(_, on)| best.is_none_or(|(_, distance)| on.distance(point) < distance));
        if let Some((partials, on)) = closer {
            let distance = on.distance(point);
            best = Some((at, distance));
            if distance <= allowance {
                break;
            }
            let Some((u, v)) = least_squares_step(partials.du, partials.dv, on.vector_from(point))
            else {
                break;
            };
            step = [u.get(), v.get()];
        } else {
            step = step.map(|step| step * 0.5);
        }
        let Some((from, _)) = best else {
            break;
        };
        at = inside(from.u - step[0], from.v - step[1]);
        if at == from {
            break;
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::{nurbs_distance, FaceCarrier, Sampled, Shape};
    use crate::display_mesh::TopologyIndex;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::eval::nurbs_surface_partials;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::units::UnitVector3;

    /// The square of side 10 in the plane z = 0, whose normal is +Z.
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
                let on = nurbs_surface_partials(ctx, &folded, u, 0.4).expect("partials");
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
            let carrier = FaceCarrier(Shape::Offset {
                support: Sampled::new(&support),
                distance,
            });
            assert_measures(&carrier, distance);
        }
    }

    #[test]
    fn a_carrier_can_hold_the_points_near_the_box_of_its_poles() {
        let support = square();
        let on = FaceCarrier(Shape::Nurbs(Sampled::new(&support)));
        let raised = FaceCarrier(Shape::Offset {
            support: Sampled::new(&support),
            distance: -2.0,
        });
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
        let carrier = FaceCarrier(Shape::Offset {
            support: Sampled::new(&support),
            distance: 0.4,
        });
        crate::test_support::with_service_context(|ctx| {
            for span in 0..spans {
                let u = f64::from(span) + 0.3;
                let on = nurbs_surface_partials(ctx, &support, u, 0.4).expect("partials");
                let normal =
                    UnitVector3::normalized_by_largest_component(on.du.get().cross(on.dv.get()))
                        .expect("normal");
                let point = on.point.get().translated(*normal.as_raw(), 0.4);
                let held = carrier.holds(ctx, point, 1.0e-6, &mut None);
                assert!(held.expect("search"), "{span}");
            }
        });
    }
}
