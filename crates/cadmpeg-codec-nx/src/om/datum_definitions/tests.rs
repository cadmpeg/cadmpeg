// SPDX-License-Identifier: Apache-2.0
//! The inputs of datums in made-up sections.

use super::{
    datum_definitions, DatumConstruction, DatumCoordinate, DatumDefinition, DatumGap, DatumInput,
    DatumOffset, DatumSections, DatumSense, DatumTarget, ModelSection, ModelSections,
};
use crate::om::edge_picks::{EdgeName, FaceName};
use crate::om::model_objects::{
    ExpressionObjectTable, ExtLinkTable, ModelObjectTable, OmSectionSpan,
};
use crate::om::operation_record::OperationPayload;
use crate::test_support::test_datums::{link_rows, object_section, with_classes};
use cadmpeg_ir::design::construction::{Relation, Subject};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

const HISTORY_CLASSES: [(&str, Option<usize>); 12] = [
    ("UGS::FEATURE_PARMS", None),
    ("UGS::DATUM_PARMS", Some(0)),
    ("UGS::DATUM_CSYS_PARMS", Some(1)),
    ("UGS::DATUM_PLANE_PARMS", Some(1)),
    ("UGS::DPLANE_CONSTR_PARMS", Some(3)),
    ("UGS::CONSTR_PARMS", None),
    ("UGS::CONSTR_DIM_PARMS", Some(5)),
    ("UGS::CONSTR_DIST_PARMS", Some(6)),
    ("UGS::CM_object", None),
    ("UGS::CM_reference", Some(8)),
    ("UGS::FACE_REFERENCE", Some(9)),
    ("UGS::EDGE_REFERENCE", Some(9)),
];
const CSYS_PARMS: u8 = 3;
const PLANE_PARMS: u8 = 5;
const ANGLE_OR_OTHER: u8 = 7;
const DISTANCE: u8 = 8;

const MODEL_CLASSES: [(&str, Option<usize>); 19] = [
    ("UGS::SO_parms", None),
    ("UGS::CSYSTEM_xform_parms", Some(0)),
    ("UGS::XFORM_parms", Some(0)),
    ("UGS::XformPlaneAxisPointParms", Some(2)),
    ("UGS::XformPlaneXaxisPointParms", Some(3)),
    ("UGS::XFORM_point_two_dirs_parms", Some(2)),
    ("UGS::XFORM_point_zx_dirs_parms", Some(5)),
    ("UGS::DIRR_line_parms", Some(0)),
    ("UGS::POINT_parms", Some(0)),
    ("UGS::POINT_on_curve_parms", Some(8)),
    ("UGS::POINT_three_scalars_parms", Some(8)),
    ("UGS::SCALAR_exp_parms", Some(0)),
    ("UGS::CSYSTEM", None),
    ("UGS::XFORM", None),
    ("UGS::DIRR", None),
    ("UGS::POINT", None),
    ("UGS::SCALAR_generic", None),
    ("UGS::SCALAR", Some(16)),
    ("UGS::Unknown", Some(2)),
];
const BY_TRANSFORM: u8 = 2;
const PLANE_X_POINT: u8 = 5;
const POINT_X_Y: u8 = 6;
const POINT_Z_X: u8 = 7;
const LINE: u8 = 8;
const ON_CURVE: u8 = 10;
const THREE_SCALARS: u8 = 11;
const BY_EXPRESSION: u8 = 12;
const UNKNOWN: u8 = 19;

// The operations, each in the object of the same place.
const BASE: usize = 0;
const SYSTEM: usize = 1;
const PLANE: usize = 2;
const BODY: usize = 3;
// The name records.
const FACE_NAME: usize = 4;
const EDGE_NAME: usize = 5;
const PLANE_NAME: usize = 6;

// The objects of the `model` section. Each row of the history names the one of
// the same number.
const BASE_CSYS: usize = 1;
const CSYS: usize = 2;
const FIXED: usize = 3;
const TRANSFORM: usize = 4;
const BASE_PLANE: usize = 5;
const BASE_AXIS: usize = 6;
const BASE_ORIGIN: usize = 7;
const ALONG_AXIS: usize = 8;
const UNIT: usize = 9;
const FACE: usize = 10;
const EDGE: usize = 11;
const ALONG_EDGE: usize = 12;
const ON_EDGE: usize = 13;
const FREE_DIRECTION: usize = 14;
const COORDINATES: usize = 15;
const LENGTH: usize = 16;
const DRIVEN: usize = 17;
const MODEL_OBJECTS: usize = 18;
/// The row of the history that names the expression.
const EXPRESSION_ROW: u8 = 18;

const FIRST_ID: u32 = 10;
const EXPRESSION_ID: u8 = 100;
const SCALE: f64 = 25.4;

fn to(own: usize, target: usize) -> u8 {
    u8::try_from(0x40 + target - own).expect("a near object")
}

fn row(target: usize) -> [u8; 2] {
    [0xf0, u8::try_from(target).expect("a row of one byte")]
}

/// A parameter object of `class` with the fields of `SO_parms`.
fn smart(class: u8, own: &[u8]) -> Vec<u8> {
    let parms = [class, 0x00, 0xff, 0x00, 0x00, 0x01, 0x01, 0x01, 0x01];
    [&parms, own].concat()
}

/// The usual real of a coordinate system, 1.25.
const SIZE: [u8; 4] = [0x50, 0x14, 0x00, 0x00];

fn csystem(own: usize, transform: usize) -> Vec<u8> {
    let parms = smart(BY_TRANSFORM, &[to(own, transform)]);
    [&SIZE[..], &parms, &[0x01]].concat()
}

/// A transform at the origin, with the scale `scale` and the held `parms`.
fn xform(scale: u8, parms: &[u8]) -> Vec<u8> {
    let frame = [0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, scale];
    [&frame, parms, &[0x00]].concat()
}

fn transform(class: u8, reversed: u8, inputs: [usize; 3]) -> Vec<u8> {
    let [first, second, third] = inputs.map(|input| to(TRANSFORM, input));
    let scale = to(TRANSFORM, UNIT);
    let fields = [0x00, 0x00, reversed, first, second, third, scale];
    xform(0x01, &smart(class, &fields))
}

/// The direction (0, 1, 0) with the held `parms`.
fn direction(parms: &[u8]) -> Vec<u8> {
    [&[0x00, 0x01, 0x00, 0x00, 0x00, 0x00], parms].concat()
}

/// The point (1, 2, 0) with the held `parms`.
fn point(parms: &[u8]) -> Vec<u8> {
    [&[0x01, 0x02, 0x00], parms, &[0x01, 0x00]].concat()
}

fn model() -> Vec<Vec<u8>> {
    let mut objects = vec![vec![0xee; 3]; MODEL_OBJECTS];
    objects[BASE_CSYS] = csystem(BASE_CSYS, FIXED);
    objects[CSYS] = csystem(CSYS, TRANSFORM);
    objects[FIXED] = xform(0x01, &[0x00]);
    objects[TRANSFORM] = transform(PLANE_X_POINT, 0, [BASE_PLANE, ALONG_AXIS, BASE_ORIGIN]);
    objects[BASE_ORIGIN] = point(&[0x00]);
    objects[ALONG_AXIS] = direction(&smart(LINE, &[to(ALONG_AXIS, BASE_AXIS), 0x01]));
    objects[UNIT] = vec![0x00, 0x00, 0x01, 0xff, 0x01];
    objects[ALONG_EDGE] = direction(&smart(LINE, &[to(ALONG_EDGE, EDGE), 0x01]));
    let on_edge = [
        &[0x02, 0x00, 0x00, 0x00, 0x00, 0x00][..],
        &[to(ON_EDGE, EDGE), to(ON_EDGE, UNIT)],
        &[0x01, 0x01, 0xff, 0x00, 0x00],
    ];
    objects[ON_EDGE] = point(&smart(ON_CURVE, &on_edge.concat()));
    objects[FREE_DIRECTION] = direction(&[0x00]);
    let coordinates = [LENGTH, DRIVEN, LENGTH].map(|scalar| to(COORDINATES, scalar));
    objects[COORDINATES] = point(&smart(THREE_SCALARS, &[&[0x02], &coordinates[..]].concat()));
    objects[COORDINATES][..3].copy_from_slice(&[0x03, 0x04, 0x03]);
    objects[LENGTH] = vec![0x00, 0x00, 0x03, 0xff, 0x01];
    let driven = smart(BY_EXPRESSION, &[0xf0, 0x00, 0x01]);
    objects[DRIVEN] = [&driven[..], &[0x00, 0x04, 0xff, 0x01]].concat();
    objects
}

/// The fields of `FEATURE_PARMS`.
const FEATURE: [u8; 4] = [0x00, 0x00, 0x01, 0x00];

fn csys_payload(system: usize, origin: usize, axes: [usize; 3], planes: [usize; 3]) -> Vec<u8> {
    let mut payload = vec![CSYS_PARMS];
    payload.extend(FEATURE);
    payload.extend([0x00, 0x01, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00]);
    payload.push(0x00);
    for object in [&[system, origin], &axes[..], &planes[..]].concat() {
        payload.extend(row(object));
    }
    payload.extend([0x01, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00]);
    payload.extend([0xff; 9]);
    payload
}

/// What a plane at a distance states.
struct Distance {
    class: u8,
    turned: u8,
    against: u8,
    side: u8,
    reference: usize,
}

const DISTANCE_PLANE: Distance = Distance {
    class: DISTANCE,
    turned: 0,
    against: 0,
    side: 1,
    reference: PLANE_NAME,
};

impl Distance {
    fn payload(&self) -> Vec<u8> {
        let mut payload = vec![PLANE_PARMS];
        payload.extend(FEATURE);
        payload.extend([
            0x01,
            0x02,
            self.class,
            0x01,
            0x02,
            to(PLANE, self.reference),
        ]);
        payload.extend([self.turned + 1, 0xf0, EXPRESSION_ROW]);
        if self.class == DISTANCE {
            payload.push(self.against);
        }
        payload.extend([0x14, self.side + 1, 0x00, 0x01, 0x00, 0x00, 0x00]);
        payload.extend([0x00, 0xff, 0xff, 0x00]);
        payload.extend([0xff; 9]);
        payload
    }
}

fn face_name(own: usize, operation: usize, label: u8, object: usize) -> Vec<u8> {
    let head = [0xff, 0xff, 0x00, 0x01, to(own, operation), label + 1];
    [&head[..], &row(object), &[0x09, 0x09, 0x93, 0x8c]].concat()
}

/// The edge 2 between the faces 7 and 8 of `operation`.
fn edge_name(own: usize, operation: usize, object: usize) -> Vec<u8> {
    let holder = to(own, operation);
    let head = [0xff, 0xff, 0x00, 0x02, holder, holder, 0x08, 0x09];
    [&head[..], &row(object), &[0x01, 0x01, 0x01]].concat()
}

struct Part {
    model: Vec<Vec<u8>>,
    names: Vec<Vec<u8>>,
    plane: Vec<u8>,
    /// The payload of `SYSTEM`.
    system: Vec<u8>,
    /// How many sections declare the one expression.
    expression_sections: usize,
    unknown: &'static [&'static str],
}

impl Part {
    fn new() -> Self {
        Self {
            model: model(),
            names: vec![
                face_name(FACE_NAME, BODY, 7, FACE),
                edge_name(EDGE_NAME, BODY, EDGE),
                face_name(PLANE_NAME, BASE, 2, BASE_PLANE),
            ],
            plane: DISTANCE_PLANE.payload(),
            system: csys_payload(CSYS, 0, [0; 3], [0; 3]),
            expression_sections: 1,
            unknown: &["UGS::Unknown"],
        }
    }

    fn with(mut self, object: usize, bytes: Vec<u8>) -> Self {
        self.model[object] = bytes;
        self
    }

    /// The definitions of the two coordinate systems, the plane, and the body.
    fn read(&self) -> Vec<Option<DatumDefinition>> {
        let mut history = vec![vec![0xee; 6]; 4];
        history.extend(self.names.iter().cloned());
        let mut history = object_section(&history, 40);
        let ids = (0..MODEL_OBJECTS).map(|object| u8::try_from(object + 10).expect("an ID"));
        let ids = ids.chain([EXPRESSION_ID]).collect::<Vec<_>>();
        link_rows(&mut history, &ids);
        let mut section = object_section(&self.model, FIRST_ID);
        link_rows(&mut section, &[EXPRESSION_ID, 50]);
        let expression = [0x01, 0x01, 0x04, 0x04, b'p', b'9', 0x00, 0xff];
        let mut expressions = object_section(&[expression.to_vec()], u32::from(EXPRESSION_ID));
        expressions.extend(b"UGS::EXP_expression");

        let base = csys_payload(
            BASE_CSYS,
            BASE_ORIGIN,
            [0, BASE_AXIS, 0],
            [0, BASE_PLANE, 0],
        );
        let operations = [
            (BASE, "DATUM_CSYS", &base),
            (SYSTEM, "DATUM_CSYS", &self.system),
            (PLANE, "DATUM_PLANE", &self.plane),
            (BODY, "EXTRUDE", &self.system),
        ];
        let operations = operations.map(|(place, label, payload)| {
            let payload = OperationPayload::new(payload, 0, label).expect("a payload");
            (32 + 6 * place + 1, payload)
        });
        let span = |bytes| OmSectionSpan {
            file_offset: 0,
            bytes,
        };
        let table = ModelObjectTable::parse(span(&section)).expect("a table");
        let expressions = (0..self.expression_sections)
            .map(|_| ExpressionObjectTable::parse(span(&expressions)).expect("a table"))
            .collect::<Vec<_>>();
        with_classes(&HISTORY_CLASSES, self.unknown, &[], |history_classes| {
            with_classes(&MODEL_CLASSES, self.unknown, &[], |classes| {
                let model = ModelSection {
                    table: &table,
                    classes,
                    links: ExtLinkTable::parse(&section),
                };
                let models = ModelSections::new(vec![model], &expressions);
                let sections = DatumSections {
                    history: &history,
                    history_classes,
                    links: &ExtLinkTable::parse(&history).expect("link rows"),
                    models: &models,
                    length_scale: SCALE,
                };
                datum_definitions(&sections, &operations)
            })
        })
    }

    fn system(&self) -> DatumDefinition {
        self.read()[SYSTEM].clone().expect("a datum")
    }

    fn plane(&self) -> DatumDefinition {
        self.read()[PLANE].clone().expect("a datum")
    }

    fn system_targets(&self) -> Vec<Result<DatumTarget, DatumGap>> {
        let inputs = self.system().expect("a construction").inputs;
        inputs.into_iter().map(|input| input.target).collect()
    }
}

fn datum(part: PrincipalEntity) -> DatumTarget {
    DatumTarget::Datum {
        operation: BASE,
        part: Some(part),
    }
}

fn position() -> FinitePoint3 {
    FinitePoint3::new(Point3::new(SCALE, 2.0 * SCALE, 0.0)).expect("a point")
}

/// The position of `COORDINATES`, whose third coordinate is 0.5.
fn driven_position(z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(0.5 * SCALE, 0.25 * SCALE, z * SCALE)).expect("a point")
}

fn face(label: u32) -> FaceName {
    FaceName {
        operation: BODY,
        label,
    }
}

fn edge() -> EdgeName {
    EdgeName {
        faces: [face(7), face(8)],
        number: 2,
    }
}

fn input(subject: Subject, relation: Relation, target: DatumTarget) -> DatumInput {
    DatumInput {
        subject,
        relation,
        target: Ok(target),
        sense: DatumSense::Same,
        offset: None,
    }
}

#[test]
fn a_system_on_the_parts_of_another_one_names_them() {
    let construction = Part::new().system().expect("a construction");
    let plane = datum(PrincipalEntity::YzPlane);
    let axis = datum(PrincipalEntity::YAxis);
    let origin = datum(PrincipalEntity::Origin);
    assert_eq!(
        construction,
        DatumConstruction {
            inputs: vec![
                input(Subject::Whole, Relation::Coincident, plane),
                DatumInput {
                    sense: DatumSense::Reversed(true),
                    ..input(Subject::XAxis, Relation::Parallel, axis)
                },
                input(Subject::Origin, Relation::Projection, origin),
            ],
            gaps: Vec::new(),
        }
    );
}

#[test]
fn a_system_on_a_body_names_its_face_and_its_edges() {
    let inputs = [FACE, ALONG_EDGE, ON_EDGE];
    let part = Part::new().with(TRANSFORM, transform(PLANE_X_POINT, 1, inputs));
    let construction = part.system().expect("a construction");
    let on_edge = DatumTarget::PointOnEdge {
        edge: edge(),
        position: position(),
    };
    assert_eq!(
        construction.inputs,
        [
            input(
                Subject::Whole,
                Relation::Coincident,
                DatumTarget::Face(face(7))
            ),
            DatumInput {
                sense: DatumSense::Reversed(true),
                ..input(
                    Subject::Whole,
                    Relation::Parallel,
                    DatumTarget::Face(face(7))
                )
            },
            DatumInput {
                sense: DatumSense::Unread,
                ..input(
                    Subject::XAxis,
                    Relation::Parallel,
                    DatumTarget::Edge(edge())
                )
            },
            input(Subject::Origin, Relation::Projection, on_edge),
        ]
    );
}

fn coordinate(value: f64, expression: Option<&str>) -> DatumCoordinate {
    DatumCoordinate {
        value: value * SCALE,
        expression: expression.map(str::to_owned),
    }
}

#[test]
fn a_system_by_two_directions_states_its_point_first() {
    let inputs = [COORDINATES, FREE_DIRECTION, ALONG_AXIS];
    let part = Part::new().with(TRANSFORM, transform(POINT_Z_X, 0, inputs));
    let coordinates = DatumTarget::PointAt {
        coordinates: [
            coordinate(0.5, None),
            coordinate(0.25, Some("p9")),
            coordinate(0.5, None),
        ],
        position: driven_position(0.5),
    };
    let axis = datum(PrincipalEntity::YAxis);
    let free = DatumTarget::Direction(UnitVector3::Y_AXIS);
    assert_eq!(
        part.system().expect("a construction").inputs,
        [
            input(Subject::Origin, Relation::Coincident, coordinates),
            input(Subject::Whole, Relation::Perpendicular, free),
            DatumInput {
                sense: DatumSense::Reversed(true),
                ..input(Subject::XAxis, Relation::Parallel, axis)
            },
        ]
    );
}

#[test]
fn a_fixed_system_has_no_input() {
    let definitions = Part::new().read();
    let fixed = Ok(DatumConstruction {
        inputs: Vec::new(),
        gaps: Vec::new(),
    });
    assert_eq!(definitions[BASE], Some(fixed));
    assert_eq!(definitions[BODY], None);
}

#[test]
fn what_a_system_states_besides_its_inputs_is_a_gap() {
    let gaps = |part: Part| part.system().expect("a construction").gaps;
    assert_eq!(gaps(Part::new()), []);
    let scaled = Part::new().with(TRANSFORM, xform(0x03, &[0x00]));
    assert_eq!(gaps(scaled), [DatumGap::Scale]);
    // The real of the system is 1 in place of 1.25.
    let size = [&[0x01], &csystem(CSYS, TRANSFORM)[SIZE.len()..]].concat();
    assert_eq!(gaps(Part::new().with(CSYS, size)), [DatumGap::Variant]);

    let scale = |bytes: Vec<u8>| gaps(Part::new().with(UNIT, bytes));
    let mut driven = model().swap_remove(DRIVEN);
    assert_eq!(scale(driven.clone()), [DatumGap::Scale]);
    driven.truncate(3);
    assert_eq!(scale(driven), [DatumGap::Form]);
    assert_eq!(
        scale(vec![0x00, 0x00, 0x01, 0xff, 0x02]),
        [DatumGap::Variant]
    );
}

#[test]
fn a_point_at_another_place_than_its_coordinates_keeps_its_position() {
    let inputs = [COORDINATES, FREE_DIRECTION, ALONG_AXIS];
    let mut part = Part::new().with(TRANSFORM, transform(POINT_Z_X, 0, inputs));
    // The third real of the position.
    part.model[COORDINATES][2] = 0x01;
    let system = part.system().expect("a construction");
    let position = DatumTarget::Point(driven_position(1.0));
    assert_eq!(system.inputs[0].target, Ok(position));
    assert_eq!(system.gaps, [DatumGap::Coordinates]);
}

#[test]
fn a_system_with_a_field_of_an_unusual_value_is_unread() {
    // The fields of `FEATURE_PARMS`, `DATUM_PARMS`, and `DATUM_CSYS_PARMS`.
    const NUMBERS: [usize; 5] = [3, 6, 7, 30, 31];
    const BITS: [usize; 12] = [4, 8, 9, 10, 11, 12, 32, 33, 34, 35, 36, 37];
    let usual = Part::new().system;
    for place in NUMBERS.into_iter().chain(BITS) {
        let mut part = Part::new();
        part.system[place] = if NUMBERS.contains(&place) {
            usual[place] + 1
        } else {
            usual[place] ^ 1
        };
        assert_eq!(part.system(), Err(DatumGap::Variant), "{place}");
    }
    // The last truth of the coordinate system, and that of the transform.
    for (object, value) in [(CSYS, 0x00), (TRANSFORM, 0x01)] {
        let mut part = Part::new();
        *part.model[object].last_mut().expect("an object") = value;
        assert_eq!(part.system(), Err(DatumGap::Variant), "{object}");
    }
}

#[test]
fn a_point_with_a_field_of_an_unusual_value_is_unread() {
    let point = |change: &dyn Fn(&mut Part)| {
        let inputs = [COORDINATES, FREE_DIRECTION, ALONG_AXIS];
        let mut part = Part::new().with(TRANSFORM, transform(POINT_Z_X, 0, inputs));
        change(&mut part);
        part.system_targets().swap_remove(0)
    };
    assert!(point(&|_| ()).is_ok());
    // The two truths of the point, the number of a coordinate, and the number
    // of the object that leads to the expression.
    let expression = smart(BY_EXPRESSION, &[0xf0, 0x00]).len();
    let point_end = model()[COORDINATES].len();
    for (object, place, value) in [
        (COORDINATES, point_end - 2, 0x00),
        (COORDINATES, point_end - 1, 0x01),
        (LENGTH, 4, 0x02),
        (DRIVEN, expression, 0x02),
    ] {
        let unread = point(&|part| part.model[object][place] = value);
        assert_eq!(unread, Err(DatumGap::Variant), "{object} {place}");
    }
    // Two sections declare the expression.
    let twice = point(&|part| part.expression_sections = 2);
    assert_eq!(twice, Err(DatumGap::Expression));
}

#[test]
fn a_face_that_shares_its_name_is_named_with_a_gap() {
    let plane = |numbered: usize, object: usize| {
        let mut part = Part::new();
        let mut name = face_name(7, BODY, 7, numbered);
        // The number of `CM_reference` is 1.
        name[3] = 0x02;
        part.names.push(name);
        let inputs = [object, ALONG_AXIS, BASE_ORIGIN];
        part = part.with(TRANSFORM, transform(PLANE_X_POINT, 1, inputs));
        let system = part.system().expect("a construction");
        (system.inputs[0].target.clone(), system.gaps)
    };
    let named = Ok(DatumTarget::Face(face(7)));
    let shared = (named, vec![DatumGap::Shared]);
    assert_eq!(plane(FREE_DIRECTION, FACE), shared);
    assert_eq!(plane(FREE_DIRECTION, FREE_DIRECTION), shared);
    let (_, gaps) = plane(FREE_DIRECTION, BASE_PLANE);
    assert_eq!(gaps, []);
}

#[test]
fn a_rule_that_is_not_read_is_named() {
    let inputs = [BASE_ORIGIN, FREE_DIRECTION, FREE_DIRECTION];
    let other = Part::new().with(TRANSFORM, transform(POINT_X_Y, 0, inputs));
    let class = "UGS::XFORM_point_two_dirs_parms".to_owned();
    assert_eq!(other.system(), Err(DatumGap::Rule(class)));
    let unknown = Part::new().with(TRANSFORM, transform(UNKNOWN, 0, inputs));
    let class = "UGS::Unknown".to_owned();
    assert_eq!(unknown.system(), Err(DatumGap::Class(class)));
    let none = Part::new().with(CSYS, [&SIZE[..], &[0x00, 0x01]].concat());
    assert_eq!(none.system(), Err(DatumGap::NoRule));
}

#[test]
fn an_input_that_does_not_read_leaves_the_others() {
    let gaps = |part: Part| {
        let targets = part.system_targets();
        targets.into_iter().map(Result::err).collect::<Vec<_>>()
    };
    let inputs = |inputs| Part::new().with(TRANSFORM, transform(PLANE_X_POINT, 0, inputs));
    // The plane is an object that the history does not name.
    let part = inputs([0, ALONG_EDGE, ON_EDGE]);
    assert_eq!(gaps(part), [Some(DatumGap::Name), None, None]);
    // Two records name the same edge.
    let mut part = inputs([FACE, ALONG_EDGE, ON_EDGE]);
    part.names.push(edge_name(7, BODY, EDGE));
    let name = Some(DatumGap::Name);
    assert_eq!(gaps(part), [None, name.clone(), name]);
    // The transform as its own direction and point.
    let part = inputs([FACE, TRANSFORM, TRANSFORM]);
    let form = Some(DatumGap::Form);
    assert_eq!(gaps(part), [None, form.clone(), form]);
    // A field of the point on the edge that has no known meaning.
    let mut part = inputs([FACE, ALONG_EDGE, ON_EDGE]);
    let place = part.model[ON_EDGE].len() - 3;
    part.model[ON_EDGE][place] = 0x01;
    assert_eq!(gaps(part), [None, None, Some(DatumGap::Variant)]);
}

#[test]
fn a_rule_with_a_value_that_is_not_understood_is_unread() {
    // The fields of the transform and of `SO_parms` stand before the truths.
    const TRUTHS: usize = 10 + 9;
    const POINT_NUMBER: usize = 3 + 9;
    let plane = [BASE_PLANE, ALONG_AXIS, BASE_ORIGIN];
    let directions = [BASE_ORIGIN, FREE_DIRECTION, ALONG_AXIS];
    for (class, inputs, truth) in [
        (PLANE_X_POINT, plane, 0),
        (PLANE_X_POINT, plane, 1),
        (POINT_Z_X, directions, 2),
    ] {
        let mut bytes = transform(class, 0, inputs);
        assert!(Part::new().with(TRANSFORM, bytes.clone()).system().is_ok());
        bytes[TRUTHS + truth] = 0x01;
        let unread = Part::new().with(TRANSFORM, bytes).system();
        assert_eq!(unread, Err(DatumGap::Variant), "{class} {truth}");
    }
    // The number of `POINT_parms` is 0 in place of 1.
    let mut part = Part::new().with(
        TRANSFORM,
        transform(PLANE_X_POINT, 0, [BASE_PLANE, ALONG_AXIS, ON_EDGE]),
    );
    assert_eq!(part.model[ON_EDGE][POINT_NUMBER], 0x02);
    part.model[ON_EDGE][POINT_NUMBER] = 0x01;
    assert_eq!(part.system_targets()[2], Err(DatumGap::Variant));
}

#[test]
fn a_part_of_a_system_of_another_kind_is_no_input() {
    // An axis as the plane, and the plane as the axis and as the origin.
    let inputs = [BASE_AXIS, ALONG_EDGE, BASE_PLANE];
    let mut part = Part::new().with(TRANSFORM, transform(PLANE_X_POINT, 0, inputs));
    part.model[ALONG_EDGE] = direction(&smart(LINE, &[to(ALONG_EDGE, BASE_PLANE), 0x00]));
    let targets = part.system_targets();
    assert_eq!(targets[0], Err(DatumGap::Name));
    assert_eq!(targets[1], Err(DatumGap::Name));
    assert_eq!(targets[2], Err(DatumGap::Form));
}

#[test]
fn an_operation_without_a_name_record_is_no_maker() {
    let mut part = Part::new();
    // The record names the edge record as the maker of the face.
    part.names[0] = face_name(FACE_NAME, EDGE_NAME, 7, FACE);
    let inputs = [FACE, ALONG_AXIS, BASE_ORIGIN];
    let part = part.with(TRANSFORM, transform(PLANE_X_POINT, 0, inputs));
    assert_eq!(part.system_targets()[0], Err(DatumGap::Name));
}

fn distance(target: DatumTarget, against: bool) -> DatumConstruction {
    DatumConstruction {
        inputs: vec![DatumInput {
            offset: Some(DatumOffset {
                expression: "p9".to_owned(),
                against,
            }),
            ..input(Subject::Whole, Relation::Offset, target)
        }],
        gaps: Vec::new(),
    }
}

#[test]
fn a_plane_at_a_distance_names_its_reference_and_its_expression() {
    let plane = |distance: Distance| {
        let mut part = Part::new();
        part.plane = distance.payload();
        part.plane()
    };
    let yz = datum(PrincipalEntity::YzPlane);
    assert_eq!(plane(DISTANCE_PLANE), Ok(distance(yz.clone(), false)));
    let against = Distance {
        turned: 1,
        against: 1,
        ..DISTANCE_PLANE
    };
    assert_eq!(plane(against), Ok(distance(yz, true)));
    let on_body = Distance {
        reference: FACE_NAME,
        ..DISTANCE_PLANE
    };
    let on_face = distance(DatumTarget::Face(face(7)), false);
    assert_eq!(plane(on_body), Ok(on_face));
}

#[test]
fn a_plane_with_an_unknown_value_or_rule_is_unread() {
    let plane = |distance: Distance| {
        let mut part = Part::new();
        part.plane = distance.payload();
        part.plane()
    };
    for (turned, against, side) in [(1, 0, 1), (0, 1, 1), (0, 0, 2)] {
        let unread = plane(Distance {
            turned,
            against,
            side,
            ..DISTANCE_PLANE
        });
        assert_eq!(unread, Err(DatumGap::Variant), "{turned} {against} {side}");
    }
    let other = Distance {
        class: ANGLE_OR_OTHER,
        ..DISTANCE_PLANE
    };
    let class = "UGS::CONSTR_DIM_PARMS".to_owned();
    assert_eq!(plane(other), Err(DatumGap::Rule(class)));
}

#[test]
fn a_plane_with_a_field_of_an_unusual_value_is_unread() {
    // The fields of `FEATURE_PARMS`, `DATUM_PARMS`, and `DPLANE_CONSTR_PARMS`.
    const NUMBERS: [usize; 2] = [3, 15];
    const BITS: [usize; 7] = [4, 17, 18, 19, 20, 21, 25];
    for place in NUMBERS.into_iter().chain(BITS) {
        let mut part = Part::new();
        if NUMBERS.contains(&place) {
            part.plane[place] += 1;
        } else {
            part.plane[place] ^= 1;
        }
        assert_eq!(part.plane(), Err(DatumGap::Variant), "{place}");
    }
}

#[test]
fn a_plane_on_a_face_that_shares_its_name_has_a_gap() {
    let mut part = Part::new();
    part.plane = Distance {
        reference: FACE_NAME,
        ..DISTANCE_PLANE
    }
    .payload();
    // The number of `CM_reference` is 1.
    part.names[0][3] = 0x02;
    let shared = DatumConstruction {
        gaps: vec![DatumGap::Shared],
        ..distance(DatumTarget::Face(face(7)), false)
    };
    assert_eq!(part.plane(), Ok(shared.clone()));
    // The face with the number is no longer in the model.
    part.names[0] = face_name(FACE_NAME, BODY, 7, usize::from(EXPRESSION_ROW));
    part.names[0][3] = 0x02;
    assert_eq!(part.plane(), Ok(shared));
}

#[test]
fn a_plane_with_two_constraints_is_unread() {
    // The list and its first item.
    const LIST: usize = 1 + FEATURE.len();
    const ITEM: usize = 8;
    let one = DISTANCE_PLANE.payload();
    let item = &one[LIST + 2..LIST + 2 + ITEM];
    let two = [
        &one[..LIST],
        &[0x01, 0x03],
        item,
        item,
        &one[LIST + 2 + ITEM..],
    ];
    let mut part = Part::new();
    part.plane = two.concat();
    let class = "UGS::DPLANE_CONSTR_PARMS".to_owned();
    assert_eq!(part.plane(), Err(DatumGap::Rule(class)));
}

#[test]
fn a_cut_payload_is_unread() {
    let whole = Part::new();
    for end in 1..whole.plane.len() - 9 {
        let mut part = Part::new();
        part.plane.truncate(end);
        assert!(part.plane().is_err(), "{end}");
    }
    assert!(whole.plane().is_ok());
}
