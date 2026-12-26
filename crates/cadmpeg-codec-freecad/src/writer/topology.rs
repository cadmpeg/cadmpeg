// SPDX-License-Identifier: Apache-2.0
//! Neutral topology to text B-rep construction.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::images::{Image, Images};
use crate::topology_transfer::occt_parabola_range;
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::unsigned::UnsignedChart;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Body, BodyKind, Edge, Face, LoopBoundary, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::OrthonormalFrame3;

#[derive(Default)]
pub(super) struct Index<'a> {
    vertices_by_id: BTreeMap<&'a str, usize>,
    points_by_id: BTreeMap<&'a str, usize>,
    edges_by_id: BTreeMap<&'a str, usize>,
    curves_by_id: BTreeMap<&'a str, usize>,
    shells_by_id: BTreeMap<&'a str, usize>,
    surfaces_by_id: BTreeMap<&'a str, usize>,
    loops_by_id: BTreeMap<&'a str, usize>,
    coedges_by_id: BTreeMap<&'a str, usize>,
    faces: BTreeMap<&'a str, Vec<usize>>,
    regions: BTreeMap<&'a str, Vec<usize>>,
    /// The edges whose interval the document does not state.
    assumed: BTreeSet<&'a str>,
}
/// An edge on a curved surface of the text: the surface, its curve in the
/// parameters there, and the second curve of a seam.
struct Pcurve {
    surface: usize,
    curve: usize,
    second: Option<usize>,
    sense: Sense,
}

enum Data {
    Text(&'static str),
    Face {
        tolerance: f64,
        surface: usize,
    },
    Vertex {
        tolerance: f64,
        position: Point3,
    },
    Edge {
        tolerance: f64,
        /// The curve in space. An edge without length has none.
        curve: Option<usize>,
        range: [f64; 2],
        pcurves: Vec<Pcurve>,
    },
}

impl Data {
    fn widen(&mut self, to: f64) {
        if let Self::Vertex { tolerance, .. } | Self::Edge { tolerance, .. } = self {
            *tolerance = tolerance.max(to);
        }
    }

    fn write(&self, text: &mut String) {
        match self {
            Self::Text(data) => text.push_str(data),
            Self::Face { tolerance, surface } => {
                write!(text, "Fa\n0 {tolerance:?} {surface:?} 0\n\n").unwrap_or_default();
            }
            Self::Vertex {
                tolerance,
                position: p,
            } => {
                write!(
                    text,
                    "Ve\n{tolerance:?} {:?} {:?} {:?}\n0 0\n\n",
                    p.x, p.y, p.z
                )
                .unwrap_or_default();
            }
            Self::Edge {
                tolerance,
                curve,
                range: [start, end],
                pcurves,
            } => {
                let degenerate = u8::from(curve.is_none());
                write!(text, "Ed\n{tolerance:?} 1 1 {degenerate:?}\n").unwrap_or_default();
                if let Some(curve) = curve {
                    writeln!(text, "1 {curve:?} 0 {start:?} {end:?}").unwrap_or_default();
                }
                for pcurve in pcurves {
                    let Pcurve { surface, curve, .. } = pcurve;
                    match pcurve.second {
                        Some(second) => writeln!(
                            text,
                            "3 {curve:?} {second:?} CN {surface:?} 0 {start:?} {end:?}"
                        ),
                        None => writeln!(text, "2 {curve:?} {surface:?} 0 {start:?} {end:?}"),
                    }
                    .unwrap_or_default();
                }
                text.push_str("0\n\n");
            }
        }
    }
}

/// A shape of the text B-rep: the record it states, its data, and its
/// children with their senses.
struct Shape {
    id: String,
    data: Data,
    children: Vec<(usize, Sense)>,
}

struct Shapes<'a> {
    index: &'a Index<'a>,
    images: &'a Images,
    records: Vec<Shape>,
    ids: BTreeMap<String, usize>,
    /// The records without a shape of their own that the text holds.
    held: Vec<String>,
    curves: Vec<String>,
    curves_2d: Vec<String>,
    surfaces: Vec<String>,
    omitted: Vec<OmittedMember>,
    /// One message for each edge interval that the text assumes.
    assumed: Vec<String>,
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
    /// One message for each edge interval that the text assumes.
    pub(super) assumed: Vec<String>,
}

fn unsupported(message: &str) -> CodecError {
    CodecError::NotImplemented(message.to_owned())
}

impl Shapes<'_> {
    fn add(&mut self, id: &str, data: Data, children: Vec<(usize, Sense)>) -> usize {
        let index = self.records.len();
        self.records.push(Shape {
            id: id.to_owned(),
            data,
            children,
        });
        self.ids.insert(id.to_owned(), index);
        index
    }

    /// Adds `face`, or nothing where a part of it has no text form.
    fn whole_face(&mut self, ir: &CadIr, face: &Face) -> Result<(usize, Sense), CodecError> {
        let (records, held) = (self.records.len(), self.held.len());
        let (curves, surfaces) = (self.curves.len(), self.surfaces.len());
        let curves_2d = self.curves_2d.len();
        let added = self.face(ir, face);
        if added.is_err() {
            for shape in self.records.drain(records..) {
                self.ids.remove(&shape.id);
            }
            self.held.truncate(held);
            self.curves.truncate(curves);
            self.curves_2d.truncate(curves_2d);
            for shape in &mut self.records {
                if let Data::Edge { pcurves, .. } = &mut shape.data {
                    pcurves.retain(|pcurve| pcurve.surface <= surfaces);
                }
            }
            self.surfaces.truncate(surfaces);
        }
        added
    }

    fn vertex(&mut self, ir: &CadIr, id: &str) -> Result<usize, CodecError> {
        if let Some(index) = self.ids.get(id) {
            return Ok(*index);
        }
        let vertex = self
            .index
            .vertices_by_id
            .get(id)
            .map(|&i| &ir.geometry.vertices[i])
            .ok_or_else(|| unsupported("missing vertex"))?;
        let point = self
            .index
            .points_by_id
            .get(vertex.point.as_str())
            .map(|&i| &ir.geometry.points[i])
            .ok_or_else(|| unsupported("missing point"))?;
        self.held.push(point.id.to_string());
        let p = point.position().get();
        let tolerance = vertex.tolerance.unwrap_or(ir.tolerances.linear).get();
        Ok(self.add(
            id,
            Data::Vertex {
                tolerance,
                position: p,
            },
            vec![],
        ))
    }

    fn position(&self, ir: &CadIr, id: &str) -> Result<(Point3, f64), CodecError> {
        let vertex = self
            .index
            .vertices_by_id
            .get(id)
            .map(|&i| &ir.geometry.vertices[i])
            .ok_or_else(|| unsupported("missing vertex"))?;
        let point = self
            .index
            .points_by_id
            .get(vertex.point.as_str())
            .map(|&i| &ir.geometry.points[i])
            .ok_or_else(|| unsupported("missing point"))?;
        Ok((
            point.position().get(),
            vertex.tolerance.unwrap_or(ir.tolerances.linear).get(),
        ))
    }

    fn is_degenerate(&self, ir: &CadIr, edge: &Edge) -> bool {
        edge.curve().is_none_or(|id| {
            self.index
                .curves_by_id
                .get(id.as_str())
                .and_then(|&i| ir.geometry.curves[i].geometry.solved())
                .is_some_and(|curve| matches!(curve, SolvedCurveGeometry::Degenerate(_)))
        })
    }

    /// Gives the edge of the record `edge` its curve `image` on the surface
    /// `surface`, whose parameters in the text `chart` makes.
    fn add_image(
        &mut self,
        edge: usize,
        sense: Sense,
        surface: usize,
        image: &Image,
        chart: impl Fn([f64; 2]) -> [f64; 2],
    ) {
        let place = self.curves_2d.len() + 1;
        let Data::Edge {
            range: [start, end],
            pcurves,
            ..
        } = &mut self.records[edge].data
        else {
            return;
        };
        let mut placed: Vec<f64> = image
            .knots
            .iter()
            .map(|knot| (*end - *start).mul_add(*knot, *start))
            .collect();
        // The ends are the ends of the edge without rounding.
        for (knot, at) in placed.iter_mut().zip(&image.knots) {
            if *at >= 1.0 {
                *knot = *end;
            }
        }
        let (knots, count) = knots(&placed);
        let mut text = format!(
            "7 0 0 {:?} {:?} {count}\n",
            image.degree,
            image.points.len()
        );
        for point in &image.points {
            let [u, v] = chart(*point);
            write!(text, "{u:?} {v:?} ").unwrap_or_default();
        }
        text.push_str(&knots);
        text.push('\n');
        match pcurves
            .iter_mut()
            .find(|pcurve| pcurve.surface == surface && pcurve.second.is_none())
        {
            // The first curve of a seam is that of its forward use.
            Some(pcurve) if pcurve.sense == Sense::Forward => pcurve.second = Some(place),
            Some(pcurve) => pcurve.second = Some(std::mem::replace(&mut pcurve.curve, place)),
            None => pcurves.push(Pcurve {
                surface,
                curve: place,
                second: None,
                sense,
            }),
        }
        self.curves_2d.push(text);
        let deviation = image.deviation * 1.1;
        self.records[edge].data.widen(deviation);
        for (vertex, _) in self.records[edge].children.clone() {
            self.records[vertex].data.widen(deviation);
        }
    }

    fn edge(&mut self, ir: &CadIr, id: &str) -> Result<usize, CodecError> {
        if let Some(index) = self.ids.get(id) {
            return Ok(*index);
        }
        let edge = self
            .index
            .edges_by_id
            .get(id)
            .map(|&i| &ir.geometry.edges[i])
            .ok_or_else(|| unsupported("missing edge"))?;
        if self.is_degenerate(ir, edge) {
            let ends = edge
                .ends
                .as_ref()
                .filter(|ends| ends.start == ends.end)
                .ok_or_else(|| unsupported("edge has no curve"))?;
            let vertex = self.vertex(ir, ends.start.as_str())?;
            return Ok(self.add(
                id,
                Data::Edge {
                    tolerance: edge.tolerance.unwrap_or(ir.tolerances.linear).get(),
                    curve: None,
                    range: [0.0, std::f64::consts::TAU],
                    pcurves: Vec::new(),
                },
                vec![(vertex, Sense::Forward), (vertex, Sense::Reversed)],
            ));
        }
        let curve_id = edge
            .curve()
            .ok_or_else(|| unsupported("edge has no curve"))?;
        let curve = self
            .index
            .curves_by_id
            .get(curve_id.as_str())
            .map(|&i| &ir.geometry.curves[i])
            .ok_or_else(|| unsupported("missing curve"))?;
        let Some(geometry) = curve.geometry.solved() else {
            return Err(unsupported("procedural edge curve"));
        };
        let (text, default_range) = match geometry {
            SolvedCurveGeometry::Line(line) => {
                let p = line.origin().get();
                let d = Vector3::from(line.direction());
                (
                    format!(
                        "1 {:?} {:?} {:?} {:?} {:?} {:?}\n",
                        p.x, p.y, p.z, d.x, d.y, d.z
                    ),
                    None,
                )
            }
            SolvedCurveGeometry::Circle(circle) => (
                format!(
                    "2 {} {:?}\n",
                    frame(circle.center().get(), circle.frame()),
                    circle.radius().get()
                ),
                Some([0.0, std::f64::consts::TAU]),
            ),
            SolvedCurveGeometry::Ellipse(c) => (
                format!(
                    "3 {} {:?} {:?}\n",
                    frame(c.center().get(), c.frame()),
                    c.major_radius().get(),
                    c.minor_radius().get()
                ),
                Some([0.0, std::f64::consts::TAU]),
            ),
            SolvedCurveGeometry::Parabola(c) => (
                format!(
                    "4 {} {:?}\n",
                    frame(c.vertex().get(), c.frame()),
                    c.focal_distance().get()
                ),
                None,
            ),
            SolvedCurveGeometry::Hyperbola(c) => (
                format!(
                    "5 {} {:?} {:?}\n",
                    frame(c.center().get(), c.frame()),
                    c.major_radius().get(),
                    c.minor_radius().get()
                ),
                None,
            ),
            SolvedCurveGeometry::Nurbs(curve)
                if !curve.periodic()
                    || is_clamped(curve.knots().as_slice(), index_from_u32(curve.degree())) =>
            {
                let (knots, count) = knots(curve.knots().as_slice());
                let weights = curve.weights();
                let points = curve.control_points();
                let mut text = format!(
                    "7 {:?} 0 {:?} {:?} {count}\n",
                    u8::from(weights.is_some()),
                    curve.degree(),
                    points.len()
                );
                for (index, point) in points.iter().enumerate() {
                    let p = point.get();
                    write!(text, "{:?} {:?} {:?} ", p.x, p.y, p.z)
                        .map_err(|_| unsupported("BREP text"))?;
                    if let Some(weights) = &weights {
                        write!(text, "{:?} ", weights[index].get())
                            .map_err(|_| unsupported("BREP text"))?;
                    }
                }
                text.push_str(&knots);
                text.push('\n');
                (text, None)
            }
            _ => return Err(unsupported("edge curve family")),
        };
        let stated = edge
            .carrier
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get);
        let range = match (stated, &edge.ends) {
            (Some(range), _) => range,
            (None, Some(ends)) => {
                let (start, start_tolerance) = self.position(ir, ends.start.as_str())?;
                let (end, end_tolerance) = self.position(ir, ends.end.as_str())?;
                let tolerance = edge
                    .tolerance
                    .unwrap_or(ir.tolerances.linear)
                    .get()
                    .max(start_tolerance)
                    .max(end_tolerance);
                let range =
                    interval_from_ends(geometry, start, end, tolerance).ok_or_else(|| {
                        unsupported("edge ends do not bound an interval of the carrier")
                    })?;
                self.assumed.push(assumed_interval(id, range));
                range
            }
            (None, None) => {
                default_range.ok_or_else(|| unsupported("edge parameter interval is absent"))?
            }
        };
        if self.index.assumed.contains(id) {
            self.assumed.push(assumed_interval(id, range));
        }
        let ends_at = range;
        let range = match geometry {
            SolvedCurveGeometry::Parabola(parabola) => occt_parabola_range(parabola, range)
                .ok_or_else(|| unsupported("parabola parameter outside the finite range"))?,
            _ => range,
        };
        // The vertices reach the ends of the curve.
        let mut gap = 0.0_f64;
        if let Some(ends) = &edge.ends {
            for (vertex, t) in [(&ends.start, ends_at[0]), (&ends.end, ends_at[1])] {
                let at = curve_point_solved(EvaluationAdmission::Standard, geometry, t);
                if let Some(at) = finite_or_refusal(at)? {
                    let (point, _) = self.position(ir, vertex.as_str())?;
                    gap = gap.max(point.vector_from(at.get()).norm() * 1.1);
                }
            }
        }
        self.curves.push(text);
        self.held.push(curve.id.to_string());
        let mut children = Vec::new();
        if edge.ends.is_none() {
            return Err(unsupported("edge has no endpoint vertices"));
        }
        if let Some(ends) = &edge.ends {
            children.push((self.vertex(ir, ends.start.as_str())?, Sense::Forward));
            children.push((self.vertex(ir, ends.end.as_str())?, Sense::Reversed));
        }
        for (vertex, _) in &children {
            self.records[*vertex].data.widen(gap);
        }
        let tolerance = edge.tolerance.unwrap_or(ir.tolerances.linear).get();
        Ok(self.add(
            id,
            Data::Edge {
                tolerance,
                curve: Some(self.curves.len()),
                range,
                pcurves: Vec::new(),
            },
            children,
        ))
    }

    /// Adds the shell `id` with each of its faces that has a text form, or
    /// nothing where it has no such face.
    fn shell(&mut self, ir: &CadIr, id: &str, reversed: bool) -> Result<Option<usize>, CodecError> {
        let index = self.index;
        let shell = index
            .shells_by_id
            .get(id)
            .map(|&i| &ir.geometry.shells[i])
            .ok_or_else(|| unsupported("missing shell"))?;
        self.omitted
            .extend(shell.members.iter().map(|member| OmittedMember {
                id: member.as_str().to_owned(),
                reason: unsupported("shell member other than a face"),
            }));
        let mut faces = Vec::new();
        for &i in index.faces.get(shell.id.as_str()).into_iter().flatten() {
            let face = &ir.geometry.faces[i];
            match self.whole_face(ir, face) {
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
        Ok((!faces.is_empty()).then(|| self.add(id, Data::Text("Sh\n\n"), faces)))
    }

    /// Adds `face` and its sense against the positive chart of its surface.
    fn face(&mut self, ir: &CadIr, face: &Face) -> Result<(usize, Sense), CodecError> {
        let surface = self
            .index
            .surfaces_by_id
            .get(face.surface.as_str())
            .map(|&i| &ir.geometry.surfaces[i])
            .ok_or_else(|| unsupported("missing surface"))?;
        let solved = surface
            .geometry
            .solved()
            .ok_or_else(|| unsupported("surface family"))?;
        // The kernel refuses a negative radius and has no reversed torus.
        let (geometry, chart) = solved.unsigned();
        let sense = if chart.is_some_and(UnsignedChart::reverses_normal) {
            face.sense.reversed()
        } else {
            face.sense
        };
        let text = match geometry.as_ref() {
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
            SolvedSurfaceGeometry::Nurbs(surface)
                if (!surface.u_periodic()
                    || is_clamped(
                        surface.u_knots().as_slice(),
                        index_from_u32(surface.u_degree()),
                    ))
                    && (!surface.v_periodic()
                        || is_clamped(
                            surface.v_knots().as_slice(),
                            index_from_u32(surface.v_degree()),
                        ))
                    && !surface.normal_reversed() =>
            {
                let (u_knots, u_count) = knots(surface.u_knots().as_slice());
                let (v_knots, v_count) = knots(surface.v_knots().as_slice());
                let rational = surface.weight(0, 0).is_some();
                let mut text = format!(
                    "9 {:?} {:?} 0 0 {:?} {:?} {:?} {:?} {u_count} {v_count}\n",
                    u8::from(rational),
                    u8::from(rational),
                    surface.u_degree(),
                    surface.v_degree(),
                    surface.u_count(),
                    surface.v_count()
                );
                for u in 0..surface.u_count() {
                    for v in 0..surface.v_count() {
                        let p = surface
                            .pole(u, v)
                            .ok_or_else(|| unsupported("missing surface pole"))?
                            .get();
                        write!(text, "{:?} {:?} {:?} ", p.x, p.y, p.z)
                            .map_err(|_| unsupported("BREP text"))?;
                        if let Some(weight) = surface.weight(u, v) {
                            write!(text, "{:?} ", weight.get())
                                .map_err(|_| unsupported("BREP text"))?;
                        }
                    }
                }
                text.push_str(&u_knots);
                text.push_str(&v_knots);
                text.push('\n');
                text
            }
            _ => return Err(unsupported("surface family")),
        };
        self.surfaces.push(text);
        self.held.push(surface.id.to_string());
        let surface_index = self.surfaces.len();
        // The kernel measures the second parameter of a cone along its side.
        let side = match geometry.as_ref() {
            SolvedSurfaceGeometry::Cone(cone) => cone.half_angle().get().cos(),
            _ => 1.0,
        };
        let to_text = |uv: [f64; 2]| {
            let [u, v] = chart.map_or(uv, |chart| {
                let (sign, offset) = (chart.sign(), chart.offset());
                [0, 1].map(|axis| sign[axis].mul_add(uv[axis], offset[axis]))
            });
            [u, v / side]
        };
        let mut wires = Vec::new();
        for loop_id in face.loops.stated() {
            let boundary = self
                .index
                .loops_by_id
                .get(loop_id.as_str())
                .map(|&i| &ir.geometry.loops[i])
                .ok_or_else(|| unsupported("missing loop"))?;
            let LoopBoundary::Ring(ring) = &boundary.boundary else {
                return Err(unsupported("vertex loop"));
            };
            if !ring.vertex_uses().is_empty() {
                return Err(unsupported("anchored pole"));
            }
            let mut edges = Vec::new();
            for id in ring.coedges() {
                let coedge = self
                    .index
                    .coedges_by_id
                    .get(id.as_str())
                    .map(|&i| &ir.geometry.coedges[i])
                    .ok_or_else(|| unsupported("missing coedge"))?;
                if coedge.use_curve.is_some() {
                    return Err(unsupported("coedge-local curve"));
                }
                let image = self.images.get(coedge.id.as_str());
                let edge = self
                    .index
                    .edges_by_id
                    .get(coedge.edge.as_str())
                    .map(|&i| &ir.geometry.edges[i])
                    .ok_or_else(|| unsupported("missing edge"))?;
                if image.is_none() && self.is_degenerate(ir, edge) {
                    continue;
                }
                let edge = self.edge(ir, coedge.edge.as_str())?;
                if let Some(image) = image {
                    let in_face = if sense == Sense::Forward {
                        coedge.sense
                    } else {
                        coedge.sense.reversed()
                    };
                    self.add_image(edge, in_face, surface_index, image, to_text);
                }
                edges.push((edge, coedge.sense));
                self.held.push(coedge.id.to_string());
            }
            wires.push((
                self.add(loop_id.as_str(), Data::Text("Wi\n\n"), edges),
                sense,
            ));
        }
        let tolerance = face.tolerance.unwrap_or(ir.tolerances.linear).get();
        // Open CASCADE reads the line after the location of the surface to look
        // for a triangulation, so the flags do not start on it.
        Ok((
            self.add(
                face.id.as_str(),
                Data::Face {
                    tolerance,
                    surface: surface_index,
                },
                wires,
            ),
            sense,
        ))
    }
}

/// The angle of `point` on the conic of `frame` and radii `major`, `minor`,
/// when the point lies on the conic within `tolerance`.
fn conic_angle(
    center: Point3,
    frame: &OrthonormalFrame3,
    major: f64,
    minor: f64,
    point: Point3,
    tolerance: f64,
) -> Option<f64> {
    let offset = point.vector_from(center);
    let reference = *frame.reference().as_raw();
    let second = *frame.binormal().as_raw();
    let axial = offset.dot(*frame.axis().as_raw());
    let angle = (offset.dot(second) / minor).atan2(offset.dot(reference) / major);
    let on_conic = center
        .translated(reference, major * angle.cos())
        .translated(second, minor * angle.sin());
    (axial.abs() <= tolerance && on_conic.distance(point) <= tolerance).then_some(angle)
}

/// The parameter interval of an edge that runs from `start` to `end` in the
/// parameter direction of its carrier, when both ends lie on the carrier
/// within `tolerance`. Equal ends on a closed conic give one full turn.
pub(super) fn interval_from_ends(
    geometry: &SolvedCurveGeometry,
    start: Point3,
    end: Point3,
    tolerance: f64,
) -> Option<[f64; 2]> {
    let conic = |center: Point3, frame: &OrthonormalFrame3, major: f64, minor: f64| {
        let first = conic_angle(center, frame, major, minor, start, tolerance)?;
        let mut last = conic_angle(center, frame, major, minor, end, tolerance)?;
        if start.distance(end) <= tolerance {
            last = first + std::f64::consts::TAU;
        }
        while last <= first {
            last += std::f64::consts::TAU;
        }
        Some([first, last])
    };
    match geometry {
        SolvedCurveGeometry::Line(line) => {
            let origin = line.origin().get();
            let direction = Vector3::from(line.direction());
            let parameter = |point: Point3| {
                let t = point.vector_from(origin).dot(direction);
                (origin.translated(direction, t).distance(point) <= tolerance).then_some(t)
            };
            let [first, last] = [parameter(start)?, parameter(end)?];
            (last - first > tolerance).then_some([first, last])
        }
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            conic(circle.center().get(), circle.frame(), radius, radius)
        }
        SolvedCurveGeometry::Ellipse(ellipse) => conic(
            ellipse.center().get(),
            ellipse.frame(),
            ellipse.major_radius().get(),
            ellipse.minor_radius().get(),
        ),
        SolvedCurveGeometry::Nurbs(curve) if !curve.periodic() => {
            let knots = curve.knots().as_slice();
            let points = curve.control_points();
            let (first, last) = (knots.first()?, knots.last()?);
            let clamped_at = |point: Option<&cadmpeg_ir::units::FinitePoint3>, end: Point3| {
                point.is_some_and(|p| p.get().distance(end) <= tolerance)
            };
            (first < last && clamped_at(points.first(), start) && clamped_at(points.last(), end))
                .then_some([*first, *last])
        }
        _ => None,
    }
}

fn assumed_interval(edge: &str, [start, end]: [f64; 2]) -> String {
    format!(
        "FCStd export derives the interval [{start}, {end}] of edge {edge} from its end vertices"
    )
}

/// Whether a spline of `degree` starts and ends on its first and last pole.
fn is_clamped(knots: &[f64], degree: usize) -> bool {
    knots.len() > 2 * degree + 1
        && knots[..=degree].iter().all(|knot| *knot == knots[0])
        && knots[knots.len() - degree - 1..]
            .iter()
            .all(|knot| *knot == knots[knots.len() - 1])
}

fn knots(values: &[f64]) -> (String, usize) {
    let mut text = String::new();
    let mut count = 0;
    let mut index = 0;
    while index < values.len() {
        let start = index;
        let value = values[index];
        while index < values.len() && values[index] == value {
            index += 1;
        }
        write!(text, "{value:?}").unwrap_or_default();
        text.push(' ');
        text.push_str(&(index - start).to_string());
        text.push(' ');
        count += 1;
    }
    (text, count)
}

fn frame(point: Point3, frame: &OrthonormalFrame3) -> String {
    let normal = frame.axis().as_raw();
    let reference = frame.reference().as_raw();
    let second = Vector3::new(
        normal.y * reference.z - normal.z * reference.y,
        normal.z * reference.x - normal.x * reference.z,
        normal.x * reference.y - normal.y * reference.x,
    );
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        point.x,
        point.y,
        point.z,
        normal.x,
        normal.y,
        normal.z,
        reference.x,
        reference.y,
        reference.z,
        second.x,
        second.y,
        second.z
    )
}

pub(super) fn index<'a>(ir: &'a CadIr, assumed: &'a BTreeSet<String>) -> Index<'a> {
    let mut faces = BTreeMap::<_, Vec<_>>::new();
    let mut regions = BTreeMap::<_, Vec<_>>::new();
    for (i, f) in ir.geometry.faces.iter().enumerate() {
        faces.entry(f.shell.as_str()).or_default().push(i);
    }
    for (i, r) in ir.geometry.regions.iter().enumerate() {
        regions.entry(r.body.as_str()).or_default().push(i);
    }
    Index {
        assumed: assumed.iter().map(String::as_str).collect(),
        faces,
        regions,
        vertices_by_id: ir
            .geometry
            .vertices
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        points_by_id: ir
            .geometry
            .points
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        edges_by_id: ir
            .geometry
            .edges
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        curves_by_id: ir
            .geometry
            .curves
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        shells_by_id: ir
            .geometry
            .shells
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        surfaces_by_id: ir
            .geometry
            .surfaces
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        loops_by_id: ir
            .geometry
            .loops
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        coedges_by_id: ir
            .geometry
            .coedges
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
    }
}
/// The text B-rep of `body`, whose topology is complete, with each of its faces
/// that has a text form. A region that lacks a face is written as a compound
/// of its shells.
/// Adds `body` and returns the shape that states it, before its transform.
fn add_body(shapes: &mut Shapes<'_>, ir: &CadIr, body: &Body) -> Result<usize, CodecError> {
    let mut regions = Vec::new();
    let first_omitted = shapes.omitted.len();
    let topology = shapes.index;
    for &i in topology.regions.get(body.id.as_str()).into_iter().flatten() {
        let region = &ir.geometry.regions[i];
        shapes.open = false;
        let mut shells = Vec::new();
        for (index, id) in region.stated_shells().enumerate() {
            let Some(shell) = shapes.shell(ir, id.as_str(), index != 0)? else {
                // Void shells bound no solid without the outer one.
                shapes.open |= index == 0;
                continue;
            };
            let sense = if index == 0 {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            shells.push((shell, sense));
        }
        if shells.is_empty() {
            continue;
        }
        let index = if body.kind == BodyKind::Solid && !shapes.open {
            shapes.add(region.id.as_str(), Data::Text("So\n\n"), shells)
        } else {
            shapes.add(region.id.as_str(), Data::Text("Co\n\n"), shells)
        };
        regions.push((index, Sense::Forward));
    }
    if regions.is_empty() {
        return Err(match shapes.omitted.drain(first_omitted..).next() {
            Some(member) => member.reason,
            None => unsupported("body has no face"),
        });
    }
    let root = if regions.len() == 1 {
        regions[0].0
    } else {
        shapes.add(body.id.as_str(), Data::Text("Co\n\n"), regions)
    };
    shapes.held.push(body.id.to_string());
    Ok(root)
}

/// The text of `shapes` with one root: the one use, or a compound of `uses`.
fn text(shapes: &Shapes<'_>, uses: &[(usize, Option<Transform>)]) -> String {
    let count = shapes.records.len() + usize::from(uses.len() != 1);
    let mut located = 0_usize;
    let mut locations = String::new();
    let mut roots = Vec::with_capacity(uses.len());
    for (root, transform) in uses {
        let location = transform.map_or(0, |transform| {
            located += 1;
            locations.push('1');
            for value in transform.affine_rows().into_iter().flatten() {
                write!(locations, " {value:?}").unwrap_or_default();
            }
            locations.push('\n');
            located
        });
        roots.push(format!("+{} {location}", count - root));
    }
    let mut text = format!(
        "CASCADE Topology V3, (c) Open Cascade\nLocations {located}\n{locations}Curve2ds {}\n{}Curves {}\n{}Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces {}\n{}Triangulations 0\nTShapes {count}\n",
        shapes.curves_2d.len(),
        shapes.curves_2d.concat(),
        shapes.curves.len(),
        shapes.curves.concat(),
        shapes.surfaces.len(),
        shapes.surfaces.concat()
    );
    for Shape { data, children, .. } in &shapes.records {
        data.write(&mut text);
        text.push_str("0101000\n");
        for (index, sense) in children {
            text.push(if *sense == Sense::Forward { '+' } else { '-' });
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
    text
}

fn written(shapes: Shapes<'_>, uses: &[(usize, Option<Transform>)]) -> WrittenBody {
    let bytes = text(&shapes, uses).into_bytes();
    let mut held: BTreeSet<String> = shapes.held.into_iter().collect();
    held.extend(shapes.records.into_iter().map(|shape| shape.id));
    WrittenBody {
        bytes,
        held,
        omitted: shapes.omitted,
        assumed: shapes.assumed,
    }
}

fn shapes<'a>(index: &'a Index<'a>, images: &'a Images) -> Shapes<'a> {
    Shapes {
        index,
        images,
        records: Vec::new(),
        ids: BTreeMap::new(),
        held: Vec::new(),
        curves: Vec::new(),
        curves_2d: Vec::new(),
        surfaces: Vec::new(),
        omitted: Vec::new(),
        assumed: Vec::new(),
        open: false,
    }
}

pub(super) fn body(
    index: &Index<'_>,
    images: &Images,
    ir: &CadIr,
    body: &Body,
) -> Result<WrittenBody, CodecError> {
    let mut shapes = shapes(index, images);
    let root = add_body(&mut shapes, ir, body)?;
    Ok(written(shapes, &[(root, body.transform)]))
}

/// One text B-rep of every placed body, or `None` where no body has a text
/// form. A body that has none is an omitted member.
pub(super) fn placed_bodies(
    index: &Index<'_>,
    images: &Images,
    ir: &CadIr,
    placed: &[(BodyId, Transform)],
) -> Result<Option<WrittenBody>, CodecError> {
    let mut shapes = shapes(index, images);
    let mut roots = BTreeMap::new();
    for body in &ir.geometry.bodies {
        if !placed.iter().any(|(id, _)| *id == body.id) {
            continue;
        }
        match add_body(&mut shapes, ir, body) {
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
    Ok((!uses.is_empty()).then(|| written(shapes, &uses)))
}
