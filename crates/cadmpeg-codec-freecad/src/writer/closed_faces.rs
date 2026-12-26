// SPDX-License-Identifier: Apache-2.0
//! Faces closed the way the kernel of `FreeCAD` closes them.
//!
//! The kernel bounds a face by wires that close in the parameters of its
//! surface. A band between two rings needs a seam between them, a cap a seam to
//! its pole, a whole sphere or torus the sides of its parameter rectangle, and
//! a wire that passes a pole an edge without length there. Many formats state
//! none of these.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::analytic_surface_parameters_solved;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PointId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

/// Samples of one edge.
const SAMPLES: u32 = 32;
/// Positions tried for a seam that no vertex offers.
const POSITIONS: u32 = 24;
const EPS_ANGLE: f64 = 1e-7;
const EPS_POLE: f64 = 1e-6;
const EPS_TURN: f64 = 1e-3;
const BISECTIONS: u32 = 60;

type Uv = [f64; 2];

/// `ir` with every face on a cylinder, a cone, a sphere or a torus closed in
/// its parameters, and a vertex on every closed edge that has none. A face
/// whose boundary this cannot read stays as it is. Every edge gets its
/// interval, and the second result names those that state none.
pub(super) fn closed(ir: &CadIr) -> (Cow<'_, CadIr>, BTreeSet<String>) {
    let revolved = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| surface.geometry.solved())
        .any(|solved| RevolvedForm::of(solved).is_some());
    if !revolved && ir.geometry.edges.iter().all(|edge| edge.ends.is_some()) {
        return (Cow::Borrowed(ir), BTreeSet::new());
    }
    let mut model = Model::new(ir.clone());
    model.make_unsigned();
    let mut assumed = BTreeSet::new();
    for edge in 0..model.ir.geometry.edges.len() {
        model.anchor(edge);
        if model.bound(edge).is_some() {
            assumed.insert(model.ir.geometry.edges[edge].id.as_str().to_owned());
        }
    }
    for face in 0..model.ir.geometry.faces.len() {
        model.close(face);
    }
    let dropped = model.dropped;
    let mut ir = model.ir;
    ir.geometry
        .loops
        .retain(|boundary| !dropped.contains(boundary.id.as_str()));
    (Cow::Owned(ir), assumed)
}

fn point_of(geometry: &SolvedCurveGeometry, t: f64) -> Option<Point3> {
    match finite_or_refusal(curve_point_solved(
        EvaluationAdmission::Standard,
        geometry,
        t,
    )) {
        Ok(point) => point.map(FinitePoint3::get),
        Err(_limit) => None,
    }
}

/// `angle` less the whole turns that bring it nearest to zero.
fn wrapped(angle: f64) -> f64 {
    angle - TAU * (angle / TAU).round()
}

fn along(from: Point3, direction: Vector3, length: f64) -> Point3 {
    Point3::new(
        direction.x.mul_add(length, from.x),
        direction.y.mul_add(length, from.y),
        direction.z.mul_add(length, from.z),
    )
}

/// The surface of a face with its parameters.
struct Chart<'a> {
    surface: &'a SolvedSurfaceGeometry,
    form: RevolvedForm,
}

impl Chart<'_> {
    const fn is_circular(&self) -> bool {
        matches!(self.form.profile, RevolvedProfile::Circular { .. })
    }

    fn is_torus(&self) -> bool {
        matches!(self.surface, SolvedSurfaceGeometry::Torus(_))
    }

    fn scale(&self) -> f64 {
        match self.form.profile {
            RevolvedProfile::Ruled { radius, .. } => radius.abs().max(1.0),
            RevolvedProfile::Circular { offset, radius } => offset.abs().max(radius.abs()),
        }
    }

    fn at_pole(&self, v: f64) -> bool {
        !matches!(self.form.profile, RevolvedProfile::Ruled { slope: 0.0, .. })
            && self.form.radius_at(v).abs() <= EPS_POLE * self.scale()
    }

    /// The second parameter of the pole on the side `up` of `v`.
    fn pole(&self, v: f64, up: bool) -> Option<f64> {
        let pole = match self.form.profile {
            RevolvedProfile::Ruled { slope: 0.0, .. } => return None,
            RevolvedProfile::Ruled { radius, slope, .. } => -radius / slope,
            RevolvedProfile::Circular { offset: 0.0, .. } if up => FRAC_PI_2,
            RevolvedProfile::Circular { offset: 0.0, .. } => -FRAC_PI_2,
            RevolvedProfile::Circular { .. } => return None,
        };
        ((pole > v) == up).then_some(pole)
    }

    fn radial(&self, u: f64) -> Vector3 {
        let (sin, cos) = u.sin_cos();
        let (x, y) = (self.form.x, self.form.y);
        Vector3::new(
            x.x.mul_add(cos, y.x * sin),
            x.y.mul_add(cos, y.y * sin),
            x.z.mul_add(cos, y.z * sin),
        )
    }

    fn point(&self, [u, v]: Uv) -> Point3 {
        let ring = along(self.form.origin, self.radial(u), self.form.radius_at(v));
        along(ring, self.form.z, self.form.height_at(v))
    }

    /// The parameters of `point`. The angle at a pole is absent.
    fn parameters(&self, point: Point3) -> (Option<f64>, Option<f64>) {
        match analytic_surface_parameters_solved(self.surface, point) {
            Some(uv) if self.at_pole(uv.get().v) => (None, Some(uv.get().v)),
            Some(uv) => (Some(uv.get().u), Some(uv.get().v)),
            None => match self.form.profile {
                RevolvedProfile::Ruled { radius, slope, .. } if slope != 0.0 => {
                    (None, Some(-radius / slope))
                }
                _ => (None, None),
            },
        }
    }

    /// The line at a constant parameter `at` of `axis` over `range` of the
    /// other parameter, on a carrier whose parameter is that parameter, or the
    /// length on a ruled surface.
    fn iso(&self, axis: usize, at: f64, range: Uv) -> Option<(SolvedCurveGeometry, Uv)> {
        if range[1] <= range[0] {
            return None;
        }
        if axis == 1 {
            let center = along(self.form.origin, self.form.z, self.form.height_at(at));
            let circle =
                CircleCurve::try_new(center, self.form.z, self.form.x, self.form.radius_at(at));
            return Some((SolvedCurveGeometry::Circle(circle.ok()?), range));
        }
        match self.form.profile {
            RevolvedProfile::Ruled { .. } => {
                let (from, to) = (self.point([at, range[0]]), self.point([at, range[1]]));
                let chord = to.vector_from(from);
                let length = chord.norm();
                if length <= EPS_POLE {
                    return None;
                }
                let direction = Vector3::new(chord.x / length, chord.y / length, chord.z / length);
                let line = LineCurve::try_new(from, direction).ok()?;
                Some((SolvedCurveGeometry::Line(line), [0.0, length]))
            }
            RevolvedProfile::Circular { offset, radius } => {
                let radial = self.radial(at);
                let center = along(self.form.origin, radial, offset);
                let circle =
                    CircleCurve::try_new(center, radial.cross(self.form.z), radial, radius);
                Some((SolvedCurveGeometry::Circle(circle.ok()?), range))
            }
        }
    }
}

struct Sample {
    uv: Uv,
    /// The place of the coedge in its ring.
    at: usize,
    t: f64,
    pole: bool,
}

/// The samples of a ring, continuous in the parameters.
struct Walk {
    boundary: usize,
    samples: Vec<Sample>,
    turns: [f64; 2],
    /// The places of the coedges after which the ring passes a pole.
    poles: Vec<usize>,
    touches_pole: bool,
}

impl Walk {
    fn area(&self) -> f64 {
        let mut sum = 0.0;
        for (k, a) in self.samples.iter().enumerate() {
            let b = &self.samples[(k + 1) % self.samples.len()];
            sum += a.uv[0].mul_add(b.uv[1], -(b.uv[0] * a.uv[1]));
        }
        sum / 2.0
    }
}

/// A place where a ring meets a line of constant parameter.
struct Crossing {
    at: usize,
    t: f64,
    uv: Uv,
}

struct Model {
    ir: CadIr,
    surfaces: BTreeMap<String, usize>,
    curves: BTreeMap<String, usize>,
    points: BTreeMap<String, usize>,
    vertices: BTreeMap<String, usize>,
    edges: BTreeMap<String, usize>,
    coedges: BTreeMap<String, usize>,
    loops: BTreeMap<String, usize>,
    uses: BTreeMap<String, Vec<usize>>,
    dropped: BTreeSet<String>,
}

fn places<'a>(ids: impl Iterator<Item = &'a str>) -> BTreeMap<String, usize> {
    ids.enumerate().map(|(i, id)| (id.to_owned(), i)).collect()
}

impl Model {
    fn new(ir: CadIr) -> Self {
        let geometry = &ir.geometry;
        let mut uses = BTreeMap::<_, Vec<_>>::new();
        for (i, coedge) in geometry.coedges.iter().enumerate() {
            uses.entry(coedge.edge.as_str().to_owned())
                .or_default()
                .push(i);
        }
        Self {
            surfaces: places(geometry.surfaces.iter().map(|item| item.id.as_str())),
            curves: places(geometry.curves.iter().map(|item| item.id.as_str())),
            points: places(geometry.points.iter().map(|item| item.id.as_str())),
            vertices: places(geometry.vertices.iter().map(|item| item.id.as_str())),
            edges: places(geometry.edges.iter().map(|item| item.id.as_str())),
            coedges: places(geometry.coedges.iter().map(|item| item.id.as_str())),
            loops: places(geometry.loops.iter().map(|item| item.id.as_str())),
            uses,
            dropped: BTreeSet::new(),
            ir,
        }
    }

    /// Replaces each surface with a negative number by the positive one with
    /// the same points. The faces keep their outsides.
    fn make_unsigned(&mut self) {
        let mut mirrored = BTreeMap::new();
        for surface in &mut self.ir.geometry.surfaces {
            let Some((positive, Some(chart))) = surface
                .geometry
                .solved()
                .map(|solved| (solved.unsigned().0.into_owned(), solved.unsigned().1))
            else {
                continue;
            };
            mirrored.insert(surface.id.clone(), chart.reverses_normal());
            surface.geometry = SurfaceGeometry::Solved(positive);
        }
        let mut loops = BTreeSet::new();
        for face in &mut self.ir.geometry.faces {
            let Some(reversed) = mirrored.get(&face.surface) else {
                continue;
            };
            if *reversed {
                face.sense = face.sense.reversed();
            }
            loops.extend(face.loops.stated().cloned());
        }
        for coedge in &mut self.ir.geometry.coedges {
            if loops.contains(&coedge.owner_loop) {
                coedge.pcurves.clear();
            }
        }
    }

    /// Splits the edges of a ring that pass a pole.
    fn split_at_poles(&mut self, chart: &Chart<'_>, boundary: usize) -> Option<()> {
        for id in self.ring(boundary).to_vec() {
            // An edge can pass both poles.
            for _ in 0..2 {
                let coedge = self.coedge(&id)?;
                let place = *self.edges.get(coedge.edge.as_str())?;
                let edge = &self.ir.geometry.edges[place];
                if self.is_degenerate(edge) {
                    break;
                }
                let Some(t) = self.pole_inside(chart, edge) else {
                    break;
                };
                self.split(place, t)?;
            }
        }
        Some(())
    }

    /// The first parameter inside `edge` where it passes a pole.
    fn pole_inside(&self, chart: &Chart<'_>, edge: &Edge) -> Option<f64> {
        let geometry = self.curve(edge)?;
        let [start, end] = self.range(edge)?;
        let step = (end - start) / f64::from(SAMPLES);
        let away = |t: f64| {
            let (_, v) = chart.parameters(point_of(geometry, t)?);
            Some(chart.form.radius_at(v?).abs())
        };
        for k in 1..SAMPLES {
            let middle = step.mul_add(f64::from(k), start);
            let (before, here, after) = (away(middle - step)?, away(middle)?, away(middle + step)?);
            if here > before || here > after {
                continue;
            }
            let (mut low, mut high) = (middle - step, middle + step);
            for _ in 0..BISECTIONS {
                let third = (high - low) / 3.0;
                if away(low + third)? <= away(high - third)? {
                    high -= third;
                } else {
                    low += third;
                }
            }
            let t = f64::midpoint(low, high);
            if away(t)? <= EPS_POLE * chart.scale()
                && t - start > step * EPS_TURN
                && end - t > step * EPS_TURN
            {
                return Some(t);
            }
        }
        None
    }

    /// A new identity of `kind` made from `id`.
    fn derived(&self, id: &str, kind: &str, suffix: &str) -> Option<String> {
        let (head, key) = id.split_once('#')?;
        let (scope, _) = head.rsplit_once(':')?;
        let taken = |id: &str| {
            [
                &self.curves,
                &self.points,
                &self.vertices,
                &self.edges,
                &self.coedges,
                &self.loops,
            ]
            .iter()
            .any(|places| places.contains_key(id))
        };
        (0..1000_u32)
            .map(|n| match n {
                0 => format!("{scope}:{kind}#{key}.{suffix}"),
                n => format!("{scope}:{kind}#{key}.{suffix}-{n}"),
            })
            .find(|id| !taken(id))
    }

    fn position(&self, vertex: &VertexId) -> Option<Point3> {
        let vertex = &self.ir.geometry.vertices[*self.vertices.get(vertex.as_str())?];
        let point = &self.ir.geometry.points[*self.points.get(vertex.point.as_str())?];
        Some(point.position().get())
    }

    fn curve(&self, edge: &Edge) -> Option<&SolvedCurveGeometry> {
        let curve = self.curves.get(edge.curve()?.as_str())?;
        self.ir.geometry.curves[*curve].geometry.solved()
    }

    fn is_degenerate(&self, edge: &Edge) -> bool {
        edge.curve().is_none()
            || matches!(self.curve(edge), Some(SolvedCurveGeometry::Degenerate(_)))
    }

    fn range(&self, edge: &Edge) -> Option<Uv> {
        if let Some(range) = edge.param_range() {
            return Some(range.get());
        }
        let geometry = self.curve(edge)?;
        let Some(ends) = &edge.ends else {
            return matches!(
                geometry,
                SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)
            )
            .then_some([0.0, TAU]);
        };
        let tolerance = edge
            .tolerance
            .unwrap_or(self.ir.tolerances.linear)
            .get()
            .max(EPS_POLE);
        super::topology::interval_from_ends(
            geometry,
            self.position(&ends.start)?,
            self.position(&ends.end)?,
            tolerance,
        )
    }

    fn add_vertex(&mut self, origin: &str, suffix: &str, position: Point3) -> Option<VertexId> {
        let point = PointId::try_from(self.derived(origin, "point", suffix)?).ok()?;
        let id = VertexId::try_from(self.derived(origin, "vertex", suffix)?).ok()?;
        let geometry = &mut self.ir.geometry;
        self.points
            .insert(point.as_str().to_owned(), geometry.points.len());
        self.vertices
            .insert(id.as_str().to_owned(), geometry.vertices.len());
        geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(position)?,
            None,
        ));
        geometry.vertices.push(Vertex {
            id: id.clone(),
            point,
            tolerance: None,
        });
        Some(id)
    }

    /// Gives the closed edge at `at` a vertex where it has none.
    fn anchor(&mut self, at: usize) -> Option<()> {
        let edge = &self.ir.geometry.edges[at];
        if edge.ends.is_some() {
            return None;
        }
        let range = self.range(edge)?;
        let geometry = self.curve(edge)?;
        let start = point_of(geometry, range[0])?;
        let end = point_of(geometry, range[1])?;
        if start.vector_from(end).norm() > EPS_POLE.max(self.ir.tolerances.linear.get()) {
            return None;
        }
        let id = edge.id.as_str().to_owned();
        let carrier = EdgeCarrier::new(edge.curve().cloned(), Some(range)).ok()?;
        let vertex = self.add_vertex(&id, "start", start)?;
        let edge = &mut self.ir.geometry.edges[at];
        edge.carrier = carrier;
        edge.ends = Some(EdgeEnds::new(vertex.clone(), vertex));
        Some(())
    }

    /// States the interval of an edge between two vertices that states none.
    fn bound(&mut self, at: usize) -> Option<()> {
        let edge = &self.ir.geometry.edges[at];
        if edge.param_range().is_some() || edge.ends.is_none() || self.is_degenerate(edge) {
            return None;
        }
        let range = self.range(edge)?;
        let carrier = EdgeCarrier::new(edge.curve().cloned(), Some(range)).ok()?;
        self.ir.geometry.edges[at].carrier = carrier;
        Some(())
    }

    fn ring(&self, boundary: usize) -> &[CoedgeId] {
        self.ir.geometry.loops[boundary].coedges()
    }

    fn coedge(&self, id: &CoedgeId) -> Option<&Coedge> {
        Some(&self.ir.geometry.coedges[*self.coedges.get(id.as_str())?])
    }

    fn edge_of(&self, coedge: &Coedge) -> Option<&Edge> {
        Some(&self.ir.geometry.edges[*self.edges.get(coedge.edge.as_str())?])
    }

    fn walk(&self, chart: &Chart<'_>, boundary: usize) -> Option<Walk> {
        let ring = self.ring(boundary);
        let mut samples: Vec<Sample> = Vec::new();
        let mut ends = Vec::with_capacity(ring.len());
        let mut last: [Option<f64>; 2] = [None, None];
        let mut has_degenerate = false;
        for (at, id) in ring.iter().enumerate() {
            let coedge = self.coedge(id)?;
            let edge = self.edge_of(coedge)?;
            if coedge.use_curve.is_some() {
                return None;
            }
            if self.is_degenerate(edge) {
                has_degenerate = true;
                ends.push(None);
                continue;
            }
            let geometry = self.curve(edge)?;
            let [start, end] = self.range(edge)?;
            let first = samples.len();
            for step in 0..=SAMPLES {
                let fraction = f64::from(match coedge.sense {
                    Sense::Forward => step,
                    Sense::Reversed => SAMPLES - step,
                }) / f64::from(SAMPLES);
                let t = (end - start).mul_add(fraction, start);
                let (u, v) = chart.parameters(point_of(geometry, t)?);
                let mut v = v?;
                if chart.is_torus() {
                    if let Some(near) = last[1] {
                        v = near + wrapped(v - near);
                    }
                }
                last[1] = Some(v);
                let turned = u.map(|u| last[0].map_or(u, |near| near + wrapped(u - near)));
                if turned.is_some() && last[0].is_none() {
                    for sample in &mut samples {
                        sample.uv[0] = turned.unwrap_or_default();
                    }
                }
                last[0] = turned.or(last[0]);
                if chart.form.radius_at(v) < -EPS_POLE * chart.scale() {
                    return None;
                }
                samples.push(Sample {
                    uv: [last[0].unwrap_or_default(), v],
                    at,
                    t,
                    pole: u.is_none(),
                });
            }
            ends.push(Some((first, samples.len() - 1)));
        }
        let (first, end) = (samples.first()?.uv, samples.last()?.uv);
        let mut poles = Vec::new();
        for (at, here) in ends.iter().enumerate() {
            if let (Some((_, stop)), Some((next, _))) = (here, ends[(at + 1) % ends.len()]) {
                if samples[*stop].pole && samples[next].pole {
                    poles.push(at);
                }
            }
        }
        let touches_pole = has_degenerate || samples.iter().any(|sample| sample.pole);
        let turns = if touches_pole {
            [0.0, 0.0]
        } else {
            let gap = [end[0] - first[0], end[1] - first[1]];
            let turns = [(gap[0] / TAU).round(), {
                if chart.is_torus() {
                    (gap[1] / TAU).round()
                } else {
                    0.0
                }
            }];
            if (0..2).any(|axis| (TAU.mul_add(-turns[axis], gap[axis])).abs() > EPS_TURN) {
                return None;
            }
            turns
        };
        Some(Walk {
            boundary,
            samples,
            turns,
            poles,
            touches_pole,
        })
    }

    /// Where `walk` meets the line at `place` of `axis`.
    fn crossings(
        &self,
        chart: &Chart<'_>,
        walk: &Walk,
        axis: usize,
        place: f64,
    ) -> Option<Vec<Crossing>> {
        let mut found: Vec<Crossing> = Vec::new();
        let off = |sample: &Sample| wrapped(sample.uv[axis] - place);
        for (k, sample) in walk.samples.iter().enumerate() {
            let here = off(sample);
            if here.abs() <= EPS_ANGLE {
                let same = |other: &Crossing| {
                    wrapped(other.uv[1 - axis] - sample.uv[1 - axis]).abs() <= EPS_ANGLE
                };
                if !found.iter().any(same) {
                    found.push(Crossing {
                        at: sample.at,
                        t: sample.t,
                        uv: sample.uv,
                    });
                }
                continue;
            }
            let Some(before) = k.checked_sub(1).map(|k| &walk.samples[k]) else {
                continue;
            };
            let there = off(before);
            if before.at != sample.at
                || there.abs() <= EPS_ANGLE
                || there * here > 0.0
                || (there - here).abs() > PI
            {
                continue;
            }
            let geometry =
                self.curve(self.edge_of(self.coedge(&self.ring(walk.boundary)[sample.at])?)?)?;
            let (mut low, mut high) = (before.t, sample.t);
            let mut uv = sample.uv;
            for _ in 0..BISECTIONS {
                let middle = f64::midpoint(low, high);
                let (u, v) = chart.parameters(point_of(geometry, middle)?);
                uv = [u?, v?];
                if wrapped(uv[axis] - place) * there > 0.0 {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            found.push(Crossing {
                at: sample.at,
                t: high,
                uv,
            });
        }
        Some(found)
    }

    /// Splits the edge at `at` at the parameter `t`, in every ring that uses
    /// it, and returns the new vertex.
    fn split(&mut self, at: usize, t: f64) -> Option<VertexId> {
        let edge = self.ir.geometry.edges[at].clone();
        let [start, end] = self.range(&edge)?;
        let position = point_of(self.curve(&edge)?, t)?;
        let ends = edge.ends.clone()?;
        let id = edge.id.as_str().to_owned();
        let second = EdgeId::try_from(self.derived(&id, "edge", "rest")?).ok()?;
        let carriers = [
            EdgeCarrier::new(edge.curve().cloned(), Some([start, t])).ok()?,
            EdgeCarrier::new(edge.curve().cloned(), Some([t, end])).ok()?,
        ];
        let vertex = self.add_vertex(&id, "split", position)?;
        let [first, rest] = carriers;
        self.edges
            .insert(second.as_str().to_owned(), self.ir.geometry.edges.len());
        self.ir.geometry.edges.push(Edge {
            id: second.clone(),
            carrier: rest,
            ends: Some(EdgeEnds::new(vertex.clone(), ends.end)),
            tolerance: edge.tolerance,
        });
        self.ir.geometry.edges[at].carrier = first;
        self.ir.geometry.edges[at].ends = Some(EdgeEnds::new(ends.start, vertex.clone()));
        let uses = self.uses.get(&id).cloned().unwrap_or_default();
        let mut twins = Vec::with_capacity(uses.len());
        for used in uses {
            let mut twin = self.ir.geometry.coedges[used].clone();
            twin.id = CoedgeId::try_from(self.derived(twin.id.as_str(), "coedge", "rest")?).ok()?;
            twin.edge = second.clone();
            twin.pcurves.clear();
            let coedge = &mut self.ir.geometry.coedges[used];
            coedge.pcurves.clear();
            let after = coedge.id.clone();
            let forward = coedge.sense == Sense::Forward;
            let owner = *self.loops.get(coedge.owner_loop.as_str())?;
            let mut ring = self.ring(owner).to_vec();
            let place = ring.iter().position(|id| *id == after)?;
            ring.insert(place + usize::from(forward), twin.id.clone());
            self.set_ring(owner, ring)?;
            twins.push(self.add_coedge(twin));
        }
        for (k, twin) in twins.iter().enumerate() {
            let next = self.ir.geometry.coedges[twins[(k + 1) % twins.len()]]
                .id
                .clone();
            self.ir.geometry.coedges[*twin].radial_next = next;
        }
        Some(vertex)
    }

    fn add_coedge(&mut self, coedge: Coedge) -> usize {
        let place = self.ir.geometry.coedges.len();
        self.coedges.insert(coedge.id.as_str().to_owned(), place);
        self.uses
            .entry(coedge.edge.as_str().to_owned())
            .or_default()
            .push(place);
        self.ir.geometry.coedges.push(coedge);
        place
    }

    /// Sets the coedges of a loop. The pole occurrences that it states end:
    /// an edge without length stands for each.
    fn set_ring(&mut self, boundary: usize, coedges: Vec<CoedgeId>) -> Option<()> {
        let uses = match &self.ir.geometry.loops[boundary].boundary {
            LoopBoundary::Ring(ring) => ring.vertex_uses().to_vec(),
            LoopBoundary::Vertex { .. } => Vec::new(),
        };
        self.ir.geometry.loops[boundary].boundary =
            LoopBoundary::Ring(LoopRing::new(coedges, uses).ok()?);
        Some(())
    }

    /// The vertex at `crossing`, with the coedge that starts there.
    fn vertex_at(&mut self, walk: &Walk, crossing: &Crossing) -> Option<(VertexId, CoedgeId)> {
        let ring = self.ring(walk.boundary).to_vec();
        let id = ring[crossing.at].clone();
        let coedge = self.coedge(&id)?.clone();
        let place = *self.edges.get(coedge.edge.as_str())?;
        let edge = self.ir.geometry.edges[place].clone();
        let [start, end] = self.range(&edge)?;
        let near = (end - start).abs() * EPS_ANGLE;
        let ends = edge.ends?;
        let along = coedge.sense == Sense::Forward;
        let next = || ring[(crossing.at + 1) % ring.len()].clone();
        if (crossing.t - start).abs() <= near {
            return Some((ends.start, if along { id } else { next() }));
        }
        if (crossing.t - end).abs() <= near {
            return Some((ends.end, if along { next() } else { id }));
        }
        let vertex = self.split(place, crossing.t)?;
        let ring = self.ring(walk.boundary);
        let at = ring.iter().position(|other| *other == id)?;
        // The first part comes first along the edge, last against it.
        let starts = if along {
            &ring[(at + 1) % ring.len()]
        } else {
            &id
        };
        Some((vertex, starts.clone()))
    }

    /// The coedges of the loop at `boundary` from `first` on.
    fn ring_from(&self, boundary: usize, first: &CoedgeId) -> Option<Vec<CoedgeId>> {
        let mut ring = self.ring(boundary).to_vec();
        let at = ring.iter().position(|id| id == first)?;
        ring.rotate_left(at);
        Some(ring)
    }

    fn add_edge(
        &mut self,
        origin: &str,
        name: &str,
        (geometry, range): (SolvedCurveGeometry, Uv),
        ends: [VertexId; 2],
        owner: &LoopId,
    ) -> Option<[CoedgeId; 2]> {
        let curve = CurveId::try_from(self.derived(origin, "curve", name)?).ok()?;
        let edge = EdgeId::try_from(self.derived(origin, "edge", name)?).ok()?;
        let carrier = EdgeCarrier::new(Some(curve.clone()), Some(range)).ok()?;
        let forward =
            CoedgeId::try_from(self.derived(origin, "coedge", &format!("{name}-forward"))?).ok()?;
        let reversed =
            CoedgeId::try_from(self.derived(origin, "coedge", &format!("{name}-reversed"))?)
                .ok()?;
        self.curves
            .insert(curve.as_str().to_owned(), self.ir.geometry.curves.len());
        self.ir.geometry.curves.push(Curve {
            id: curve,
            geometry: CurveGeometry::Solved(geometry),
            parameter_range: None,
            source_object: None,
        });
        self.edges
            .insert(edge.as_str().to_owned(), self.ir.geometry.edges.len());
        let [start, end] = ends;
        self.ir.geometry.edges.push(Edge {
            id: edge.clone(),
            carrier,
            ends: Some(EdgeEnds::new(start, end)),
            tolerance: None,
        });
        for (id, next, sense) in [
            (&forward, &reversed, Sense::Forward),
            (&reversed, &forward, Sense::Reversed),
        ] {
            self.add_coedge(Coedge {
                id: id.clone(),
                owner_loop: owner.clone(),
                edge: edge.clone(),
                radial_next: next.clone(),
                sense,
                use_curve: None,
                pcurves: Vec::new(),
            });
        }
        Some([forward, reversed])
    }

    /// The use of a new edge without length at `vertex`.
    fn add_pole(&mut self, origin: &str, vertex: VertexId, owner: &LoopId) -> Option<CoedgeId> {
        let edge = EdgeId::try_from(self.derived(origin, "edge", "pole")?).ok()?;
        let id = CoedgeId::try_from(self.derived(origin, "coedge", "pole")?).ok()?;
        self.edges
            .insert(edge.as_str().to_owned(), self.ir.geometry.edges.len());
        self.ir.geometry.edges.push(Edge {
            id: edge.clone(),
            carrier: EdgeCarrier::Free,
            ends: Some(EdgeEnds::new(vertex.clone(), vertex)),
            tolerance: None,
        });
        self.add_coedge(Coedge {
            id: id.clone(),
            owner_loop: owner.clone(),
            edge,
            radial_next: id.clone(),
            sense: Sense::Forward,
            use_curve: None,
            pcurves: Vec::new(),
        });
        Some(id)
    }

    /// Closes the face at `at`, or leaves it where its boundary is not read.
    fn close(&mut self, at: usize) -> Option<()> {
        let face = self.ir.geometry.faces[at].clone();
        let surface = self.surfaces.get(face.surface.as_str())?;
        let surface = self.ir.geometry.surfaces[*surface]
            .geometry
            .solved()?
            .clone();
        let form = RevolvedForm::of(&surface)?;
        if matches!(form.profile, RevolvedProfile::Ruled { ratio, .. } if ratio != 1.0) {
            return None;
        }
        let chart = Chart {
            surface: &surface,
            form,
        };
        for id in face.loops.boundary()? {
            let boundary = *self.loops.get(id.as_str())?;
            if !matches!(form.profile, RevolvedProfile::Ruled { slope: 0.0, .. }) {
                self.split_at_poles(&chart, boundary)?;
            }
        }
        let mut walks = Vec::new();
        let mut points = Vec::new();
        for id in face.loops.boundary()? {
            let boundary = *self.loops.get(id.as_str())?;
            match &self.ir.geometry.loops[boundary].boundary {
                LoopBoundary::Vertex { vertex, .. } => points.push((id.clone(), vertex.clone())),
                LoopBoundary::Ring(_) => walks.push(self.walk(&chart, boundary)?),
            }
        }
        for walk in &walks {
            self.pass_poles(walk)?;
        }
        let left = face.sense == Sense::Forward;
        let wraps = [0, 1].map(|axis| {
            (0..walks.len())
                .filter(|k| walks[*k].turns[axis] != 0.0)
                .collect::<Vec<_>>()
        });
        if walks
            .iter()
            .any(|walk| walk.turns.iter().any(|turns| turns.abs() > 1.0))
        {
            return None;
        }
        // The side of the ring on which the other parameter grows.
        let grows = |walk: &Walk, axis: usize| ((walk.turns[axis] > 0.0) == left) == (axis == 0);
        match (wraps[0].as_slice(), wraps[1].as_slice()) {
            ([a, b], []) | ([], [a, b]) => {
                let axis = usize::from(wraps[0].is_empty());
                let (first, second) = if grows(&walks[*a], axis) {
                    (*a, *b)
                } else {
                    (*b, *a)
                };
                if !grows(&walks[first], axis) || grows(&walks[second], axis) {
                    return None;
                }
                self.band(&face, at, &chart, &walks, [first, second], axis)
            }
            ([only], []) => {
                let up = grows(&walks[*only], 0);
                self.cap(&face, at, &chart, &walks, (*only, up), &points)
            }
            ([], []) if chart.is_circular() => {
                let area: f64 = walks.iter().map(Walk::area).sum();
                let whole = walks.is_empty()
                    || (!walks.iter().any(|walk| walk.touches_pole) && (area < 0.0) == left);
                whole.then_some(())?;
                self.whole(&face, at, &chart, &walks, &points)
            }
            _ => None,
        }
    }

    /// Adds an edge without length wherever `walk` passes a pole.
    fn pass_poles(&mut self, walk: &Walk) -> Option<()> {
        if walk.poles.is_empty() {
            return Some(());
        }
        let owner = self.ir.geometry.loops[walk.boundary].id.clone();
        let mut ring = self.ring(walk.boundary).to_vec();
        for at in walk.poles.iter().rev() {
            let coedge = self.coedge(&ring[*at])?;
            let vertex = self
                .edge_of(coedge)?
                .ends
                .as_ref()?
                .along(coedge.sense)
                .1
                .clone();
            let pole = self.add_pole(owner.as_str(), vertex, &owner)?;
            ring.insert(at + 1, pole);
        }
        self.ir.geometry.loops[walk.boundary].boundary =
            LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).ok()?);
        Some(())
    }

    /// The places of `axis` to try for a seam: those of the vertices of
    /// `rings` first.
    fn seam_places(walks: &[Walk], rings: &[usize], axis: usize) -> Vec<f64> {
        let mut places = Vec::new();
        for ring in rings {
            let samples = &walks[*ring].samples;
            for (k, sample) in samples.iter().enumerate() {
                if k == 0 || samples[k - 1].at != sample.at {
                    places.push(sample.uv[axis]);
                }
            }
        }
        places.extend((0..POSITIONS).map(|k| TAU * f64::from(k) / f64::from(POSITIONS)));
        places
    }

    /// The one crossing of each ring of `rings` with a line of `axis` that no
    /// other ring meets.
    fn seam(
        &self,
        chart: &Chart<'_>,
        walks: &[Walk],
        rings: &[usize],
        axis: usize,
    ) -> Option<(f64, Vec<Crossing>)> {
        'places: for place in Self::seam_places(walks, rings, axis) {
            let mut met = BTreeMap::new();
            for (k, walk) in walks.iter().enumerate() {
                let mut found = self.crossings(chart, walk, axis, place)?;
                if found.len() != usize::from(rings.contains(&k)) {
                    continue 'places;
                }
                if let Some(found) = found.pop() {
                    met.insert(k, found);
                }
            }
            return Some((
                place,
                rings.iter().filter_map(|ring| met.remove(ring)).collect(),
            ));
        }
        None
    }

    fn band(
        &mut self,
        face: &Face,
        at: usize,
        chart: &Chart<'_>,
        walks: &[Walk],
        rings: [usize; 2],
        axis: usize,
    ) -> Option<()> {
        let (place, met) = self.seam(chart, walks, &rings, axis)?;
        let [low, high] = met.as_slice() else {
            return None;
        };
        let from = low.uv[1 - axis];
        let mut to = high.uv[1 - axis];
        if chart.is_torus() {
            to = from + (to - from).rem_euclid(TAU);
        }
        let seam = chart.iso(axis, place, [from, to])?;
        let [first, second] = rings.map(|ring| &walks[ring]);
        let (start, first_coedge) = self.vertex_at(first, low)?;
        let (end, second_coedge) = self.vertex_at(second, high)?;
        let owner = self.ir.geometry.loops[first.boundary].id.clone();
        let joined = self.ir.geometry.loops[second.boundary].id.clone();
        let mut ring = self.ring_from(first.boundary, &first_coedge)?;
        let rest = self.ring_from(second.boundary, &second_coedge)?;
        let [forward, reversed] =
            self.add_edge(face.id.as_str(), "seam", seam, [start, end], &owner)?;
        for id in &rest {
            let place = *self.coedges.get(id.as_str())?;
            self.ir.geometry.coedges[place].owner_loop = owner.clone();
        }
        ring.push(forward);
        ring.extend(rest);
        ring.push(reversed);
        self.set_ring(first.boundary, ring)?;
        self.set_loops(face, at, &owner, &BTreeSet::from([joined]));
        Some(())
    }

    fn cap(
        &mut self,
        face: &Face,
        at: usize,
        chart: &Chart<'_>,
        walks: &[Walk],
        (ring, up): (usize, bool),
        points: &[(LoopId, VertexId)],
    ) -> Option<()> {
        let (place, met) = self.seam(chart, walks, &[ring], 0)?;
        let crossing = met.first()?;
        let from = crossing.uv[1];
        let pole = chart.pole(from, up)?;
        let seam = chart.iso(0, place, if up { [from, pole] } else { [pole, from] })?;
        let position = chart.point([place, pole]);
        let boundary = walks[ring].boundary;
        let (start, first) = self.vertex_at(&walks[ring], crossing)?;
        let stated = points.iter().find(|(_, vertex)| {
            self.position(vertex)
                .is_some_and(|point| point.vector_from(position).norm() <= EPS_TURN * chart.scale())
        });
        let (tip, joined) = match stated {
            Some((id, vertex)) => (vertex.clone(), BTreeSet::from([id.clone()])),
            None => (
                self.add_vertex(face.id.as_str(), "pole", position)?,
                BTreeSet::new(),
            ),
        };
        let owner = self.ir.geometry.loops[boundary].id.clone();
        let mut coedges = self.ring_from(boundary, &first)?;
        let ends = if up {
            [start, tip.clone()]
        } else {
            [tip.clone(), start]
        };
        let [forward, reversed] = self.add_edge(face.id.as_str(), "seam", seam, ends, &owner)?;
        let pole = self.add_pole(face.id.as_str(), tip, &owner)?;
        let (out, back) = if up {
            (forward, reversed)
        } else {
            (reversed, forward)
        };
        coedges.extend([out, pole, back]);
        self.set_ring(boundary, coedges)?;
        self.set_loops(face, at, &owner, &joined);
        Some(())
    }

    /// Bounds a face that covers its sphere or torus but for the holes `walks`.
    fn whole(
        &mut self,
        face: &Face,
        at: usize,
        chart: &Chart<'_>,
        walks: &[Walk],
        points: &[(LoopId, VertexId)],
    ) -> Option<()> {
        let origin = face.id.as_str();
        let (u, _) = self.seam(chart, walks, &[], 0)?;
        let owner = LoopId::try_from(self.derived(origin, "loop", "whole")?).ok()?;
        let ring = if chart.is_torus() {
            let (v, _) = self.seam(chart, walks, &[], 1)?;
            let meridian = chart.iso(0, u, [v, v + TAU])?;
            let parallel = chart.iso(1, v, [u, u + TAU])?;
            let vertex = self.add_vertex(origin, "corner", chart.point([u, v]))?;
            let ends = || [vertex.clone(), vertex.clone()];
            let [a, a_back] = self.add_edge(origin, "parallel", parallel, ends(), &owner)?;
            let [b, b_back] = self.add_edge(origin, "meridian", meridian, ends(), &owner)?;
            if face.sense == Sense::Forward {
                vec![a, b, a_back, b_back]
            } else {
                vec![b, a, b_back, a_back]
            }
        } else {
            let seam = chart.iso(0, u, [-FRAC_PI_2, FRAC_PI_2])?;
            let south = self.add_vertex(origin, "south", chart.point([u, -FRAC_PI_2]))?;
            let north = self.add_vertex(origin, "north", chart.point([u, FRAC_PI_2]))?;
            let ends = [south.clone(), north.clone()];
            let [forward, reversed] = self.add_edge(origin, "seam", seam, ends, &owner)?;
            let south = self.add_pole(origin, south, &owner)?;
            let north = self.add_pole(origin, north, &owner)?;
            vec![south, forward, north, reversed]
        };
        self.loops
            .insert(owner.as_str().to_owned(), self.ir.geometry.loops.len());
        self.ir.geometry.loops.push(Loop {
            id: owner.clone(),
            face: face.id.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).ok()?),
        });
        let points = points.iter().map(|(id, _)| id.clone()).collect();
        self.set_loops(face, at, &owner, &points);
        Some(())
    }

    /// Makes `outer` the outer loop of `face` and drops the loops `ended`.
    fn set_loops(&mut self, face: &Face, at: usize, outer: &LoopId, ended: &BTreeSet<LoopId>) {
        let inner = face
            .loops
            .stated()
            .filter(|id| *id != outer && !ended.contains(id))
            .cloned()
            .collect();
        self.ir.geometry.faces[at].loops = FaceLoops::classified(outer.clone(), inner);
        self.dropped
            .extend(ended.iter().map(|id| id.as_str().to_owned()));
    }
}
