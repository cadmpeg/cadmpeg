// SPDX-License-Identifier: Apache-2.0
//! Distance of a point from the extrusion, revolution, and rolling-ball
//! carriers, which store no closed-form inverse.

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::foot::nearest_starts;
use cadmpeg_ir::eval::swept::SweepMotion;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::minimum::{narrowed, Minimum};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Turn;

use crate::display_mesh::TopologyIndex;

const SPAN_SECTIONS: usize = 16;
const REFINED_MINIMA: usize = 4;
const TRAVEL_BOUND: f64 = 2.0;
/// Golden-section steps of one refinement.
const REFINEMENT_STEPS: u32 = 48;

pub(crate) struct SweptCarrier<'a> {
    sweep: Sweep<'a>,
    /// Signed distance of this surface from the sweep it moves. Zero is the sweep.
    offset: f64,
    sections: Vec<(f64, Section)>,
    travels: Vec<f64>,
}

/// The solved directrix and motion of a linear sweep, an extrusion, an axis
/// revolution or a revolution. A rolling-ball jet is not one of these.
pub(crate) fn profile_motion<'a>(
    topology: &TopologyIndex<'a>,
    definition: &'a ProceduralSurfaceDefinition,
) -> Option<(&'a SolvedCurveGeometry, SweepMotion)> {
    let (directrix, motion) = match definition {
        ProceduralSurfaceDefinition::LinearSweep(sweep) => (
            sweep.directrix(),
            SweepMotion::Line(sweep.direction().get()),
        ),
        ProceduralSurfaceDefinition::Extrusion(extrusion) => (
            extrusion.directrix(),
            SweepMotion::Line(extrusion.direction().get()),
        ),
        ProceduralSurfaceDefinition::AxisRevolution(sweep) => (
            sweep.directrix(),
            SweepMotion::Turn {
                origin: sweep.axis_origin().get(),
                axis: *sweep.axis_direction().as_raw(),
            },
        ),
        ProceduralSurfaceDefinition::Revolution(revolution) => (
            revolution.directrix(),
            SweepMotion::Turn {
                origin: revolution.axis_origin().get(),
                axis: *revolution.axis_direction().as_raw(),
            },
        ),
        _ => return None,
    };
    match topology.curve(directrix)? {
        CurveGeometry::Solved(solved) => Some((solved, motion)),
        CurveGeometry::Procedural { .. } => None,
    }
}

enum Sweep<'a> {
    Profile(&'a SolvedCurveGeometry, SweepMotion),
    RollingBall(&'a ProceduralSurfaceDefinition),
}

#[derive(Clone, Copy)]
enum Section {
    Swept(Point3),
    Arc([Point3; 3]),
}

impl<'a> SweptCarrier<'a> {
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
        let swept = match definition {
            ProceduralSurfaceDefinition::RollingBallJet(jet) => Some((
                Sweep::RollingBall(definition),
                jet.stations()
                    .iter()
                    .map(|station| station.knot.get())
                    .collect(),
            )),
            _ => profile_motion(topology, definition)
                .map(|(solved, motion)| (Sweep::Profile(solved, motion), profile_breaks(solved))),
        };
        let Some((sweep, breaks)) = swept else {
            return Ok(None);
        };
        sample(ctx, sweep, &breaks, 0.0)
    }

    /// A sweep of `profile` by `motion`, at a signed `offset` along the sweep normal.
    pub(crate) fn from_profile(
        ctx: &DecodeContext<'_>,
        profile: &'a SolvedCurveGeometry,
        motion: SweepMotion,
        offset: f64,
    ) -> Result<Option<Self>, ResourceLimit> {
        sample(
            ctx,
            Sweep::Profile(profile, motion),
            &profile_breaks(profile),
            offset,
        )
    }

    pub(crate) fn holds(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        allowance: f64,
    ) -> Result<bool, ResourceLimit> {
        Ok(self.nearest(ctx, point, Some(allowance))? <= allowance)
    }

    pub(crate) fn distance(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
    ) -> Result<f64, ResourceLimit> {
        self.nearest(ctx, point, None)
    }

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
        // A point on an offset lies about |offset| from the sweep, so the
        // unsigned reach cannot be compared with the caller's allowance.
        let on_sweep = self.offset == 0.0;
        let reported = allowance.unwrap_or(f64::NEG_INFINITY);
        let enough = if on_sweep {
            reported
        } else {
            f64::NEG_INFINITY
        };
        let mut nearest = if on_sweep {
            distances.iter().copied().fold(f64::INFINITY, f64::min)
        } else {
            f64::INFINITY
        };
        if nearest <= enough {
            return Ok(nearest);
        }
        let prune = if on_sweep { allowance } else { None };
        for index in self.refined_minima(&distances, prune) {
            let parameter = |at: Option<usize>| {
                at.and_then(|at| self.sections.get(at))
                    .unwrap_or(&self.sections[index])
                    .0
            };
            let from = Minimum {
                parameter: parameter(Some(index)),
                value: distances[index],
            };
            let bracket = [index.checked_sub(1), index.checked_add(1)].map(parameter);
            let least = narrowed(bracket, from, REFINEMENT_STEPS, enough, |parameter| {
                Ok(self
                    .sweep
                    .section(ctx, parameter)?
                    .map_or(f64::INFINITY, |section| {
                        self.sweep.distance(&section, point)
                    }))
            })?;
            let gap = if on_sweep {
                least.value
            } else {
                self.sweep
                    .signed_gap(ctx, least.parameter, point, self.offset)?
            };
            nearest = nearest.min(gap);
            if nearest <= reported {
                break;
            }
        }
        Ok(nearest)
    }

    fn refined_minima(&self, distances: &[f64], allowance: Option<f64>) -> Vec<usize> {
        let minima = (0..distances.len())
            .filter(|&index| {
                let neighbor = |at: Option<usize>| at.and_then(|at| distances.get(at));
                neighbor(index.checked_sub(1)).is_none_or(|left| distances[index] <= *left)
                    && neighbor(index.checked_add(1)).is_none_or(|right| distances[index] <= *right)
                    && allowance
                        .is_none_or(|allowance| distances[index] - self.travels[index] <= allowance)
            })
            .map(|index| (distances[index], index));
        nearest_starts(minima, REFINED_MINIMA)
    }
}

fn sample<'a>(
    ctx: &DecodeContext<'_>,
    sweep: Sweep<'a>,
    breaks: &[f64],
    offset: f64,
) -> Result<Option<SweptCarrier<'a>>, ResourceLimit> {
    let mut sections = Vec::new();
    for span in breaks.windows(2) {
        for index in 0..=SPAN_SECTIONS {
            let (Some(index), Some(count)) = (f64_from_index(index), f64_from_index(SPAN_SECTIONS))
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
        offset,
        sections,
        travels,
    }))
}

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
            Self::Profile(profile, _) => Ok(finite_or_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, profile, parameter),
            )?
            .map(|point| Section::Swept(point.get()))),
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
            (Self::Profile(_, motion), Section::Swept(profile)) => motion.reach(*profile, point).0,
            (Self::RollingBall(_), Section::Swept(profile)) => point.distance(*profile),
        }
    }

    /// `|signed - offset|` at `parameter`. The search still minimizes the
    /// unsigned reach; this is the distance from the offset surface there.
    /// A line's normal is `tangent × direction`. A turn's is
    /// `(axis × rotated radial) × turned tangent`.
    fn signed_gap(
        &self,
        ctx: &DecodeContext<'_>,
        parameter: f64,
        point: Point3,
        offset: f64,
    ) -> Result<f64, ResourceLimit> {
        let Self::Profile(profile, motion) = self else {
            return Ok(f64::INFINITY);
        };
        let Some(on) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
            ctx, profile, parameter,
        ))?
        else {
            return Ok(f64::INFINITY);
        };
        let Some(tangent) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::curve_tangent(ctx, profile, parameter),
        )?
        else {
            return Ok(f64::INFINITY);
        };
        let Some(signed) = normal_distance(*motion, on.get(), tangent.get(), point) else {
            return Ok(f64::INFINITY);
        };
        Ok((signed - offset).abs())
    }
}

/// Signed distance from the sweep to `target`, along the oriented normal at the foot.
fn normal_distance(
    motion: SweepMotion,
    from: Point3,
    tangent: Vector3,
    target: Point3,
) -> Option<f64> {
    match motion {
        SweepMotion::Line(direction) => {
            let arm = target.vector_from(from);
            let scale = direction.dot(direction);
            if !(scale > 0.0) {
                return None;
            }
            let residual = arm - direction.scale(arm.dot(direction) / scale);
            let normal = UnitVector3::normalized(tangent.cross(direction))?;
            Some(residual.dot(*normal.as_raw()))
        }
        SweepMotion::Turn { origin, axis } => {
            let (_, angle) = motion.reach(from, target);
            let turn = Turn::new(UnitVector3::normalized(axis)?, angle?);
            let rotated = turn.vector(from.vector_from(origin));
            let du = turn.axis().cross(rotated);
            let normal = UnitVector3::normalized(du.cross(turn.vector(tangent)))?;
            Some(target.vector_from(origin + rotated).dot(*normal.as_raw()))
        }
    }
}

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
