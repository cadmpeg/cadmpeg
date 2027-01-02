// SPDX-License-Identifier: Apache-2.0
//! Neutral topology to text B-rep construction.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::analytic::unsigned::UnsignedChart;
use cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::{BodyId, VertexId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::OrthonormalFrame3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, Face, Loop, LoopBoundary, Sense, Shell, ShellMember,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_lower::joined_knots::{curve_direction, surface_direction, weighted_pole, Joined};
use cadmpeg_lower::use_intervals::{UseIntervals, UseModel};

use cadmpeg_brep::topology_transfer::occt_parabola_range;
use intervals::interval_from_ends;
use trims::{reach, Chart, Use};

mod intervals;
mod traced;
mod trims;

// resource-cap: MAX_ARCS = N
const MAX_ARCS: u32 = 64;
use crate::native::CONFUSION_MM as EPS_VERTEX;
/// The share of a period by which a fitted boundary may pass the seam.
const EPS_PERIOD: f64 = 1.0e-4;

/// The document whose bodies are written. Threads that write bodies share one.
pub(super) struct Source<'a> {
    ir: &'a CadIr,
    index: ModelIndex<'a>,
    uses: Arc<UseModel<'a>>,
}

impl<'a> Source<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        Self {
            ir,
            index: ModelIndex::new_model_only(ir),
            uses: Arc::new(UseModel::new(ir, EPS_VERTEX)),
        }
    }

    /// The range of `edge`, whose curve is `geometry`. An edge without a range
    /// has the one between its end vertices, and a closed circle or ellipse
    /// without vertices on it has a full turn.
    fn edge_range(
        &self,
        edge: &Edge,
        geometry: &SolvedCurveGeometry,
    ) -> Result<[f64; 2], CodecError> {
        if let Some(range) = edge.param_range() {
            return Ok(range.get());
        }
        let linear = self.ir.tolerances.linear;
        let place = |id: &VertexId| {
            let vertex = self.index.vertices(id.as_str(), StandardIndex)?;
            let point = self
                .index
                .points(vertex.point.as_str(), StandardIndex)?
                .position()
                .get();
            Some((point, vertex.tolerance.unwrap_or(linear).get()))
        };
        let ends = edge.ends.as_ref();
        let between = ends.and_then(|ends| {
            let (start, start_tolerance) = place(&ends.start)?;
            let (end, end_tolerance) = place(&ends.end)?;
            let tolerance = edge.tolerance.unwrap_or(linear).get();
            let widest = tolerance.max(start_tolerance).max(end_tolerance);
            interval_from_ends(geometry, start, end, widest)
        });
        if let Some(range) = between {
            return Ok(range);
        }
        let closed = ends.is_none_or(|ends| ends.start == ends.end);
        match geometry {
            SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) if closed => {
                Ok([0.0, std::f64::consts::TAU])
            }
            _ => Err(unsupported(
                "edge without a parameter interval has ends that bound none on its curve",
            )),
        }
    }
}

/// The index of a shape and its sense in the shape that holds it.
type Child = (usize, Sense);

/// A shape of the text B-rep: the record it states, its data, and its
/// children with their senses.
struct Shape {
    id: String,
    /// The data. That of an edge grows with each curve that states the edge.
    data: String,
    is_edge: bool,
    children: Vec<Child>,
}

struct Shapes<'s, 'a, 'ctx, 'arena> {
    source: &'s Source<'a>,
    uses: UseIntervals<'a, 'ctx, 'arena>,
    admission: EvaluationAdmission<'ctx, 'arena>,
    records: Vec<Shape>,
    ids: BTreeMap<String, usize>,
    /// The records without a shape of their own that the text holds.
    held: Vec<String>,
    curves: Vec<String>,
    curve2ds: Vec<String>,
    surfaces: Vec<String>,
    surface_ids: HashMap<String, usize>,
    surface_texts: HashMap<String, usize>,
    omitted: Vec<OmittedMember>,
    untrimmed: Vec<String>,
    /// The region being added lacks a face.
    open: bool,
}

/// A face, or another member of a shell, that the text B-rep of its body
/// leaves out.
pub(super) struct OmittedMember {
    pub(super) id: String,
    pub(super) reason: CodecError,
}

/// The text B-rep of a body.
pub(super) struct WrittenBody {
    pub(super) bytes: Vec<u8>,
    /// The records that the text holds.
    pub(super) held: BTreeSet<String>,
    pub(super) omitted: Vec<OmittedMember>,
    /// The faces whose boundary does not close in the parameters of their
    /// surface.
    pub(super) untrimmed: Vec<String>,
}

/// A real number of the text, with an exponent where its magnitude is small.
/// Open CASCADE reads a token of limited length, and the decimal form of a
/// value such as `1e-17` is longer.
fn number(value: f64) -> String {
    format!("{value:?}")
}

fn unsupported(message: &str) -> CodecError {
    CodecError::NotImplemented(message.to_owned())
}

impl Shapes<'_, '_, '_, '_> {
    fn add(&mut self, id: &str, data: String, children: Vec<Child>) -> usize {
        let index = self.records.len();
        self.records.push(Shape {
            id: id.to_owned(),
            data,
            is_edge: false,
            children,
        });
        self.ids.insert(id.to_owned(), index);
        index
    }

    fn add_edge(&mut self, id: &str, data: String, [start, end]: [usize; 2]) -> usize {
        let children = vec![(start, Sense::Forward), (end, Sense::Reversed)];
        let index = self.add(id, data, children);
        self.records[index].is_edge = true;
        index
    }

    fn add_vertex(&mut self, id: &str, p: Point3, tolerance: Option<PositiveLength>) -> usize {
        let tolerance = tolerance.unwrap_or(self.source.ir.tolerances.linear).get();
        let data = format!("Ve\n{tolerance:?} {:?} {:?} {:?}\n0 0\n", p.x, p.y, p.z);
        self.add(id, data, Vec::new())
    }

    /// Adds `face`, or nothing where a part of it has no text form.
    fn whole_face(&mut self, face: &Face) -> Result<(usize, Sense), CodecError> {
        let (records, held) = (self.records.len(), self.held.len());
        let (curves, surfaces) = (self.curves.len(), self.surfaces.len());
        let added = self.face(face);
        if added.is_err() {
            self.give_up(records, held, curves);
            self.surfaces.truncate(surfaces);
        }
        added
    }

    fn vertex(&mut self, id: &str) -> Result<usize, CodecError> {
        if let Some(index) = self.ids.get(id) {
            return Ok(*index);
        }
        let index = &self.source.index;
        let vertex = index
            .vertices(id, StandardIndex)
            .ok_or_else(|| unsupported("missing vertex"))?;
        let point = index
            .points(vertex.point.as_str(), StandardIndex)
            .ok_or_else(|| unsupported("missing point"))?;
        self.held.push(point.id.to_string());
        Ok(self.add_vertex(id, point.position().get(), vertex.tolerance))
    }

    /// Adds `edge`. An edge without a curve lies at one point, a pole.
    fn edge(&mut self, edge: &Edge) -> Result<usize, CodecError> {
        let id = edge.id.as_str();
        if let Some(index) = self.ids.get(id) {
            return Ok(*index);
        }
        let ends = edge
            .ends
            .as_ref()
            .ok_or_else(|| unsupported("edge has no endpoint vertices"))?;
        let tolerance = edge
            .tolerance
            .unwrap_or(self.source.ir.tolerances.linear)
            .get();
        let Some(curve_id) = edge.curve() else {
            if ends.start != ends.end {
                return Err(unsupported("edge has no curve"));
            }
            let pole = self.vertex(ends.start.as_str())?;
            return Ok(self.add_edge(id, format!("Ed\n{tolerance:?} 1 1 1\n"), [pole; 2]));
        };
        let curve = self
            .source
            .index
            .curves(curve_id.as_str(), StandardIndex)
            .ok_or_else(|| unsupported("missing curve"))?;
        let Some(geometry) = curve.geometry.solved() else {
            return Err(unsupported("procedural edge curve"));
        };
        let range = self.source.edge_range(edge, geometry)?;
        let text = match geometry {
            SolvedCurveGeometry::Line(line) => {
                let p = line.origin().get();
                let d = Vector3::from(line.direction());
                format!(
                    "1 {:?} {:?} {:?} {:?} {:?} {:?}\n",
                    p.x, p.y, p.z, d.x, d.y, d.z
                )
            }
            SolvedCurveGeometry::Circle(circle) => format!(
                "2 {} {:?}\n",
                frame(circle.center().get(), circle.frame()),
                circle.radius().get()
            ),
            SolvedCurveGeometry::Ellipse(c) => format!(
                "3 {} {:?} {:?}\n",
                frame(c.center().get(), c.frame()),
                c.major_radius().get(),
                c.minor_radius().get()
            ),
            SolvedCurveGeometry::Parabola(c) => format!(
                "4 {} {:?}\n",
                frame(c.vertex().get(), c.frame()),
                c.focal_distance().get()
            ),
            SolvedCurveGeometry::Hyperbola(c) => format!(
                "5 {} {:?} {:?}\n",
                frame(c.center().get(), c.frame()),
                c.major_radius().get(),
                c.minor_radius().get()
            ),
            SolvedCurveGeometry::Nurbs(curve) if !curve.periodic() => curve_text(curve)?,
            _ => curve_text(
                &geometry
                    .to_nurbs(range, MAX_ARCS)
                    .map_err(|_| unsupported("edge curve family"))?,
            )?,
        };
        let written = match geometry {
            SolvedCurveGeometry::Parabola(parabola) => occt_parabola_range(parabola, range)
                .ok_or_else(|| unsupported("parabola parameter outside the finite range"))?,
            _ => range,
        };
        self.curves.push(text);
        self.held.push(curve.id.to_string());
        let vertices = [
            self.vertex(ends.start.as_str())?,
            self.vertex(ends.end.as_str())?,
        ];
        let data = format!(
            "Ed\n{tolerance:?} 1 1 0\n1 {} 0 {:?} {:?}\n",
            self.curves.len(),
            written[0],
            written[1]
        );
        Ok(self.add_edge(id, data, vertices))
    }

    /// Adds the edges and the free vertices that `shell` holds beside its
    /// faces.
    fn members(&mut self, shell: &Shell) -> Result<Vec<usize>, CodecError> {
        let mut added = Vec::new();
        for member in &shell.members {
            let (records, held, curves) = (self.records.len(), self.held.len(), self.curves.len());
            let shape = match member {
                ShellMember::WireEdge { id } => self
                    .source
                    .index
                    .edges(id.as_str(), StandardIndex)
                    .ok_or_else(|| unsupported("missing edge"))
                    .and_then(|edge| self.edge(edge)),
                ShellMember::FreeVertex { id } => self.vertex(id.as_str()),
                ShellMember::Subd { .. } => Err(unsupported("subdivision cage")),
            };
            match shape {
                Ok(shape) => added.push(shape),
                Err(reason @ CodecError::NotImplemented(_)) => {
                    self.give_up(records, held, curves);
                    self.omitted.push(OmittedMember {
                        id: member.as_str().to_owned(),
                        reason,
                    });
                }
                Err(error) => return Err(error),
            }
        }
        Ok(added)
    }

    /// Drops what was added since the counts.
    fn give_up(&mut self, records: usize, held: usize, curves: usize) {
        for shape in self.records.drain(records..) {
            self.ids.remove(&shape.id);
        }
        self.held.truncate(held);
        self.curves.truncate(curves);
    }

    /// Adds `shell` with each of its faces that has a text form, or nothing
    /// where it has no such face.
    fn shell(&mut self, shell: &Shell, reversed: bool) -> Result<Option<usize>, CodecError> {
        let source = self.source;
        let mut faces = Vec::new();
        for face in source.index.child_lists().stated_shell_faces(&shell.id) {
            match self.whole_face(face) {
                Ok((shape, sense)) => {
                    faces.push((shape, if reversed { sense.reversed() } else { sense }));
                }
                Err(reason @ CodecError::NotImplemented(_)) => {
                    self.open = true;
                    self.omitted.push(OmittedMember {
                        id: face.id.to_string(),
                        reason,
                    });
                }
                Err(error) => return Err(error),
            }
        }
        Ok((!faces.is_empty()).then(|| self.add(shell.id.as_str(), "Sh\n".to_owned(), faces)))
    }

    /// Adds the edges of `boundary`, the ring of a loop on `surface`. The
    /// second value has them with their curves in the parameters of the
    /// surface, where each of them has one.
    fn ring(
        &mut self,
        boundary: &Loop,
        surface: Option<(&Surface, Option<UnsignedChart>)>,
    ) -> Result<(Vec<Child>, Option<Vec<Use>>), CodecError> {
        let LoopBoundary::Ring(ring) = &boundary.boundary else {
            return Err(unsupported("vertex loop"));
        };
        let source = self.source;
        let mut edges = Vec::new();
        let mut uses = Some(Vec::<Use>::new());
        let mut starts_after_pole = false;
        for id in ring.coedges() {
            let coedge = source
                .index
                .coedges(id.as_str(), StandardIndex)
                .ok_or_else(|| unsupported("missing coedge"))?;
            if coedge.use_curve.is_some() {
                return Err(unsupported("coedge-local curve"));
            }
            let edge = source
                .index
                .edges(coedge.edge.as_str(), StandardIndex)
                .ok_or_else(|| unsupported("missing edge"))?;
            let shape = self.edge(edge)?;
            self.held.push(coedge.id.to_string());
            edges.push((shape, coedge.sense));
            let (Some(known), Some((surface, chart))) = (&mut uses, surface) else {
                uses = None;
                continue;
            };
            let range = match edge.curve() {
                Some(id) => source
                    .index
                    .curves(id.as_str(), StandardIndex)
                    .and_then(|curve| source.edge_range(edge, curve.geometry.solved()?).ok()),
                None => None,
            };
            match self.trim(coedge, edge, surface, chart, range)? {
                Some(trim) => {
                    let mut vertices = [0, 1].map(|end| self.records[shape].children[end].0);
                    if coedge.sense == Sense::Reversed {
                        vertices.reverse();
                    }
                    known.push(Use {
                        edge: shape,
                        sense: coedge.sense,
                        vertices,
                        trim,
                        pole_after: ring.vertex_uses().iter().any(|pole| pole.after == *id),
                    });
                }
                None if edge.curve().is_none() => match known.last_mut() {
                    Some(last) => last.pole_after = true,
                    None => starts_after_pole = true,
                },
                None => uses = None,
            }
        }
        if let Some(last) = uses.as_mut().and_then(|uses| uses.last_mut()) {
            last.pole_after |= starts_after_pole;
        }
        Ok((edges, uses))
    }

    /// Adds `face` and its sense against the positive chart of its surface.
    fn face(&mut self, face: &Face) -> Result<(usize, Sense), CodecError> {
        let source = self.source;
        let surface = source
            .index
            .surfaces(face.surface.as_str(), StandardIndex)
            .ok_or_else(|| unsupported("missing surface"))?;
        let solved = surface
            .geometry
            .solved()
            .ok_or_else(|| unsupported("surface family"))?;
        // The kernel refuses a negative radius and has no reversed torus.
        let (geometry, chart) = solved.unsigned();
        let turned = chart.is_some_and(UnsignedChart::reverses_normal)
            != matches!(geometry.as_ref(), SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.normal_reversed());
        let sense = if turned {
            face.sense.reversed()
        } else {
            face.sense
        };
        let curved = !matches!(geometry.as_ref(), SolvedSurfaceGeometry::Plane(_));
        let mut wires = Vec::new();
        let mut rings = Some(Vec::new());
        let mut poles = Vec::new();
        let mut name = None;
        for loop_id in face.loops.stated() {
            let boundary = source
                .index
                .loops(loop_id.as_str(), StandardIndex)
                .ok_or_else(|| unsupported("missing loop"))?;
            self.held.push(loop_id.to_string());
            if let LoopBoundary::Vertex { vertex, .. } = &boundary.boundary {
                poles.push(self.vertex(vertex.as_str())?);
                continue;
            }
            name.get_or_insert(loop_id.as_str());
            let (edges, uses) = self.ring(boundary, curved.then_some((surface, chart)))?;
            let ring_has_pole = matches!(&boundary.boundary, LoopBoundary::Ring(ring) if !ring.vertex_uses().is_empty());
            if uses.is_none() && ring_has_pole {
                return Err(unsupported("anchored pole"));
            }
            wires.push(edges);
            match (&mut rings, uses) {
                (Some(rings), Some(uses)) => rings.push(uses),
                _ => rings = None,
            }
        }
        let written = Chart {
            surface: geometry.as_ref(),
            reversed: sense == Sense::Reversed,
        };
        let mut closes = !curved;
        let trimmed = match rings {
            Some(rings) if curved && !rings.is_empty() => {
                let (trimmed, closed) =
                    self.trimmed_wires(face.id.as_str(), &written, rings, &poles)?;
                wires = trimmed
                    .iter()
                    .map(|uses| uses.iter().map(|use_| (use_.edge, use_.sense)).collect())
                    .collect();
                closes = closed;
                Some(trimmed)
            }
            _ if !poles.is_empty() => return Err(unsupported("vertex loop")),
            _ => None,
        };
        let is_periodic_nurbs = matches!(
            geometry.as_ref(),
            SolvedSurfaceGeometry::Nurbs(surface) if surface.periodic_domains() != [None, None]
        );
        let cached = (!is_periodic_nurbs)
            .then(|| self.surface_ids.get(surface.id.as_str()).copied())
            .flatten();
        let surface_index = match cached {
            Some(index) => index,
            None => {
                let text = surface_text(geometry.as_ref(), trimmed.as_deref())?;
                let index = match self.surface_texts.get(&text) {
                    Some(&index) => index,
                    None => {
                        self.surfaces.push(text.clone());
                        let index = self.surfaces.len();
                        self.surface_texts.insert(text, index);
                        index
                    }
                };
                if !is_periodic_nurbs {
                    self.surface_ids.insert(surface.id.to_string(), index);
                }
                index
            }
        };
        if !closes {
            self.untrimmed.push(face.id.to_string());
        }
        self.held.push(surface.id.to_string());
        if let Some(trimmed) = trimmed {
            self.state_trims(&written, sense, trimmed);
        }
        let mut children = Vec::with_capacity(wires.len());
        for (position, edges) in wires.into_iter().enumerate() {
            let id = format!("{}:wire:{position}", face.id);
            children.push((self.add(&id, "Wi\n".to_owned(), edges), sense));
        }
        let tolerance = face.tolerance.unwrap_or(source.ir.tolerances.linear).get();
        // Open CASCADE reads the line after the location of the surface to look
        // for a triangulation, so the flags do not start on it.
        let data = format!("Fa\n0 {tolerance:?} {surface_index} 0\n\n");
        Ok((self.add(face.id.as_str(), data, children), sense))
    }
}

/// The record of a spline. Each pole is its coordinates and, where the spline
/// is `rational`, its weight.
fn spline_text(
    degree: u32,
    poles: impl IntoIterator<Item = Vec<f64>>,
    rational: bool,
    knots: &[f64],
    multiplicities: &[usize],
) -> String {
    let mut text = String::new();
    let mut count = 0;
    for pole in poles {
        count += 1;
        for value in pole {
            text.push_str(&number(value));
            text.push(' ');
        }
    }
    format!(
        "7 {} 0 {degree} {count} {}\n{text}{}\n",
        u8::from(rational),
        knots.len(),
        knots_text(knots, multiplicities)
    )
}

fn knots_text(knots: &[f64], multiplicities: &[usize]) -> String {
    let mut runs = Vec::with_capacity(2 * knots.len());
    for (knot, count) in knots.iter().zip(multiplicities) {
        runs.extend([number(*knot), count.to_string()]);
    }
    runs.join(" ") + " "
}

fn curve_text(curve: &NurbsCurve) -> Result<String, CodecError> {
    let joined = curve_direction(curve, EPS_VERTEX)
        .joined()
        .ok_or_else(|| unsupported("edge curve with a jump or a weight that is not positive"))?;
    let given = curve.weighted_poles().collect::<Vec<_>>();
    let rational = curve.weights().is_some();
    let poles = joined.poles.iter().map(|&(row, factor)| {
        let (at, weight) = given[row];
        let mut pole = vec![at.x, at.y, at.z];
        pole.extend(rational.then_some(weight * factor));
        pole
    });
    Ok(spline_text(
        curve.degree(),
        poles,
        rational,
        &joined.knots,
        &joined.multiplicities,
    ))
}

/// The record of `geometry`. That of a periodic spline is the period from the
/// smallest parameter of `wires`, or its own.
fn surface_text(
    geometry: &SolvedSurfaceGeometry,
    wires: Option<&[Vec<Use>]>,
) -> Result<String, CodecError> {
    Ok(match geometry {
        SolvedSurfaceGeometry::Plane(p) => {
            format!("1 {}\n", frame(p.origin().get(), p.frame()))
        }
        SolvedSurfaceGeometry::Cylinder(c) => format!(
            "2 {} {:?}\n",
            frame(c.origin().get(), c.frame()),
            c.radius().get()
        ),
        SolvedSurfaceGeometry::Cone(c) if c.ratio().get() == 1.0 => {
            format!(
                "3 {} {:?} {:?}\n",
                frame(c.origin().get(), c.frame()),
                c.radius().get(),
                c.half_angle().get()
            )
        }
        SolvedSurfaceGeometry::Sphere(c) => format!(
            "4 {} {:?}\n",
            frame(c.center().get(), c.frame()),
            c.radius().get()
        ),
        SolvedSurfaceGeometry::Torus(c) => format!(
            "5 {} {:?} {:?}\n",
            frame(c.center().get(), c.frame()),
            c.major_radius().get(),
            c.minor_radius().get()
        ),
        SolvedSurfaceGeometry::Nurbs(surface) => {
            let domains = surface.periodic_domains();
            if domains == [None, None] {
                return nurbs_text(surface);
            }
            let boundary = wires.map(|wires| wires.iter().flatten());
            let mut window = [None; 2];
            for (axis, domain) in domains.into_iter().enumerate() {
                let Some([start, end]) = domain else {
                    continue;
                };
                let period = end - start;
                let [from, to] = boundary
                    .clone()
                    .map_or([start, end], |uses| reach(uses, axis));
                if to - from > period * (1.0 + EPS_PERIOD) {
                    return Err(unsupported("boundary longer than a period of its surface"));
                }
                window[axis] = Some([from, from + period]);
            }
            let [u, v] = window;
            let opened = surface
                .restricted(u, v, RANGE_ROUNDING)
                .map_err(|_| unsupported("periodic surface with an open seam"))?;
            nurbs_text(&opened)?
        }
        _ => return Err(unsupported("surface family")),
    })
}

fn nurbs_text(surface: &NurbsSurface) -> Result<String, CodecError> {
    let joined = |along_u| {
        surface_direction(surface, along_u, EPS_VERTEX)
            .joined()
            .ok_or_else(|| unsupported("surface with a jump or a weight that is not positive"))
    };
    let (u, v): (Joined, Joined) = (joined(true)?, joined(false)?);
    let rational = surface.weight(0, 0).is_some();
    let mut text = format!(
        "9 {0} {0} 0 0 {1} {2} {3} {4} {5} {6}\n",
        u8::from(rational),
        surface.u_degree(),
        surface.v_degree(),
        u.poles.len(),
        v.poles.len(),
        u.knots.len(),
        v.knots.len()
    );
    for &(row, row_factor) in &u.poles {
        for &(column, column_factor) in &v.poles {
            let (at, weight) = weighted_pole(surface, row, column);
            let weight = rational.then_some(weight * row_factor * column_factor);
            for value in [at.x, at.y, at.z].into_iter().chain(weight) {
                text.push_str(&number(value));
                text.push(' ');
            }
        }
    }
    text.push_str(&knots_text(&u.knots, &u.multiplicities));
    text.push_str(&knots_text(&v.knots, &v.multiplicities));
    text.push('\n');
    Ok(text)
}

fn frame(point: Point3, frame: &OrthonormalFrame3) -> String {
    let normal = *frame.axis().as_raw();
    let reference = *frame.reference().as_raw();
    axes_text(point, [normal, reference, normal.cross(reference)])
}

fn axes_text(point: Point3, axes: [Vector3; 3]) -> String {
    let mut text = format!("{:?} {:?} {:?}", point.x, point.y, point.z);
    for value in axes.into_iter().flat_map(<[f64; 3]>::from) {
        text.push(' ');
        text.push_str(&number(value));
    }
    text
}

fn new_shapes<'s, 'a, 'ctx, 'arena>(
    source: &'s Source<'a>,
    ctx: &'ctx DecodeContext<'arena>,
) -> Shapes<'s, 'a, 'ctx, 'arena> {
    let admission = EvaluationAdmission::Write(ctx);
    Shapes {
        source,
        uses: UseIntervals::of(Arc::clone(&source.uses), admission),
        admission,
        records: Vec::new(),
        ids: BTreeMap::new(),
        held: Vec::new(),
        curves: Vec::new(),
        curve2ds: Vec::new(),
        surfaces: Vec::new(),
        surface_ids: HashMap::new(),
        surface_texts: HashMap::new(),
        omitted: Vec::new(),
        untrimmed: Vec::new(),
        open: false,
    }
}

fn add_body(shapes: &mut Shapes<'_, '_, '_, '_>, body: &Body) -> Result<usize, CodecError> {
    let omitted_start = shapes.omitted.len();
    let mut regions = Vec::new();
    for region in shapes
        .source
        .index
        .child_lists()
        .stated_body_regions(&body.id)
    {
        shapes.open = false;
        let mut shells = Vec::new();
        for (position, id) in region.stated_shells().enumerate() {
            let shell = shapes
                .source
                .index
                .shells(id.as_str(), StandardIndex)
                .ok_or_else(|| unsupported("missing shell"))?;
            let members = shapes.members(shell)?;
            if !members.is_empty() {
                shapes.held.push(id.to_string());
                shapes.held.push(region.id.to_string());
                regions.extend(members.into_iter().map(|member| (member, Sense::Forward)));
            }
            let Some(shape) = shapes.shell(shell, position != 0)? else {
                // Void shells bound no solid without the outer one.
                shapes.open |= position == 0;
                continue;
            };
            let sense = if position == 0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            shells.push((shape, sense));
        }
        if shells.is_empty() {
            continue;
        }
        let form = if body.kind == BodyKind::Solid && !shapes.open {
            "So\n"
        } else {
            "Co\n"
        };
        let region = shapes.add(region.id.as_str(), form.to_owned(), shells);
        regions.push((region, Sense::Forward));
    }
    if regions.is_empty() {
        return Err(match shapes.omitted.drain(omitted_start..).next() {
            Some(member) => member.reason,
            None => unsupported("body has no face, edge or vertex"),
        });
    }
    let root = if regions.len() == 1 {
        regions[0].0
    } else {
        shapes.add(body.id.as_str(), "Co\n".to_owned(), regions)
    };
    shapes.held.push(body.id.to_string());
    Ok(root)
}

fn finish(shapes: Shapes<'_, '_, '_, '_>, uses: &[(usize, Option<Transform>)]) -> WrittenBody {
    let compound = uses.len() != 1;
    let count = shapes.records.len() + usize::from(compound);
    let mut located = 0_usize;
    let mut locations = String::new();
    let mut roots = Vec::with_capacity(uses.len());
    for &(root, transform) in uses {
        let location = transform.map_or(0, |transform| {
            located += 1;
            locations.push('1');
            for value in transform.affine_rows().into_iter().flatten() {
                locations.push(' ');
                locations.push_str(&number(value));
            }
            locations.push('\n');
            located
        });
        roots.push(format!("+{} {location}", count - root));
    }
    let mut text = format!(
        "CASCADE Topology V3, (c) Open Cascade\nLocations {located}\n{locations}Curve2ds {}\n{}Curves {}\n{}Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces {}\n{}Triangulations 0\nTShapes {count}\n",
        shapes.curve2ds.len(),
        shapes.curve2ds.concat(),
        shapes.curves.len(),
        shapes.curves.concat(),
        shapes.surfaces.len(),
        shapes.surfaces.concat()
    );
    let mut held: BTreeSet<String> = shapes.held.into_iter().collect();
    for shape in shapes.records {
        held.insert(shape.id);
        text.push_str(&shape.data);
        if shape.is_edge {
            text.push_str("0\n");
        }
        text.push_str("0101000\n");
        for (index, sense) in shape.children {
            text.push(if sense == Sense::Forward { '+' } else { '-' });
            text.push_str(&(count - index).to_string());
            text.push_str(" 0 ");
        }
        text.push_str("*\n");
    }
    if let [root] = roots.as_slice() {
        text.push_str(root);
    } else {
        text.push_str("Co\n\n0101000\n");
        for root in &roots {
            text.push_str(root);
            text.push(' ');
        }
        text.push_str("*\n+1 0");
    }
    text.push('\n');
    WrittenBody {
        bytes: text.into_bytes(),
        held,
        omitted: shapes.omitted,
        untrimmed: shapes.untrimmed,
    }
}

/// The text B-rep of `body`, whose topology is complete, with each of its faces
/// that has a text form. A region that lacks a face is written as a compound
/// of its shells.
pub(super) fn body(
    ctx: &DecodeContext<'_>,
    source: &Source<'_>,
    body: &Body,
) -> Result<WrittenBody, CodecError> {
    let mut shapes = new_shapes(source, ctx);
    let root = add_body(&mut shapes, body)?;
    Ok(finish(shapes, &[(root, body.transform)]))
}

/// One text B-rep of every placed body, or `None` where no body has a text
/// form. A body that has none is an omitted member.
pub(super) fn placed_bodies(
    ctx: &DecodeContext<'_>,
    source: &Source<'_>,
    placed: &[(BodyId, Transform)],
) -> Result<Option<WrittenBody>, CodecError> {
    let mut shapes = new_shapes(source, ctx);
    let mut roots = BTreeMap::new();
    for body in &source.ir.geometry.bodies {
        if !placed.iter().any(|(id, _)| *id == body.id) {
            continue;
        }
        match add_body(&mut shapes, body) {
            Ok(root) => {
                roots.insert(&body.id, (root, body.transform));
            }
            Err(reason @ CodecError::NotImplemented(_)) => shapes.omitted.push(OmittedMember {
                id: body.id.to_string(),
                reason,
            }),
            Err(error) => return Err(error),
        }
    }
    let mut uses = Vec::new();
    for (id, placement) in placed {
        let Some((root, own)) = roots.get(id) else {
            continue;
        };
        let transform = own.map_or(Ok(*placement), |own| {
            placement
                .compose(own)
                .map_err(|error| CodecError::malformed(error.to_string()))
        })?;
        if !transform.is_proper_rigid() {
            shapes.omitted.push(OmittedMember {
                id: id.to_string(),
                reason: unsupported("an instance is mirrored, scaled or sheared"),
            });
            continue;
        }
        uses.push((
            *root,
            Some(transform).filter(|transform| *transform != Transform::identity()),
        ));
    }
    Ok((!uses.is_empty()).then(|| finish(shapes, &uses)))
}
