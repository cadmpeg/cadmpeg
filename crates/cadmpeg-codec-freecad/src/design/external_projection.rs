// SPDX-License-Identifier: Apache-2.0
//! Projection of uncached `ExternalGeometry` links from decoded shape topology
//! onto a sketch's local plane.
//!
//! `FreeCAD` versions before 1.0 store `ExternalGeometry` links without a
//! cached `ExternalGeo` list. When the linked object's `Shape` payload is in
//! the same coordinate container and its edge or vertex has analytic geometry
//! that projects onto the sketch plane, orthogonal projection recovers the
//! planar curve so constraints referencing its endpoints or center resolve.

use std::collections::HashMap;

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::topology::{Edge, Point, Vertex};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint2;

use super::sketch_curve::SketchCurve;

use crate::brep::topology_transfer::TopologyOccurrence;
use crate::brep::ShapePayloadMeta;
use crate::native::PropertyRecord;
use crate::product::ParentMap;

/// Minimum projected segment length in millimetres treated as a line rather
/// than a degenerate point.
const MIN_LINE_LENGTH: f64 = 1.0e-7;

/// Maximum deviation from 1.0 of `|circle_axis · sketch_normal|` for an
/// exact circular projection.
const PARALLEL_NORMAL_TOLERANCE: f64 = 1.0e-6;

/// Relative scale tolerance when checking that a shape transform preserves
/// circle radii.
const UNIT_SCALE_TOLERANCE: f64 = 1.0e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubElement {
    Edge(usize),
    Vertex(usize),
}

impl SubElement {
    fn parse(name: &str) -> Option<Self> {
        let indexed = match name.rsplit_once('.') {
            Some((path, indexed)) => path
                .rsplit('.')
                .next()
                .is_some_and(|segment| segment.starts_with(';'))
                .then_some(indexed)?,
            None => name,
        };
        let number = |digits: &str| {
            (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                .then(|| digits.parse::<usize>().ok())
                .flatten()
                .filter(|index| *index > 0)
        };
        if let Some(digits) = indexed.strip_prefix("Edge") {
            return number(digits).map(Self::Edge);
        }
        if let Some(digits) = indexed.strip_prefix("Vertex") {
            return number(digits).map(Self::Vertex);
        }
        None
    }
}

/// Indexed topology of stored shapes for projecting uncached external geometry.
pub(super) struct ExternalShapes<'a> {
    parents: &'a ParentMap<'a>,
    shape_property: HashMap<&'a str, &'a str>,
    edges: HashMap<(&'a str, usize), Option<&'a str>>,
    vertices: HashMap<(&'a str, usize), Option<&'a str>>,
    placements: HashMap<&'a str, Option<Transform>>,
    edge_records: HashMap<&'a str, &'a Edge>,
    vertex_records: HashMap<&'a str, &'a Vertex>,
    point_records: HashMap<&'a str, &'a Point>,
    curve_records: HashMap<&'a str, &'a Curve>,
}

impl<'a> ExternalShapes<'a> {
    /// Builds the topology index only when the document contains at least one
    /// sketch with `ExternalGeometry` links and no `ExternalGeo` cache.
    pub(super) fn new(
        ir: &'a CadIr,
        properties: &'a [PropertyRecord],
        payloads: &'a [ShapePayloadMeta],
        occurrences: &'a [TopologyOccurrence],
        parents: &'a ParentMap<'a>,
    ) -> Self {
        let mut index = Self {
            parents,
            shape_property: HashMap::new(),
            edges: HashMap::new(),
            vertices: HashMap::new(),
            placements: HashMap::new(),
            edge_records: HashMap::new(),
            vertex_records: HashMap::new(),
            point_records: HashMap::new(),
            curve_records: HashMap::new(),
        };
        let has_uncached_external = properties
            .iter()
            .any(|property| property.name == "ExternalGeometry" && !property.links().is_empty());
        if !has_uncached_external {
            return index;
        }
        let mut shape_counts = HashMap::<&str, usize>::new();
        for property in properties {
            if property.name == "Shape" && property.type_name == "Part::PropertyPartShape" {
                *shape_counts.entry(property.owner.as_str()).or_insert(0) += 1;
                index
                    .shape_property
                    .insert(property.owner.as_str(), property.id.as_str());
            }
        }
        index
            .shape_property
            .retain(|owner, _| shape_counts.get(owner) == Some(&1));

        for occurrence in occurrences {
            let id = occurrence.topology_id.as_str();
            match occurrence.indexed_name {
                "Edge" => insert_consistent(
                    &mut index.edges,
                    (occurrence.property.as_str(), occurrence.source_index),
                    id,
                ),
                "Vertex" => insert_consistent(
                    &mut index.vertices,
                    (occurrence.property.as_str(), occurrence.source_index),
                    id,
                ),
                _ => {}
            }
        }
        let keys = payloads
            .iter()
            .map(|payload| {
                (
                    crate::native::id_key(&payload.id),
                    payload.property.as_str(),
                )
            })
            .collect::<HashMap<_, _>>();
        for body in &ir.geometry.bodies {
            let property =
                crate::native::payload_of(body.id.as_str(), |key| keys.contains_key(key))
                    .and_then(|key| keys.get(key));
            let Some(property) = property else {
                continue;
            };
            let placement = body.transform.unwrap_or_else(Transform::identity);
            insert_consistent(&mut index.placements, *property, placement);
        }
        let geometry = &ir.geometry;
        index.edge_records = geometry
            .edges
            .iter()
            .map(|edge| (edge.id.as_str(), edge))
            .collect();
        index.vertex_records = geometry
            .vertices
            .iter()
            .map(|vertex| (vertex.id.as_str(), vertex))
            .collect();
        index.point_records = geometry
            .points
            .iter()
            .map(|point| (point.id.as_str(), point))
            .collect();
        index.curve_records = geometry
            .curves
            .iter()
            .map(|curve| (curve.id.as_str(), curve))
            .collect();
        index
    }

    /// Projects `subelement` of `target_object` onto `sketch_frame` when both
    /// objects share one coordinate container and the subelement has analytic
    /// geometry that projects cleanly.
    pub(super) fn project(
        &self,
        sketch_object: &str,
        sketch_frame: &FrameValue,
        target_object: &str,
        subelements: &[String],
    ) -> Option<SketchCurve> {
        let [subelement] = subelements else {
            return None;
        };
        if self.parents.coordinate(sketch_object) != self.parents.coordinate(target_object) {
            return None;
        }
        let sub = SubElement::parse(subelement)?;
        let property = *self.shape_property.get(target_object)?;
        let placement = (*self.placements.get(property)?)?;
        match sub {
            SubElement::Vertex(number) => {
                self.project_vertex(property, number, placement, sketch_frame)
            }
            SubElement::Edge(number) => {
                self.project_edge(property, number, placement, sketch_frame)
            }
        }
    }

    fn vertex_position(&self, vertex_id: &str, placement: Transform) -> Option<Point3> {
        let vertex = self.vertex_records.get(vertex_id)?;
        let point = self.point_records.get(vertex.point.as_str())?;
        Some(placement.apply_point(point.position().get())?.get())
    }

    fn project_vertex(
        &self,
        property: &str,
        number: usize,
        placement: Transform,
        frame: &FrameValue,
    ) -> Option<SketchCurve> {
        let vertex_id = (*self.vertices.get(&(property, number))?)?;
        let world = self.vertex_position(vertex_id, placement)?;
        Some(SketchCurve::Point {
            position: project_point(frame, world)?.get(),
        })
    }

    fn project_edge(
        &self,
        property: &str,
        number: usize,
        placement: Transform,
        frame: &FrameValue,
    ) -> Option<SketchCurve> {
        let edge_id = (*self.edges.get(&(property, number))?)?;
        let edge = self.edge_records.get(edge_id)?;
        let curve = self.curve_records.get(edge.curve()?.as_str())?;
        let solved = curve.geometry.solved()?.flattened()?;
        match solved.as_ref() {
            SolvedCurveGeometry::Line(_) => {
                let ends = edge.ends.as_ref()?;
                let p_start = self.vertex_position(ends.start.as_str(), placement)?;
                let p_end = self.vertex_position(ends.end.as_str(), placement)?;
                let start = project_point(frame, p_start)?.get();
                let end = project_point(frame, p_end)?.get();
                let du = end.u - start.u;
                let dv = end.v - start.v;
                if du.portable_hypot(dv) > MIN_LINE_LENGTH {
                    Some(SketchCurve::Line { start, end })
                } else {
                    Some(SketchCurve::Point { position: start })
                }
            }
            SolvedCurveGeometry::Circle(circle) => {
                let x_vec = placement
                    .apply_vector(*circle.frame().reference().as_raw())?
                    .get();
                let y_raw = circle
                    .frame()
                    .axis()
                    .as_raw()
                    .cross(*circle.frame().reference().as_raw());
                let y_vec = placement.apply_vector(y_raw)?.get();
                let x_scale = vector_length(x_vec);
                let y_scale = vector_length(y_vec);
                if (x_scale - y_scale).abs() > UNIT_SCALE_TOLERANCE * x_scale.max(1.0)
                    || x_scale <= MIN_LINE_LENGTH
                    || dot(x_vec, y_vec).abs() > UNIT_SCALE_TOLERANCE * x_scale * y_scale
                {
                    return None;
                }
                let sweep_axis = x_vec.cross(y_vec);
                let sweep_len = vector_length(sweep_axis);
                if sweep_len <= MIN_LINE_LENGTH {
                    return None;
                }
                let normal_dot = dot(sweep_axis, *frame.z_axis.as_raw()) / sweep_len;
                if 1.0 - normal_dot.abs() > PARALLEL_NORMAL_TOLERANCE {
                    return None;
                }
                let radius = PositiveLength::new(circle.radius().get() * x_scale)?;
                let center_world = placement.apply_point(circle.center().get())?.get();
                let center = project_point(frame, center_world)?;
                let is_closed = match &edge.ends {
                    None => true,
                    Some(ends) => ends.start == ends.end,
                };
                if is_closed {
                    return Some(SketchCurve::Circle {
                        center: center.get(),
                        radius: Length::from(radius),
                    });
                }
                let ends = edge.ends.as_ref()?;
                let p_start = self.vertex_position(ends.start.as_str(), placement)?;
                let p_end = self.vertex_position(ends.end.as_str(), placement)?;
                let a = project_point(frame, p_start)?;
                let b = project_point(frame, p_end)?;
                let angle_a =
                    (a.get().v - center.get().v).portable_atan2(a.get().u - center.get().u);
                let angle_b =
                    (b.get().v - center.get().v).portable_atan2(b.get().u - center.get().u);
                let (start_angle, end_angle) = if normal_dot > 0.0 {
                    (Angle::new(angle_a)?, Angle::new(angle_b)?)
                } else {
                    (Angle::new(angle_b)?, Angle::new(angle_a)?)
                };
                Some(SketchCurve::Arc {
                    center,
                    radius,
                    start_angle,
                    end_angle,
                })
            }
            _ => None,
        }
    }
}

fn project_point(frame: &FrameValue, world: Point3) -> Option<FinitePoint2> {
    let origin = frame.origin.get();
    let delta = Vector3::new(world.x - origin.x, world.y - origin.y, world.z - origin.z);
    let u = dot(delta, *frame.x_axis.as_raw());
    let v = dot(delta, *frame.y_axis.as_raw());
    FinitePoint2::new(Point2::new(u, v))
}

fn dot(a: Vector3, b: Vector3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn vector_length(v: Vector3) -> f64 {
    v.x.portable_hypot(v.y).portable_hypot(v.z)
}

#[cfg(test)]
mod tests;
