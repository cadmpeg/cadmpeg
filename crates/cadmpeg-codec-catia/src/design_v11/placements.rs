// SPDX-License-Identifier: Apache-2.0
//! The positions of the part's points, planes, axis systems, and lines
//! (`catia.md` §7.3.3, Datums).
//!
//! A position comes from the first source that states it: the definition, a
//! sketch with the normal of the plane, the display symbol, the stored
//! geometry, a definition whose reading is assumed, and then a sketch whose
//! normal can be opposite to that of the plane.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{AxisValue, CurveValue, FrameValue, PlaneValue};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::classes;
use super::dimensions::scalar_kind;
use crate::container::scene_tree::Symbol;
use crate::families::stored_elements::StoredElement;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::operation::{Curve, Operation, PrincipalPlane, ScalarKind};
use crate::sketch::record::SketchFrame;

/// The longest chain of definitions that a position is evaluated through.
// resource-cap: MAX_DEFINITION_DEPTH = 2
const MAX_DEFINITION_DEPTH: usize = 64;

/// A position in the model frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Placed {
    Point(Vector3),
    Plane(PlaneAt),
    Frame(FrameAt),
    Line(LineAt),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlaneAt {
    pub(crate) origin: Vector3,
    pub(crate) normal: UnitVector3,
    pub(crate) x_axis: UnitVector3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FrameAt {
    pub(crate) origin: Vector3,
    pub(crate) axes: [UnitVector3; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LineAt {
    pub(crate) origin: Vector3,
    pub(crate) direction: UnitVector3,
    /// The two ends, where the line is bounded.
    pub(crate) ends: Option<[Vector3; 2]>,
}

/// A position and whether an assumed reading gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Position {
    pub(crate) at: Placed,
    pub(crate) assumed: bool,
}

fn point3(at: Vector3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(at.x, at.y, at.z))
}

impl Placed {
    pub(crate) fn point(self) -> Option<FinitePoint3> {
        match self {
            Self::Point(at) => point3(at),
            _ => None,
        }
    }

    pub(crate) fn plane(self) -> Option<PlaneValue> {
        let Self::Plane(plane) = self else {
            return None;
        };
        Some(PlaneValue {
            origin: point3(plane.origin)?,
            normal: plane.normal,
            x_axis: plane.x_axis,
        })
    }

    pub(crate) fn frame(self) -> Option<FrameValue> {
        let Self::Frame(frame) = self else {
            return None;
        };
        let [x_axis, y_axis, z_axis] = frame.axes;
        Some(FrameValue {
            origin: point3(frame.origin)?,
            x_axis,
            y_axis,
            z_axis,
        })
    }

    pub(crate) fn axis(self) -> Option<AxisValue> {
        let Self::Line(line) = self else {
            return None;
        };
        Some(AxisValue {
            origin: point3(line.origin)?,
            direction: line.direction,
        })
    }

    /// Whether this position is the value of an element of class `class`.
    pub(super) fn places(self, class: &str) -> bool {
        match classes::operation(class) {
            Operation::Point => self.point().is_some(),
            Operation::Plane => self.plane().is_some(),
            Operation::AxisSystem => self.frame().is_some(),
            Operation::Curve(Curve::Line) => self.segment().is_some(),
            _ => false,
        }
    }

    /// The one position of an element of class `class` that `stored` states.
    pub(crate) fn stored(stored: &[StoredElement], class: &str) -> Option<Self> {
        let mut placed = stored
            .iter()
            .filter_map(|element| Self::from_element(*element))
            .filter(|placed| placed.places(class));
        let only = placed.next()?;
        placed.next().is_none().then_some(only)
    }

    fn from_element(element: StoredElement) -> Option<Self> {
        let vector = |at: FinitePoint3| {
            let at = at.get();
            Vector3::new(at.x, at.y, at.z)
        };
        Some(match element {
            StoredElement::Point(at) => Self::Point(vector(at)),
            StoredElement::Line([start, end]) => Self::Line(segment(vector(start), vector(end))?),
            StoredElement::Plane(plane) => Self::Plane(PlaneAt {
                origin: vector(plane.origin()),
                normal: *plane.frame().axis(),
                x_axis: *plane.frame().reference(),
            }),
            StoredElement::AxisSystem { origin, axes } => Self::Frame(FrameAt {
                origin: vector(origin),
                axes,
            }),
        })
    }

    pub(crate) fn segment(self) -> Option<CurveValue> {
        let Self::Line(LineAt {
            ends: Some([start, end]),
            ..
        }) = self
        else {
            return None;
        };
        Some(CurveValue::Segment {
            start: point3(start)?,
            end: point3(end)?,
        })
    }
}

/// The plane through `origin` with a derived horizontal direction.
fn plane(origin: Vector3, normal: UnitVector3) -> Placed {
    Placed::Plane(PlaneAt {
        origin,
        normal,
        x_axis: normal.derived_reference(),
    })
}

/// The bounded line from `start` to `end`.
fn segment(start: Vector3, end: Vector3) -> Option<LineAt> {
    Some(LineAt {
        origin: start,
        direction: UnitVector3::normalized(end - start)?,
        ends: Some([start, end]),
    })
}

/// The part's own frame.
const fn model_frame() -> FrameAt {
    FrameAt {
        origin: ORIGIN,
        axes: [
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
            UnitVector3::Z_AXIS,
        ],
    }
}

/// The largest deviation of two directions that are parallel.
const AXIS_EPS: f64 = 1.0e-6;

const ORIGIN: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

/// The position of a principal plane.
pub(super) const fn principal(plane: PrincipalPlane) -> PlaneAt {
    let (normal, x_axis) = match plane {
        PrincipalPlane::Xy => (UnitVector3::Z_AXIS, UnitVector3::X_AXIS),
        PrincipalPlane::Yz => (UnitVector3::X_AXIS, UnitVector3::Y_AXIS),
        PrincipalPlane::Zx => (UnitVector3::Y_AXIS, UnitVector3::Z_AXIS),
    };
    PlaneAt {
        origin: ORIGIN,
        normal,
        x_axis,
    }
}

impl FrameAt {
    /// The model vector with `components` in this frame.
    fn vector(self, [x, y, z]: [f64; 3]) -> Vector3 {
        let [along_x, along_y, along_z] = self.axes.map(|axis| *axis.as_raw());
        along_x.scale(x) + along_y.scale(y) + along_z.scale(z)
    }
}

/// The frame of a sketch on a plane.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sketched {
    pub(super) frame: SketchFrame,
    /// The plane has the normal of the sketch. Without it, the normal can be
    /// opposite.
    pub(super) same_normal: bool,
}

/// Evaluates the positions of one object graph.
pub(super) struct Placements<'r, 'a> {
    named: &'r NamedRecords<'a>,
    graph: &'a str,
    /// The frame of a sketch on each plane.
    sketched: BTreeMap<u32, Sketched>,
    /// The display symbol of each entity.
    symbols: &'r BTreeMap<u32, Symbol>,
    /// The stored geometry of each entity.
    elements: &'r BTreeMap<u32, Vec<StoredElement>>,
    /// The positions found. An entity under evaluation has none.
    found: BTreeMap<u32, Option<Position>>,
}

impl<'r, 'a> Placements<'r, 'a> {
    pub(super) fn new(
        named: &'r NamedRecords<'a>,
        graph: &'a str,
        sketched: BTreeMap<u32, Sketched>,
        symbols: &'r BTreeMap<u32, Symbol>,
        elements: &'r BTreeMap<u32, Vec<StoredElement>>,
    ) -> Self {
        Self {
            named,
            graph,
            sketched,
            symbols,
            elements,
            found: BTreeMap::new(),
        }
    }

    /// The position of the entity `entity_id`.
    pub(super) fn of(&mut self, entity_id: u32) -> Option<Position> {
        self.at(entity_id, 0)
    }

    fn at(&mut self, entity_id: u32, depth: usize) -> Option<Position> {
        if let Some(found) = self.found.get(&entity_id) {
            return *found;
        }
        if depth >= MAX_DEFINITION_DEPTH {
            return None;
        }
        let record = self.named.record(self.graph, entity_id)?;
        self.found.insert(entity_id, None);
        let evaluated = self.evaluate(record, depth);
        let position = evaluated
            .filter(|position| !position.assumed)
            .or_else(|| {
                let at = self
                    .sketched(entity_id, true)
                    .or_else(|| self.displayed(entity_id))
                    .or_else(|| Placed::stored(self.elements.get(&entity_id)?, record.class()))?;
                Some(Position { at, assumed: false })
            })
            .or(evaluated)
            .or_else(|| {
                let at = self.sketched(entity_id, false)?;
                Some(Position { at, assumed: true })
            });
        self.found.insert(entity_id, position);
        position
    }

    /// The plane of the sketch on `entity_id`, where that sketch has the normal
    /// of the plane or not, as `same_normal` states.
    fn sketched(&self, entity_id: u32, same_normal: bool) -> Option<Placed> {
        let sketched = self.sketched.get(&entity_id)?;
        (sketched.same_normal == same_normal).then_some(())?;
        let frame = sketched.frame;
        Some(Placed::Plane(PlaneAt {
            origin: Vector3::new(frame.origin.x, frame.origin.y, frame.origin.z),
            normal: UnitVector3::normalized(frame.normal)?,
            x_axis: UnitVector3::normalized(frame.u_axis)?,
        }))
    }

    fn displayed(&self, entity_id: u32) -> Option<Placed> {
        Some(match *self.symbols.get(&entity_id)? {
            Symbol::Point(at) => Placed::Point(at),
            Symbol::Plane {
                center,
                normal,
                x_axis,
            } => Placed::Plane(PlaneAt {
                origin: center,
                normal,
                x_axis,
            }),
            Symbol::Segment { start, end } => Placed::Line(segment(start, end)?),
        })
    }

    /// The position that the definition of `record` gives.
    fn evaluate(&mut self, record: &'r NamedRecord<'a>, depth: usize) -> Option<Position> {
        let settled = |at| Position { at, assumed: false };
        if let Some(plane) = principal_plane(record) {
            return Some(settled(Placed::Plane(principal(plane))));
        }
        if record.class() == classes::AXIS_SYSTEM {
            return self.coordinates(record).map(Placed::Frame).map(settled);
        }
        let record = definition_record(self.named, record)?;
        let mut definition = Definition {
            assumed: !settled_definition(self.named, record),
            depth: depth + 1,
            record,
        };
        let at = match definition.record.class() {
            "GSMPlaneOffset" => self.offset_plane(&mut definition),
            "GSMPlaneOffsetPt" => self.parallel_plane(&mut definition),
            "GSMPlaneNormal" => self.normal_plane(&mut definition),
            "GSMPlane3Points" => self.point_plane(&mut definition),
            "GSMPlane2Lines" => self.line_plane(&mut definition),
            "GSMPlaneEquation" => self.equation_plane(&mut definition),
            "GSMPointCoord" => self.coordinate_point(&mut definition),
            "GSMPointOnPlane" => self.plane_point(&mut definition),
            "GSMPointBetween" => self.point_between(&mut definition),
            "GSMLinePtPt" => self.line_between(&mut definition),
            "GSMLinePtDir" => self.line_along(&mut definition),
            _ => None,
        }?;
        Some(Position {
            at,
            assumed: definition.assumed,
        })
    }

    /// The position of the record that field `name` of `definition` selects.
    fn selected(&mut self, definition: &mut Definition<'r, 'a>, name: &str) -> Option<Placed> {
        let entity_id = definition.record.fields().entity(name)?;
        let position = self.at(entity_id, definition.depth)?;
        definition.assumed |= position.assumed;
        Some(position.at)
    }

    fn point(&mut self, definition: &mut Definition<'r, 'a>, name: &str) -> Option<Vector3> {
        match self.selected(definition, name)? {
            Placed::Point(at) => Some(at),
            _ => None,
        }
    }

    fn plane(&mut self, definition: &mut Definition<'r, 'a>, name: &str) -> Option<PlaneAt> {
        match self.selected(definition, name)? {
            Placed::Plane(at) => Some(at),
            _ => None,
        }
    }

    fn line(&mut self, definition: &mut Definition<'r, 'a>, name: &str) -> Option<LineAt> {
        match self.selected(definition, name)? {
            Placed::Line(at) => Some(at),
            _ => None,
        }
    }

    /// The values that field `name` of `record` selects.
    fn scalars<const N: usize>(&self, record: &NamedRecord<'a>, name: &str) -> Option<[f64; N]> {
        let entities: &[u32; N] = record.fields().entities(name).try_into().ok()?;
        let mut values = [0.0; N];
        for (value, entity_id) in values.iter_mut().zip(entities) {
            let record = self.named.record(self.graph, *entity_id)?;
            *value = match scalar_kind(record)? {
                ScalarKind::Length | ScalarKind::Real => record.value()?.real()?,
                ScalarKind::Angle | ScalarKind::Integer => return None,
            };
        }
        Some(values)
    }

    /// The frame of the twelve coordinates that an axis system stores.
    fn coordinates(&self, record: &NamedRecord<'a>) -> Option<FrameAt> {
        let [ox, oy, oz, axes @ ..] = self.scalars::<12>(record, "_Coord")?;
        let axis = |first: usize| {
            UnitVector3::normalized(Vector3::new(axes[first], axes[first + 1], axes[first + 2]))
        };
        let [x, y, z] = [axis(0)?, axis(3)?, axis(6)?];
        let turned = x.as_raw().cross(*y.as_raw()) - *z.as_raw();
        (turned.norm() <= AXIS_EPS).then_some(FrameAt {
            origin: Vector3::new(ox, oy, oz),
            axes: [x, y, z],
        })
    }

    /// The frame that `RefAxis` selects, or the part's own.
    fn reference_frame(&mut self, definition: &mut Definition<'r, 'a>) -> Option<FrameAt> {
        if !definition.selects("RefAxis") {
            return Some(model_frame());
        }
        match self.selected(definition, "RefAxis")? {
            Placed::Frame(frame) => Some(frame),
            _ => None,
        }
    }

    /// The point that `RefPoint` selects, or `origin`.
    fn reference_point(
        &mut self,
        definition: &mut Definition<'r, 'a>,
        origin: Vector3,
    ) -> Option<Vector3> {
        if definition.selects("RefPoint") {
            self.point(definition, "RefPoint")
        } else {
            Some(origin)
        }
    }

    /// The direction that `Direction` selects: the direction of an element,
    /// or three components in a frame.
    fn direction(&mut self, definition: &mut Definition<'r, 'a>) -> Option<UnitVector3> {
        let mut direction = Definition {
            record: self.named.target(definition.record, "Direction")?,
            depth: definition.depth + 1,
            assumed: false,
        };
        let along = if direction.selects("ElementDir") {
            match self.selected(&mut direction, "ElementDir")? {
                Placed::Line(line) => Some(line.direction),
                Placed::Plane(plane) => Some(plane.normal),
                Placed::Point(_) | Placed::Frame(_) => None,
            }
        } else {
            let frame = self.reference_frame(&mut direction)?;
            let [x, y, z] = ["RatioX", "RatioY", "RatioZ"]
                .map(|name| self.scalars::<1>(direction.record, name));
            UnitVector3::normalized(frame.vector([x?[0], y?[0], z?[0]]))
        };
        definition.assumed |= direction.assumed;
        along
    }

    fn offset_plane(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let reference = self.plane(definition, "RefPlane")?;
        let [distance] = self.scalars(definition.record, "Distance")?;
        let along = if against(definition.record) {
            reference.normal.negated()
        } else {
            reference.normal
        };
        Some(Placed::Plane(PlaneAt {
            origin: reference.origin + along.as_raw().scale(distance),
            ..reference
        }))
    }

    fn parallel_plane(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let reference = self.plane(definition, "RefPlane")?;
        Some(Placed::Plane(PlaneAt {
            origin: self.point(definition, "RefPoint")?,
            ..reference
        }))
    }

    fn normal_plane(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let curve = self.line(definition, "Curve")?;
        // The definition does not state the sense of the normal.
        definition.assumed = true;
        Some(plane(self.point(definition, "RefPoint")?, curve.direction))
    }

    fn point_plane(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let first = self.point(definition, "Element1")?;
        let second = self.point(definition, "Element2")?;
        let third = self.point(definition, "Element3")?;
        let normal = UnitVector3::normalized((second - first).cross(third - first))?;
        Some(plane(first, normal))
    }

    fn line_plane(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let first = self.line(definition, "Element1")?;
        let second = self.line(definition, "Element2")?;
        let along = *first.direction.as_raw();
        let crossed = along.cross(*second.direction.as_raw());
        let normal = if crossed.norm() > AXIS_EPS {
            crossed
        } else {
            along.cross(second.origin - first.origin)
        };
        // The definition does not state the sense of the normal.
        definition.assumed = true;
        Some(plane(first.origin, UnitVector3::normalized(normal)?))
    }

    fn equation_plane(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let frame = self.reference_frame(definition)?;
        let normal = frame.vector(self.scalars(definition.record, "Ratio")?);
        let (normal, length) = UnitVector3::normalized_with_length(normal)?;
        let origin = if definition.selects("RefPoint") {
            self.point(definition, "RefPoint")?
        } else {
            let [constant] = self.scalars(definition.record, "Length")?;
            frame.origin + normal.as_raw().scale(constant / length.get())
        };
        // The definition has no horizontal direction, and a stored plane has one.
        definition.assumed = true;
        Some(plane(origin, normal))
    }

    fn coordinate_point(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let frame = self.reference_frame(definition)?;
        let origin = self.reference_point(definition, frame.origin)?;
        let values = self.scalars(definition.record, "Values")?;
        Some(Placed::Point(origin + frame.vector(values)))
    }

    /// The frame that measures a point on a plane.
    fn plane_frame(&mut self, definition: &mut Definition<'r, 'a>) -> Option<FrameAt> {
        let support = self.plane(definition, "Support")?;
        let origin = self.reference_point(definition, ORIGIN)?;
        let direction = *self.direction(definition)?.as_raw();
        let normal = *support.normal.as_raw();
        let h = UnitVector3::normalized(direction - normal.scale(direction.dot(normal)))?;
        Some(FrameAt {
            origin: origin - normal.scale((origin - support.origin).dot(normal)),
            axes: [
                h,
                second_axis(definition.record)
                    .or_else(|| UnitVector3::normalized(normal.cross(*h.as_raw())))?,
                support.normal,
            ],
        })
    }

    fn plane_point(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let frame = self.plane_frame(definition)?;
        let [h, v] = self.scalars(definition.record, "Values")?;
        Some(Placed::Point(frame.origin + frame.vector([h, v, 0.0])))
    }

    fn point_between(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        if against(definition.record) || definition.selects("Support") {
            return None;
        }
        let first = self.point(definition, "FirstPoint")?;
        let second = self.point(definition, "SecondPoint")?;
        let [ratio] = self.scalars(definition.record, "Ratio")?;
        Some(Placed::Point(first + (second - first).scale(ratio)))
    }

    fn line_between(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let first = self.point(definition, "FirstPoint")?;
        let second = self.point(definition, "SecondPoint")?;
        let line = segment(first, second)?;
        let [before, after] =
            ["Length1", "Length2"].map(|name| self.scalars::<1>(definition.record, name));
        let ([before], [after]) = (before?, after?);
        if before == 0.0 && after == 0.0 {
            return Some(Placed::Line(line));
        }
        definition.assumed = true;
        let along = *line.direction.as_raw();
        Some(Placed::Line(LineAt {
            ends: Some([first - along.scale(before), second + along.scale(after)]),
            ..line
        }))
    }

    fn line_along(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let origin = self.point(definition, "RefPoint")?;
        let direction = self.direction(definition)?;
        let direction = if against(definition.record) {
            direction.negated()
        } else {
            direction
        };
        let ends = self
            .scalars::<2>(definition.record, "Values")
            .filter(|[start, end]| start != end)
            .map(|ends| ends.map(|at| origin + direction.as_raw().scale(at)));
        Some(Placed::Line(LineAt {
            origin,
            direction,
            ends,
        }))
    }
}

/// A definition record under evaluation.
struct Definition<'r, 'a> {
    record: &'r NamedRecord<'a>,
    depth: usize,
    /// An assumed reading gives the position.
    assumed: bool,
}

impl Definition<'_, '_> {
    fn selects(&self, name: &str) -> bool {
        self.record.fields().entity(name).is_some()
    }
}

/// The classes of the picks of a face of a body. A plane offset from a face
/// has a normal against the outward normal of the face.
pub(super) const FACES: [&str; 2] = ["FeatureFSUR", "FeatureRSUR"];

/// The record that defines the element of `record`: the one that `TypeObject`
/// selects, or `record` itself where its class is that of a definition.
pub(super) fn definition_record<'r, 'a>(
    named: &'r NamedRecords<'a>,
    record: &'r NamedRecord<'a>,
) -> Option<&'r NamedRecord<'a>> {
    if classes::defines_itself(record.class()) {
        Some(record)
    } else {
        named.target(record, "TypeObject")
    }
}

/// Whether the definition record `definition` has a settled reading.
pub(super) fn settled_definition<'a>(
    named: &NamedRecords<'a>,
    definition: &NamedRecord<'a>,
) -> bool {
    match definition.class() {
        "GSMPlaneOffset" => named.target(definition, "RefPlane").is_some_and(|plane| {
            let class = plane.class();
            classes::PLANES.contains(&class)
                || classes::PRINCIPAL_PLANES.contains(&class)
                || FACES.contains(&class)
        }),
        "GSMLinePtPt" | "GSMPlane2Lines" | "GSMPlaneOffsetPt" | "GSMPointCenter"
        | "GSMPointCoord" => true,
        "GSMPlaneNormal" => {
            definition.fields().entity("RefPoint").is_some() && stays_at_point(named, definition)
        }
        "GSMLinePtDir" => {
            !against(definition)
                && definition.fields().entity("RefPoint").is_some()
                && has_components(named, definition)
        }
        classes::EXTREMUM => {
            definition.properties().integer("ExtremumType") == Some(1)
                && has_components(named, definition)
                && !["Direction2", "Direction3"]
                    .iter()
                    .any(|name| definition.fields().contains(name))
        }
        "GSMPlaneEquation" => definition.fields().entity("RefPoint").is_some(),
        "GSMPointOnPlane" => {
            second_axis(definition).is_some() && definition.fields().entity("RefPoint").is_none()
        }
        _ => false,
    }
}

/// Whether `Ratio` moves the element along its curve by nothing.
fn stays_at_point(named: &NamedRecords<'_>, definition: &NamedRecord<'_>) -> bool {
    !definition.fields().contains("Ratio")
        || named
            .target(definition, "Ratio")
            .and_then(|ratio| ratio.value()?.real())
            == Some(0.0)
}

/// Whether the direction of `definition` is three components.
fn has_components(named: &NamedRecords<'_>, definition: &NamedRecord<'_>) -> bool {
    named
        .target(definition, "Direction")
        .is_some_and(|direction| direction.properties().integer("DirType") == Some(1))
}

/// The direction in the plane that the second coordinate of a point on it is
/// along.
pub(super) fn second_axis(definition: &NamedRecord<'_>) -> Option<UnitVector3> {
    match definition.properties().reals("Position")?.as_slice() {
        &[x, y, z] => UnitVector3::normalized(Vector3::new(x, y, z)),
        _ => None,
    }
}

/// Whether `definition` runs against its reference direction.
pub(super) fn against(definition: &NamedRecord<'_>) -> bool {
    definition.properties().integer("Orientation") == Some(1)
}

/// The principal plane that `record` is.
pub(super) fn principal_plane(record: &NamedRecord<'_>) -> Option<PrincipalPlane> {
    crate::design_feature::principal_plane(record.class(), record.second_name().as_deref())
}
