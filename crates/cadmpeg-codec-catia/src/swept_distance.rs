// SPDX-License-Identifier: Apache-2.0
//! Distance of a point from the extrusion, revolution, and rolling-ball
//! carriers, which store no closed-form inverse.

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::display_mesh::TopologyIndex;

/// Sections of one knot span, and of one eighth of a conic.
const SPAN_SECTIONS: usize = 16;
/// Local minima of the section distances that are refined.
const REFINED_MINIMA: usize = 4;
/// Bound of the way that a section travels to its neighbor, as a multiple of
/// the distance between the two. The way is an arc, and its chord is shorter.
const TRAVEL_BOUND: f64 = 2.0;
/// Bisection steps of one refinement.
const REFINEMENT_STEPS: usize = 48;

/// A swept carrier and its sections at sampled sweep parameters.
pub(crate) struct SweptCarrier<'a> {
    sweep: Sweep<'a>,
    sections: Vec<(f64, Section)>,
    /// The way that each section can travel to a neighbor.
    travels: Vec<f64>,
}

enum Sweep<'a> {
    Extrusion {
        profile: &'a SolvedCurveGeometry,
        direction: Vector3,
    },
    Revolution {
        profile: &'a SolvedCurveGeometry,
        origin: Point3,
        axis: Vector3,
    },
    RollingBall(&'a ProceduralSurfaceDefinition),
}

/// The part of a carrier at one parameter of its profile or spine.
#[derive(Clone, Copy)]
enum Section {
    /// A line or a circle through a profile point.
    Swept(Point3),
    /// The arc through three points.
    Arc([Point3; 3]),
}

impl<'a> SweptCarrier<'a> {
    /// The swept carrier of `geometry`, or `None` for another carrier.
    pub(crate) fn new(
        ctx: &DecodeContext<'_>,
        topology: &TopologyIndex<'a>,
        geometry: &SurfaceGeometry,
    ) -> Result<Option<Self>, ResourceLimit> {
        let SurfaceGeometry::Procedural { construction, .. } = geometry else {
            return Ok(None);
        };
        let Some(definition) = topology.construction(construction) else {
            return Ok(None);
        };
        let profile = |id: &CurveId| match topology.curve(id)? {
            CurveGeometry::Solved(solved) => Some(solved),
            CurveGeometry::Procedural { .. } => None,
        };
        let (sweep, breaks) = match definition {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                let Some(profile) = profile(sweep.directrix()) else {
                    return Ok(None);
                };
                let direction = sweep.direction().get();
                (
                    Sweep::Extrusion { profile, direction },
                    profile_breaks(profile),
                )
            }
            ProceduralSurfaceDefinition::AxisRevolution(sweep) => {
                let Some(profile) = profile(sweep.directrix()) else {
                    return Ok(None);
                };
                let sweep = Sweep::Revolution {
                    profile,
                    origin: sweep.axis_origin().get(),
                    axis: *sweep.axis_direction().as_raw(),
                };
                (sweep, profile_breaks(profile))
            }
            ProceduralSurfaceDefinition::RollingBallJet(jet) => (
                Sweep::RollingBall(definition),
                jet.stations()
                    .iter()
                    .map(|station| station.knot.get())
                    .collect(),
            ),
            _ => return Ok(None),
        };
        let mut sections = Vec::new();
        for span in breaks.windows(2) {
            for index in 0..=SPAN_SECTIONS {
                let (Some(index), Some(count)) =
                    (f64_from_index(index), f64_from_index(SPAN_SECTIONS))
                else {
                    continue;
                };
                let parameter = span[0] + (span[1] - span[0]) * (index / count);
                if let Some(section) = sweep.section(ctx, parameter.min(span[1]))? {
                    sections.push((parameter.min(span[1]), section));
                }
            }
        }
        sections.dedup_by(|next, kept| next.0 == kept.0);
        let steps = sections
            .windows(2)
            .map(|pair| TRAVEL_BOUND * sweep.step(&pair[0].1, &pair[1].1))
            .collect::<Vec<_>>();
        let travels = (0..sections.len())
            .map(|index| {
                let step = |at: Option<usize>| at.and_then(|at| steps.get(at)).copied();
                step(index.checked_sub(1))
                    .unwrap_or(0.0)
                    .max(step(Some(index)).unwrap_or(0.0))
            })
            .collect();
        Ok((!sections.is_empty()).then_some(SweptCarrier {
            sweep,
            sections,
            travels,
        }))
    }

    /// Whether `point` lies on the carrier within `allowance`.
    pub(crate) fn holds(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        allowance: f64,
    ) -> Result<bool, ResourceLimit> {
        Ok(self.nearest(ctx, point, Some(allowance))? <= allowance)
    }

    /// Distance of `point` from the carrier.
    pub(crate) fn distance(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
    ) -> Result<f64, ResourceLimit> {
        self.nearest(ctx, point, None)
    }

    /// The least distance that the search finds. With an `allowance`, it stops
    /// at the first distance within it and leaves out sections that cannot come
    /// that near.
    fn nearest(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        allowance: Option<f64>,
    ) -> Result<f64, ResourceLimit> {
        let distances = self
            .sections
            .iter()
            .map(|(_, section)| self.sweep.distance(section, point))
            .collect::<Vec<_>>();
        let found = |nearest: f64| allowance.is_some_and(|allowance| nearest <= allowance);
        let mut nearest = distances.iter().copied().fold(f64::INFINITY, f64::min);
        if found(nearest) {
            return Ok(nearest);
        }
        for index in self.refined_minima(&distances, allowance) {
            let parameter = |at: Option<usize>| {
                at.and_then(|at| self.sections.get(at))
                    .unwrap_or(&self.sections[index])
                    .0
            };
            let mut low = parameter(index.checked_sub(1));
            let mut high = parameter(index.checked_add(1));
            for _ in 0..REFINEMENT_STEPS {
                let third = (high - low) / 3.0;
                let inner = [low + third, high - third];
                let mut near = [f64::INFINITY; 2];
                for (near, parameter) in near.iter_mut().zip(inner) {
                    if let Some(section) = self.sweep.section(ctx, parameter)? {
                        *near = self.sweep.distance(&section, point);
                    }
                }
                nearest = nearest.min(near[0]).min(near[1]);
                if found(nearest) {
                    return Ok(nearest);
                }
                if near[0] <= near[1] {
                    high = inner[1];
                } else {
                    low = inner[0];
                }
            }
        }
        Ok(nearest)
    }

    /// The nearest local minima of the section distances that can come within
    /// `allowance` on the way to a neighbor section.
    fn refined_minima(&self, distances: &[f64], allowance: Option<f64>) -> Vec<usize> {
        let mut minima = (0..distances.len())
            .filter(|&index| {
                let neighbor = |at: Option<usize>| at.and_then(|at| distances.get(at));
                neighbor(index.checked_sub(1)).is_none_or(|left| distances[index] <= *left)
                    && neighbor(index.checked_add(1)).is_none_or(|right| distances[index] <= *right)
                    && allowance
                        .is_none_or(|allowance| distances[index] - self.travels[index] <= allowance)
            })
            .collect::<Vec<_>>();
        minima.sort_by(|left, right| distances[*left].total_cmp(&distances[*right]));
        minima.truncate(REFINED_MINIMA);
        minima
    }
}

/// The distinct knots of a spline, or eighths of a turn of a conic.
fn profile_breaks(profile: &SolvedCurveGeometry) -> Vec<f64> {
    match profile {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let mut knots = nurbs.knots().to_vec();
            knots.dedup();
            knots
        }
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => (0_u8..=8)
            .map(|eighth| f64::from(eighth) * std::f64::consts::FRAC_PI_4)
            .collect(),
        _ => Vec::new(),
    }
}

impl Sweep<'_> {
    fn section(
        &self,
        ctx: &DecodeContext<'_>,
        parameter: f64,
    ) -> Result<Option<Section>, ResourceLimit> {
        use cadmpeg_ir::eval::finite_or_refusal;
        match self {
            Self::Extrusion { profile, .. } | Self::Revolution { profile, .. } => Ok(
                finite_or_refusal(cadmpeg_ir::eval::decode::curve_point_solved(
                    ctx, profile, parameter,
                ))?
                .map(|point| Section::Swept(point.get())),
            ),
            Self::RollingBall(definition) => {
                let mut arc = [Point3::new(0.0, 0.0, 0.0); 3];
                for (point, transverse) in arc.iter_mut().zip([0.0, 0.5, 1.0]) {
                    let Some(value) = finite_or_refusal(cadmpeg_ir::eval::rolling_ball_jet_point(
                        definition, parameter, transverse,
                    ))?
                    else {
                        return Ok(None);
                    };
                    *point = value.get();
                }
                Ok(Some(Section::Arc(arc)))
            }
        }
    }

    /// The largest distance of the stored points of `to` from the section
    /// `from`, and of corresponding points of two arcs.
    fn step(&self, from: &Section, to: &Section) -> f64 {
        match (from, to) {
            (Section::Arc(from), Section::Arc(to)) => from
                .iter()
                .zip(to)
                .map(|(from, to)| from.distance(*to))
                .fold(0.0, f64::max),
            (_, Section::Swept(to)) => self.distance(from, *to),
            (Section::Swept(_), Section::Arc(_)) => f64::INFINITY,
        }
    }

    fn distance(&self, section: &Section, point: Point3) -> f64 {
        match (self, section) {
            (_, Section::Arc(arc)) => arc_distance(*arc, point),
            (Self::Revolution { origin, axis, .. }, Section::Swept(profile)) => {
                let meridian = |point: Point3| {
                    let from = point.vector_from(*origin);
                    let height = from.dot(*axis);
                    let radial = from - axis.scale(height);
                    [radial.dot(radial).sqrt(), height]
                };
                let [left, right] = [meridian(point), meridian(*profile)];
                (left[0] - right[0]).hypot(left[1] - right[1])
            }
            (Self::Extrusion { direction, .. }, Section::Swept(profile)) => {
                let from = point.vector_from(*profile);
                let across = from - direction.scale(from.dot(*direction));
                across.dot(across).sqrt()
            }
            (Self::RollingBall(_), Section::Swept(profile)) => point.distance(*profile),
        }
    }
}

/// Distance of `point` from the arc through `start`, `middle`, and `end`.
fn arc_distance([start, middle, end]: [Point3; 3], point: Point3) -> f64 {
    let ends = point.distance(start).min(point.distance(end));
    let [chord, whole] = [middle.vector_from(start), end.vector_from(start)];
    let normal = chord.cross(whole);
    let area = normal.dot(normal);
    if area == 0.0 {
        return ends.min(point.distance(middle));
    }
    let to_center = (whole.cross(normal).scale(chord.dot(chord))
        + normal.cross(chord).scale(whole.dot(whole)))
    .scale(0.5 / area);
    let radius = to_center.dot(to_center).sqrt();
    let normal = normal.scale(1.0 / area.sqrt());
    let first = to_center.scale(-1.0 / radius);
    let second = normal.cross(first);
    let from = point.vector_from(start) - to_center;
    let turn = |vector: Vector3| {
        vector
            .dot(second)
            .atan2(vector.dot(first))
            .rem_euclid(std::f64::consts::TAU)
    };
    if turn(from) > turn(whole - to_center) {
        return ends;
    }
    let in_plane = from.dot(first).hypot(from.dot(second));
    (in_plane - radius).hypot(from.dot(normal))
}

#[cfg(test)]
mod tests;
