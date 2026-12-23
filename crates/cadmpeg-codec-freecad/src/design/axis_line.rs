// SPDX-License-Identifier: Apache-2.0
//! The line that an axis link selects by a sketch line or by an edge.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, Surface};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{Edge, Face};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use super::operand::{ReadLinePick, ReadSelection};
use super::sketch_curve::SketchCurve;
use super::{placed, DesignReferenceGraph, PropertyRecord};
use crate::brep::ShapePayloadMeta;
use crate::native::ObjectRecord;
use crate::product::ParentMap;
use crate::topology_transfer::TopologyOccurrence;

/// The properties whose link can select a line.
const LINE_CARRIERS: [&str; 7] = [
    "Axis",
    "AxisLink",
    "Direction",
    "Direction2",
    "MirrorPlane",
    "PullDirection",
    "ReferenceAxis",
];
/// The largest distance in millimetres between two readings of one line or
/// surface.
pub(super) const COINCIDENT_DISTANCE: f64 = 1.0e-6;
/// The largest sine of the angle between two readings of one direction.
pub(super) const PARALLEL_SINE: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selector {
    /// `AxisN` of a sketch, counted from zero.
    Axis(usize),
    /// `EdgeN` of a shape, counted from one.
    Edge(usize),
}

impl Selector {
    /// The selector `name`, or the indexed name that ends a mapped name.
    fn read(name: &str) -> Option<Self> {
        let indexed = match name.rsplit_once('.') {
            Some((path, indexed)) => path
                .rsplit('.')
                .next()
                .is_some_and(|segment| segment.starts_with(';'))
                .then_some(indexed)?,
            None => name,
        };
        let number = |digits: &str| {
            digits
                .bytes()
                .all(|digit| digit.is_ascii_digit())
                .then(|| digits.parse::<usize>().ok())
                .flatten()
        };
        if let Some(digits) = indexed.strip_prefix("Axis") {
            return number(digits).map(Self::Axis);
        }
        number(indexed.strip_prefix("Edge")?)
            .filter(|index| *index > 0)
            .map(Self::Edge)
    }
}

fn selector(property: &PropertyRecord) -> Option<Selector> {
    let (link, name) = super::singular_reference_link(property)?;
    if link.document().is_some() {
        return None;
    }
    Selector::read(name?)
}

/// Whether the link of `property` names a sketch line or an edge.
pub(super) fn selects_line(property: &PropertyRecord) -> bool {
    selector(property).is_some()
}

/// The stored shapes and the feature order that a selected line is read from.
pub(super) struct Shapes<'a> {
    ordinals: &'a HashMap<&'a str, u64>,
    cyclic: &'a BTreeSet<String>,
    parents: &'a ParentMap<'a>,
    faces: HashMap<&'a str, Vec<&'a str>>,
    edges: HashMap<(&'a str, usize), Option<&'a str>>,
    /// The placement of the bodies of a shape property. `None` where they
    /// have more than one.
    placements: HashMap<&'a str, Option<Transform>>,
    face_records: HashMap<&'a str, &'a Face>,
    surface_records: HashMap<&'a str, &'a Surface>,
    edge_records: HashMap<&'a str, &'a Edge>,
    curve_records: HashMap<&'a str, &'a Curve>,
}

impl<'a> Shapes<'a> {
    /// The shapes are indexed only where a property selects a line.
    pub(super) fn new(
        ir: &'a CadIr,
        properties: &[PropertyRecord],
        payloads: &'a [ShapePayloadMeta],
        occurrences: &'a [TopologyOccurrence],
        parents: &'a ParentMap<'a>,
        (ordinals, cyclic): (&'a HashMap<&'a str, u64>, &'a BTreeSet<String>),
    ) -> Self {
        let mut shapes = Self {
            ordinals,
            cyclic,
            parents,
            faces: HashMap::new(),
            edges: HashMap::new(),
            placements: HashMap::new(),
            face_records: HashMap::new(),
            surface_records: HashMap::new(),
            edge_records: HashMap::new(),
            curve_records: HashMap::new(),
        };
        let used = properties.iter().any(|property| {
            LINE_CARRIERS.contains(&property.name.as_str()) && selects_line(property)
        });
        if !used {
            return shapes;
        }
        for occurrence in occurrences {
            let (property, id) = (
                occurrence.property.as_str(),
                occurrence.topology_id.as_str(),
            );
            match occurrence.indexed_name {
                "Face" => shapes.faces.entry(property).or_default().push(id),
                "Edge" => {
                    shapes
                        .edges
                        .entry((property, occurrence.source_index))
                        .and_modify(|held| {
                            if *held != Some(id) {
                                *held = None;
                            }
                        })
                        .or_insert(Some(id));
                }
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
            shapes
                .placements
                .entry(*property)
                .and_modify(|held| {
                    if *held != Some(placement) {
                        *held = None;
                    }
                })
                .or_insert(Some(placement));
        }
        let geometry = &ir.geometry;
        shapes.face_records = by_id(&geometry.faces, |face| face.id.as_str());
        shapes.surface_records = by_id(&geometry.surfaces, |surface| surface.id.as_str());
        shapes.edge_records = by_id(&geometry.edges, |edge| edge.id.as_str());
        shapes.curve_records = by_id(&geometry.curves, |curve| curve.id.as_str());
        shapes
    }

    /// Whether `target` is an object of the coordinate system of `owner` and
    /// comes before it.
    fn precedes(&self, target: &str, owner: &str) -> bool {
        let container = |object| self.parents.coordinate(object);
        let apart = container(target)
            .zip(container(owner))
            .is_some_and(|(target, owner)| target != owner);
        !apart
            && !self.cyclic.contains(target)
            && !self.cyclic.contains(owner)
            && self
                .ordinals
                .get(target)
                .zip(self.ordinals.get(owner))
                .is_some_and(|(target, owner)| target < owner)
    }

    /// The surfaces of the faces of shape property `property`, and the
    /// placement that carries them into the coordinates of its object.
    pub(super) fn surfaces(&self, property: &str) -> Option<(Vec<&'a Surface>, Transform)> {
        let placement = (*self.placements.get(property)?)?;
        let surfaces = self
            .faces
            .get(property)?
            .iter()
            .map(|id| {
                let face = self.face_records.get(id)?;
                self.surface_records.get(face.surface.as_str()).copied()
            })
            .collect::<Option<Vec<_>>>()?;
        Some((surfaces, placement))
    }

    /// The line of edge `number` of shape property `property`. `None` where
    /// the edge has another curve.
    fn edge(&self, property: &str, number: usize) -> Option<(Point3, UnitVector3)> {
        let edge = self
            .edge_records
            .get((*self.edges.get(&(property, number))?)?)?;
        let curve = self.curve_records.get(edge.curve()?.as_str())?;
        let shown = placed::curve(curve)?;
        let SolvedCurveGeometry::Line(line) = shown.as_ref() else {
            return None;
        };
        let placement = (*self.placements.get(property)?)?;
        let direction = placement.apply_vector(*line.direction().as_raw())?;
        Some((
            placement.apply_point(line.origin().get())?.get(),
            UnitVector3::normalized(direction.get())?,
        ))
    }
}

fn by_id<'a, T>(records: &'a [T], id: impl Fn(&'a T) -> &'a str) -> HashMap<&'a str, &'a T> {
    records.iter().map(|record| (id(record), record)).collect()
}

/// A line that a selector can name.
struct Line {
    /// The sketch line, where the selector names one.
    entity: Option<SketchEntityId>,
    origin: Point3,
    /// From the stored start to the stored end.
    direction: UnitVector3,
    construction: bool,
}

/// The axis that a link states.
pub(super) struct ReadAxis {
    pub(super) origin: Point3,
    pub(super) direction: UnitVector3,
    pub(super) pick: ReadLinePick,
}

/// The lines that the selector of one link can name.
pub(super) struct Candidates {
    lines: Vec<Line>,
    /// The position in `lines` of the most likely line.
    likely: Option<usize>,
    /// The selector numbers the construction lines of a sketch.
    numbered: bool,
    /// The normal of the sketch whose construction lines the selector numbers.
    pub(super) normal: Option<UnitVector3>,
}

impl Candidates {
    pub(super) fn len(&self) -> usize {
        self.lines.len()
    }

    /// The line that `agrees` with the stored result, where a result is
    /// stored. A result that agrees with one line only proves it. A result
    /// that does not agree with the most likely line refuses it.
    /// `sensed` states that the direction of the line has an effect.
    pub(super) fn settle(
        &self,
        agrees: Option<&dyn Fn(Point3, UnitVector3) -> bool>,
        sensed: bool,
    ) -> Option<ReadAxis> {
        let axis = |line: &Line, opposite, assumed_line, assumed_sense| ReadAxis {
            origin: line.origin,
            direction: if opposite {
                line.direction.reversed()
            } else {
                line.direction
            },
            pick: ReadLinePick::Read {
                entity: line.entity.clone(),
                opposite,
                assumed_line,
                assumed_sense,
            },
        };
        let Some(agrees) = agrees else {
            let line = self.lines.get(self.likely?)?;
            return Some(axis(line, false, self.numbered, sensed));
        };
        let agreeing = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(position, line)| {
                let forward = agrees(line.origin, line.direction);
                let backward = sensed && agrees(line.origin, line.direction.reversed());
                (forward || backward).then_some((position, line, forward, backward))
            })
            .collect::<Vec<_>>();
        let (_, line, forward, backward) = match agreeing.as_slice() {
            [only] => only,
            several => several
                .iter()
                .find(|(position, ..)| Some(*position) == self.likely)?,
        };
        Some(axis(
            line,
            !forward,
            self.numbered && agreeing.len() > 1,
            *forward && *backward,
        ))
    }
}

/// The lines that the link of `property` can select. `None` where its
/// selector names no line that its owner can use.
pub(super) fn candidates(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    references: DesignReferenceGraph<'_>,
) -> Result<Option<Candidates>, CodecError> {
    let DesignReferenceGraph {
        objects,
        properties_by_owner,
        shapes,
    } = references;
    let selector = required!(selector(property));
    let (link, _) = required!(super::singular_reference_link(property));
    let target = required!(link.object());
    let object = *required!(objects.get(target));
    if super::is_body(&object.type_name) || !shapes.precedes(target, property.owner.as_str()) {
        return Ok(None);
    }
    let owned = required!(properties_by_owner.get(target).map(Vec::as_slice));
    let sketch = if super::is_sketch(&object.type_name) {
        Some(required!(sketch_lines(ctx, object, owned)?))
    } else {
        None
    };
    Ok(match (selector, sketch) {
        (Selector::Axis(_), None) => None,
        (Selector::Axis(number), Some(sketch)) => Some(Candidates {
            likely: sketch.construction.get(number).copied().flatten(),
            lines: sketch.lines,
            numbered: true,
            normal: Some(sketch.normal),
        }),
        (Selector::Edge(number), sketch) => {
            let shape = required!(super::property(owned, "Shape"));
            let (origin, direction) = required!(shapes.edge(&shape.id, number));
            let entity = sketch.and_then(|sketch| sketch.drawn_on(origin, direction));
            let line = entity.unwrap_or(Line {
                entity: None,
                origin,
                direction,
                construction: false,
            });
            Some(Candidates {
                lines: vec![line],
                likely: Some(0),
                numbered: false,
                normal: None,
            })
        }
    })
}

/// The pick of the link of `property`, for an axis whose origin and direction
/// the file stores beside it.
pub(super) fn stored_pick(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    references: DesignReferenceGraph<'_>,
    (origin, direction): (Point3, UnitVector3),
) -> Result<ReadLinePick, CodecError> {
    let Some(candidates) = candidates(ctx, property, references)? else {
        return Ok(match selector(property) {
            Some(Selector::Axis(_)) => ReadLinePick::Unread,
            _ => ReadLinePick::None,
        });
    };
    let agrees = |line_origin: Point3, line_direction: UnitVector3| {
        line_direction.as_raw().dot(*direction.as_raw()) > 0.0
            && collinear((origin, direction), (line_origin, line_direction))
    };
    Ok(match candidates.settle(Some(&agrees), true) {
        Some(axis) => axis.pick,
        None => ReadLinePick::Unread,
    })
}

/// Whether two lines are one, in either direction.
pub(super) fn collinear(
    (origin, direction): (Point3, UnitVector3),
    (other_origin, other_direction): (Point3, UnitVector3),
) -> bool {
    let direction = *direction.as_raw();
    direction.cross(*other_direction.as_raw()).norm() <= PARALLEL_SINE
        && direction.cross(other_origin.vector_from(origin)).norm() <= COINCIDENT_DISTANCE
}

struct SketchLines {
    lines: Vec<Line>,
    /// The position in `lines` of each construction line, in stored order.
    /// `None` is one with no direction.
    construction: Vec<Option<usize>>,
    normal: UnitVector3,
}

impl SketchLines {
    /// The one drawn line along the line at `origin`.
    fn drawn_on(self, origin: Point3, direction: UnitVector3) -> Option<Line> {
        let mut drawn = self.lines.into_iter().filter(|line| {
            !line.construction && collinear((origin, direction), (line.origin, line.direction))
        });
        let line = drawn.next()?;
        drawn.next().is_none().then_some(line)
    }
}

/// The lines of a sketch in the coordinates of its container. `None` where its
/// frame is not read.
fn sketch_lines(
    ctx: &DecodeContext<'_>,
    object: &ObjectRecord,
    owned: &[&PropertyRecord],
) -> Result<Option<SketchLines>, CodecError> {
    let frame = required!(super::sketch_frame(owned));
    let normal = required!(UnitVector3::normalized(frame.normal));
    let v_axis = frame.normal.cross(frame.u_axis);
    let geometry = required!(super::property(owned, "Geometry"));
    let xml = ctx.parse_xml(geometry.xml.text(), "FreeCAD XML tree")?;
    let records =
        super::direct_counted_records(xml.tree(), "GeometryList", "Geometry", &geometry.id)?;
    let place = |point: Point2| {
        frame
            .origin
            .translated(frame.u_axis, point.u)
            .translated(v_axis, point.v)
    };
    let mut lines = Vec::new();
    let mut numbered = Vec::new();
    for (index, node) in records.into_iter().enumerate() {
        let Some(carrier) = super::sketch_carrier(node) else {
            continue;
        };
        let kind = node
            .attribute("type")
            .unwrap_or_else(|| carrier.tag_name().name());
        if !matches!(
            kind,
            "Part::GeomLineSegment" | "Part::GeomLine" | "LineSegment" | "Line"
        ) {
            continue;
        }
        let attributes: BTreeMap<String, String> = super::sketch_attributes(Some(carrier));
        let construction = super::is_construction_geometry(node);
        let line = match super::sketch_geometry(kind, &attributes, &mut Vec::new())? {
            SketchCurve::Line { start, end } => {
                let (start, end) = (place(start), place(end));
                let along: Vector3 = end.vector_from(start);
                UnitVector3::normalized(along).map(|direction| (start, direction))
            }
            _ => None,
        };
        if construction {
            numbered.push(line.is_some().then_some(lines.len()));
        }
        if let Some((origin, direction)) = line {
            lines.push(Line {
                entity: Some(super::sketch_entity_id(object, index)?),
                origin,
                direction,
                construction,
            });
        }
    }
    Ok(Some(SketchLines {
        lines,
        construction: numbered,
        normal,
    }))
}

/// `selection`, where its only link selects `pick`.
pub(super) fn picked(mut selection: ReadSelection, pick: ReadLinePick) -> ReadSelection {
    if let [Some(link)] = selection.links.as_mut_slice() {
        link.line = pick;
    }
    selection
}

#[cfg(test)]
mod tests {
    use super::Selector;

    #[test]
    fn a_line_selector_is_an_indexed_name_or_ends_a_mapped_name() {
        assert_eq!(Selector::read("Axis0"), Some(Selector::Axis(0)));
        assert_eq!(Selector::read("Edge12"), Some(Selector::Edge(12)));
        assert_eq!(Selector::read(";g3;SKT.Edge2"), Some(Selector::Edge(2)));
        for name in [
            "Axis",
            "Axis-1",
            "Axis+1",
            "Edge",
            "Edge0",
            "Face1",
            "H_Axis",
            "N_Axis",
            "Pad.Edge2",
            "",
        ] {
            assert_eq!(Selector::read(name), None, "{name}");
        }
    }
}
