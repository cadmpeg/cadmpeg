// SPDX-License-Identifier: Apache-2.0
//! The inputs from which a `DATUM_CSYS` and a `DATUM_PLANE` are constructed.
//!
//! `siemens_nx.md` §7.1 "**Inputs of a coordinate system.**" and "**Inputs of
//! a datum plane.**" state them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;

use cadmpeg_core::decode::insert_unique;
use cadmpeg_ir::design::construction::{Relation, Subject};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::class_fields::SectionClasses;
use super::class_record::{read, read_prefix, Fields, Link, Record, Unread, Value};
use super::edge_picks::{EdgeName, FaceName};
use super::model_objects::{
    common_frame_datum_reference_index, ExpressionObjectTable, ExtLinkTable, ModelObjectTable,
};
use super::number_token::read_index;
use super::operation_chain::ObjectStarts;
use super::operation_record::OperationPayload;

/// A `model` section and its classes.
pub(crate) struct ModelSection<'s, 'a> {
    pub(crate) table: &'s ModelObjectTable<'a>,
    pub(crate) classes: &'s SectionClasses<'a>,
    /// The link rows of the section, where it has some.
    pub(crate) links: Option<ExtLinkTable>,
}

/// An object of a `model` section: the place of the section and its own.
type Place = (usize, usize);

/// The `model` sections of a part, and the names of its expressions.
pub(crate) struct ModelSections<'s, 'a> {
    sections: Vec<ModelSection<'s, 'a>>,
    /// The object that each object ID names. `None` for an ID of several.
    places: BTreeMap<u32, Option<Place>>,
    /// The name of the expression with each object ID. `None` for an ID of
    /// several.
    expressions: BTreeMap<u32, Option<&'a str>>,
}

impl<'s, 'a> ModelSections<'s, 'a> {
    pub(crate) fn new(
        sections: Vec<ModelSection<'s, 'a>>,
        expressions: &[ExpressionObjectTable<'a>],
    ) -> Self {
        let mut places = BTreeMap::new();
        for (model, section) in sections.iter().enumerate() {
            for (object_id, object) in section.table.object_ids() {
                insert_unique(&mut places, object_id, (model, object));
            }
        }
        let mut names = BTreeMap::new();
        for (object_id, name) in expressions.iter().flat_map(ExpressionObjectTable::names) {
            insert_unique(&mut names, object_id, name);
        }
        Self {
            sections,
            places,
            expressions: names,
        }
    }

    fn get(&self, model: usize) -> Result<&ModelSection<'s, 'a>, DatumGap> {
        self.sections.get(model).ok_or(DatumGap::Link)
    }
}

/// The sections that state the datums of a feature history.
pub(crate) struct DatumSections<'s, 'a> {
    pub(crate) history: &'s [u8],
    pub(crate) history_classes: &'s SectionClasses<'a>,
    pub(crate) links: &'s ExtLinkTable,
    pub(crate) models: &'s ModelSections<'s, 'a>,
    /// Millimeters for a unit of the part.
    pub(crate) length_scale: f64,
}

/// Why an input is not read.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DatumGap {
    /// The class declarations of the section do not read.
    Declarations,
    /// A link leads to no object, or to one of several.
    Link,
    /// The field list of this class is not known.
    Class(String),
    /// An object does not have the form that its class gives.
    Form,
    /// The datum is made by a rule of this class.
    Rule(String),
    /// The datum does not state the rule.
    NoRule,
    /// A field that is not understood has another value than usual.
    Variant,
    /// The history has no name for the face, edge, or datum.
    Name,
    /// The name of the picked face is also that of another one.
    Shared,
    /// The history names a feature that does not stand before the datum.
    Feature,
    /// The link of a value leads to no named expression.
    Expression,
    /// The coordinates of a point are not those of its position.
    Coordinates,
    /// A coordinate system has a scale other than 1, or one that is not fixed.
    Scale,
    /// A direction runs along an edge.
    EdgeSense,
    /// A point lies on an edge.
    EdgeParameter,
}

impl fmt::Display for DatumGap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declarations => formatter.write_str("the class declarations do not read"),
            Self::Link => formatter.write_str("a link leads to no single object"),
            Self::Class(class) => write!(formatter, "the fields of {class} are not known"),
            Self::Form => formatter.write_str("an object does not have the form of its class"),
            Self::Rule(class) => write!(formatter, "the rule {class} is not read"),
            Self::NoRule => formatter.write_str("the datum states no rule"),
            Self::Variant => formatter.write_str("a field without a known meaning has a value"),
            Self::Name => formatter.write_str("the picked entity has no name in the history"),
            Self::Shared => formatter.write_str("the picked face has the name of several faces"),
            Self::Feature => formatter.write_str("the picked entity is not of an earlier feature"),
            Self::Expression => formatter.write_str("a value names no expression"),
            Self::Coordinates => {
                formatter.write_str("the coordinates of a point do not give its position")
            }
            Self::Scale => formatter.write_str("a scale other than a fixed 1 is not transferred"),
            Self::EdgeSense => formatter.write_str("the sense of a direction along an edge"),
            Self::EdgeParameter => formatter.write_str("the parameter of a point on an edge"),
        }
    }
}

impl From<Unread<'_>> for DatumGap {
    fn from(unread: Unread<'_>) -> Self {
        match unread {
            Unread::Class(class) => Self::Class(class.to_owned()),
            Unread::Form => Self::Form,
        }
    }
}

/// A coordinate of a point.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumCoordinate {
    /// The coordinate in millimeters.
    pub(crate) value: f64,
    /// The name of the expression that drives it.
    pub(crate) expression: Option<String>,
}

/// The sense of an input against the direction of its reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatumSense {
    /// The input has no direction, or the one of its reference.
    Same,
    /// Whether the input is against the direction.
    Reversed(bool),
    /// The sense is stated in a form that is not known.
    Unread,
}

/// What an input names: a face `F`, an edge `E`, or the datum of an operation
/// `O`. This module gives an operation by its position in the list of the
/// caller.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DatumTarget<F = FaceName, E = EdgeName, O = usize> {
    Face(F),
    Edge(E),
    /// A datum, or one part of a coordinate system.
    Datum {
        operation: O,
        part: Option<PrincipalEntity>,
    },
    Direction(UnitVector3),
    Point(FinitePoint3),
    /// A point on an edge, and where it is. What the parameter of the point
    /// measures is not known.
    PointOnEdge {
        edge: E,
        position: FinitePoint3,
    },
    PointAt {
        coordinates: [DatumCoordinate; 3],
        position: FinitePoint3,
    },
}

/// Gives the face, the edge, or the operation that a name of a history stands
/// for. `None` for one that is not of an earlier feature.
pub(crate) trait DatumNames {
    type Face;
    type Edge;
    type Operation;

    fn face(&self, name: FaceName) -> Option<Self::Face>;
    fn edge(&self, name: EdgeName) -> Option<Self::Edge>;
    fn operation(&self, place: usize) -> Option<Self::Operation>;
}

type NamedTarget<N> =
    DatumTarget<<N as DatumNames>::Face, <N as DatumNames>::Edge, <N as DatumNames>::Operation>;

impl DatumTarget {
    /// Leaves a point its position only, where its coordinates give another one.
    fn keep_position(&mut self) -> Option<DatumGap> {
        let Self::PointAt {
            coordinates,
            position,
        } = self
        else {
            return None;
        };
        let at = position.get();
        let mut places = coordinates.iter().zip([at.x, at.y, at.z]);
        if places.all(|(given, at)| (given.value - at).abs() <= COORDINATE_TOLERANCE) {
            return None;
        }
        *self = Self::Point(*position);
        Some(DatumGap::Coordinates)
    }

    fn named<N: DatumNames>(self, names: &N) -> Option<NamedTarget<N>> {
        Some(match self {
            Self::Face(face) => DatumTarget::Face(names.face(face)?),
            Self::Edge(edge) => DatumTarget::Edge(names.edge(edge)?),
            Self::Datum { operation, part } => DatumTarget::Datum {
                operation: names.operation(operation)?,
                part,
            },
            Self::Direction(direction) => DatumTarget::Direction(direction),
            Self::Point(point) => DatumTarget::Point(point),
            Self::PointOnEdge { edge, position } => DatumTarget::PointOnEdge {
                edge: names.edge(edge)?,
                position,
            },
            Self::PointAt {
                coordinates,
                position,
            } => DatumTarget::PointAt {
                coordinates,
                position,
            },
        })
    }
}

/// The distance of an offset, and whether it goes against the direction of the
/// reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatumOffset {
    pub(crate) expression: String,
    pub(crate) against: bool,
}

/// One input of the construction of a datum.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumInput<T = DatumTarget> {
    pub(crate) subject: Subject,
    pub(crate) relation: Relation,
    pub(crate) target: Result<T, DatumGap>,
    pub(crate) sense: DatumSense,
    pub(crate) offset: Option<DatumOffset>,
}

/// What constructs a datum.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumConstruction<T = DatumTarget> {
    /// A fixed datum has none.
    pub(crate) inputs: Vec<DatumInput<T>>,
    /// What the datum states besides the inputs and its value.
    pub(crate) gaps: Vec<DatumGap>,
}

impl DatumConstruction {
    /// The construction with the entities that `names` gives.
    pub(crate) fn named<N: DatumNames>(self, names: &N) -> DatumConstruction<NamedTarget<N>> {
        let inputs = self.inputs.into_iter().map(|input| DatumInput {
            subject: input.subject,
            relation: input.relation,
            target: input
                .target
                .and_then(|target| target.named(names).ok_or(DatumGap::Feature)),
            sense: input.sense,
            offset: input.offset,
        });
        DatumConstruction {
            inputs: inputs.collect(),
            gaps: self.gaps,
        }
    }
}

pub(crate) type DatumDefinition<T = DatumTarget> = Result<DatumConstruction<T>, DatumGap>;

/// The names that a history has for the objects of the `model` sections. Two
/// names of one object name neither.
#[derive(Default)]
struct Names {
    /// The datum that an object belongs to, and its part in it.
    datums: BTreeMap<Place, Option<(usize, Option<PrincipalEntity>)>>,
    faces: BTreeMap<Place, Option<NumberedFace>>,
    /// The names that several faces have.
    shared: BTreeSet<(usize, u32)>,
    edges: BTreeMap<Place, Option<EdgeName>>,
}

/// What was read of an object, or why nothing was.
type Kept<K, T> = RefCell<BTreeMap<K, Result<T, DatumGap>>>;

struct Reader<'s, 'a> {
    sections: &'s DatumSections<'s, 'a>,
    objects: ObjectStarts<'s>,
    /// The operation that each object of the history holds.
    operations: BTreeMap<usize, usize>,
    names: Names,
    /// The objects of the `model` sections that were read, by the class.
    /// Several datums can lead to one object, which is read once.
    read: Kept<(Place, &'static str), Rc<Record>>,
    /// The name records of the history that were read for a plane.
    references: Kept<usize, (Link, NumberedFace)>,
}

/// A face, and its number among the faces with its name.
type NumberedFace = (FaceName, i64);

const UNIT_TOLERANCE: f64 = 1.0e-4;
/// Millimeters between a coordinate and the position of its point.
const COORDINATE_TOLERANCE: f64 = 1.0e-6;
/// The real of a coordinate system that nearly each one has. Its meaning is not
/// known, and no rule uses it.
const USUAL_SIZE: f64 = 1.25;
/// The last fields of the parameters of each datum.
const DATUM_OPTIONS: [Value; 5] = [
    Value::Number(0),
    Value::Truth(true),
    Value::Truth(false),
    Value::Truth(false),
    Value::Truth(false),
];
/// The fields behind the parts of each coordinate system.
const CSYS_OPTIONS: [Value; 8] = [
    Value::Number(0),
    Value::Number(0),
    Value::Truth(false),
    Value::Truth(true),
    Value::Truth(false),
    Value::Truth(false),
    Value::Truth(false),
    Value::Truth(false),
];

const CSYS_LABEL: &str = "DATUM_CSYS";
const PLANE_LABEL: &str = "DATUM_PLANE";

/// The planes of a coordinate system in the order of its parameters.
const PLANES: [PrincipalEntity; 3] = [
    PrincipalEntity::XyPlane,
    PrincipalEntity::YzPlane,
    PrincipalEntity::XzPlane,
];
/// The plane has the normal of its construction.
const KEPT_NORMAL: Value = Value::Number(1);
/// The kind of a plane whose constraint is one distance.
const AT_DISTANCE: Value = Value::Number(19);

const AXES: [PrincipalEntity; 3] = [
    PrincipalEntity::XAxis,
    PrincipalEntity::YAxis,
    PrincipalEntity::ZAxis,
];

/// Whether an operation with this label states what constructs its datum.
pub(crate) fn states_inputs(label: &str) -> bool {
    matches!(label, CSYS_LABEL | PLANE_LABEL)
}

/// The inputs of each of `operations`. An operation is given by the offset of
/// its header in the section and by its payload. `None` for another operation
/// than `DATUM_CSYS` and `DATUM_PLANE`.
pub(crate) fn datum_definitions(
    sections: &DatumSections<'_, '_>,
    operations: &[(usize, OperationPayload<'_>)],
) -> Vec<Option<DatumDefinition>> {
    let is_datum = |payload: &OperationPayload<'_>| states_inputs(payload.name());
    if !operations.iter().any(|(_, payload)| is_datum(payload)) {
        return vec![None; operations.len()];
    }
    let reader = Reader::new(sections, operations);
    operations
        .iter()
        .map(|(header, payload)| {
            is_datum(payload).then(|| {
                let reader = reader.as_ref().ok_or(DatumGap::Form)?;
                let holder = reader.objects.containing(*header).ok_or(DatumGap::Form)?;
                let (record, _) = reader.parameters(payload.payload(), holder)?;
                let parameters = record.fields(sections.history_classes);
                match payload.name() {
                    CSYS_LABEL => reader.coordinate_system(parameters),
                    _ => reader.plane(parameters),
                }
            })
        })
        .collect()
}

impl<'s, 'a> Reader<'s, 'a> {
    fn new(
        sections: &'s DatumSections<'s, 'a>,
        operations: &[(usize, OperationPayload<'_>)],
    ) -> Option<Self> {
        let objects = ObjectStarts::read(sections.history)?;
        let mut holders = BTreeMap::new();
        for (place, (header, _)) in operations.iter().enumerate() {
            if let Some(holder) = objects.containing(*header) {
                insert_unique(&mut holders, holder, place);
            }
        }
        let holders = holders
            .into_iter()
            .filter_map(|(holder, operation)| Some((holder, operation?)))
            .collect();
        let mut reader = Self {
            sections,
            objects,
            operations: holders,
            names: Names::default(),
            read: RefCell::default(),
            references: RefCell::default(),
        };
        let faces = reader.entity_names("FACE_REFERENCE", face_name);
        let numbered = faces.values().flatten();
        let numbered = numbered.filter(|(_, number)| *number != 0);
        reader.names = Names {
            datums: reader.datum_names(operations),
            shared: numbered.map(|(face, _)| face_key(*face)).collect(),
            faces,
            edges: reader.entity_names("EDGE_REFERENCE", edge_name),
        };
        Some(reader)
    }

    /// The parameter object at the start of the payload of an operation that
    /// the object `holder` has, and its length.
    fn parameters(&self, payload: &[u8], holder: usize) -> Result<(Record, usize), Unread<'a>> {
        let mut at = 0;
        let class = read_index(payload, &mut at).ok_or(Unread::Form)?;
        let bytes = payload.get(at..).ok_or(Unread::Form)?;
        let classes = self.sections.history_classes;
        classes.name(class).ok_or(Unread::Form)?;
        read_prefix(classes, class, holder, bytes)
    }

    fn datum_names(
        &self,
        operations: &[(usize, OperationPayload<'_>)],
    ) -> BTreeMap<Place, Option<(usize, Option<PrincipalEntity>)>> {
        let mut names = BTreeMap::new();
        for (holder, operation) in &self.operations {
            let Some((_, payload)) = operations.get(*operation) else {
                continue;
            };
            match payload.name() {
                CSYS_LABEL => {
                    let Ok((record, _)) = self.parameters(payload.payload(), *holder) else {
                        continue;
                    };
                    let fields = record.fields(self.sections.history_classes);
                    let Some([_, _, origin, Value::List(axes), Value::List(planes), ..]) =
                        fields.own("DATUM_CSYS_PARMS")
                    else {
                        continue;
                    };
                    let parts = std::iter::once((origin, PrincipalEntity::Origin))
                        .chain(axes.iter().zip(AXES))
                        .chain(planes.iter().zip(PLANES));
                    for (link, part) in parts {
                        if let Some(place) = self.history_link(link) {
                            insert_unique(&mut names, place, (*operation, Some(part)));
                        }
                    }
                }
                PLANE_LABEL => {
                    let result = common_frame_datum_reference_index(payload.payload());
                    if let Some(place) = result.and_then(|row| self.row(row)) {
                        insert_unique(&mut names, place, (*operation, None));
                    }
                }
                _ => {}
            }
        }
        names
    }

    /// The names that the records of `class` give to the entities of the
    /// `model` sections. The form of such a record is that of no other class.
    fn entity_names<T>(
        &self,
        class: &str,
        name: fn(&Self, Fields<'_, 'a>) -> Option<(Link, T)>,
    ) -> BTreeMap<Place, Option<T>> {
        let mut names = BTreeMap::new();
        let classes = self.sections.history_classes;
        let Some(class) = classes.place(class) else {
            return names;
        };
        let mut index = 0_usize;
        while let Some(object) = self.objects.object(index) {
            if let Ok(record) = read(classes, class, index, object) {
                if let Some((Link::Row(row), name)) = name(self, record.fields(classes)) {
                    if let Some(place) = self.row(row) {
                        insert_unique(&mut names, place, name);
                    }
                }
            }
            let Some(next) = index.checked_add(1) else {
                break;
            };
            index = next;
        }
        names
    }

    /// The object of a `model` section that a link row of the history names.
    fn row(&self, row: u32) -> Option<Place> {
        let object_id = self.sections.links.get(row)?.object_id;
        *self.sections.models.places.get(&object_id)?
    }

    fn history_link(&self, value: &Value) -> Option<Place> {
        match value {
            Value::Link(Link::Row(row)) => self.row(*row),
            _ => None,
        }
    }

    /// The object that a field of an object of the section `model` names.
    fn model_link(model: usize, value: &Value) -> Result<Place, DatumGap> {
        match value {
            Value::Link(Link::Object(object)) => Ok((model, *object)),
            _ => Err(DatumGap::Link),
        }
    }

    fn classes(&self, model: usize) -> Result<&'s SectionClasses<'a>, DatumGap> {
        Ok(self.sections.models.get(model)?.classes)
    }

    fn object(&self, place: Place, class: &'static str) -> Result<Rc<Record>, DatumGap> {
        if let Some(known) = self.read.borrow().get(&(place, class)) {
            return known.clone();
        }
        let record = self.read_object(place, class).map(Rc::new);
        self.read
            .borrow_mut()
            .insert((place, class), record.clone());
        record
    }

    fn read_object(&self, (model, object): Place, class: &str) -> Result<Record, DatumGap> {
        let section = self.sections.models.get(model)?;
        let class = section.classes.place(class).ok_or(DatumGap::Form)?;
        let (bytes, _) = section.table.object(object).ok_or(DatumGap::Link)?;
        Ok(read(section.classes, class, object, bytes)?)
    }

    fn coordinate_system(&self, parameters: Fields<'_, 'a>) -> DatumDefinition {
        let (
            Some([held, system, _, _, _, options @ ..]),
            Some([constraints, kind, side, datum_options @ ..]),
            Some(feature),
        ) = (
            parameters.own("DATUM_CSYS_PARMS"),
            parameters.own("DATUM_PARMS"),
            parameters.own("FEATURE_PARMS"),
        )
        else {
            return Err(DatumGap::Form);
        };
        let usual = [held, constraints, kind, side].into_iter().chain(feature);
        if !usual.into_iter().all(is_usual)
            || *options != CSYS_OPTIONS
            || *datum_options != DATUM_OPTIONS
        {
            return Err(DatumGap::Variant);
        }
        let place = self.history_link(system).ok_or(DatumGap::Link)?;
        let model = place.0;
        let classes = self.classes(model)?;
        let system = self.object(place, "CSYSTEM")?;
        let system = system.fields(classes);
        let Some([Value::Real(size), placement, Value::Truth(usual)]) = system.own("CSYSTEM")
        else {
            return Err(DatumGap::Form);
        };
        if !usual {
            return Err(DatumGap::Variant);
        }
        let placement = system.held(placement).ok_or(DatumGap::NoRule)?;
        let Some([transform]) = placement.own("CSYSTEM_xform_parms") else {
            return Err(rule(placement));
        };
        let transform = self.object(Self::model_link(model, transform)?, "XFORM")?;
        let transform = transform.fields(classes);
        let Some([_, _, _, Value::Real(scale), held, last]) = transform.own("XFORM") else {
            return Err(DatumGap::Form);
        };
        if !is_usual(last) {
            return Err(DatumGap::Variant);
        }
        let (mut inputs, scalar) = match transform.held(held) {
            Some(inputs) => self.frame_inputs(model, inputs)?,
            None => (Vec::new(), Ok(())),
        };
        let scale = if scale.to_bits() == 1.0_f64.to_bits() {
            scalar
        } else {
            Err(DatumGap::Scale)
        };
        let size = if size.to_bits() == USUAL_SIZE.to_bits() {
            Ok(())
        } else {
            Err(DatumGap::Variant)
        };
        let shared = if inputs.iter().any(|input| self.is_shared(&input.target)) {
            Err(DatumGap::Shared)
        } else {
            Ok(())
        };
        let gaps = [scale, size, shared].into_iter().filter_map(Result::err);
        let mut gaps = gaps.collect::<Vec<_>>();
        for input in &mut inputs {
            if let Ok(target) = &mut input.target {
                gaps.extend(target.keep_position());
            }
        }
        Ok(DatumConstruction { inputs, gaps })
    }

    /// The inputs that the parameter object `inputs` of an `XFORM` states, and
    /// whether its scale is fixed.
    fn frame_inputs(
        &self,
        model: usize,
        inputs: Fields<'_, 'a>,
    ) -> Result<(Vec<DatumInput>, Result<(), DatumGap>), DatumGap> {
        let Some([Value::Truth(first), Value::Truth(second), Value::Truth(reversed)]) =
            inputs.own("XFORM_parms")
        else {
            return Err(rule(inputs));
        };
        if *first || *second {
            return Err(DatumGap::Variant);
        }
        match inputs.class() {
            Some("XformPlaneXaxisPointParms") => {
                let Some([plane, direction, point, scale]) = inputs.own("XformPlaneAxisPointParms")
                else {
                    return Err(DatumGap::Form);
                };
                let plane = Self::model_link(model, plane).and_then(|plane| self.planar(plane));
                let on_plane = DatumInput {
                    subject: Subject::Whole,
                    relation: Relation::Coincident,
                    target: plane,
                    sense: DatumSense::Same,
                    offset: None,
                };
                let against = (*reversed && on_plane.target.is_ok()).then(|| DatumInput {
                    relation: Relation::Parallel,
                    sense: DatumSense::Reversed(true),
                    ..on_plane.clone()
                });
                let direction =
                    self.direction(model, direction, Subject::XAxis, Relation::Parallel);
                let origin = self.origin(model, point, Relation::Projection);
                let inputs = std::iter::once(on_plane).chain(against);
                let inputs = inputs.chain([direction, origin]).collect();
                Ok((inputs, self.fixed_scale(model, scale)))
            }
            Some("XFORM_point_zx_dirs_parms") => {
                let Some([point, normal, direction, scale]) =
                    inputs.own("XFORM_point_two_dirs_parms")
                else {
                    return Err(DatumGap::Form);
                };
                if *reversed {
                    return Err(DatumGap::Variant);
                }
                let inputs = vec![
                    self.origin(model, point, Relation::Coincident),
                    self.direction(model, normal, Subject::Whole, Relation::Perpendicular),
                    self.direction(model, direction, Subject::XAxis, Relation::Parallel),
                ];
                Ok((inputs, self.fixed_scale(model, scale)))
            }
            _ => Err(rule(inputs)),
        }
    }

    /// Checks that nothing drives the scale that `link` names.
    fn fixed_scale(&self, model: usize, link: &Value) -> Result<(), DatumGap> {
        let record = self.object(Self::model_link(model, link)?, "SCALAR")?;
        let fields = record.fields(self.classes(model)?);
        let (Some([held, _]), Some([_, rest @ ..])) =
            (fields.own("SCALAR_generic"), fields.own("SCALAR"))
        else {
            return Err(DatumGap::Form);
        };
        if fields.held(held).is_some() {
            return Err(DatumGap::Scale);
        }
        if rest.iter().all(is_usual) {
            Ok(())
        } else {
            Err(DatumGap::Variant)
        }
    }

    /// The datum, or its part, that is the object at `place` and for which
    /// `fits` holds.
    fn datum(
        &self,
        place: Place,
        fits: impl Fn(Option<PrincipalEntity>) -> bool,
    ) -> Option<DatumTarget> {
        let (operation, part) = (*self.names.datums.get(&place)?)?;
        fits(part).then_some(DatumTarget::Datum { operation, part })
    }

    /// The datum plane, or the face, that is the object at `place`.
    fn planar(&self, place: Place) -> Result<DatumTarget, DatumGap> {
        let is_plane =
            |part: Option<PrincipalEntity>| part.is_none_or(|part| PLANES.contains(&part));
        if let Some(plane) = self.datum(place, is_plane) {
            return Ok(plane);
        }
        let face = self.names.faces.get(&place).copied().flatten();
        let (face, _) = face.ok_or(DatumGap::Name)?;
        Ok(DatumTarget::Face(face))
    }

    /// Whether `target` is a face whose name is also that of another one.
    fn is_shared(&self, target: &Result<DatumTarget, DatumGap>) -> bool {
        match target {
            Ok(DatumTarget::Face(face)) => self.names.shared.contains(&face_key(*face)),
            _ => false,
        }
    }

    fn edge(&self, place: Place) -> Result<EdgeName, DatumGap> {
        let edge = self.names.edges.get(&place).copied().flatten();
        edge.ok_or(DatumGap::Name)
    }

    fn direction(
        &self,
        model: usize,
        link: &Value,
        subject: Subject,
        relation: Relation,
    ) -> DatumInput {
        let stated = Self::model_link(model, link).and_then(|place| self.direction_of(place));
        let (target, sense) = match stated {
            Ok((target, sense)) => (Ok(target), sense),
            Err(gap) => (Err(gap), DatumSense::Same),
        };
        DatumInput {
            subject,
            relation,
            target,
            sense,
            offset: None,
        }
    }

    /// What gives a direction, and the sense of the direction.
    fn direction_of(&self, place: Place) -> Result<(DatumTarget, DatumSense), DatumGap> {
        let model = place.0;
        let record = self.object(place, "DIRR")?;
        let fields = record.fields(self.classes(model)?);
        // The second array is a place, such as an end of the edge.
        let Some([vector, _, held]) = fields.own("DIRR") else {
            return Err(DatumGap::Form);
        };
        let Some(source) = fields.held(held) else {
            let [x, y, z] = reals(vector).ok_or(DatumGap::Form)?;
            let vector = Vector3::new(x, y, z);
            let vector = vector
                .is_unit_within(UNIT_TOLERANCE)
                .then(|| UnitVector3::normalized(vector))
                .flatten()
                .ok_or(DatumGap::Form)?;
            return Ok((DatumTarget::Direction(vector), DatumSense::Same));
        };
        let Some([line, Value::Truth(against)]) = source.own("DIRR_line_parms") else {
            return Err(rule(source));
        };
        let line = Self::model_link(model, line)?;
        let is_axis = |part: Option<PrincipalEntity>| part.is_some_and(|part| AXES.contains(&part));
        if let Some(axis) = self.datum(line, is_axis) {
            return Ok((axis, DatumSense::Reversed(*against)));
        }
        // The direction of the edge itself is not known.
        Ok((DatumTarget::Edge(self.edge(line)?), DatumSense::Unread))
    }

    fn origin(&self, model: usize, link: &Value, relation: Relation) -> DatumInput {
        DatumInput {
            subject: Subject::Origin,
            relation,
            target: Self::model_link(model, link).and_then(|place| self.point_of(place)),
            sense: DatumSense::Same,
            offset: None,
        }
    }

    fn point_of(&self, place: Place) -> Result<DatumTarget, DatumGap> {
        if let Some(origin) = self.datum(place, |part| part == Some(PrincipalEntity::Origin)) {
            return Ok(origin);
        }
        let model = place.0;
        let record = self.object(place, "POINT")?;
        let fields = record.fields(self.classes(model)?);
        let Some([position, held, options @ ..]) = fields.own("POINT") else {
            return Err(DatumGap::Form);
        };
        if *options != [Value::Truth(true), Value::Truth(false)] {
            return Err(DatumGap::Variant);
        }
        let scale = self.sections.length_scale;
        let [x, y, z] = reals(position).ok_or(DatumGap::Form)?;
        let position = Point3::new(x * scale, y * scale, z * scale);
        let position = FinitePoint3::new(position).ok_or(DatumGap::Form)?;
        let Some(source) = fields.held(held) else {
            return Ok(DatumTarget::Point(position));
        };
        if !matches!(source.own("POINT_parms"), Some([Value::Number(1)])) {
            return Err(DatumGap::Variant);
        }
        if let Some(scalars) = source.own("POINT_three_scalars_parms") {
            let [x, y, z] = scalars else {
                return Err(DatumGap::Form);
            };
            let scalar = |link| self.coordinate(model, link);
            return Ok(DatumTarget::PointAt {
                coordinates: [scalar(x)?, scalar(y)?, scalar(z)?],
                position,
            });
        }
        let Some([first, offset, second, curve, _, rest @ ..]) = source.own("POINT_on_curve_parms")
        else {
            return Err(rule(source));
        };
        let usual = [first, second].iter().all(|value| is_usual(value))
            && matches!(offset, Value::List(values) if values.iter().all(is_usual))
            && rest.iter().all(is_usual);
        if !usual {
            return Err(DatumGap::Variant);
        }
        Ok(DatumTarget::PointOnEdge {
            edge: self.edge(Self::model_link(model, curve)?)?,
            position,
        })
    }

    fn coordinate(&self, model: usize, link: &Value) -> Result<DatumCoordinate, DatumGap> {
        let record = self.object(Self::model_link(model, link)?, "SCALAR")?;
        let fields = record.fields(self.classes(model)?);
        let (Some([held, _]), Some([Value::Real(value), rest @ ..])) =
            (fields.own("SCALAR_generic"), fields.own("SCALAR"))
        else {
            return Err(DatumGap::Form);
        };
        if !rest.iter().all(is_usual) {
            return Err(DatumGap::Variant);
        }
        let value = value * self.sections.length_scale;
        let Some(source) = fields.held(held) else {
            return Ok(DatumCoordinate {
                value,
                expression: None,
            });
        };
        let Some([expression, last]) = source.own("SCALAR_exp_parms") else {
            return Err(rule(source));
        };
        if !is_usual(last) {
            return Err(DatumGap::Variant);
        }
        let section = self.sections.models.get(model)?;
        let links = section.links.as_ref().ok_or(DatumGap::Link)?;
        Ok(DatumCoordinate {
            value,
            expression: Some(self.expression(links, expression)?),
        })
    }

    fn plane(&self, parameters: Fields<'_, 'a>) -> DatumDefinition {
        let Some(extra) = parameters.own("DPLANE_CONSTR_PARMS") else {
            return Err(rule(parameters));
        };
        let (
            Some([held, link]),
            Some([Value::List(constraints), kind, side, options @ ..]),
            Some(feature),
        ) = (
            parameters.own("DATUM_PLANE_PARMS"),
            parameters.own("DATUM_PARMS"),
            parameters.own("FEATURE_PARMS"),
        )
        else {
            return Err(DatumGap::Form);
        };
        let [constraint] = constraints.as_slice() else {
            return Err(DatumGap::Rule("UGS::DPLANE_CONSTR_PARMS".to_owned()));
        };
        let constraint = parameters.held(constraint).ok_or(DatumGap::Form)?;
        let Some([Value::Truth(against)]) = constraint.own("CONSTR_DIST_PARMS") else {
            return Err(rule(constraint));
        };
        let unknown = extra.iter().chain(feature).chain([held, link]);
        let usual = unknown.into_iter().all(is_usual)
            && *kind == AT_DISTANCE
            && *side == KEPT_NORMAL
            && *options == DATUM_OPTIONS;
        let (Some([Value::List(references), Value::Number(turned)]), Some([distance])) = (
            constraint.own("CONSTR_PARMS"),
            constraint.own("CONSTR_DIM_PARMS"),
        ) else {
            return Err(DatumGap::Form);
        };
        if !usual || *turned != i64::from(*against) {
            return Err(DatumGap::Variant);
        }
        let [reference] = references.as_slice() else {
            return Err(DatumGap::Form);
        };
        let (target, numbered) = match self.referenced_plane(reference) {
            Ok((plane, numbered)) => (Ok(plane), numbered),
            Err(gap) => (Err(gap), false),
        };
        let shared = numbered || self.is_shared(&target);
        let offset = DatumInput {
            subject: Subject::Whole,
            relation: Relation::Offset,
            target,
            sense: DatumSense::Same,
            offset: Some(DatumOffset {
                expression: self.expression(self.sections.links, distance)?,
                against: *against,
            }),
        };
        Ok(DatumConstruction {
            inputs: vec![offset],
            gaps: shared.then_some(DatumGap::Shared).into_iter().collect(),
        })
    }

    /// The plane that a name record of the history names, and whether the record
    /// states that its name is that of several faces.
    fn referenced_plane(&self, reference: &Value) -> Result<(DatumTarget, bool), DatumGap> {
        let Value::Link(Link::Object(object)) = reference else {
            return Err(DatumGap::Link);
        };
        let mut references = self.references.borrow_mut();
        let reference = references.entry(*object);
        let (link, (face, number)) = reference
            .or_insert_with(|| self.face_reference(*object))
            .clone()?;
        let place = match link {
            Link::Row(row) => self.row(row),
            _ => None,
        };
        if let Some(place) = place {
            if let Ok(datum @ DatumTarget::Datum { .. }) = self.planar(place) {
                return Ok((datum, false));
            }
        }
        Ok((DatumTarget::Face(face), number != 0))
    }

    fn face_reference(&self, object: usize) -> Result<(Link, NumberedFace), DatumGap> {
        let classes = self.sections.history_classes;
        let class = classes.place("FACE_REFERENCE").ok_or(DatumGap::Form)?;
        let bytes = self.objects.object(object).ok_or(DatumGap::Link)?;
        let record = read(classes, class, object, bytes)?;
        face_name(self, record.fields(classes)).ok_or(DatumGap::Name)
    }

    /// The name of the expression that `link` names in the link rows `links`.
    fn expression(&self, links: &ExtLinkTable, link: &Value) -> Result<String, DatumGap> {
        let Value::Link(Link::Row(row)) = link else {
            return Err(DatumGap::Expression);
        };
        let row = links.get(*row).ok_or(DatumGap::Link)?;
        let name = self.sections.models.expressions.get(&row.object_id);
        let name = name.copied().flatten().ok_or(DatumGap::Expression)?;
        Ok(name.to_owned())
    }
}

/// The gap of a rule that the reader does not know.
fn rule(parameters: Fields<'_, '_>) -> DatumGap {
    let class = parameters.class().unwrap_or_default();
    DatumGap::Rule(format!("UGS::{class}"))
}

fn reals(value: &Value) -> Option<[f64; 3]> {
    match value {
        Value::List(values) => match values.as_slice() {
            [Value::Real(x), Value::Real(y), Value::Real(z)] => Some([*x, *y, *z]),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a field that is not understood has the value that it has in every
/// object whose meaning is known.
fn is_usual(value: &Value) -> bool {
    match value {
        Value::Truth(value) => !value,
        Value::Number(value) => *value == 0,
        Value::Real(value) => *value == 0.0,
        Value::Link(link) => *link == Link::Null,
        Value::Held(held) => held.is_none(),
        Value::List(values) => values.is_empty(),
        Value::Passed => false,
    }
}

/// The object that a record names, and the face: the operation that made it
/// and its label in that operation.
fn face_name(reader: &Reader<'_, '_>, fields: Fields<'_, '_>) -> Option<(Link, NumberedFace)> {
    let [Value::Link(Link::Object(holder)), Value::Number(label), Value::Link(object), _] =
        fields.own("FACE_REFERENCE")?
    else {
        return None;
    };
    let [_, Value::Number(number)] = fields.own("CM_reference")? else {
        return None;
    };
    Some((*object, (reader.face(*holder, *label)?, *number)))
}

const fn face_key(face: FaceName) -> (usize, u32) {
    (face.operation, face.label)
}

/// The object that a record names, and the edge by the two faces beside it.
fn edge_name(reader: &Reader<'_, '_>, fields: Fields<'_, '_>) -> Option<(Link, EdgeName)> {
    let [Value::List(holders), Value::List(labels), Value::Link(object), _] =
        fields.own("EDGE_REFERENCE")?
    else {
        return None;
    };
    let [_, Value::Number(ordinal)] = fields.own("CM_reference")? else {
        return None;
    };
    let face = |holder: &Value, label: &Value| match (holder, label) {
        (Value::Link(Link::Object(holder)), Value::Number(label)) => reader.face(*holder, *label),
        _ => None,
    };
    let ([first, second], [first_label, second_label]) = (holders.as_slice(), labels.as_slice())
    else {
        return None;
    };
    let name = EdgeName {
        faces: [face(first, first_label)?, face(second, second_label)?],
        number: u8::try_from(ordinal.checked_add(1)?).ok()?,
    };
    Some((*object, name))
}

impl Reader<'_, '_> {
    /// The face with this label of the operation in the object `holder`.
    fn face(&self, holder: usize, label: i64) -> Option<FaceName> {
        Some(FaceName {
            operation: *self.operations.get(&holder)?,
            label: u32::try_from(label).ok()?,
        })
    }
}

pub(crate) mod extrudes;

#[cfg(test)]
mod tests;
