// SPDX-License-Identifier: Apache-2.0
//! The roles of an attachment that the stored geometry of its references and
//! the stored frame prove (`docs/formats/freecad_fcstd.md` §8, Attachment
//! roles).

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::construction::{Relation, ScalarDimension};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::{curve_tangent_solved, finite_or_refusal};
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{interpolate, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{Edge, Face, Point, Sense, Vertex};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, Tolerances};

use super::sketches::{support_links, Attached, Scope};
use super::Source;
use crate::attachment::map_mode_name;
use crate::design::resolve::index_occurrences;
use crate::design::stored::StoredValue;
use crate::native::PropertyRecord;
use crate::topology_transfer::TopologyOccurrence;

const NORMAL_TO_EDGE: &str = "NormalToEdge";
const TANGENT_PLANE: &str = "TangentPlane";

/// Whether the roles of attachment mode `mode` need the stored geometry.
pub(super) fn needs_geometry(mode: &str) -> bool {
    matches!(mode, NORMAL_TO_EDGE | TANGENT_PLANE)
}

/// The stored shapes of a document, by the names that links give their
/// edges, faces, and vertices.
pub(super) struct AttachedGeometry<'a> {
    tolerances: Tolerances,
    names: HashMap<(&'a str, &'a str, usize), Option<&'a str>>,
    edges: HashMap<&'a str, &'a Edge>,
    curves: HashMap<&'a str, &'a Curve>,
    faces: HashMap<&'a str, &'a Face>,
    surfaces: HashMap<&'a str, &'a Surface>,
    vertices: HashMap<&'a str, &'a Vertex>,
    points: HashMap<&'a str, &'a Point>,
    /// The point and the tangent of an edge on a curve that is neither a line
    /// nor a circle, by the edge and the bits of the fraction of its parameter
    /// range where a plane is normal to it.
    evaluated: HashMap<(&'a str, u64), (Point3, Vector3)>,
}

/// The role of one reference of an attachment.
pub(super) struct ProvenRole {
    /// The index of the reference among the links of the support.
    pub(super) reference: usize,
    /// How the reference constrains the whole plane.
    pub(super) relation: Relation,
    pub(super) value: Option<ScalarDimension>,
    pub(super) reversed: Option<bool>,
}

/// The frame of an attached object before `MapReversed` and
/// `AttachmentOffset`.
struct AttachedFrame {
    origin: Point3,
    normal: Vector3,
}

impl AttachedFrame {
    fn of(placement: Transform, offset: Transform, flipped: bool) -> Option<Self> {
        let frame = placement.compose(offset.try_inverse_affine().ok()?).ok()?;
        let z = if flipped { -1.0 } else { 1.0 };
        Some(Self {
            origin: frame.apply_point(Point3::new(0.0, 0.0, 0.0))?.get(),
            normal: frame.apply_vector(Vector3::new(0.0, 0.0, z))?.get(),
        })
    }
}

/// A shape that an object stores, and the placement of the object.
struct StoredShape<'a> {
    property: &'a PropertyRecord,
    placement: Transform,
}

impl StoredShape<'_> {
    fn point(&self, point: Point3) -> Option<Point3> {
        self.placement.apply_point(point).map(FinitePoint3::get)
    }

    fn vector(&self, vector: Vector3) -> Option<Vector3> {
        self.placement.apply_vector(vector).map(FiniteVector3::get)
    }
}

/// A point of an edge and the unit tangent there, along the edge's stored
/// direction.
struct Station {
    point: Point3,
    tangent: Vector3,
    /// Whether the curve's parameter is proportional to its arc length.
    by_length: bool,
}

/// How a plane is normal to an edge.
struct NormalToEdge {
    /// Whether the plane's normal is against the edge's direction.
    against: bool,
    /// Whether the fraction of the parameter range is that of the arc length.
    by_length: bool,
}

impl<'a> AttachedGeometry<'a> {
    /// The stored shapes of `topology`. An edge that an object of
    /// `properties` is normal to is evaluated there.
    pub(super) fn of(
        ctx: &DecodeContext<'_>,
        source: &Source<'a>,
        properties: &'a [PropertyRecord],
        topology: &'a Topology,
        occurrences: &'a [TopologyOccurrence],
        tolerances: Tolerances,
    ) -> Result<Self, ResourceLimit> {
        let mut geometry = Self {
            tolerances,
            names: index_occurrences(occurrences),
            edges: topology
                .edges
                .iter()
                .rev()
                .map(|edge| (edge.id.as_str(), edge))
                .collect(),
            curves: topology
                .curves
                .iter()
                .rev()
                .map(|curve| (curve.id.as_str(), curve))
                .collect(),
            faces: topology
                .faces
                .iter()
                .rev()
                .map(|face| (face.id.as_str(), face))
                .collect(),
            surfaces: topology
                .surfaces
                .iter()
                .rev()
                .map(|surface| (surface.id.as_str(), surface))
                .collect(),
            vertices: topology
                .vertices
                .iter()
                .rev()
                .map(|vertex| (vertex.id.as_str(), vertex))
                .collect(),
            points: topology
                .points
                .iter()
                .rev()
                .map(|point| (point.id.as_str(), point))
                .collect(),
            evaluated: HashMap::new(),
        };
        for property in properties.iter().filter(|property| {
            property.name == "MapMode" && map_mode_name(property) == Some(NORMAL_TO_EDGE)
        }) {
            let object = property.owner.as_str();
            let Some(fraction) = source
                .property(object, "MapPathParameter")
                .and_then(stored_float)
            else {
                continue;
            };
            if let [(owner, subelements)] = support_links(source, object).as_slice() {
                if let (Some(shape), [name]) =
                    (source.property(owner, "Shape"), subelements.as_slice())
                {
                    geometry.evaluate(ctx, &shape.id, name, fraction.get())?;
                }
            }
        }
        Ok(geometry)
    }

    /// Evaluates the edge `name` of the shape property `shape` at `fraction`,
    /// where its curve is neither a line nor a circle.
    fn evaluate(
        &mut self,
        ctx: &DecodeContext<'_>,
        shape: &str,
        name: &str,
        fraction: f64,
    ) -> Result<(), ResourceLimit> {
        let Some(edge) = self
            .id(shape, "Edge", name)
            .and_then(|id| self.edges.get(id).copied())
        else {
            return Ok(());
        };
        let curve = edge
            .curve()
            .and_then(|id| self.curves.get(id.as_str()).copied())
            .and_then(|curve| curve.geometry.solved()?.flattened());
        let parameter = edge.param_range().and_then(|range| {
            let [start, end] = range.get();
            interpolate(start, end, fraction)
        });
        let (Some(curve), Some(parameter)) = (curve, parameter) else {
            return Ok(());
        };
        let curve = curve.as_ref();
        if !matches!(
            curve,
            SolvedCurveGeometry::Ellipse(_)
                | SolvedCurveGeometry::Parabola(_)
                | SolvedCurveGeometry::Hyperbola(_)
                | SolvedCurveGeometry::Nurbs(_)
        ) {
            return Ok(());
        }
        let point = finite_or_refusal(curve_point_solved(ctx, curve, parameter.get()))?;
        let tangent = finite_or_refusal(curve_tangent_solved(ctx, curve, parameter.get()))?;
        if let (Some(point), Some(tangent)) = (point, tangent.and_then(|along| along.get().unit()))
        {
            self.evaluated.insert(
                (edge.id.as_str(), fraction.to_bits()),
                (point.get(), tangent),
            );
        }
        Ok(())
    }

    /// The record of the subelement `name`, such as `Edge5`, of the shape that
    /// the property `shape` stores.
    fn id(&self, shape: &str, kind: &str, name: &str) -> Option<&'a str> {
        let number = name
            .rsplit('.')
            .next()?
            .strip_prefix(kind)?
            .parse::<usize>()
            .ok()?;
        *self.names.get(&(shape, kind, number))?
    }

    fn is_same_point(&self, first: Point3, second: Point3) -> bool {
        first.distance(second) <= self.tolerances.linear.get()
    }

    /// Whether two unit vectors have one line of direction.
    fn is_same_line(&self, first: Vector3, second: Vector3) -> bool {
        first.cross(second).norm() <= self.tolerances.angular.get()
    }

    /// The point of the edge `name` of `shape` at `fraction` of its stored
    /// parameter range.
    fn station(
        &self,
        shape: &StoredShape<'_>,
        name: &str,
        fraction: f64,
    ) -> Result<Station, &'static str> {
        const OVERFLOW: &str = "the point on the picked edge is not finite";
        let edge = self
            .id(&shape.property.id, "Edge", name)
            .and_then(|id| self.edges.get(id))
            .ok_or("the decoder reads no stored edge of that name")?;
        let curve = edge
            .curve()
            .and_then(|id| self.curves.get(id.as_str()))
            .and_then(|curve| curve.geometry.solved()?.flattened())
            .ok_or("the picked edge has no curve that the decoder reads")?;
        let [start, end] = edge
            .param_range()
            .ok_or("the picked edge has no parameter range")?
            .get();
        let parameter = interpolate(start, end, fraction)
            .ok_or("its MapPathParameter is not from 0 to 1")?
            .get();
        let (point, tangent, by_length) = match curve.as_ref() {
            SolvedCurveGeometry::Line(line) => {
                let tangent = *line.direction().as_raw();
                let point = line.origin().get().translated(tangent, parameter);
                (point, tangent, true)
            }
            SolvedCurveGeometry::Circle(circle) => {
                let (sin, cos) = parameter.portable_sin_cos();
                let x = *circle.frame().reference().as_raw();
                let y = *circle.frame().binormal().as_raw();
                (
                    circle
                        .center()
                        .get()
                        .translated(x.scale(cos) + y.scale(sin), circle.radius().get()),
                    y.scale(cos) - x.scale(sin),
                    true,
                )
            }
            SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
            | SolvedCurveGeometry::Nurbs(_) => {
                let (point, tangent) = self
                    .evaluated
                    .get(&(edge.id.as_str(), fraction.to_bits()))
                    .ok_or("the picked edge has no point and tangent at MapPathParameter")?;
                (*point, *tangent, false)
            }
            _ => return Err("the picked edge is on a curve of another kind"),
        };
        Ok(Station {
            point: shape.point(point).ok_or(OVERFLOW)?,
            tangent: shape.vector(tangent).ok_or(OVERFLOW)?,
            by_length,
        })
    }

    /// How a plane with `frame` is normal to an edge at `fraction` of the
    /// edge's parameter range from its start.
    fn normal_to_edge(
        &self,
        shape: &StoredShape<'_>,
        name: &str,
        fraction: f64,
        frame: &AttachedFrame,
    ) -> Result<NormalToEdge, &'static str> {
        let station = self.station(shape, name, fraction)?;
        if !self.is_same_point(station.point, frame.origin) {
            return Err("its frame is not at MapPathParameter on the picked edge");
        }
        if !self.is_same_line(station.tangent, frame.normal) {
            return Err("the normal of its frame is not along the picked edge at MapPathParameter");
        }
        Ok(NormalToEdge {
            against: station.tangent.dot(frame.normal) < 0.0,
            by_length: station.by_length,
        })
    }

    /// Whether a plane that is tangent to the face `face` at the vertex
    /// `vertex` has its normal against the outward normal of the face.
    fn tangent_plane(
        &self,
        (face_shape, face): (&StoredShape<'_>, &str),
        (vertex_shape, vertex): (&StoredShape<'_>, &str),
        frame: &AttachedFrame,
    ) -> Result<bool, &'static str> {
        const OVERFLOW: &str = "the picked face or vertex has no finite place";
        let face = self
            .id(&face_shape.property.id, "Face", face)
            .and_then(|id| self.faces.get(id))
            .ok_or("the decoder reads no stored face of that name")?;
        let surface = self
            .surfaces
            .get(face.surface.as_str())
            .and_then(|surface| surface.geometry.solved()?.flattened())
            .ok_or("the picked face has no surface that the decoder reads")?;
        let SolvedSurfaceGeometry::Cylinder(cylinder) = surface.as_ref() else {
            return Err("the picked face is not a cylinder");
        };
        let at = self
            .id(&vertex_shape.property.id, "Vertex", vertex)
            .and_then(|id| self.vertices.get(id))
            .and_then(|vertex| self.points.get(vertex.point.as_str()))
            .ok_or("the decoder reads no stored vertex of that name")?;
        let at = vertex_shape.point(at.position().get()).ok_or(OVERFLOW)?;
        let origin = face_shape.point(cylinder.origin().get()).ok_or(OVERFLOW)?;
        let axis = face_shape
            .vector(*cylinder.frame().axis().as_raw())
            .ok_or(OVERFLOW)?;
        if !self.is_same_point(at, frame.origin) {
            return Err("its frame is not at the picked vertex");
        }
        let from_origin = at.vector_from(origin);
        let radial = from_origin - axis.scale(from_origin.dot(axis));
        if (radial.norm() - cylinder.radius().get()).abs() > self.tolerances.linear.get() {
            return Err("the picked vertex is not on the picked face");
        }
        let away = radial
            .unit()
            .ok_or("the picked vertex is on the axis of the picked face")?;
        if !self.is_same_line(away, frame.normal) {
            return Err("its frame is not tangent to the picked face at the picked vertex");
        }
        let along = away.dot(frame.normal) > 0.0;
        Ok(along != matches!(face.sense, Sense::Forward))
    }
}

/// The shape that `object` stores.
fn stored_shape<'a>(scope: &Scope<'a>, object: &str) -> Result<StoredShape<'a>, &'static str> {
    Ok(StoredShape {
        property: scope
            .source
            .property(object, "Shape")
            .ok_or("a reference stores no shape")?,
        placement: stored_transform(scope, object, "Placement")
            .ok_or("the placement of a reference is not readable")?,
    })
}

/// The placement property `name` of `object`: the identity where the object
/// stores none, and `None` where it is not readable.
fn stored_transform(scope: &Scope<'_>, object: &str, name: &str) -> Option<Transform> {
    match scope.source.property(object, name) {
        Some(property) => crate::placement::placement_matrix_unreported(property)
            .map(crate::native::frame::FiniteFrame::transform),
        None => Some(Transform::identity()),
    }
}

fn stored_float(property: &PropertyRecord) -> Option<FiniteReal> {
    match property.values() {
        [value] if value.tag == "Float" => value
            .attributes
            .get("value")?
            .parse()
            .ok()
            .and_then(FiniteReal::new),
        _ => None,
    }
}

/// The roles that attachment mode `mode` gives the references `links`, where
/// the stored frame of the object agrees with them, or why they are not
/// stated:
/// - `NormalToEdge` with one edge: the plane contains the point of the edge
///   at the fraction `MapPathParameter` of its parameter range from the
///   start, and is perpendicular to the edge there;
/// - `TangentPlane` with a cylindrical face and a vertex on it: the plane is
///   tangent to the face, and contains the vertex.
pub(super) fn roles(
    scope: &Scope<'_>,
    attached: &Attached<'_>,
    links: &[(String, Vec<String>)],
    mode: &str,
) -> Result<Vec<ProvenRole>, &'static str> {
    let object = attached.object.ok_or("it has no stored object")?;
    if scope.by_object.get(object).is_some_and(|record| {
        matches!(
            record.type_name.as_str(),
            "PartDesign::Line" | "PartDesign::Point"
        )
    }) {
        return Err("the object is not a plane");
    }
    let geometry = scope
        .attached_geometry
        .as_ref()
        .ok_or("the stored geometry is not read")?;
    if scope.source.property(object, "Placement").is_none() {
        return Err("it stores no frame");
    }
    let frame = stored_transform(scope, object, "Placement")
        .zip(stored_transform(scope, object, "AttachmentOffset"))
        .and_then(|(placement, offset)| {
            let flipped = scope
                .source
                .property(object, "MapReversed")
                .and_then(crate::native::PropertyRecord::sole_flag)
                .unwrap_or(false);
            AttachedFrame::of(placement, offset, flipped)
        })
        .ok_or("its stored frame is not readable")?;
    let named = links
        .iter()
        .map(|(object, subelements)| match subelements.as_slice() {
            [name] => Some((object.as_str(), name.as_str())),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("a reference names a whole object")?;
    match (mode, named.as_slice()) {
        (NORMAL_TO_EDGE, [(owner, name)]) => {
            let fraction = scope
                .source
                .property(object, "MapPathParameter")
                .and_then(stored_float)
                .ok_or("it stores no readable MapPathParameter")?;
            let NormalToEdge { against, by_length } = geometry.normal_to_edge(
                &stored_shape(scope, owner)?,
                name,
                fraction.get(),
                &frame,
            )?;
            let value = scope
                .parameters
                .get(&(attached.feature, "MapPathParameter"))
                .filter(|parameter| {
                    matches!(&parameter.value, Some(StoredValue::Real(value)) if *value == fraction)
                })
                .map_or(Dimension::Literal(fraction), |parameter| {
                    Dimension::Parameter(parameter.id.clone())
                });
            // The two fractions agree at the ends of the edge.
            let at_end =
                matches!(&value, Dimension::Literal(value) if [0.0, 1.0].contains(&value.get()));
            let value = if by_length || at_end {
                ScalarDimension::Ratio(value)
            } else {
                ScalarDimension::ParameterRatio(value)
            };
            Ok(vec![
                ProvenRole {
                    reference: 0,
                    relation: Relation::AtParameter,
                    value: Some(value),
                    reversed: Some(false),
                },
                ProvenRole {
                    reference: 0,
                    relation: Relation::Perpendicular,
                    value: None,
                    reversed: Some(against),
                },
            ])
        }
        (NORMAL_TO_EDGE, _) => Err("its references are not one edge"),
        (TANGENT_PLANE, [(face_owner, face), (vertex_owner, vertex)]) => {
            let against = geometry.tangent_plane(
                (&stored_shape(scope, face_owner)?, *face),
                (&stored_shape(scope, vertex_owner)?, *vertex),
                &frame,
            )?;
            Ok(vec![
                ProvenRole {
                    reference: 0,
                    relation: Relation::Tangent,
                    value: None,
                    reversed: Some(against),
                },
                ProvenRole {
                    reference: 1,
                    relation: Relation::Coincident,
                    value: None,
                    reversed: None,
                },
            ])
        }
        (TANGENT_PLANE, _) => Err("its references are not a face and a vertex"),
        _ => Err("no stored file shows the roles of the mode"),
    }
}
