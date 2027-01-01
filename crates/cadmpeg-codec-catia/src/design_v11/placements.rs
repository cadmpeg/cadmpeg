// SPDX-License-Identifier: Apache-2.0
//! The positions of the part's points, planes, axis systems, and lines
//! (`catia.md` §7.3.3, Datums).
//!
//! A position comes from the first source that states it: the definition, a
//! sketch with the normal of the plane, the display symbol, the stored
//! geometry, a definition whose reading is assumed, and then a sketch whose
//! normal can be opposite to that of the plane.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{AxisValue, CurveValue, FrameValue, PlaneValue};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::dimensions::scalar_kind;
use crate::classes;
use crate::container::scene_tree::Symbol;
use crate::families::stored_elements::StoredElement;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::operation::{Curve, Operation, PrincipalPlane, ScalarKind};
use crate::operation::{FrameAt, LineAt, Placed, PlaneAt};
use crate::sketch_record::SketchFrame;

// resource-cap: MAX_DEFINITION_DEPTH = 2
const MAX_DEFINITION_DEPTH: usize = 64;
const INTERSECTION: &str = "GSMIntersect";
const MODEL_RESOLUTION_MM: f64 = 1e-3;
/// The fraction that is the same from each end.
const HALF_WAY: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Position {
    pub(crate) at: Placed,
    pub(crate) assumed: bool,
}

fn point3(at: Vector3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(at.x, at.y, at.z))
}

fn add_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn sub_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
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

    pub(super) fn places(self, class: &str) -> bool {
        match classes::operation(class) {
            Operation::Point => self.point().is_some(),
            Operation::Plane => self.plane().is_some(),
            Operation::AxisSystem => self.frame().is_some(),
            Operation::Curve(Curve::Line) => self.segment().is_some(),
            _ => false,
        }
    }

    /// Whether this is a form of an edge, a vertex, or an intersection. The
    /// stored plane of a face has the outward normal and is no such form.
    fn lies_on(self, class: &str) -> bool {
        match self {
            Self::Point(_) => class.ends_with("VERTEX") || class == INTERSECTION,
            Self::Line(_) => class.ends_with("EDGE") || class == INTERSECTION,
            Self::Plane(_) | Self::Frame(_) => false,
        }
    }

    pub(crate) fn stored(stored: &[StoredElement], class: &str) -> Option<Self> {
        let mut placed = stored
            .iter()
            .filter_map(|element| Self::from_element(*element))
            .filter(|placed| placed.places(class) || placed.lies_on(class));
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

fn plane(origin: Vector3, normal: UnitVector3) -> Placed {
    Placed::Plane(PlaneAt {
        origin,
        normal,
        x_axis: normal.derived_reference(),
    })
}

fn segment(start: Vector3, end: Vector3) -> Option<LineAt> {
    Some(LineAt {
        origin: start,
        direction: UnitVector3::normalized(sub_vec(end, start))?,
        ends: Some([start, end]),
    })
}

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

/// How far the product of the stored x and y axes of an axis system can be from
/// its stored z axis. [`Placements::coordinates`] makes the axes perpendicular
/// again, so a skew within this bound does not reach the placement.
const AXIS_SYSTEM_SKEW: f64 = 1.0e-6;

/// The sine of the angle below which two lines of a plane are parallel, so that
/// the way from one line to the other gives the plane.
const PARALLEL_LINES: f64 = 1.0e-6;

const ORIGIN: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

pub(super) fn principal(plane: PrincipalPlane) -> PlaneAt {
    let (entity, x_axis) = match plane {
        PrincipalPlane::Xy => (PrincipalEntity::XyPlane, UnitVector3::X_AXIS),
        PrincipalPlane::Yz => (PrincipalEntity::YzPlane, UnitVector3::Y_AXIS),
        PrincipalPlane::Zx => (PrincipalEntity::XzPlane, UnitVector3::Z_AXIS),
    };
    let normal = entity.plane_normal().unwrap_or(UnitVector3::Z_AXIS);
    PlaneAt {
        origin: ORIGIN,
        normal,
        x_axis,
    }
}

impl FrameAt {
    fn vector(self, [x, y, z]: [f64; 3]) -> Vector3 {
        let [along_x, along_y, along_z] = self.axes.map(|axis| *axis.as_raw());
        add_vec(
            add_vec(along_x.scale(x), along_y.scale(y)),
            along_z.scale(z),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Sketched {
    pub(super) frame: SketchFrame,
    pub(super) same_normal: bool,
}

pub(super) struct Placements<'r, 'a> {
    named: &'r NamedRecords<'a>,
    graph: &'a str,
    sketched: BTreeMap<u32, Sketched>,
    symbols: &'r BTreeMap<u32, Symbol>,
    elements: &'r BTreeMap<u32, Vec<StoredElement>>,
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
            depth: depth.checked_add(1)?,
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
            "GSMPointOnCurve" => self.point_on_curve(&mut definition),
            "GSMLinePtPt" => self.line_between(&mut definition),
            "GSMLinePtDir" => self.line_along(&mut definition),
            _ => None,
        }?;
        Some(Position {
            at,
            assumed: definition.assumed,
        })
    }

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

    /// The frame of the twelve coordinates that an axis system stores, with
    /// its x and y axes made perpendicular to its z axis.
    fn coordinates(&self, record: &NamedRecord<'a>) -> Option<FrameAt> {
        let [ox, oy, oz, x0, x1, x2, y0, y1, y2, z0, z1, z2] =
            self.scalars::<12>(record, "_Coord")?;
        let axis = |[a, b, c]: [f64; 3]| UnitVector3::normalized(Vector3::new(a, b, c));
        let [x, y, z] = [
            axis([x0, x1, x2])?,
            axis([y0, y1, y2])?,
            axis([z0, z1, z2])?,
        ];
        let turned = sub_vec(x.as_raw().cross(*y.as_raw()), *z.as_raw());
        if turned.norm() > AXIS_SYSTEM_SKEW {
            return None;
        }
        let x = z.perpendicular_direction(*x.as_raw())?;
        let y = UnitVector3::normalized(z.as_raw().cross(*x.as_raw()))?;
        Some(FrameAt {
            origin: Vector3::new(ox, oy, oz),
            axes: [x, y, z],
        })
    }

    fn reference_frame(&mut self, definition: &mut Definition<'r, 'a>) -> Option<FrameAt> {
        if !definition.selects("RefAxis") {
            return Some(model_frame());
        }
        match self.selected(definition, "RefAxis")? {
            Placed::Frame(frame) => Some(frame),
            _ => None,
        }
    }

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

    fn direction(&mut self, definition: &mut Definition<'r, 'a>) -> Option<UnitVector3> {
        let mut direction = Definition {
            record: self.named.target(definition.record, "Direction")?,
            depth: definition.depth.checked_add(1)?,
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
        let face = ref_plane_is_face(self.named, definition.record);
        let along = if offset_reversed(self.named, definition.record) {
            reference.normal.negated()
        } else {
            reference.normal
        };
        Some(Placed::Plane(PlaneAt {
            origin: add_vec(reference.origin, along.as_raw().scale(distance)),
            normal: if face { along } else { reference.normal },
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
        let normal = UnitVector3::normalized(sub_vec(second, first).cross(sub_vec(third, first)))?;
        Some(plane(first, normal))
    }

    fn line_plane(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let first = self.line(definition, "Element1")?;
        let second = self.line(definition, "Element2")?;
        let along = *first.direction.as_raw();
        let crossed = along.cross(*second.direction.as_raw());
        let normal = if crossed.norm() > PARALLEL_LINES {
            crossed
        } else {
            along.cross(sub_vec(second.origin, first.origin))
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
            add_vec(frame.origin, normal.as_raw().scale(constant / length.get()))
        };
        definition.assumed = true;
        Some(plane(origin, normal))
    }

    fn coordinate_point(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        let frame = self.reference_frame(definition)?;
        let origin = self.reference_point(definition, frame.origin)?;
        let values = self.scalars(definition.record, "Values")?;
        Some(Placed::Point(add_vec(origin, frame.vector(values))))
    }

    fn plane_frame(&mut self, definition: &mut Definition<'r, 'a>) -> Option<FrameAt> {
        let support = self.plane(definition, "Support")?;
        let origin = self.reference_point(definition, ORIGIN)?;
        let direction = *self.direction(definition)?.as_raw();
        let normal = *support.normal.as_raw();
        let h = support.normal.perpendicular_direction(direction)?;
        Some(FrameAt {
            origin: sub_vec(
                origin,
                normal.scale(sub_vec(origin, support.origin).dot(normal)),
            ),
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
        Some(Placed::Point(add_vec(
            frame.origin,
            frame.vector([h, v, 0.0]),
        )))
    }

    fn point_between(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        if against(definition.record) || definition.selects("Support") {
            return None;
        }
        let first = self.point(definition, "FirstPoint")?;
        let second = self.point(definition, "SecondPoint")?;
        let [ratio] = self.scalars(definition.record, "Ratio")?;
        Some(Placed::Point(add_vec(
            first,
            sub_vec(second, first).scale(ratio),
        )))
    }

    fn point_on_curve(&mut self, definition: &mut Definition<'r, 'a>) -> Option<Placed> {
        if half_way_ratio(self.named, definition.record) {
            let LineAt {
                ends: Some([start, end]),
                ..
            } = self.line(definition, "Support")?
            else {
                return None;
            };
            return Some(Placed::Point(add_vec(
                start,
                sub_vec(end, start).scale(HALF_WAY),
            )));
        }
        if !stays_at_point(self.named, definition.record, "Values") {
            return None;
        }
        let point = self.point(definition, "RefPoint")?;
        let line = self.line(definition, "Support")?;
        let gap = sub_vec(point, line.origin)
            .cross(*line.direction.as_raw())
            .norm();
        (gap <= MODEL_RESOLUTION_MM).then_some(Placed::Point(point))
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
            ends: Some([
                sub_vec(first, along.scale(before)),
                add_vec(second, along.scale(after)),
            ]),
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
            .map(|ends| ends.map(|at| add_vec(origin, direction.as_raw().scale(at))));
        Some(Placed::Line(LineAt {
            origin,
            direction,
            ends,
        }))
    }
}

struct Definition<'r, 'a> {
    record: &'r NamedRecord<'a>,
    depth: usize,
    assumed: bool,
}

impl Definition<'_, '_> {
    fn selects(&self, name: &str) -> bool {
        self.record.fields().entity(name).is_some()
    }
}

pub(super) const FACES: [&str; 2] = ["FeatureFSUR", "FeatureRSUR"];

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
            definition.fields().entity("RefPoint").is_some()
                && (!definition.fields().contains("Ratio")
                    || stays_at_point(named, definition, "Ratio"))
        }
        "GSMPointOnCurve" => {
            (definition.fields().entity("RefPoint").is_some()
                && stays_at_point(named, definition, "Values"))
                || half_way_ratio(named, definition)
        }
        "GSMPlaneBetween" | "GSMPointBetween" => {
            !against(definition)
                && definition.fields().entity("Support").is_none()
                && scalar(named, definition, "Ratio") == Some(HALF_WAY)
        }
        "GSMAxisLine" => named
            .target(definition, "Element")
            .is_some_and(|element| FACES.contains(&element.class())),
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

fn scalar(named: &NamedRecords<'_>, definition: &NamedRecord<'_>, name: &str) -> Option<f64> {
    let &[entity_id] = definition.fields().entities(name) else {
        return None;
    };
    let record = named.record(&definition.entity.object_graph, entity_id)?;
    record.value()?.real()
}

/// Whether the value `name` moves the element along its curve by nothing.
fn stays_at_point(named: &NamedRecords<'_>, definition: &NamedRecord<'_>, name: &str) -> bool {
    scalar(named, definition, name) == Some(0.0)
}

/// Whether `definition` places a point at the ratio one half along its curve
/// without a reference point or a direction mode, so `Orientation` has no effect.
fn half_way_ratio(named: &NamedRecords<'_>, definition: &NamedRecord<'_>) -> bool {
    if definition.fields().entity("RefPoint").is_some()
        || !matches!(
            definition.properties().integer("OnCurveType"),
            None | Some(0)
        )
    {
        return false;
    }
    let &[entity_id] = definition.fields().entities("Values") else {
        return false;
    };
    let Some(record) = named.record(&definition.entity.object_graph, entity_id) else {
        return false;
    };
    scalar_kind(record) == Some(ScalarKind::Real)
        && record.value().and_then(|value| value.real()) == Some(HALF_WAY)
}

/// Whether the direction of `definition` is three components.
fn has_components(named: &NamedRecords<'_>, definition: &NamedRecord<'_>) -> bool {
    named
        .target(definition, "Direction")
        .is_some_and(|direction| direction.properties().integer("DirType") == Some(1))
}

pub(super) fn second_axis(definition: &NamedRecord<'_>) -> Option<UnitVector3> {
    match definition.properties().reals("Position")?.as_slice() {
        &[x, y, z] => UnitVector3::normalized(Vector3::new(x, y, z)),
        _ => None,
    }
}

pub(super) fn against(definition: &NamedRecord<'_>) -> bool {
    definition.properties().integer("Orientation") == Some(1)
}

pub(super) fn ref_plane_is_face(named: &NamedRecords<'_>, definition: &NamedRecord<'_>) -> bool {
    named
        .target(definition, "RefPlane")
        .is_some_and(|plane| FACES.contains(&plane.class()))
}

/// Orientation one reverses a definition. A face offset also reverses, so its
/// normal is opposite the outward normal and distance runs along that normal.
pub(super) fn offset_reversed(named: &NamedRecords<'_>, definition: &NamedRecord<'_>) -> bool {
    against(definition) != ref_plane_is_face(named, definition)
}

pub(super) fn principal_plane(record: &NamedRecord<'_>) -> Option<PrincipalPlane> {
    crate::design_feature::principal_plane(record.class(), record.second_name().as_deref())
}
