// SPDX-License-Identifier: Apache-2.0
//! The parameter lines of the line and circle edges of cylinder and cone
//! faces whose coedges carry no pcurve.

use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, surface_point};
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, PcurveId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, PcurveUse, Sense};
use cadmpeg_ir::units::FiniteVector;

/// The largest difference from one of the absolute cosine between a circle's
/// axis and the support's axis, for a circle about that axis.
const AXIS_ALIGNMENT: f64 = 1.0e-9;

/// The fractions of an edge range at which a computed parameter line is
/// checked against its edge.
const SAMPLES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// The frame of a cylinder or a cone in which a point gives its parameters:
/// `p = origin + r(v) (cos u · x + ratio · sin u · y) + v · z`, with
/// `r(v) = radius + v · slope`.
struct Revolved {
    origin: Point3,
    x: Vector3,
    y: Vector3,
    z: Vector3,
    radius: f64,
    slope: f64,
    ratio: f64,
}

impl Revolved {
    fn of(geometry: &SurfaceGeometry) -> Option<Self> {
        match geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                let z = *cylinder.frame().axis().as_raw();
                let x = *cylinder.frame().reference().as_raw();
                Some(Self {
                    origin: cylinder.origin().get(),
                    x,
                    y: z.cross(x),
                    z,
                    radius: cylinder.radius().get(),
                    slope: 0.0,
                    ratio: 1.0,
                })
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
                let z = *cone.frame().axis().as_raw();
                let x = *cone.frame().reference().as_raw();
                Some(Self {
                    origin: cone.origin().get(),
                    x,
                    y: z.cross(x),
                    z,
                    radius: cone.radius().get(),
                    slope: cone.half_angle().get().tan(),
                    ratio: cone.ratio().get(),
                })
            }
            _ => None,
        }
    }

    /// The parameters of `point`, where its distance from the axis is not
    /// zero.
    fn parameters(&self, point: Point3) -> Option<Point2> {
        let relative = point.vector_from(self.origin);
        let v = relative.dot(self.z);
        let local = self.radius + v * self.slope;
        let (x, y) = (relative.dot(self.x), relative.dot(self.y) / self.ratio);
        if local <= 0.0 || x.hypot(y) <= f64::EPSILON * local {
            return None;
        }
        Some(Point2::new(y.atan2(x), v))
    }
}

/// One coedge's computed parameter line `uv(t) = start + (t - from) rate`
/// over its edge range `[from, to]`.
struct Line {
    coedge: CoedgeId,
    sense: Sense,
    from: f64,
    to: f64,
    start: Point2,
    rate: Point2,
}

impl Line {
    fn at(&self, parameter: f64) -> Point2 {
        let along = parameter - self.from;
        Point2::new(
            self.start.u + along * self.rate.u,
            self.start.v + along * self.rate.v,
        )
    }

    /// The parameters at the coedge's start and end.
    fn ends(&self) -> [Point2; 2] {
        match self.sense {
            Sense::Forward => [self.at(self.from), self.at(self.to)],
            Sense::Reversed => [self.at(self.to), self.at(self.from)],
        }
    }

    fn shift(&mut self, turns: f64) {
        self.start.u += turns * TAU;
    }
}

/// The value of an evaluation, `None` where it has none, and the refusal of
/// a resource limit.
fn evaluated<T, P>(result: Result<T, EvaluationFailure<P>>) -> Result<Option<T>, ResourceLimit> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit),
        Err(_) => Ok(None),
    }
}

/// The whole number of turns by which `u` moves nearest to `target`.
fn turns_to(u: f64, target: f64) -> f64 {
    ((target - u) / TAU).round()
}

/// Adds to `ir` a degree-1 pcurve for each coedge of each cylinder or cone
/// face whose coedges carry none, where each coedge runs on a line along a
/// generator or a circle about the axis at one height. Each pcurve is the
/// parameter line of its edge over the edge's own range; within a loop each
/// is moved by whole turns of `u` to start where the previous one ends, and
/// each later loop of the face is moved by whole turns toward the first. A
/// face with another edge, an edge without a range, a loop whose lines do
/// not meet or do not close where they start, or a line that misses its
/// edge at a sample beyond the edge tolerance gets none.
pub(super) fn state(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), ResourceLimit> {
    let mut computed = Vec::new();
    {
        let geometry = &ir.geometry;
        let surfaces = geometry
            .surfaces
            .iter()
            .map(|surface| (surface.id.as_str(), surface))
            .collect::<HashMap<_, _>>();
        let loops = geometry
            .loops
            .iter()
            .map(|loop_| (loop_.id.as_str(), loop_))
            .collect::<HashMap<_, _>>();
        let coedges = geometry
            .coedges
            .iter()
            .map(|coedge| (coedge.id.as_str(), coedge))
            .collect::<HashMap<_, _>>();
        for face in &geometry.faces {
            let Some(surface) = surfaces.get(face.surface.as_str()) else {
                continue;
            };
            let Some(form) = Revolved::of(&surface.geometry) else {
                continue;
            };
            let Some(face_loops) = face
                .loops
                .stated()
                .map(|id| {
                    loops.get(id.as_str()).map(|loop_| {
                        loop_
                            .coedges()
                            .iter()
                            .map(|id| coedges.get(id.as_str()).copied())
                            .collect::<Option<Vec<_>>>()
                    })
                })
                .collect::<Option<Option<Vec<_>>>>()
                .flatten()
            else {
                continue;
            };
            if face_loops
                .iter()
                .flatten()
                .any(|coedge| !coedge.pcurves.is_empty())
            {
                continue;
            }
            let mut lines = Vec::new();
            let mut middles = Vec::new();
            let mut complete = true;
            for loop_coedges in &face_loops {
                let Some(mut chain) = loop_lines(ctx, ir, &surface.geometry, &form, loop_coedges)?
                else {
                    complete = false;
                    break;
                };
                let (low, high) = chain
                    .iter()
                    .flat_map(Line::ends)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                        (low.min(point.u), high.max(point.u))
                    });
                let middle = f64::midpoint(low, high);
                let turns = middles
                    .first()
                    .map_or(0.0, |first| turns_to(middle, *first));
                for line in &mut chain {
                    line.shift(turns);
                }
                middles.push(middle + turns * TAU);
                lines.extend(chain);
            }
            if complete && !lines.is_empty() {
                computed.extend(lines);
            }
        }
    }
    for line in computed {
        let Some(id) = super::derived_id(line.coedge.as_str(), "pcurve", "analytic")
            .and_then(|id| PcurveId::try_from(id).ok())
        else {
            continue;
        };
        if ir.geometry.pcurves.iter().any(|pcurve| pcurve.id == id) {
            continue;
        }
        let (start, end) = (line.at(line.from), line.at(line.to));
        let Ok(nurbs) = PcurveNurbs::from_lanes(
            1,
            vec![line.from, line.from, line.to, line.to],
            vec![start, end],
            None,
            false,
        ) else {
            continue;
        };
        let Some(range) = FiniteVector::new([line.from, line.to]) else {
            continue;
        };
        let parameter_range = match line.sense {
            Sense::Forward => None,
            Sense::Reversed => DirectedParameterRange::new([line.to, line.from]).ok(),
        };
        let Some(coedge) = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id == line.coedge)
        else {
            continue;
        };
        coedge.pcurves.push(PcurveUse {
            pcurve: id.clone(),
            isoparametric: Some(true),
            parameter_range,
        });
        ir.geometry.pcurves.push(Pcurve {
            id,
            geometry: PcurveGeometry::Nurbs { nurbs },
            metadata: PcurveMetadata::general(None, Some(range), None),
        });
    }
    ir.geometry
        .pcurves
        .sort_by(|left, right| left.id.cmp(&right.id));
    Ok(())
}

/// The parameter lines of the coedges of one loop, each moved by whole turns
/// of `u` to start where the previous one ends, or `None` where one of them
/// has none, one starts elsewhere, or the last does not end where the first
/// starts.
fn loop_lines(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceGeometry,
    form: &Revolved,
    coedges: &[&Coedge],
) -> Result<Option<Vec<Line>>, ResourceLimit> {
    let tolerance = super::super::stated_write_tolerance(None, ir).max(f64::EPSILON);
    let meets = |end: Point2, start: Point2| {
        (end.u - start.u).abs() * form.radius.max(1.0) <= tolerance
            && (end.v - start.v).abs() <= tolerance
    };
    let mut chain: Vec<Line> = Vec::new();
    for coedge in coedges {
        let Some(mut line) = coedge_line(ctx, ir, surface, form, coedge)? else {
            return Ok(None);
        };
        let [start, _] = line.ends();
        let turns = match chain.last() {
            Some(previous) => turns_to(start.u, previous.ends()[1].u),
            None => turns_to(start.u, start.u.rem_euclid(TAU)),
        };
        line.shift(turns);
        if let Some(previous) = chain.last() {
            if !meets(previous.ends()[1], line.ends()[0]) {
                return Ok(None);
            }
        }
        chain.push(line);
    }
    let (Some(first), Some(last)) = (chain.first(), chain.last()) else {
        return Ok(None);
    };
    Ok(meets(last.ends()[1], first.ends()[0]).then_some(chain))
}

/// The parameter line of `coedge`'s edge where the edge is a line along a
/// generator or a circle about the axis at one height, checked against the
/// edge at [`SAMPLES`].
fn coedge_line(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceGeometry,
    form: &Revolved,
    coedge: &Coedge,
) -> Result<Option<Line>, ResourceLimit> {
    let Some(edge) = ir.geometry.edges.iter().find(|edge| edge.id == coedge.edge) else {
        return Ok(None);
    };
    let Some(curve) = edge
        .curve()
        .and_then(|id| ir.geometry.curves.iter().find(|curve| curve.id == *id))
    else {
        return Ok(None);
    };
    let Some(solved) = curve.geometry.solved() else {
        return Ok(None);
    };
    let Some(range) = edge.param_range().map(FiniteVector::get) else {
        return Ok(None);
    };
    let [from, to] = range;
    let point = |parameter: f64| {
        evaluated(curve_point(
            EvaluationAdmission::Write(ctx),
            &curve.geometry,
            parameter,
        ))
        .map(|point| point.map(cadmpeg_ir::units::FinitePoint3::get))
    };
    let (start, rate) = match solved {
        SolvedCurveGeometry::Circle(circle) => {
            let turn = circle.frame().axis().as_raw().dot(form.z);
            if (turn.abs() - 1.0).abs() > AXIS_ALIGNMENT {
                return Ok(None);
            }
            let Some(start) = point(from)?.and_then(|point| form.parameters(point)) else {
                return Ok(None);
            };
            (start, Point2::new(turn.signum(), 0.0))
        }
        SolvedCurveGeometry::Line(line) => {
            let rise = line.direction().as_raw().dot(form.z);
            let ends = [point(from)?, point(to)?];
            let Some(anchor) = ends
                .iter()
                .flatten()
                .find_map(|point| form.parameters(*point))
            else {
                return Ok(None);
            };
            let Some(first) = ends[0] else {
                return Ok(None);
            };
            let start = Point2::new(anchor.u, first.vector_from(form.origin).dot(form.z));
            (start, Point2::new(0.0, rise))
        }
        _ => return Ok(None),
    };
    let line = Line {
        coedge: coedge.id.clone(),
        sense: coedge.sense,
        from,
        to,
        start,
        rate,
    };
    let tolerance = super::super::stated_write_tolerance(edge.tolerance, ir);
    for fraction in SAMPLES {
        let parameter = from + (to - from) * fraction;
        let uv = line.at(parameter);
        let (Some(on_edge), Some(on_surface)) = (
            point(parameter)?,
            evaluated(surface_point(
                EvaluationAdmission::Write(ctx),
                surface,
                uv.u,
                uv.v,
            ))?,
        ) else {
            return Ok(None);
        };
        if on_edge.distance(on_surface.get()) > tolerance {
            return Ok(None);
        }
    }
    Ok(Some(line))
}
