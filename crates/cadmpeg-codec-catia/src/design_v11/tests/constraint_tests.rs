// SPDX-License-Identifier: Apache-2.0
//! Compact sketch constraint transfer (`catia.md` §7.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DefiningRole, DistanceAxis, EntityDefinition, Operand, Planar, PlanarCurve,
    SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_test_support::EditableDecodeResult;

use super::{
    design_findings, entity, field_packet, has_loss, point_packet, roster_field, solver,
    with_data_bloc,
};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    compact, escaped, part, stream_with_catalog_values, ValuedEntity, CATALOG, FTR_LIST, SKETCH,
};
use crate::test_support::test_product::linked_identity;

const CLASSES: [&str; 16] = [
    "2DPoint",
    "2DLine",
    "2DCircle",
    "ConstraintDYS",
    "SketchSupport",
    "2DAxis_Origin",
    "2DAxis_HDirection",
    "2DAxis_VDirection",
    "LENGTH",
    "ftype",
    "elts",
    "values",
    "father",
    "SolveManager",
    "StartPoint",
    "EndPoint",
];
const POINT: u8 = 0x45;
const LINE: u8 = 0x46;
const CIRCLE: u8 = 0x47;
const CONSTRAINT: u8 = 0x48;
const SUPPORT: u8 = 0x49;
const AXIS_ORIGIN: u8 = 0x4a;
const AXIS_H: u8 = 0x4b;
const AXIS_V: u8 = 0x4c;
const VALUE: u8 = 0x4d;
const FTYPE: u8 = 0x4e;
const ELTS: u8 = 0x4f;
const VALUES: u8 = 0x50;
const FATHER: u8 = 0x51;
const SOLVE_MANAGER: u8 = 0x52;
const START_POINT: u8 = 0x53;
const END_POINT: u8 = 0x54;

/// Entity identities of the fixture sketch's support, its axes, and its first
/// curve.
const SUPPORT_ID: u8 = 8;
const ORIGIN: u8 = 9;
const H: u8 = 10;
const V: u8 = 11;
const A: u8 = 12;
const B: u8 = 13;
const C: u8 = 14;

/// The class of a curve, its scalars, and its fields.
type Curve = (u8, Vec<u8>, Vec<u8>);

/// A field whose list pairs each entity with the null persistent identity.
fn list_field(tag: u8, entities: &[u8]) -> Vec<u8> {
    let count = u8::try_from(entities.len()).expect("fixture count");
    let mut field = vec![tag, 0x81 + count, 0x81];
    for entity in entities {
        field.extend([0x81 + entity, 0x81]);
    }
    field
}

fn constraint_payload(kind: u32, operands: &[u8], value: Option<u8>) -> Vec<u8> {
    let mut payload = vec![FTYPE];
    payload.extend(linked_identity([7; 16], kind, 0));
    payload.extend(list_field(ELTS, operands));
    if let Some(value) = value {
        payload.extend([VALUES, 0x82, 0x81, 0x81 + value]);
        payload.extend(escaped(0x3000));
    }
    payload.extend([FATHER, 0x86, 0xfe]);
    payload
}

fn point(u: f64, v: f64) -> Curve {
    (POINT, point_packet(u, v), vec![0xfe])
}

fn real(bytes: &mut Vec<u8>, value: f64) {
    bytes.push(0xe6);
    bytes.extend(value.to_le_bytes());
}

fn line(origin: [f64; 2], direction: [f64; 2], length: f64) -> Curve {
    let mut bytes = vec![0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81];
    for value in [
        origin[0],
        origin[1],
        direction[0],
        direction[1],
        0.0,
        length,
    ] {
        real(&mut bytes, value);
    }
    bytes.extend([0xe7, 0xfe]);
    (LINE, bytes, vec![0xfe])
}

/// `curve` with the points that it selects as its ends.
fn selecting((class, scalars, _): Curve, [start, end]: [u8; 2]) -> Curve {
    let fields = vec![START_POINT, 0x81 + start, END_POINT, 0x81 + end, 0xfe];
    (class, scalars, fields)
}

fn circle(u: f64, v: f64, radius: f64) -> Curve {
    let mut bytes = vec![0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81];
    for value in [u, v, 0.0, radius, 0.0, std::f64::consts::TAU] {
        real(&mut bytes, value);
    }
    bytes.extend([0xe7, 0xfe]);
    (CIRCLE, bytes, vec![0xfe])
}

fn record(entity_id: u8, tag: u8, payload: Vec<u8>) -> ValuedEntity {
    ValuedEntity {
        entity_id: u32::from(entity_id),
        prefix: compact(0x08, tag),
        payload,
        value: Vec::new(),
        suffix: Vec::new(),
    }
}

/// Decode a part whose entity 5 is a compact sketch with `curves` from
/// identity 12, and `constraints`. The sketch support lists `axes`.
fn decode_with_axes(
    axes: &[u8],
    curves: Vec<Curve>,
    constraints: &[(u32, &[u8], Option<f64>)],
) -> EditableDecodeResult {
    let mut catalog = CATALOG.to_vec();
    catalog.extend(["PRTSketch", "Sketch"]);
    catalog.extend(CLASSES);
    let catalog = with_data_bloc(catalog);
    let mut records = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| ValuedEntity {
            entity_id,
            prefix,
            payload,
            value: Vec::new(),
            suffix: Vec::new(),
        })
        .collect::<Vec<_>>();
    records[4] = solver(SOLVE_MANAGER);
    let mut support = list_field(FTR_LIST, axes);
    support.push(0xfe);
    records.push(record(SUPPORT_ID, SUPPORT, support));
    records.push(record(ORIGIN, AXIS_ORIGIN, vec![0xfe]));
    records.push(record(H, AXIS_H, vec![0xfe]));
    records.push(record(V, AXIS_V, vec![0xfe]));
    let mut roster = vec![SUPPORT_ID];
    let mut next = A;
    for (tag, packet, fields) in curves {
        records.push(ValuedEntity {
            value: field_packet(packet),
            ..record(next, tag, fields)
        });
        roster.push(next);
        next += 1;
    }
    for (kind, operands, value) in constraints {
        let value = value.map(|value| {
            let mut suffix = vec![0x84, 0x96, 0x82, VALUE];
            real(&mut suffix, value);
            records.push(ValuedEntity {
                suffix,
                ..record(next, VALUE, vec![0xfe])
            });
            next += 1;
            next - 1
        });
        records.push(record(
            next,
            CONSTRAINT,
            constraint_payload(*kind, operands, value),
        ));
        roster.push(next);
        next += 1;
    }
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    records[3].payload = roster_field(&roster);
    super::decode(
        outer_container_catpart(&stream_with_catalog_values(&records, &catalog)).0,
        &DecodeOptions::default(),
    )
}

fn decode_constraint(
    curves: Vec<Curve>,
    kind: u32,
    operands: &[u8],
    value: Option<f64>,
) -> EditableDecodeResult {
    decode_with_axes(&[ORIGIN, H, V], curves, &[(kind, operands, value)])
}

fn unstated(result: &EditableDecodeResult) -> bool {
    let sketch = result
        .ir()
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 5)
        .expect("the compact sketch");
    has_loss(
        result,
        CatiaLossCode::DesignSketchConstraintsUnstated,
        sketch.id.as_str(),
    )
}

/// The one relation of the sketch. The stored curves satisfy it, and no
/// constraint is unstated.
fn stated(result: &EditableDecodeResult) -> &SketchRelation<Planar> {
    let [constraint] = result.ir().design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    assert!(!unstated(result));
    assert_eq!(design_findings(result), Vec::<String>::new());
    &constraint.relation
}

fn native(result: &EditableDecodeResult) {
    assert!(result.ir().design.sketch_constraints.is_empty());
    assert!(unstated(result));
    assert_eq!(design_findings(result), Vec::<String>::new());
}

fn curve<'r>(result: &'r EditableDecodeResult, operand: &Operand<Planar>) -> &'r PlanarCurve {
    let Operand::Entity(id) = operand else {
        panic!("a sketch entity");
    };
    result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) if entity.id == *id => Some(curve),
            _ => None,
        })
        .expect("the transferred operand")
}

/// Type 49 is a line parallel to the horizontal axis. The entity after each
/// operand is a line of the other direction and the other axis, so the
/// operand selection decides both the kind and the line.
#[test]
fn a_type_49_constraint_is_horizontal() {
    let result = decode_constraint(
        vec![
            line([0.0, 0.0], [1.0, 0.0], 3.0),
            line([0.0, 0.0], [0.0, 1.0], 3.0),
        ],
        49,
        &[A, H],
        None,
    );
    let SketchRelation::Horizontal { a, b: None } = stated(&result) else {
        panic!("a horizontal line");
    };
    let PlanarCurve::Line { end, .. } = curve(&result, a) else {
        panic!("a line");
    };
    assert_eq!([end.get().u, end.get().v], [3.0, 0.0]);
}

/// Type 50 is a line parallel to the vertical axis.
#[test]
fn a_type_50_constraint_is_vertical() {
    let result = decode_constraint(
        vec![
            line([0.0, 0.0], [0.0, 1.0], 3.0),
            line([0.0, 0.0], [1.0, 0.0], 3.0),
        ],
        50,
        &[A, V],
        None,
    );
    let SketchRelation::Vertical { a, b: None } = stated(&result) else {
        panic!("a vertical line");
    };
    let PlanarCurve::Line { end, .. } = curve(&result, a) else {
        panic!("a line");
    };
    assert_eq!([end.get().u, end.get().v], [0.0, 3.0]);
}

/// An axis operand is an axis of the sketch only when the sketch's support
/// lists it.
#[test]
fn an_axis_that_the_support_does_not_list_is_no_operand() {
    native(&decode_with_axes(
        &[ORIGIN, V],
        vec![line([0.0, 0.0], [1.0, 0.0], 3.0)],
        &[(49, &[A, H], None)],
    ));
}

/// Type 32 has one operand and no value.
#[test]
fn a_type_32_constraint_fixes_its_operand() {
    for operand in [
        point(1.0, 2.0),
        line([0.0, 0.0], [1.0, 0.0], 3.0),
        circle(1.0, 1.0, 2.0),
    ] {
        let fixed = decode_constraint(vec![operand.clone()], 32, &[A], None);
        assert!(matches!(
            stated(&fixed),
            SketchRelation::Fixed {
                of: Operand::Entity(_)
            }
        ));
        native(&decode_constraint(vec![operand], 32, &[A], Some(2.0)));
    }
    native(&decode_constraint(Vec::new(), 32, &[H], None));
}

/// Type 34 of two circles makes them concentric and equal.
#[test]
fn a_type_34_constraint_of_two_circles_states_two_relations() {
    let result = decode_constraint(
        vec![circle(1.0, 1.0, 2.0), circle(1.0, 1.0, 2.0)],
        34,
        &[A, B],
        None,
    );
    let [first, second] = result.ir().design.sketch_constraints.as_slice() else {
        panic!("two constraints");
    };
    let SketchRelation::Concentric { a, b } = &first.relation else {
        panic!("concentric circles: {first:?}");
    };
    assert_eq!(
        second.relation,
        SketchRelation::Equal {
            members: vec![a.clone(), b.clone()]
        }
    );
    assert_eq!(first.native_ref, second.native_ref);
    assert!(!unstated(&result));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// Type 35 puts a point at the center of a circle. The first point of a circle
/// holds the center role, and each further point is coincident with it.
#[test]
fn a_type_35_constraint_makes_a_point_the_center_of_a_circle() {
    let curves = || vec![point(1.0, 1.0), circle(1.0, 1.0, 2.0), point(1.0, 1.0)];
    for constraints in [
        [(35, &[A, B][..], None), (35, &[B, C][..], None)],
        [(35, &[B, A][..], None), (35, &[C, B][..], None)],
    ] {
        let result = decode_with_axes(&[ORIGIN, H, V], curves(), &constraints);
        let [first, circle, second] = result.ir().design.sketch_entities.as_slice() else {
            panic!("three entities");
        };
        let [center] = first.roles.as_slice() else {
            panic!("one role");
        };
        assert_eq!(center.of, circle.id);
        assert_eq!(center.role, DefiningRole::Center);
        assert!(second.roles.is_empty());
        assert_eq!(
            stated(&result),
            &SketchRelation::Coincident {
                a: Operand::Entity(second.id.clone()),
                b: Operand::Entity(first.id.clone()),
            }
        );
    }
    native(&decode_constraint(
        vec![circle(0.0, 0.0, 2.0)],
        35,
        &[A, ORIGIN],
        None,
    ));
    // The point does not lie at the center.
    native(&decode_constraint(
        vec![point(1.0, 1.5), circle(1.0, 1.0, 2.0)],
        35,
        &[A, B],
        None,
    ));
}

#[test]
fn a_type_34_constraint_puts_a_point_on_an_operand_or_a_line_on_a_line() {
    let on_line = decode_constraint(
        vec![point(2.0, 1.0), line([0.0, 1.0], [1.0, 0.0], 3.0)],
        34,
        &[A, B],
        None,
    );
    assert!(matches!(
        stated(&on_line),
        SketchRelation::Coincident { .. }
    ));
    let on_circle = decode_constraint(
        vec![circle(0.0, 0.0, 2.0), point(0.0, 2.0)],
        34,
        &[A, B],
        None,
    );
    assert!(matches!(
        stated(&on_circle),
        SketchRelation::Coincident { .. }
    ));
    let at_origin = decode_constraint(vec![point(0.0, 0.0)], 34, &[A, ORIGIN], None);
    assert!(matches!(
        stated(&at_origin),
        SketchRelation::Coincident {
            b: Operand::Frame(PrincipalEntity::Origin),
            ..
        }
    ));
    let on_axis = decode_constraint(vec![line([1.0, 0.0], [1.0, 0.0], 3.0)], 34, &[A, H], None);
    assert!(matches!(
        stated(&on_axis),
        SketchRelation::Collinear {
            b: Operand::Frame(PrincipalEntity::XAxis),
            ..
        }
    ));
}

#[test]
fn circle_and_line_pairs_state_their_relation() {
    let concentric = decode_constraint(
        vec![circle(1.0, 1.0, 2.0), circle(1.0, 1.0, 3.0)],
        35,
        &[A, B],
        None,
    );
    assert!(matches!(
        stated(&concentric),
        SketchRelation::Concentric { .. }
    ));
    for curves in [
        vec![circle(0.0, 0.0, 2.0), line([2.0, 0.0], [0.0, 1.0], 3.0)],
        vec![line([2.0, 0.0], [0.0, 1.0], 3.0), circle(0.0, 0.0, 2.0)],
        vec![circle(0.0, 0.0, 2.0), circle(5.0, 0.0, 3.0)],
    ] {
        let tangent = decode_constraint(curves, 36, &[A, B], None);
        assert!(matches!(
            stated(&tangent),
            SketchRelation::Tangent { contact: None, .. }
        ));
    }
    let parallel = decode_constraint(
        vec![
            line([0.0, 0.0], [1.0, 0.0], 3.0),
            line([0.0, 2.0], [1.0, 0.0], 1.0),
        ],
        40,
        &[A, B],
        None,
    );
    assert!(matches!(stated(&parallel), SketchRelation::Parallel { .. }));
    let perpendicular = decode_constraint(
        vec![
            line([0.0, 0.0], [1.0, 0.0], 3.0),
            line([0.0, 2.0], [0.0, 1.0], 1.0),
        ],
        42,
        &[A, B],
        None,
    );
    assert!(matches!(
        stated(&perpendicular),
        SketchRelation::Perpendicular { .. }
    ));
}

/// The last operand of type 45 is the mirror line, and the last operand of
/// type 46 is the equidistant point.
#[test]
fn the_last_of_three_operands_is_the_mirror_line_or_the_equidistant_point() {
    let symmetric = decode_constraint(
        vec![point(-2.0, 1.0), point(2.0, 1.0)],
        45,
        &[A, B, V],
        None,
    );
    assert!(matches!(
        stated(&symmetric),
        SketchRelation::Symmetric {
            about: Operand::Frame(PrincipalEntity::YAxis),
            ..
        }
    ));
    let equidistant = decode_constraint(
        vec![
            line([-2.0, 0.0], [0.0, 1.0], 3.0),
            line([2.0, 0.0], [0.0, 1.0], 3.0),
            point(0.0, 1.0),
        ],
        46,
        &[A, B, C],
        None,
    );
    let SketchRelation::EqualDistance { first, second } = stated(&equidistant) else {
        panic!("an equal distance");
    };
    for [_, from] in [first, second] {
        assert!(matches!(curve(&equidistant, from), PlanarCurve::Point(_)));
    }
}

#[test]
fn a_type_51_constraint_is_the_midpoint_of_its_line() {
    for (curves, operands) in [
        (
            vec![point(2.0, 0.0), line([0.0, 0.0], [1.0, 0.0], 4.0)],
            [A, B],
        ),
        (
            vec![line([0.0, 0.0], [1.0, 0.0], 4.0), point(2.0, 0.0)],
            [A, B],
        ),
    ] {
        let result = decode_constraint(curves, 51, &operands, None);
        let SketchRelation::Midpoint { of, .. } = stated(&result) else {
            panic!("a midpoint");
        };
        assert!(matches!(curve(&result, of), PlanarCurve::Line { .. }));
    }
}

#[test]
fn a_dimension_transfers_with_its_stored_value() {
    let literal = |value: &Dimension<cadmpeg_ir::scalar::Length>, expected: f64| {
        assert!(matches!(value, Dimension::Literal(value) if value.get() == expected));
    };
    let distance = decode_constraint(
        vec![point(1.0, 5.0), line([0.0, 1.0], [1.0, 0.0], 3.0)],
        33,
        &[A, B],
        Some(4.0),
    );
    let SketchRelation::Distance {
        along: Some(DistanceAxis::Aligned),
        value,
        ..
    } = stated(&distance)
    else {
        panic!("a distance");
    };
    literal(value, 4.0);
    let directed = decode_constraint(
        vec![point(1.0, 5.0), point(4.0, 9.0)],
        33,
        &[A, B, H],
        Some(3.0),
    );
    let SketchRelation::Distance {
        along: Some(DistanceAxis::Along(Operand::Frame(PrincipalEntity::XAxis))),
        value,
        ..
    } = stated(&directed)
    else {
        panic!("a distance along the horizontal axis");
    };
    literal(value, 3.0);
    let radius = decode_constraint(vec![circle(0.0, 0.0, 2.5)], 44, &[A], Some(2.5));
    let SketchRelation::Radial { value, .. } = stated(&radius) else {
        panic!("a radius");
    };
    literal(value, 2.5);
    let angle = decode_constraint(
        vec![line([0.0, 0.0], [0.0, 1.0], 3.0)],
        38,
        &[A, H],
        Some(90.0),
    );
    let SketchRelation::Angle {
        between: AngleOperands::Between(_),
        value: Dimension::Literal(value),
        ..
    } = stated(&angle)
    else {
        panic!("an angle");
    };
    assert!((value.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    native(&decode_constraint(
        vec![circle(0.0, 0.0, 2.5)],
        44,
        &[A],
        None,
    ));
}

#[test]
fn a_line_length_is_the_distance_of_the_ends_of_the_line() {
    let result = decode_constraint(vec![line([1.0, 0.0], [0.0, 1.0], 7.0)], 37, &[A], Some(7.0));
    let SketchRelation::Distance {
        a,
        b,
        along: Some(DistanceAxis::Aligned),
        doubled: None,
        value: Dimension::Literal(value),
    } = stated(&result)
    else {
        panic!("a distance");
    };
    assert_eq!(value.get(), 7.0);
    let ends = [a, b].map(|end| match curve(&result, end) {
        PlanarCurve::Point(at) => at.get(),
        other => panic!("a point, not {other:?}"),
    });
    let [start, end] = ends;
    assert_eq!((end.u - start.u).hypot(end.v - start.v), 7.0);
    native(&decode_constraint(
        vec![line([1.0, 0.0], [0.0, 1.0], 7.0)],
        37,
        &[A],
        None,
    ));
}

/// A length with an axis is the distance of the ends of its line along the axis.
#[test]
fn a_line_length_can_be_measured_along_an_axis() {
    let diagonal = || vec![line([1.0, 0.0], [0.6, 0.8], 5.0)];
    for (axis, principal, length) in [
        (H, PrincipalEntity::XAxis, 3.0),
        (V, PrincipalEntity::YAxis, 4.0),
    ] {
        let result = decode_constraint(diagonal(), 37, &[A, axis], Some(length));
        let SketchRelation::Distance {
            along: Some(DistanceAxis::Along(Operand::Frame(along))),
            value: Dimension::Literal(value),
            ..
        } = stated(&result)
        else {
            panic!("a distance along an axis");
        };
        assert_eq!((*along, value.get()), (principal, length));
    }
    native(&decode_constraint(diagonal(), 37, &[A, H], None));
    native(&decode_constraint(diagonal(), 37, &[A, ORIGIN], Some(3.0)));
    native(&decode_constraint(diagonal(), 37, &[H, A], Some(3.0)));
}

/// The length of a line is measured between the points that the line selects
/// as its ends. The decoder adds no point beside them.
#[test]
fn a_line_length_uses_the_points_that_the_line_selects() {
    let curves = vec![
        selecting(line([1.0, 0.0], [0.0, 1.0], 7.0), [B, C]),
        point(1.0, 0.0),
        point(1.0, 7.0),
    ];
    let result = decode_constraint(curves, 37, &[A], Some(7.0));
    let [_, start, end] = result.ir().design.sketch_entities.as_slice() else {
        panic!("three entities");
    };
    let SketchRelation::Distance { a, b, .. } = stated(&result) else {
        panic!("a distance");
    };
    assert_eq!(a, &Operand::Entity(start.id.clone()));
    assert_eq!(b, &Operand::Entity(end.id.clone()));
}

/// A type without a stated relation and an operand that is no transferred
/// curve leave the constraint native (DI-22).
#[test]
fn a_constraint_without_a_stated_production_stays_unstated() {
    let lines = || vec![line([0.0, 0.0], [1.0, 0.0], 3.0)];
    native(&decode_constraint(lines(), 52, &[A], None));
    native(&decode_constraint(lines(), 34, &[A, SUPPORT_ID], None));
}
