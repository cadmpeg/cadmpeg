// SPDX-License-Identifier: Apache-2.0
//! The boundary of a curved face in the parameters of its surface.
//!
//! `FreeCAD` computes no parameter curve when it reads a shape, and a curved
//! face without them has no area there. It also needs a seam edge where a
//! boundary goes around the surface, and an edge without length at a pole.

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::{index_from_u32, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::unsigned::UnsignedChart;
use cadmpeg_ir::geometry::nurbs::homogeneous::HomogeneousSpline;
use cadmpeg_ir::geometry::pcurve::image::CurveImage;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::periods::{pole_travel, LoopWalk};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::index::StandardIndex;
use cadmpeg_ir::math::period::whole_periods;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::{Coedge, Edge, Sense};
use cadmpeg_lower::joined_knots::{knot_runs, Direction};
use cadmpeg_lower::parameter_line::ParameterLine;

use super::traced::traced;
use super::{axes_text, spline_text, unsupported, Shapes, Source, EPS_VERTEX, MAX_ARCS};

const EPS_ANGLE: f64 = 1.0e-9;
const EPS_UNIT_SPEED: f64 = 1.0e-12;
const EPS_REACH: f64 = 1.0e-9;

fn reversed_if(sense: Sense, [start, end]: [f64; 2]) -> [f64; 2] {
    match sense {
        Sense::Forward => [start, end],
        Sense::Reversed => [end, start],
    }
}

#[derive(Clone)]
enum Image {
    Line { start: Point2, rate: Point2 },
    Spline(HomogeneousSpline),
}

/// The curve of an edge in the parameters of a surface, over the range of the
/// edge.
#[derive(Clone)]
pub(super) struct Trim {
    pub(super) range: [f64; 2],
    image: Image,
}

impl Trim {
    fn line(range: [f64; 2], start: [f64; 2], end: [f64; 2]) -> Self {
        let length = range[1] - range[0];
        Self {
            range,
            image: Image::Line {
                start: start.into(),
                rate: Point2::new((end[0] - start[0]) / length, (end[1] - start[1]) / length),
            },
        }
    }

    /// `geometry` from the parameter `from` to `to`, where the edge runs over
    /// `range`.
    fn stated(geometry: &PcurveGeometry, [from, to]: [f64; 2], range: [f64; 2]) -> Option<Self> {
        let speed = (to - from) / (range[1] - range[0]);
        let image = if let PcurveGeometry::Line(line) = geometry {
            let (origin, direction) = (line.origin().get(), *line.direction().as_raw());
            Image::Line {
                start: Point2::new(
                    direction.u.mul_add(from, origin.u),
                    direction.v.mul_add(from, origin.v),
                ),
                rate: Point2::new(direction.u * speed, direction.v * speed),
            }
        } else {
            let spline = geometry
                .to_nurbs([from.min(to), from.max(to)], MAX_ARCS)
                .ok()?;
            let spline = HomogeneousSpline::from(&spline);
            let spline = if to < from { spline.reversed() } else { spline };
            let [start, _] = spline.domain();
            let on_edge = |knot: &f64| (knot - start) / speed.abs() + range[0];
            let knots: Vec<_> = spline.knots().iter().map(on_edge).collect();
            let given = spline.poles();
            let joined = Direction {
                knots: &knots,
                degree: index_from_u32(spline.degree()),
                periodic: false,
                rows: given.len(),
                across: 1,
                tolerance: EPS_VERTEX,
                pole: |row: usize, _: usize| {
                    let [x, y, _, weight] = given[row];
                    (Point3::new(x / weight, y / weight, 0.0), weight)
                },
            }
            .joined()?;
            let runs = joined.knots.iter().zip(&joined.multiplicities);
            let knots = runs.flat_map(|(knot, count)| std::iter::repeat_n(*knot, *count));
            let scaled = |&(row, factor): &(usize, f64)| given[row].map(|lane| lane * factor);
            let poles: Vec<_> = joined.poles.iter().map(scaled).collect();
            let rational = poles.iter().any(|pole| pole[3] != 1.0);
            let spline = HomogeneousSpline::new(spline.degree(), knots.collect(), poles, rational);
            Image::Spline(spline.ok()?)
        };
        Some(Self { range, image })
    }

    /// The parameters where a use of the edge with `sense` starts and ends.
    fn ends(&self, sense: Sense) -> [[f64; 2]; 2] {
        let [first, last] = match &self.image {
            Image::Line { start, rate } => {
                let length = self.range[1] - self.range[0];
                [
                    [start.u, start.v],
                    [
                        rate.u.mul_add(length, start.u),
                        rate.v.mul_add(length, start.v),
                    ],
                ]
            }
            Image::Spline(spline) => {
                let mut points = spline.points().map(|point| [point.x, point.y]);
                let first = points.next().unwrap_or_default();
                [first, points.next_back().unwrap_or(first)]
            }
        };
        match sense {
            Sense::Forward => [first, last],
            Sense::Reversed => [last, first],
        }
    }

    /// The smallest and the largest value of one coordinate.
    fn reach(&self, axis: usize) -> [f64; 2] {
        let ends = self.ends(Sense::Forward).map(|end| end[axis]);
        let mut reach = [ends[0].min(ends[1]), ends[0].max(ends[1])];
        let mut parts = match &self.image {
            Image::Line { .. } => Vec::new(),
            Image::Spline(spline) => vec![spline.clone()],
        };
        while let Some(part) = parts.pop() {
            let mut values = part.poles().iter().map(|pole| pole[axis] / pole[3]);
            let first = values.next().unwrap_or(ends[0]);
            let last = values.clone().next_back().unwrap_or(first);
            reach = [reach[0].min(first).min(last), reach[1].max(first).max(last)];
            let hull = values.fold([first; 2], |[low, high], value| {
                [low.min(value), high.max(value)]
            });
            let slack = EPS_REACH * hull[0].abs().max(hull[1].abs());
            if reach[0] - slack <= hull[0] && hull[1] <= reach[1] + slack {
                continue;
            }
            let [start, end] = part.domain();
            let middle = start.midpoint(end);
            let halves = [[start, middle], [middle, end]].map(|half| part.restricted(half, 0.0));
            match halves {
                [Ok(left), Ok(right)] => parts.extend([left, right]),
                _ => reach = [reach[0].min(hull[0]), reach[1].max(hull[1])],
            }
        }
        reach
    }

    /// Maps each coordinate `x` to `scale · x + offset`.
    fn map(&mut self, scale: [f64; 2], offset: [f64; 2]) {
        match &mut self.image {
            Image::Line { start, rate } => {
                *start = Point2::new(
                    scale[0].mul_add(start.u, offset[0]),
                    scale[1].mul_add(start.v, offset[1]),
                );
                *rate = Point2::new(scale[0] * rate.u, scale[1] * rate.v);
            }
            Image::Spline(spline) => {
                for pole in spline.poles_mut() {
                    for axis in 0..2 {
                        pole[axis] = scale[axis].mul_add(pole[axis], offset[axis] * pole[3]);
                    }
                }
            }
        }
    }

    /// The record of the curve. A line there has unit speed.
    fn text(&self) -> String {
        match &self.image {
            Image::Line { start, rate } if (rate.u.hypot(rate.v) - 1.0).abs() <= EPS_UNIT_SPEED => {
                format!(
                    "1 {:?} {:?} {:?} {:?}\n",
                    rate.u.mul_add(-self.range[0], start.u),
                    rate.v.mul_add(-self.range[0], start.v),
                    rate.u,
                    rate.v
                )
            }
            Image::Line { .. } => {
                let [first, last] = self.ends(Sense::Forward);
                let [from, to] = self.range;
                spline_text(
                    1,
                    [first, last].map(|end| end.to_vec()),
                    false,
                    &[from, to],
                    &[2, 2],
                )
            }
            Image::Spline(spline) => {
                let rational = spline.poles().iter().any(|pole| pole[3] != 1.0);
                let poles = spline.poles().iter().map(|[x, y, _, weight]| {
                    let mut pole = vec![x / weight, y / weight];
                    pole.extend(rational.then_some(*weight));
                    pole
                });
                let (knots, multiplicities) = knot_runs(spline.knots());
                spline_text(spline.degree(), poles, rational, &knots, &multiplicities)
            }
        }
    }
}

/// One use of an edge by a wire of a curved face.
pub(super) struct Use {
    pub(super) edge: usize,
    pub(super) sense: Sense,
    /// The vertices where the use starts and ends.
    pub(super) vertices: [usize; 2],
    pub(super) trim: Trim,
    /// Whether the loop states a pole after this use.
    pub(super) pole_after: bool,
}

/// The way around a loop. It ends `winding` further along the first parameter
/// than it starts.
struct Lap {
    uses: Vec<Use>,
    winding: f64,
}

impl Lap {
    fn shift(&mut self, by: [f64; 2]) {
        for use_ in &mut self.uses {
            use_.trim.map([1.0; 2], by);
        }
    }

    /// The parameters where the use at `position` starts.
    fn start(&self, position: usize) -> [f64; 2] {
        let use_ = &self.uses[position];
        use_.trim.ends(use_.sense)[0]
    }

    /// The same way, that starts with the use at `position`.
    fn rotate(&mut self, position: usize) {
        for use_ in &mut self.uses[..position] {
            use_.trim.map([1.0; 2], [self.winding, 0.0]);
        }
        self.uses.rotate_left(position);
    }
}

/// The surface of a curved face in its written form.
pub(super) struct Chart<'a> {
    pub(super) surface: &'a SolvedSurfaceGeometry,
    pub(super) reversed: bool,
}

impl Chart<'_> {
    fn form(&self) -> Option<RevolvedForm> {
        RevolvedForm::of(self.surface)
    }

    /// The factors from the parameters of the surface to those of the text: a
    /// cone counts the length of its generator there.
    fn written_scale(&self) -> [f64; 2] {
        match self.surface {
            SolvedSurfaceGeometry::Cone(cone) => [1.0, cone.half_angle().get().cos().recip()],
            _ => [1.0; 2],
        }
    }

    /// The second parameter of the pole on the side of larger values, or on the
    /// other side.
    fn pole(&self, upper: bool) -> Option<f64> {
        let form = self.form()?;
        match form.profile {
            RevolvedProfile::Circular { offset: 0.0, .. } => {
                Some(if upper { FRAC_PI_2 } else { -FRAC_PI_2 })
            }
            RevolvedProfile::Ruled { radius, slope, .. }
                if slope != 0.0 && (slope < 0.0) == upper =>
            {
                Some(-radius / slope)
            }
            _ => None,
        }
    }
}

struct Seam {
    edge: usize,
    /// The vertices at the lower and the upper end.
    vertices: [usize; 2],
    trim: Trim,
}

impl Seam {
    fn at(&self, u: f64, sense: Sense) -> Use {
        let mut trim = self.trim.clone();
        trim.map([1.0; 2], [u, 0.0]);
        let [low, high] = self.vertices;
        Use {
            edge: self.edge,
            sense,
            vertices: match sense {
                Sense::Forward => [low, high],
                Sense::Reversed => [high, low],
            },
            trim,
            pole_after: false,
        }
    }
}

impl Shapes<'_, '_, '_, '_> {
    /// The curve of `edge` that its use `coedge` states, or that follows from
    /// the curve of the edge, in the parameters of the written surface.
    pub(super) fn trim(
        &mut self,
        coedge: &Coedge,
        edge: &Edge,
        surface: &Surface,
        chart: Option<UnsignedChart>,
        range: Option<[f64; 2]>,
    ) -> Result<Option<Trim>, ResourceLimit> {
        let trim = match self.stated_trim(coedge, range)? {
            Some(trim) => Some(trim),
            None => self.computed_trim(edge, surface, range)?,
        };
        Ok(trim.map(|mut trim| {
            if let Some(chart) = chart {
                trim.map(chart.sign(), chart.offset());
            }
            trim
        }))
    }

    fn stated_trim(
        &mut self,
        coedge: &Coedge,
        range: Option<[f64; 2]>,
    ) -> Result<Option<Trim>, ResourceLimit> {
        let on_face = self.source.uses.face_pcurves(coedge);
        let [(place, pcurve)] = on_face[..] else {
            return Ok(None);
        };
        let use_ = &coedge.pcurves[place];
        let directed = match use_.parameter_range {
            Some(range) => Some(range),
            None => self.source.uses.directed_range(coedge, pcurve)?,
        };
        let along = directed
            .map(|range| reversed_if(coedge.sense, DirectedParameterRange::endpoints(range)))
            .or_else(|| pcurve.range_of(use_));
        let trim = along.filter(|[from, to]| from != to).and_then(|along| {
            let own = [along[0].min(along[1]), along[0].max(along[1])];
            Trim::stated(&pcurve.geometry, along, range.unwrap_or(own))
        });
        if trim.is_some() {
            self.held.push(pcurve.id.to_string());
        }
        Ok(trim)
    }

    fn computed_trim(
        &self,
        edge: &Edge,
        surface: &Surface,
        range: Option<[f64; 2]>,
    ) -> Result<Option<Trim>, ResourceLimit> {
        let Source {
            ir,
            index,
            admission,
            ..
        } = self.source;
        let curve = edge
            .curve()
            .and_then(|id| index.curves(id.as_str(), StandardIndex));
        let (Some(range), Some(curve), Some(form)) = (
            range,
            curve,
            surface.geometry.solved().and_then(RevolvedForm::of),
        ) else {
            return Ok(None);
        };
        let Some(solved) = curve.geometry.solved() else {
            return Ok(None);
        };
        let tolerance = edge.tolerance.unwrap_or(ir.tolerances.linear).get();
        let by_trace = || -> Result<Option<Trim>, ResourceLimit> {
            // The tolerance of an edge can cover a gap to the surface, which is no
            // room for its image.
            let gap = ir.tolerances.linear.get() / 2.0;
            let image = traced(*admission, form, solved, range, [gap, tolerance])?;
            Ok(image.and_then(|image| Trim::stated(&image, range, range)))
        };
        let Some(CurveImage {
            pcurve: PcurveGeometry::Line(line),
            ..
        }) = form.image(solved, range[0])
        else {
            return by_trace();
        };
        let image = ParameterLine::of(&line, range, range[0]);
        let [start, end] = image.ends(Sense::Forward);
        let within_poles = !matches!(form.profile, RevolvedProfile::Circular { offset: 0.0, .. })
            || start.v.abs().max(end.v.abs()) <= FRAC_PI_2 + EPS_ANGLE;
        let follows = within_poles
            && image.follows(
                *admission,
                index,
                &surface.geometry,
                &curve.geometry,
                tolerance,
            )?;
        if follows {
            return Ok(Some(Trim::line(range, start.into(), end.into())));
        }
        by_trace()
    }

    fn pole_use(&mut self, face: &str, vertex: usize, from: [f64; 2], to: [f64; 2]) -> Use {
        let length = (to[0] - from[0]).hypot(to[1] - from[1]);
        let tolerance = self.source.ir.tolerances.linear.get();
        Use {
            edge: self.add_edge(
                &format!("{face}:pole:{}", self.records.len()),
                format!("Ed\n{tolerance:?} 1 1 1\n"),
                [vertex; 2],
            ),
            sense: Sense::Forward,
            vertices: [vertex; 2],
            trim: Trim::line([0.0, length], from, to),
            pole_after: false,
        }
    }

    /// Puts `uses`, the ring of a loop, one behind the other in the parameters
    /// of the surface, with an edge along each pole between two of them.
    fn lap(&mut self, face: &str, chart: &Chart<'_>, uses: Vec<Use>) -> Lap {
        let mut walk = LoopWalk::on(chart.surface);
        let mut placed: Vec<Use> = Vec::with_capacity(uses.len());
        let mut first = None;
        let mut last: Option<(usize, [[f64; 2]; 2], bool)> = None;
        let at_pole = |shapes: &mut Self,
                       walk: &LoopWalk,
                       placed: &mut Vec<Use>,
                       (edge, before, stated): (usize, [[f64; 2]; 2], bool),
                       (next, vertex, ends): (usize, usize, [[f64; 2]; 2])| {
            let through = walk.through_pole(ends);
            if !(through || stated) {
                return None;
            }
            let mut to = ends[0];
            if chart.form().is_some() {
                let upper = before[0][1] < before[1][1];
                let (direction, mut amount) =
                    pole_travel(before[1][0], to[0], upper, chart.reversed);
                if amount < EPS_ANGLE || TAU - amount < EPS_ANGLE {
                    amount = if edge == next { TAU } else { 0.0 };
                }
                to[0] = direction.mul_add(amount, before[1][0]);
            }
            if to != before[1] {
                let along = shapes.pole_use(face, vertex, before[1], to);
                placed.push(along);
            }
            Some(to[0] - ends[0][0])
        };
        for mut use_ in uses {
            let ends = use_.trim.ends(use_.sense);
            let turn = last.and_then(|last| {
                let next = (use_.edge, use_.vertices[0], ends);
                at_pole(self, &walk, &mut placed, last, next)
            });
            let shift = turn.map_or_else(|| walk.joint(ends).shift, |turn| [turn, 0.0]);
            walk.advance(ends, shift);
            use_.trim.map([1.0; 2], shift);
            let ends = use_.trim.ends(use_.sense);
            first.get_or_insert((use_.edge, use_.vertices[0], ends));
            last = Some((use_.edge, ends, use_.pole_after));
            placed.push(use_);
        }
        let winding = match first.zip(last) {
            Some((first, last)) => at_pole(self, &walk, &mut placed, last, first)
                .unwrap_or_else(|| walk.closing().map_or(0.0, |joint| joint.shift[0])),
            None => 0.0,
        };
        Lap {
            uses: placed,
            winding,
        }
    }

    /// The edge along the meridian at the angle `u` between two heights.
    fn seam(
        &mut self,
        face: &str,
        form: &RevolvedForm,
        u: f64,
        [low, high]: [(f64, usize); 2],
    ) -> Seam {
        let (sine, cosine) = u.sin_cos();
        let radial = form.x.scale(cosine) + form.y.scale(sine);
        let point = |v: f64| -> Point3 {
            form.origin + radial.scale(form.radius_at(v)) + form.z.scale(form.height_at(v))
        };
        let (text, range) = match form.profile {
            RevolvedProfile::Ruled { .. } => {
                let (from, to) = (point(low.0), point(high.0));
                let length = from.distance(to);
                let along = to.vector_from(from).scale(length.recip());
                (
                    format!(
                        "1 {:?} {:?} {:?} {:?} {:?} {:?}\n",
                        from.x, from.y, from.z, along.x, along.y, along.z
                    ),
                    [0.0, length],
                )
            }
            RevolvedProfile::Circular { offset, radius } => {
                let center = form.origin + radial.scale(offset);
                let axis = radial.cross(form.z);
                (
                    format!(
                        "2 {} {radius:?}\n",
                        axes_text(center, [axis, radial, form.z])
                    ),
                    [low.0, high.0],
                )
            }
        };
        self.curves.push(text);
        let vertices = [low.1, high.1];
        let tolerance = self.source.ir.tolerances.linear.get();
        let edge = self.add_edge(
            &format!("{face}:seam:{}", self.records.len()),
            format!(
                "Ed\n{tolerance:?} 1 1 0\n1 {} 0 {:?} {:?}\n",
                self.curves.len(),
                range[0],
                range[1]
            ),
            vertices,
        );
        Seam {
            edge,
            vertices,
            trim: Trim::line(range, [0.0, low.0], [0.0, high.0]),
        }
    }

    /// One loop out of `around`, the loops that go around the surface: one, and
    /// the face ends at a pole, or two. `None` where the face has no such ends
    /// or no two vertices lie on one meridian.
    fn seamed(
        &mut self,
        face: &str,
        chart: &Chart<'_>,
        around: &mut [Lap],
        pole: Option<usize>,
    ) -> Option<Lap> {
        let form = chart.form()?;
        let (lap, other) = around.split_first_mut()?;
        let upward = (lap.winding > 0.0) != chart.reversed;
        let (u, near, far) = if let Some(other) = other.first_mut() {
            if (other.winding > 0.0) == (lap.winding > 0.0) {
                return None;
            }
            let tolerance = self.source.ir.tolerances.linear.get();
            let (at, across) = (0..lap.uses.len())
                .flat_map(|at| (0..other.uses.len()).map(move |across| (at, across)))
                .find(|&(at, across)| {
                    let (from, to) = (lap.start(at), other.start(across));
                    let gap = from[0] - to[0];
                    let reach =
                        f64::max(form.radius_at(from[1]).abs(), form.radius_at(to[1]).abs());
                    (gap - whole_periods(gap, TAU)).abs() * reach <= tolerance
                })?;
            lap.rotate(at);
            other.rotate(across);
            let (from, to) = (lap.start(0), other.start(0));
            let turns = chart.surface.parameter_periods()[1].map_or(0.0, |period| {
                let turns = (from[1] - to[1]) / period;
                period * if upward { turns.ceil() } else { turns.floor() }
            });
            let v = to[1] + turns;
            if (v > from[1]) != upward || v == from[1] {
                return None;
            }
            other.shift([whole_periods(from[0] + lap.winding - to[0], TAU), turns]);
            let far = other.uses[0].vertices[0];
            (from[0], (from[1], lap.uses[0].vertices[0]), (v, far))
        } else {
            let at = lap.start(0);
            let v = chart.pole(upward)?;
            if (v > at[1]) != upward || v == at[1] {
                return None;
            }
            let far = pole.unwrap_or_else(|| {
                let tip = form.origin + form.z.scale(form.height_at(v));
                self.add_vertex(&format!("{face}:pole"), tip, None)
            });
            (at[0], (at[1], lap.uses[0].vertices[0]), (v, far))
        };
        let (ends, away, back) = if upward {
            ([near, far], Sense::Forward, Sense::Reversed)
        } else {
            ([far, near], Sense::Reversed, Sense::Forward)
        };
        let seam = self.seam(face, &form, u, ends);
        let turned = u + lap.winding;
        let mut uses = std::mem::take(&mut lap.uses);
        uses.push(seam.at(turned, away));
        match other.first_mut() {
            Some(other) => uses.append(&mut other.uses),
            None => uses.push(self.pole_use(face, far.1, [turned, far.0], [u, far.0])),
        }
        uses.push(seam.at(u, back));
        Some(Lap { uses, winding: 0.0 })
    }

    /// The wires of a curved face from the rings of its loops and the poles
    /// that its other loops state, one record of uses for each wire. The second
    /// value tells whether the wires close in the parameters of the surface.
    pub(super) fn trimmed_wires(
        &mut self,
        face: &str,
        chart: &Chart<'_>,
        rings: Vec<Vec<Use>>,
        poles: &[usize],
    ) -> Result<(Vec<Vec<Use>>, bool), CodecError> {
        let laps = rings.into_iter().map(|ring| self.lap(face, chart, ring));
        let (mut around, mut laps): (Vec<_>, Vec<_>) = laps
            .collect::<Vec<_>>()
            .into_iter()
            .partition(|lap| lap.winding != 0.0);
        let mut closed = around.is_empty() && poles.is_empty();
        if let (1..=2, true) = (around.len(), around.len() + poles.len() <= 2) {
            if let Some(lap) = self.seamed(face, chart, &mut around, poles.first().copied()) {
                around.clear();
                laps.insert(0, lap);
                closed = true;
            }
        }
        if !closed && !poles.is_empty() {
            return Err(unsupported("pole outside the boundary of its face"));
        }
        laps.append(&mut around);
        let periods = chart.surface.periodic_domains();
        let mut middles = [None; 2];
        for lap in &mut laps {
            let shift = std::array::from_fn(|axis| {
                let Some([start, end]) = periods[axis] else {
                    return 0.0;
                };
                let period = end - start;
                let [low, high] = reach(&lap.uses, axis);
                let shift = match middles[axis] {
                    Some(middle) => whole_periods(middle - low.midpoint(high), period),
                    None => -((low - start) / period + EPS_ANGLE).floor() * period,
                };
                middles[axis].get_or_insert(low.midpoint(high) + shift);
                shift
            });
            lap.shift(shift);
        }
        Ok((laps.into_iter().map(|lap| lap.uses).collect(), closed))
    }

    /// Adds the curves of `wires` on the last surface to their edges.
    pub(super) fn state_trims(&mut self, chart: &Chart<'_>, wire: Sense, wires: Vec<Vec<Use>>) {
        let surface = self.surfaces.len();
        let mut uses = wires.into_iter().flatten().collect::<Vec<_>>();
        // The first curve of a seam is that of its forward use.
        uses.sort_by_key(|use_| (use_.edge, use_.sense != wire));
        for pair in uses.chunk_by_mut(|left, right| left.edge == right.edge) {
            let mut curves = Vec::new();
            for use_ in &mut *pair {
                use_.trim.map(chart.written_scale(), [0.0; 2]);
                let text = use_.trim.text();
                if curves.last() != Some(&text) && curves.len() < 2 {
                    curves.push(text);
                }
            }
            let [from, to] = pair[0].trim.range;
            let first = self.curve2ds.len() + 1;
            let text = match curves.len() {
                1 => format!("2 {first} {surface} 0 {from:?} {to:?}\n"),
                _ => format!("3 {first} {} CN {surface} 0 {from:?} {to:?}\n", first + 1),
            };
            self.curve2ds.append(&mut curves);
            self.records[pair[0].edge].data.push_str(&text);
        }
    }
}

/// The smallest and the largest value that the curves of `uses` have in one
/// parameter.
pub(super) fn reach<'u>(uses: impl IntoIterator<Item = &'u Use>, axis: usize) -> [f64; 2] {
    let reaches = uses.into_iter().map(|use_| use_.trim.reach(axis));
    reaches.fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], reach| {
        [low.min(reach[0]), high.max(reach[1])]
    })
}
