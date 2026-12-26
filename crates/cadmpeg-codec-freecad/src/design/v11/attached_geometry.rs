// SPDX-License-Identifier: Apache-2.0
//! The roles of an attachment that the stored geometry of its references and
//! the stored frame prove (`docs/formats/freecad_fcstd.md` §8, Attachment
//! roles).

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::design::construction::{Relation, ScalarDimension, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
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

use super::sketches::{support_links, Attached, Scope, Targets};
use super::Source;
use crate::attachment::map_mode_name;
use crate::design::resolve::index_occurrences;
use crate::design::stored::StoredValue;
use crate::native::PropertyRecord;
use crate::topology_transfer::TopologyOccurrence;

const TWO_POINT_LINE: &str = "TwoPointLine";
const NORMAL_TO_EDGE: &str = "NormalToEdge";
const TANGENT_PLANE: &str = "TangentPlane";

pub(super) fn needs_geometry(mode: &str) -> bool {
    matches!(mode, NORMAL_TO_EDGE | TANGENT_PLANE | TWO_POINT_LINE)
}

pub(super) struct AttachedGeometry<'a> {
    tolerances: Tolerances,
    names: HashMap<(&'a str, &'a str, usize), Option<&'a str>>,
    edges: HashMap<&'a str, &'a Edge>,
    curves: HashMap<&'a str, &'a Curve>,
    faces: HashMap<&'a str, &'a Face>,
    surfaces: HashMap<&'a str, &'a Surface>,
    vertices: HashMap<&'a str, &'a Vertex>,
    points: HashMap<&'a str, &'a Point>,
    evaluated: HashMap<(&'a str, u64), (Point3, Vector3)>,
}

pub(super) struct ProvenRole {
    pub(super) reference: usize,
    pub(super) subject: Subject,
    pub(super) relation: Relation,
    pub(super) value: Option<ScalarDimension>,
    pub(super) reversed: Option<bool>,
}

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

struct Station {
    point: Point3,
    tangent: Vector3,
    by_length: bool,
}

struct NormalToEdge {
    against: bool,
    by_length: bool,
}

impl<'a> AttachedGeometry<'a> {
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

    fn is_same_line(&self, first: Vector3, second: Vector3) -> bool {
        first.cross(second).norm() <= self.tolerances.angular.get()
    }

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

    fn vertex(&self, shape: &StoredShape<'_>, name: &str) -> Result<Point3, &'static str> {
        self.id(&shape.property.id, "Vertex", name)
            .and_then(|id| self.vertices.get(id))
            .and_then(|vertex| self.points.get(vertex.point.as_str()))
            .and_then(|point| shape.point(point.position().get()))
            .ok_or("the decoder reads no placed vertex of that name")
    }

    fn straight_edge(
        &self,
        shape: &StoredShape<'_>,
        name: &str,
    ) -> Result<AttachedFrame, &'static str> {
        let edge = self
            .id(&shape.property.id, "Edge", name)
            .and_then(|id| self.edges.get(id))
            .ok_or("the decoder reads no stored edge of that name")?;
        let curve = edge
            .curve()
            .and_then(|id| self.curves.get(id.as_str()))
            .and_then(|curve| curve.geometry.solved()?.flattened())
            .ok_or("the picked edge has no curve that the decoder reads")?;
        let SolvedCurveGeometry::Line(line) = curve.as_ref() else {
            return Err("the picked edge is not straight");
        };
        Ok(AttachedFrame {
            origin: shape
                .point(line.origin().get())
                .ok_or("the picked edge has no finite place")?,
            normal: shape
                .vector(*line.direction().as_raw())
                .ok_or("the picked edge has no finite direction")?,
        })
    }

    fn two_point_line(
        &self,
        scope: &Scope<'_>,
        targets: &Targets,
        links: &[(String, Vec<String>)],
        frame: &AttachedFrame,
        subject: Subject,
    ) -> Result<Vec<ProvenRole>, &'static str> {
        let shape = |owner: &str| -> Result<StoredShape<'_>, &'static str> {
            let mut shape = stored_shape(scope, owner)?;
            shape.placement = owner_transform(scope, targets.container(owner))?
                .compose(shape.placement)
                .ok()
                .ok_or("a reference has no finite place in its owner's frame")?;
            Ok(shape)
        };
        let line = match links {
            [(owner, names)] => match names.as_slice() {
                [] => whole_line(scope, targets, owner)?,
                [name] => self.straight_edge(&shape(owner)?, name)?,
                _ => return Err("its reference is not one straight edge"),
            },
            [(first_owner, first_names), (second_owner, second_names)] => {
                let ([first], [second]) = (first_names.as_slice(), second_names.as_slice()) else {
                    return Err("its references are not two vertices");
                };
                let first = self.vertex(&shape(first_owner)?, first)?;
                let second = self.vertex(&shape(second_owner)?, second)?;
                if self.is_same_point(first, second) {
                    return Err(
                        "the picked vertices do not define a line within the document tolerance",
                    );
                }
                AttachedFrame {
                    origin: first,
                    normal: second
                        .vector_from(first)
                        .unit()
                        .ok_or("the picked vertices have no finite direction")?,
                }
            }
            _ => return Err("its references are not one line or two vertices"),
        };
        if !self.is_same_line(line.normal, frame.normal) {
            return Err("the Z axis of its frame is not along the picked line");
        }
        let away = frame.origin.vector_from(line.origin);
        let distance = away.cross(line.normal).norm();
        if !distance.is_finite() || distance > self.tolerances.linear.get() {
            return Err("the Z axis of its frame does not lie on the picked line");
        }
        Ok((0..links.len())
            .map(|reference| ProvenRole {
                reference,
                subject,
                relation: Relation::Coincident,
                value: None,
                reversed: None,
            })
            .collect())
    }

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

pub(super) fn roles(
    scope: &Scope<'_>,
    targets: &Targets,
    attached: &Attached<'_>,
    links: &[(String, Vec<String>)],
    mode: &str,
) -> Result<Vec<ProvenRole>, &'static str> {
    let object = attached.object.ok_or("it has no stored object")?;
    if scope.by_object.get(object).is_some_and(|record| {
        record.type_name == "PartDesign::Point"
            || (record.type_name == "PartDesign::Line" && mode != TWO_POINT_LINE)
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
    if mode == TWO_POINT_LINE {
        // The line is the Z axis of the attached frame, so it is normal to the frame's XY plane.
        let subject = match scope
            .by_object
            .get(object)
            .map(|record| record.type_name.as_str())
        {
            Some("PartDesign::Line") => Subject::Whole,
            Some("PartDesign::Plane") => {
                return Err("a datum plane states no role for the line of its Z axis")
            }
            _ => Subject::ZAxis,
        };
        let owner = owner_transform(scope, targets.container(object))?;
        let frame = AttachedFrame {
            origin: owner
                .apply_point(frame.origin)
                .map(FinitePoint3::get)
                .ok_or("its frame has no finite place in its owner's frame")?,
            normal: owner
                .apply_vector(frame.normal)
                .map(FiniteVector3::get)
                .ok_or("its frame has no finite direction in its owner's frame")?,
        };
        return geometry.two_point_line(scope, targets, links, &frame, subject);
    }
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
                    subject: Subject::Whole,
                    relation: Relation::AtParameter,
                    value: Some(value),
                    reversed: Some(false),
                },
                ProvenRole {
                    reference: 0,
                    subject: Subject::Whole,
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
                    subject: Subject::Whole,
                    relation: Relation::Tangent,
                    value: None,
                    reversed: Some(against),
                },
                ProvenRole {
                    reference: 1,
                    subject: Subject::Whole,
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

fn owner_transform(
    scope: &Scope<'_>,
    container: Option<&ContainerId>,
) -> Result<Transform, &'static str> {
    let Some(container) = container else {
        return Ok(Transform::identity());
    };
    let body = scope
        .bodies
        .iter()
        .find_map(|(body, id)| (id == container).then_some(*body))
        .ok_or("the decoder cannot place the owner of a reference")?;
    stored_transform(scope, body, "Placement")
        .ok_or("the placement of the owner of a reference is not readable")
}

fn whole_line(
    scope: &Scope<'_>,
    targets: &Targets,
    object: &str,
) -> Result<AttachedFrame, &'static str> {
    let (placement, direction) = match targets.origin(object) {
        Some(PickTarget::Principal { entity, container }) => {
            let direction = match entity {
                PrincipalEntity::XAxis => Vector3::new(1.0, 0.0, 0.0),
                PrincipalEntity::YAxis => Vector3::new(0.0, 1.0, 0.0),
                PrincipalEntity::ZAxis => Vector3::new(0.0, 0.0, 1.0),
                _ => return Err("the whole origin reference is not an axis"),
            };
            (owner_transform(scope, container.as_ref())?, direction)
        }
        _ if scope
            .by_object
            .get(object)
            .is_some_and(|record| record.type_name == "PartDesign::Line") =>
        {
            if scope.source.property(object, "Placement").is_none() {
                return Err("the picked datum line stores no frame");
            }
            let local = stored_transform(scope, object, "Placement")
                .ok_or("the picked datum line has no readable placement")?;
            let placement = owner_transform(scope, targets.container(object))?
                .compose(local)
                .ok()
                .ok_or("the picked datum line has no finite place")?;
            (placement, Vector3::new(0.0, 0.0, 1.0))
        }
        _ => return Err("the whole reference is not an origin axis or a datum line"),
    };
    Ok(AttachedFrame {
        origin: placement
            .apply_point(Point3::new(0.0, 0.0, 0.0))
            .map(FinitePoint3::get)
            .ok_or("the picked line has no finite place")?,
        normal: placement
            .apply_vector(direction)
            .map(FiniteVector3::get)
            .ok_or("the picked line has no finite direction")?,
    })
}
