// SPDX-License-Identifier: Apache-2.0
//! Compact sketch constraint transfer (`catia.md` §7.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, DefiningRole, DistanceAxis, EntityDefinition, Operand, Planar,
    PlanarCurve, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_test_support::EditableDecodeResult;

use super::{
    design_findings, entity, field_packet, has_loss, point_packet, roster_field, solver,
    with_data_bloc,
};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    compact, escaped, part, stream_with_catalog_values_and_heads, ValuedEntity, CATALOG, FTR_LIST,
    SKETCH,
};
use crate::test_support::test_product::{linked_identity, prefixed_identity};

const CONSTRAINT_DOCUMENT: [u8; 16] = [
    0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x1e, 0x35, 0xdc, 0x47, 0xa1, 0x00, 0x00, 0x00, 0x01,
];
const CONSTRAINT_TYPE_PREFIX: [u8; 12] = [
    0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x1e, 0x35, 0xdc, 0x47, 0xa9,
];

const CLASSES: [&str; 22] = [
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
    "2DEllipse",
    "Integer",
    "Center",
    "CstAttr_Orientation",
    "CstAttr_Side",
    "mode_integer",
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
const ELLIPSE: u8 = 0x53;
const INTEGER: u8 = 0x54;
const CENTER: u8 = 0x55;
const CST_ORIENTATION: u8 = 0x56;
const CST_SIDE: u8 = 0x57;
const MODE_INTEGER: u8 = 0x58;
const START_POINT: u8 = 0x59;
const END_POINT: u8 = 0x5a;

const SUPPORT_ID: u8 = 8;
const ORIGIN: u8 = 9;
const H: u8 = 10;
const V: u8 = 11;
const A: u8 = 12;
const B: u8 = 13;
const C: u8 = 14;

type Curve = (u8, Vec<u8>);

fn list_field(tag: u8, entities: &[u8]) -> Vec<u8> {
    let count = u8::try_from(entities.len()).expect("fixture count");
    let mut field = vec![tag, 0x81 + count, 0x81];
    for entity in entities {
        field.extend([0x81 + entity, 0x81]);
    }
    field
}

fn constraint_payload(ftype: Vec<u8>, operands: &[u8], value: Option<u8>) -> Vec<u8> {
    let mut payload = vec![FTYPE];
    payload.extend(ftype);
    payload.extend(list_field(ELTS, operands));
    if let Some(value) = value {
        payload.extend([VALUES, 0x82, 0x81, 0x81 + value]);
        payload.extend(escaped(0x3000));
    }
    payload.extend([FATHER, 0x86, 0xfe]);
    payload
}

fn point(u: f64, v: f64) -> Curve {
    (POINT, point_packet(u, v))
}

fn real(bytes: &mut Vec<u8>, value: f64) {
    bytes.push(0xe6);
    bytes.extend(value.to_le_bytes());
}

fn directed_line(origin: [f64; 2], direction: [f64; 2], bounds: [f64; 2], sense: f64) -> Curve {
    let mut bytes = vec![0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81];
    for value in [
        origin[0],
        origin[1],
        direction[0],
        direction[1],
        bounds[0],
        bounds[1],
        sense,
    ] {
        real(&mut bytes, value);
    }
    bytes.push(0xfe);
    (LINE, bytes)
}

fn line(origin: [f64; 2], direction: [f64; 2], length: f64) -> Curve {
    directed_line(origin, direction, [0.0, length], 1.0)
}

fn circle(u: f64, v: f64, radius: f64) -> Curve {
    let mut bytes = vec![0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81];
    for value in [u, v, 0.0, radius, 0.0, std::f64::consts::TAU] {
        real(&mut bytes, value);
    }
    bytes.extend([0xe7, 0xfe]);
    (CIRCLE, bytes)
}

fn ellipse(u: f64, v: f64, r0: f64, r1: f64) -> Curve {
    let mut bytes = vec![0xe8, 0xe4, 0x07, 0x37, 0x89, 0x81];
    for value in [u, v, 0.0, r0, r1, 0.0, std::f64::consts::TAU] {
        real(&mut bytes, value);
    }
    bytes.extend([0xe7, 0xfe]);
    (ELLIPSE, bytes)
}

struct ConstraintSpec<'a> {
    kind: u32,
    operands: &'a [u8],
    value: Option<f64>,
    sector: Option<(u8, u8)>,
    mode_integer: Option<u8>,
}

type CurveSpec = (Curve, Option<u8>, Option<(u8, u8)>);

fn decode_specs_with_ends(
    curves: Vec<CurveSpec>,
    specs: &[ConstraintSpec<'_>],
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
    let mut heads = vec![vec![0x12, 0x85, 0x83]; records.len()];
    records[4] = solver(SOLVE_MANAGER);
    let mut support = list_field(FTR_LIST, &[ORIGIN, H, V]);
    support.push(0xfe);
    records.push(record(SUPPORT_ID, SUPPORT, support));
    heads.push(vec![0x12, 0x85, 0x83]);
    for (id, tag) in [(ORIGIN, AXIS_ORIGIN), (H, AXIS_H), (V, AXIS_V)] {
        records.push(record(id, tag, vec![0xfe]));
        heads.push(vec![0x12, 0x85, 0x83]);
    }
    let mut roster = vec![SUPPORT_ID];
    let mut next = A;
    for ((tag, packet), center, ends) in curves {
        let mut payload = Vec::new();
        if let Some(center) = center {
            payload.extend([CENTER, 0x81 + center]);
        }
        if let Some((start, end)) = ends {
            payload.extend([START_POINT, 0x81 + start, END_POINT, 0x81 + end]);
        }
        payload.push(0xfe);
        records.push(ValuedEntity {
            value: field_packet(packet),
            ..record(next, tag, payload)
        });
        heads.push(vec![0x12, 0x85, 0x83]);
        roster.push(next);
        next += 1;
    }
    for spec in specs {
        let value_id = spec.value.map(|value| {
            let mut suffix = vec![0x84, 0x96, 0x82, VALUE];
            real(&mut suffix, value);
            records.push(ValuedEntity {
                suffix,
                ..record(next, VALUE, vec![0xfe])
            });
            // Owned by the sketch (entity 5) so feature parameter ownership admits it.
            heads.push(vec![0x12, 0x85, 0x81 + 5]);
            next += 1;
            next - 1
        });
        let sector_ids = spec.sector.map(|(ori, side)| {
            let mut push_int = |val: u8| {
                let id = next;
                records.push(ValuedEntity {
                    suffix: vec![0x84, 0x9d, 0x82, INTEGER, 0x81 + val, 0x81, 0xdb],
                    ..record(id, INTEGER, vec![0xfe])
                });
                heads.push(vec![0x12, 0x85, 0x83]);
                next += 1;
                id
            };
            (push_int(ori), push_int(side))
        });
        let mut payload = vec![FTYPE];
        payload.extend(linked_identity([7; 16], spec.kind, 0));
        payload.extend(list_field(ELTS, spec.operands));
        if let Some(value_id) = value_id {
            payload.extend([VALUES, 0x82, 0x81, 0x81 + value_id]);
            payload.extend(escaped(0x3000));
        }
        if let Some((ori_id, side_id)) = sector_ids {
            payload.extend([CST_ORIENTATION, 0x81 + ori_id, CST_SIDE, 0x81 + side_id]);
        }
        payload.extend([FATHER, 0x86, 0xfe]);
        let value = match spec.mode_integer {
            Some(mode) => vec![
                MODE_INTEGER,
                0x81,
                0xe8,
                0x00,
                0x1c,
                0x37,
                0x81 + mode,
                0xfe,
            ],
            None => Vec::new(),
        };
        records.push(ValuedEntity {
            value,
            ..record(next, CONSTRAINT, payload)
        });
        heads.push(vec![0x12, 0x85, 0x83]);
        roster.push(next);
        next += 1;
    }
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    records[3].payload = roster_field(&roster);
    super::decode(
        outer_container_catpart(&stream_with_catalog_values_and_heads(
            &records, &heads, &catalog,
        ))
        .0,
        &DecodeOptions::default(),
    )
}

fn decode_specs(
    curves: Vec<(Curve, Option<u8>)>,
    specs: &[ConstraintSpec<'_>],
) -> EditableDecodeResult {
    decode_specs_with_ends(
        curves
            .into_iter()
            .map(|(curve, center)| (curve, center, None))
            .collect(),
        specs,
    )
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

fn decode_with_axes(
    axes: &[u8],
    curves: Vec<Curve>,
    constraints: &[(Vec<u8>, &[u8], Option<f64>)],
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
    for (tag, packet) in curves {
        records.push(ValuedEntity {
            value: field_packet(packet),
            ..record(next, tag, vec![0xfe])
        });
        roster.push(next);
        next += 1;
    }
    for (ftype, operands, value) in constraints {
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
            constraint_payload(ftype.clone(), operands, value),
        ));
        roster.push(next);
        next += 1;
    }
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    records[3].payload = roster_field(&roster);
    let heads = vec![vec![0x12, 0x85, 0x83]; records.len()];
    super::decode(
        outer_container_catpart(&stream_with_catalog_values_and_heads(
            &records, &heads, &catalog,
        ))
        .0,
        &DecodeOptions::default(),
    )
}

fn decode_constraint(
    curves: Vec<Curve>,
    kind: u32,
    operands: &[u8],
    value: Option<f64>,
) -> EditableDecodeResult {
    decode_with_axes(
        &[ORIGIN, H, V],
        curves,
        &[(linked_identity([7; 16], kind, 0), operands, value)],
    )
}

fn decode_prefixed_constraint(
    curves: Vec<Curve>,
    prefix: [u8; 12],
    number: u32,
    operands: &[u8],
    value: Option<f64>,
) -> EditableDecodeResult {
    decode_with_axes(
        &[ORIGIN, H, V],
        curves,
        &[(
            prefixed_identity(CONSTRAINT_DOCUMENT, prefix, number, 0),
            operands,
            value,
        )],
    )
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

#[test]
fn an_axis_that_the_support_does_not_list_is_no_operand() {
    native(&decode_with_axes(
        &[ORIGIN, V],
        vec![line([0.0, 0.0], [1.0, 0.0], 3.0)],
        &[(linked_identity([7; 16], 49, 0), &[A, H], None)],
    ));
}

/// Type 32 fixes its operand with `design.sketch-fixed-assumed` when it has no
/// value.
#[test]
fn a_type_32_constraint_fixes_its_operand() {
    for operand in [
        point(1.0, 2.0),
        line([0.0, 0.0], [1.0, 0.0], 3.0),
        circle(1.0, 1.0, 2.0),
        ellipse(1.0, 1.0, 3.0, 2.0),
    ] {
        let fixed = decode_constraint(vec![operand.clone()], 32, &[A], None);
        assert!(matches!(
            stated(&fixed),
            SketchRelation::Fixed {
                of: Operand::Entity(_)
            }
        ));
        assert!(has_loss(
            &fixed,
            CatiaLossCode::DesignSketchFixedAssumed,
            ""
        ));
        native(&decode_constraint(vec![operand], 32, &[A], Some(2.0)));
    }
    let axis = decode_constraint(Vec::new(), 32, &[H], None);
    assert!(matches!(
        stated(&axis),
        SketchRelation::Fixed {
            of: Operand::Frame(PrincipalEntity::XAxis)
        }
    ));
    assert!(has_loss(&axis, CatiaLossCode::DesignSketchFixedAssumed, ""));
    native(&decode_constraint(Vec::new(), 32, &[H], Some(2.0)));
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
    assert_ne!(first.id, second.id);
    assert!(second.id.as_str().ends_with("/equal"));
    assert_eq!(first.native_ref, second.native_ref);
    assert!(!unstated(&result));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// Type 35 puts a point at the center of a circle. The first point lying at the
/// center holds the center role with no coincidence stated and no minted point;
/// each further point is coincident with it.
#[test]
fn a_type_35_constraint_makes_a_point_the_center_of_a_circle() {
    let curves = || vec![point(1.0, 1.0), circle(1.0, 1.0, 2.0), point(1.0, 1.0)];
    for constraints in [
        [
            (linked_identity([7; 16], 35, 0), &[A, B][..], None),
            (linked_identity([7; 16], 35, 0), &[B, C][..], None),
        ],
        [
            (linked_identity([7; 16], 35, 0), &[B, A][..], None),
            (linked_identity([7; 16], 35, 0), &[C, B][..], None),
        ],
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

fn dimension_scalar<T: Copy>(
    result: &EditableDecodeResult,
    dimension: &Dimension<T>,
    get: fn(T) -> f64,
) -> f64 {
    match dimension {
        Dimension::Literal(value) => get(*value),
        Dimension::Parameter(id) => result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == *id)
            .and_then(|parameter| match parameter.value {
                Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => {
                    Some(value.get())
                }
                _ => None,
            })
            .expect("bound parameter value"),
        Dimension::Negated(_) => panic!("unexpected dimension variant"),
    }
}

#[test]
fn a_dimension_transfers_with_its_stored_value() {
    let literal = |result: &EditableDecodeResult,
                   value: &Dimension<cadmpeg_ir::scalar::Length>,
                   expected: f64| {
        assert_eq!(
            dimension_scalar(result, value, cadmpeg_ir::scalar::Length::get),
            expected
        );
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
    literal(&distance, value, 4.0);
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
    literal(&directed, value, 3.0);
    let radius = decode_constraint(vec![circle(0.0, 0.0, 2.5)], 44, &[A], Some(2.5));
    let SketchRelation::Radial { value, .. } = stated(&radius) else {
        panic!("a radius");
    };
    literal(&radius, value, 2.5);
    let angle = decode_constraint(
        vec![line([0.0, 0.0], [0.0, 1.0], 3.0)],
        38,
        &[A, H],
        Some(90.0),
    );
    let SketchRelation::Angle {
        between: AngleOperands::Between(_),
        value,
        ..
    } = stated(&angle)
    else {
        panic!("an angle");
    };
    assert!(
        (dimension_scalar(&angle, value, cadmpeg_ir::scalar::Angle::get)
            - std::f64::consts::FRAC_PI_2)
            .abs()
            < 1e-12
    );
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
        sides: None,
        value,
    } = stated(&result)
    else {
        panic!("a distance");
    };
    assert_eq!(
        dimension_scalar(&result, value, cadmpeg_ir::scalar::Length::get),
        7.0
    );
    let ends = [a, b].map(|end| match curve(&result, end) {
        PlanarCurve::Point(at) => at.get(),
        other => panic!("a point, not {other:?}"),
    });
    let [start, end] = ends;
    assert_eq!((end.u - start.u).hypot(end.v - start.v), 7.0);
    assert!(result
        .ir()
        .design
        .sketch_entities
        .iter()
        .any(|entity| entity.id.as_str().ends_with(":start")));
    assert!(result
        .ir()
        .design
        .sketch_entities
        .iter()
        .any(|entity| entity.id.as_str().ends_with(":end")));
    native(&decode_constraint(
        vec![line([1.0, 0.0], [0.0, 1.0], 7.0)],
        37,
        &[A],
        None,
    ));

    let named = decode_specs_with_ends(
        vec![
            (point(1.0, 0.0), None, None),
            (point(1.0, 7.0), None, None),
            (line([1.0, 0.0], [0.0, 1.0], 7.0), None, Some((A, B))),
        ],
        &[ConstraintSpec {
            kind: 37,
            operands: &[C],
            value: Some(7.0),
            sector: None,
            mode_integer: None,
        }],
    );
    let SketchRelation::Distance {
        a: Operand::Entity(start_id),
        b: Operand::Entity(end_id),
        along: Some(DistanceAxis::Aligned),
        doubled: None,
        sides: None,
        value,
    } = stated(&named)
    else {
        panic!("a distance between the named ends");
    };
    assert_eq!(
        dimension_scalar(&named, value, cadmpeg_ir::scalar::Length::get),
        7.0
    );
    let named_entity = |id: &cadmpeg_ir::design::ids::SketchEntityId| {
        named
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|item| item.id == *id)
            .expect("named endpoint")
    };
    let (start_ent, end_ent) = (named_entity(start_id), named_entity(end_id));
    assert_eq!(named.ir().design.sketch_entities.len(), 3);
    assert!(start_ent.native_ref.is_some() && end_ent.native_ref.is_some());
    assert!(matches!(
        curve(&named, &Operand::Entity(start_id.clone())),
        PlanarCurve::Point(at) if [at.get().u, at.get().v] == [1.0, 0.0]
    ));
    assert!(matches!(
        curve(&named, &Operand::Entity(end_id.clone())),
        PlanarCurve::Point(at) if [at.get().u, at.get().v] == [1.0, 7.0]
    ));
    assert!(named.ir().design.sketch_entities.iter().all(|item| !item
        .id
        .as_str()
        .ends_with(":start")
        && !item.id.as_str().ends_with(":end")));
    let role_of = |item: &cadmpeg_ir::design::ops::sketch::SketchEntity<Planar>| {
        item.roles
            .iter()
            .map(|role| role.role.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(role_of(start_ent), vec![DefiningRole::Start]);
    assert_eq!(role_of(end_ent), vec![DefiningRole::End]);
}

#[test]
fn angle_constraint_reads_orientation_and_side_sector() {
    for (ori, side, expected) in [
        (
            0,
            0,
            Some(AngleSector::Directed {
                second_reversed: false,
                clockwise: false,
            }),
        ),
        (
            2,
            1,
            Some(AngleSector::Directed {
                second_reversed: true,
                clockwise: false,
            }),
        ),
        (
            1,
            2,
            Some(AngleSector::Directed {
                second_reversed: false,
                clockwise: true,
            }),
        ),
        (3, 0, None),
    ] {
        let result = decode_specs(
            vec![
                (line([0.0, 0.0], [1.0, 0.0], 3.0), None),
                (line([0.0, 0.0], [0.0, 1.0], 3.0), None),
            ],
            &[ConstraintSpec {
                kind: 38,
                operands: &[A, B],
                value: Some(90.0),
                sector: Some((ori, side)),
                mode_integer: None,
            }],
        );
        let SketchRelation::Angle { sector, .. } = stated(&result) else {
            panic!("an angle");
        };
        assert_eq!(*sector, expected, "ori={ori} side={side}");
    }

    // Stored attributes refer to DataBloc unit directions: (1, 0) at 0° and
    // (cos 30°, sin 30°) at 30°, so (ori=1, side=1) stores 30° (or 330° for side=2).
    let d2 = [30.0_f64.to_radians().cos(), 30.0_f64.to_radians().sin()];
    for (rev1, rev2, ori, side, angle_deg, expected_rev, expected_cw) in [
        (false, false, 1, 1, 30.0, false, false),
        (true, false, 1, 1, 30.0, true, false),
        (false, true, 1, 1, 30.0, true, false),
        (true, true, 1, 1, 30.0, false, false),
        (true, false, 1, 2, 330.0, true, true),
    ] {
        let mk = |dir: [f64; 2], rev: bool| {
            let (bounds, sense) = if rev {
                ([3.0, 0.0], -1.0)
            } else {
                ([0.0, 3.0], 1.0)
            };
            (directed_line([0.0, 0.0], dir, bounds, sense), None)
        };
        let result = decode_specs(
            vec![mk([1.0, 0.0], rev1), mk(d2, rev2)],
            &[ConstraintSpec {
                kind: 38,
                operands: &[A, B],
                value: Some(angle_deg),
                sector: Some((ori, side)),
                mode_integer: None,
            }],
        );
        let SketchRelation::Angle {
            between: AngleOperands::Between([op_a, op_b]),
            sector:
                Some(AngleSector::Directed {
                    second_reversed,
                    clockwise,
                }),
            value,
        } = stated(&result)
        else {
            panic!("directed angle for rev1={rev1} rev2={rev2}");
        };
        assert_eq!(
            (*second_reversed, *clockwise),
            (expected_rev, expected_cw),
            "rev1={rev1} rev2={rev2} ori={ori} side={side}"
        );
        let dir = |op: &Operand<Planar>| {
            let PlanarCurve::Line { start, end } = curve(&result, op) else {
                panic!("a line");
            };
            let (du, dv) = (end.get().u - start.get().u, end.get().v - start.get().v);
            let len = du.hypot(dv);
            (du / len, dv / len)
        };
        let (u, mut v) = (dir(op_a), dir(op_b));
        if *second_reversed {
            v = (-v.0, -v.1);
        }
        let ccw = (u.0 * v.1 - u.1 * v.0)
            .atan2(u.0 * v.0 + u.1 * v.1)
            .rem_euclid(std::f64::consts::TAU);
        let computed = if *clockwise {
            (-ccw).rem_euclid(std::f64::consts::TAU)
        } else {
            ccw
        };
        let target = dimension_scalar(&result, value, cadmpeg_ir::scalar::Angle::get);
        assert!(
            ((computed - target + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
                - std::f64::consts::PI)
                .abs()
                < 1e-12,
            "rev1={rev1} rev2={rev2} computed={computed} target={target}"
        );
    }

    // Reversed line against the horizontal axis (sense +1): raw 30° -> 0° is
    // 330° CCW; from the reversed line direction (210°) to -X (180°) is 330°.
    let axis_result = decode_specs(
        vec![(directed_line([0.0, 0.0], d2, [3.0, 0.0], -1.0), None)],
        &[ConstraintSpec {
            kind: 38,
            operands: &[A, H],
            value: Some(330.0),
            sector: Some((1, 1)),
            mode_integer: None,
        }],
    );
    assert!(matches!(
        stated(&axis_result),
        SketchRelation::Angle {
            sector: Some(AngleSector::Directed {
                second_reversed: true,
                clockwise: false,
            }),
            ..
        }
    ));
}

#[test]
fn point_at_center_uses_named_center_or_mints_one() {
    // No standing Center and points not at center: two constraints share one minted `:center`.
    let minted = decode_specs(
        vec![
            (circle(1.0, 2.0, 3.0), None),
            (point(1.0, 2.5), None),
            (point(1.5, 2.0), None),
        ],
        &[
            ConstraintSpec {
                kind: 35,
                operands: &[B, A],
                value: None,
                sector: None,
                mode_integer: None,
            },
            ConstraintSpec {
                kind: 35,
                operands: &[A, C],
                value: None,
                sector: None,
                mode_integer: None,
            },
        ],
    );
    let centers = minted
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.id.as_str().ends_with(":center"))
        .collect::<Vec<_>>();
    let [center] = centers.as_slice() else {
        panic!("one deduplicated minted center");
    };
    assert_eq!(center.construction, None);
    assert_eq!(center.centerline, None);
    assert_eq!(center.native_ref, None);
    assert_eq!(center.roles.len(), 1);
    assert_eq!(center.roles[0].role, DefiningRole::Center);
    assert_eq!(minted.ir().design.sketch_constraints.len(), 2);
    for constraint in &minted.ir().design.sketch_constraints {
        assert!(matches!(
            &constraint.relation,
            SketchRelation::Coincident { b: Operand::Entity(id), .. } if *id == center.id
        ));
    }
    assert!(!unstated(&minted));
    let findings = design_findings(&minted);
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings
        .iter()
        .all(|finding| finding.contains("design.solved-sketch-geometry-misses-constraint")));

    // Named Center distinct from point -> Coincident with named Center, no minting.
    let named = decode_specs(
        vec![
            (point(1.0, 2.0), None),
            (circle(1.0, 2.0, 3.0), Some(A)),
            (point(1.0, 2.0), None),
        ],
        &[ConstraintSpec {
            kind: 35,
            operands: &[C, B],
            value: None,
            sector: None,
            mode_integer: None,
        }],
    );
    assert!(named
        .ir()
        .design
        .sketch_entities
        .iter()
        .all(|entity| !entity.id.as_str().ends_with(":center")));
    assert!(matches!(stated(&named), SketchRelation::Coincident { .. }));

    // Named Center == Origin -> Coincident with Frame(Origin), even when a type 35 point lies there.
    let at_origin = decode_specs(
        vec![
            (circle(0.0, 0.0, 3.0), Some(ORIGIN)),
            (point(0.0, 0.0), None),
        ],
        &[ConstraintSpec {
            kind: 35,
            operands: &[B, A],
            value: None,
            sector: None,
            mode_integer: None,
        }],
    );
    assert!(matches!(
        stated(&at_origin),
        SketchRelation::Coincident {
            b: Operand::Frame(PrincipalEntity::Origin),
            ..
        }
    ));
    assert!(at_origin
        .ir()
        .design
        .sketch_entities
        .iter()
        .all(|item| item.roles.is_empty()));

    // Type 35 with the sketch origin and no Center field mints `:center`.
    let origin_operand = decode_constraint(vec![circle(0.0, 0.0, 2.0)], 35, &[A, ORIGIN], None);
    assert!(matches!(
        stated(&origin_operand),
        SketchRelation::Coincident {
            a: Operand::Frame(PrincipalEntity::Origin),
            b: Operand::Entity(id),
        } if id.as_str().ends_with(":center")
    ));

    // Named Center == constrained point -> redundant self-coincidence omitted.
    let self_center = decode_specs(
        vec![(point(1.0, 2.0), None), (circle(1.0, 2.0, 3.0), Some(A))],
        &[ConstraintSpec {
            kind: 35,
            operands: &[A, B],
            value: None,
            sector: None,
            mode_integer: None,
        }],
    );
    assert!(self_center.ir().design.sketch_constraints.is_empty());
    assert!(!unstated(&self_center));
    assert_eq!(design_findings(&self_center), Vec::<String>::new());

    // Ellipse with named Center -> Coincident.
    let ellipse_center = decode_specs(
        vec![
            (point(1.0, 2.0), None),
            (ellipse(1.0, 2.0, 3.0, 2.0), Some(A)),
            (point(1.0, 2.0), None),
        ],
        &[ConstraintSpec {
            kind: 35,
            operands: &[C, B],
            value: None,
            sector: None,
            mode_integer: None,
        }],
    );
    assert!(matches!(
        stated(&ellipse_center),
        SketchRelation::Coincident { .. }
    ));

    // Unread named Center and point not at center -> mints `:center`.
    let unread_center = decode_specs(
        vec![
            (circle(1.0, 2.0, 3.0), Some(SUPPORT_ID)),
            (point(1.0, 2.5), None),
        ],
        &[ConstraintSpec {
            kind: 35,
            operands: &[B, A],
            value: None,
            sector: None,
            mode_integer: None,
        }],
    );
    let [unread_constraint] = unread_center.ir().design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    assert!(matches!(
        &unread_constraint.relation,
        SketchRelation::Coincident {
            b: Operand::Entity(id),
            ..
        } if id.as_str().ends_with(":center")
    ));
    assert!(!unstated(&unread_center));
    let findings = design_findings(&unread_center);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(findings[0].contains("design.solved-sketch-geometry-misses-constraint"));

    // Named Center at the wrong position and type 35 point at center -> point takes
    // the center role with no minted `:center` and no coincidence stated.
    let mismatched_center = decode_specs(
        vec![
            (point(9.0, 9.0), None),
            (circle(1.0, 2.0, 3.0), Some(A)),
            (point(1.0, 2.0), None),
        ],
        &[ConstraintSpec {
            kind: 35,
            operands: &[C, B],
            value: None,
            sector: None,
            mode_integer: None,
        }],
    );
    assert!(mismatched_center.ir().design.sketch_constraints.is_empty());
    assert!(mismatched_center
        .ir()
        .design
        .sketch_entities
        .iter()
        .all(|item| !item.id.as_str().ends_with(":center")));
    let [wrong_center, circle_ent, actual_center] =
        mismatched_center.ir().design.sketch_entities.as_slice()
    else {
        panic!("three entities");
    };
    assert!(wrong_center.roles.is_empty());
    assert_eq!(actual_center.roles.len(), 1);
    assert_eq!(actual_center.roles[0].of, circle_ent.id);
    assert_eq!(actual_center.roles[0].role, DefiningRole::Center);
    assert!(!unstated(&mismatched_center));
    assert_eq!(design_findings(&mismatched_center), Vec::<String>::new());
}

#[test]
fn constraint_value_binds_parameter_and_respects_mode_integer() {
    for (curves, kind, operands) in [
        (
            vec![(line([0.0, 0.0], [1.0, 0.0], 7.0), None)],
            37,
            &[A][..],
        ),
        (
            vec![
                (point(0.0, 0.0), None),
                (line([0.0, 7.0], [1.0, 0.0], 3.0), None),
            ],
            33,
            &[A, B][..],
        ),
    ] {
        for (mode, expect_driven) in [(1, false), (2, true)] {
            let result = decode_specs(
                curves.clone(),
                &[ConstraintSpec {
                    kind,
                    operands,
                    value: Some(7.0),
                    sector: None,
                    mode_integer: Some(mode),
                }],
            );
            let SketchRelation::Distance {
                along: Some(DistanceAxis::Aligned),
                value: Dimension::Parameter(param_id),
                ..
            } = stated(&result)
            else {
                panic!("kind {kind} must bind its owned parameter as an aligned distance");
            };
            let parameter = result
                .ir()
                .design
                .parameters
                .iter()
                .find(|parameter| parameter.id == *param_id)
                .expect("bound parameter");
            if expect_driven {
                assert_eq!(parameter.definition, ParameterDefinition::Driven);
            } else {
                assert!(matches!(
                    parameter.definition,
                    ParameterDefinition::Expression(_)
                ));
            }
        }
    }
}

#[test]
fn ellipse_constraints_map_major_minor_tangent_and_coincident() {
    for (r0, r1, kind, expected) in [
        (3.0, 2.0, 52, (RadialMeasure::MinorRadius, 2.0)),
        (3.0, 2.0, 53, (RadialMeasure::MajorRadius, 3.0)),
        (2.0, 3.0, 52, (RadialMeasure::MajorRadius, 3.0)),
        (2.0, 3.0, 53, (RadialMeasure::MinorRadius, 2.0)),
    ] {
        let result = decode_specs(
            vec![(ellipse(0.0, 0.0, r0, r1), None)],
            &[ConstraintSpec {
                kind,
                operands: &[A],
                value: Some(expected.1),
                sector: None,
                mode_integer: None,
            }],
        );
        let SketchRelation::Radial { measure, value, .. } = stated(&result) else {
            panic!("a radial constraint");
        };
        assert_eq!(*measure, expected.0);
        assert_eq!(
            dimension_scalar(&result, value, cadmpeg_ir::scalar::Length::get),
            expected.1
        );
    }
    let coincident = decode_specs(
        vec![(point(3.0, 0.0), None), (ellipse(0.0, 0.0, 3.0, 2.0), None)],
        &[ConstraintSpec {
            kind: 34,
            operands: &[A, B],
            value: None,
            sector: None,
            mode_integer: None,
        }],
    );
    assert!(matches!(
        stated(&coincident),
        SketchRelation::Coincident { .. }
    ));
    for operands in [[A, B], [B, A]] {
        let tangent = decode_specs(
            vec![
                (ellipse(0.0, 0.0, 3.0, 2.0), None),
                (line([3.0, 0.0], [0.0, 1.0], 2.0), None),
            ],
            &[ConstraintSpec {
                kind: 36,
                operands: &operands,
                value: None,
                sector: None,
                mode_integer: None,
            }],
        );
        assert!(matches!(
            stated(&tangent),
            SketchRelation::Tangent { contact: None, .. }
        ));
    }
}

#[test]
fn prefixed_ftype_constraints_transfer_through_public_decode() {
    let distance = decode_prefixed_constraint(
        vec![point(1.0, 5.0), line([0.0, 1.0], [1.0, 0.0], 3.0)],
        CONSTRAINT_TYPE_PREFIX,
        36,
        &[A, B],
        Some(4.0),
    );
    let SketchRelation::Distance { value, .. } = stated(&distance) else {
        panic!("a distance");
    };
    assert_eq!(
        dimension_scalar(&distance, value, cadmpeg_ir::scalar::Length::get),
        4.0
    );

    let parallel = decode_prefixed_constraint(
        vec![
            line([0.0, 0.0], [1.0, 0.0], 3.0),
            line([0.0, 2.0], [1.0, 0.0], 1.0),
        ],
        CONSTRAINT_TYPE_PREFIX,
        43,
        &[A, B],
        None,
    );
    assert!(matches!(stated(&parallel), SketchRelation::Parallel { .. }));

    let unknown_prefix = [
        0xac, 0x96, 0x17, 0xe5, 0x00, 0x00, 0x00, 0xdb, 0x38, 0x3b, 0xe9, 0xd3,
    ];
    native(&decode_prefixed_constraint(
        vec![
            line([0.0, 0.0], [1.0, 0.0], 3.0),
            line([0.0, 2.0], [1.0, 0.0], 1.0),
        ],
        unknown_prefix,
        20,
        &[A, B],
        Some(2.0),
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

/// A distance to a circle transfers where its value is the shortest distance.
/// A value that reaches the far side or the center of a circle stays native.
#[test]
fn a_distance_to_a_circle_is_the_shortest_distance() {
    let bore = || circle(0.0, 0.0, 2.0);
    let level = |v: f64| line([-1.0, v], [1.0, 0.0], 1.0);
    for (first, second, shortest, others) in [
        (point(5.0, 0.0), bore(), 3.0, [7.0, 5.0]),
        (bore(), point(0.5, 0.0), 1.5, [2.5, 0.5]),
        (level(5.0), bore(), 3.0, [7.0, 5.0]),
        (bore(), circle(6.0, 0.0, 1.0), 3.0, [9.0, 6.0]),
        (bore(), circle(0.0, 0.0, 3.5), 1.5, [5.5, 0.0]),
    ] {
        let decode = |value| {
            let curves = vec![first.clone(), second.clone()];
            decode_constraint(curves, 33, &[A, B], Some(value))
        };
        let result = decode(shortest);
        let SketchRelation::Distance {
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: Dimension::Literal(value),
            ..
        } = stated(&result)
        else {
            panic!("an aligned distance");
        };
        assert_eq!(value.get(), shortest);
        for other in others {
            native(&decode(other));
        }
    }
    let to_axis = decode_constraint(vec![circle(0.0, 5.0, 2.0)], 33, &[A, H], Some(3.0));
    assert!(matches!(
        stated(&to_axis),
        SketchRelation::Distance {
            b: Operand::Frame(PrincipalEntity::XAxis),
            ..
        }
    ));
    let oval = vec![ellipse(0.0, 0.0, 3.0, 2.0), circle(9.0, 0.0, 2.0)];
    native(&decode_constraint(oval, 33, &[A, B], Some(4.0)));
}

#[test]
fn radial_distance_prefix_transfers_only_for_one_centerline_at_matching_distance() {
    const FIRST_CLASS_MNG: u8 = END_POINT + 1;
    let radial_prefix = [
        0xac, 0x96, 0x17, 0xe5, 0x00, 0x00, 0x00, 0xdb, 0x38, 0x3b, 0xe9, 0xd3,
    ];
    let centerline = || {
        let mut catalog = CATALOG.to_vec();
        catalog.extend(["PRTSketch", "Sketch"]);
        catalog.extend(CLASSES);
        catalog.push("MngFlgs");
        catalog
    };
    let decode_radial = |curves: Vec<(Curve, u8)>,
                         prefix: [u8; 12],
                         number: u32,
                         document: [u8; 16],
                         operands: &[u8],
                         value: Option<f64>| {
        let mng_flgs = FIRST_CLASS_MNG;
        let catalog = with_data_bloc(centerline());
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
        let mut support = list_field(FTR_LIST, &[ORIGIN, H, V]);
        support.push(0xfe);
        records.push(record(SUPPORT_ID, SUPPORT, support));
        for (id, tag) in [(ORIGIN, AXIS_ORIGIN), (H, AXIS_H), (V, AXIS_V)] {
            records.push(record(id, tag, vec![0xfe]));
        }
        let mut roster = vec![SUPPORT_ID];
        let mut next = A;
        for ((tag, packet), flags) in curves {
            let mut value_bytes = field_packet(packet);
            if flags != 0 {
                value_bytes.pop();
                value_bytes.extend([
                    mng_flgs, 0x81, 0xe8, 0x20, 0x0a, 0x37, 0x82, 0x81, flags, 0xfe,
                ]);
            }
            records.push(ValuedEntity {
                value: value_bytes,
                ..record(next, tag, vec![0xfe])
            });
            roster.push(next);
            next += 1;
        }
        let value_id = value.map(|value| {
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
            constraint_payload(
                prefixed_identity(document, prefix, number, 0),
                operands,
                value_id,
            ),
        ));
        roster.push(next);
        records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
        records[3].payload = roster_field(&roster);
        let mut heads = vec![vec![0x12, 0x85, 0x83]; records.len()];
        if let Some(value_id) = value_id {
            if let Some(pos) = records
                .iter()
                .position(|r| r.entity_id == u32::from(value_id))
            {
                heads[pos] = vec![0x12, 0x85, 0x81 + 5];
            }
        }
        super::decode(
            outer_container_catpart(&stream_with_catalog_values_and_heads(
                &records, &heads, &catalog,
            ))
            .0,
            &DecodeOptions::default(),
        )
    };
    // Positive: [centerline, line], [line, centerline], [centerline, point], [point, centerline].
    for (first, second, expected_dist) in [
        (
            (line([0.0, 0.0], [0.0, 1.0], 10.0), 0x01),
            (line([3.5, 0.0], [0.0, 1.0], 5.0), 0x00),
            3.5,
        ),
        (
            (line([3.5, 0.0], [0.0, 1.0], 5.0), 0x00),
            (line([0.0, 0.0], [0.0, 1.0], 10.0), 0x01),
            3.5,
        ),
        (
            (line([0.0, 0.0], [0.0, 1.0], 10.0), 0x01),
            (point(5.0, 2.0), 0x00),
            5.0,
        ),
        (
            (point(5.0, 2.0), 0x00),
            (line([0.0, 0.0], [0.0, 1.0], 10.0), 0x01),
            5.0,
        ),
    ] {
        let result = decode_radial(
            vec![first, second],
            radial_prefix,
            20,
            CONSTRAINT_DOCUMENT,
            &[A, B],
            Some(expected_dist),
        );
        let SketchRelation::Distance {
            along: Some(DistanceAxis::Aligned),
            doubled: Some(false),
            value,
            ..
        } = stated(&result)
        else {
            panic!("an un-doubled aligned radial distance");
        };
        assert_eq!(
            dimension_scalar(&result, value, cadmpeg_ir::scalar::Length::get),
            expected_dist
        );
    }

    // Negative: both centerlines, neither centerline, doubled value, non-parallel line,
    // missing value, wrong number, wrong document, wrong operand count.
    let cl = (line([0.0, 0.0], [0.0, 1.0], 10.0), 0x01);
    let par = (line([3.5, 0.0], [0.0, 1.0], 5.0), 0x00);
    let angled = (line([3.5, 0.0], [1.0, 1.0], 5.0), 0x00);
    for (curves, number, document, operands, value) in [
        (
            vec![cl.clone(), (line([3.5, 0.0], [0.0, 1.0], 5.0), 0x01)],
            20,
            CONSTRAINT_DOCUMENT,
            &[A, B][..],
            Some(3.5),
        ),
        (
            vec![(line([0.0, 0.0], [0.0, 1.0], 10.0), 0x00), par.clone()],
            20,
            CONSTRAINT_DOCUMENT,
            &[A, B],
            Some(3.5),
        ),
        (
            vec![cl.clone(), par.clone()],
            20,
            CONSTRAINT_DOCUMENT,
            &[A, B],
            Some(7.0),
        ),
        (
            vec![cl.clone(), angled],
            20,
            CONSTRAINT_DOCUMENT,
            &[A, B],
            Some(3.5),
        ),
        (
            vec![cl.clone(), par.clone()],
            20,
            CONSTRAINT_DOCUMENT,
            &[A, B],
            None,
        ),
        (
            vec![cl.clone(), par.clone()],
            21,
            CONSTRAINT_DOCUMENT,
            &[A, B],
            Some(3.5),
        ),
        (vec![cl.clone(), par], 20, [0x11; 16], &[A, B], Some(3.5)),
        (vec![cl], 20, CONSTRAINT_DOCUMENT, &[A], Some(3.5)),
    ] {
        native(&decode_radial(
            curves,
            radial_prefix,
            number,
            document,
            operands,
            value,
        ));
    }
}
