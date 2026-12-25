// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, SketchRelation};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::CurvePoint;

use super::{relation, relations, type_number, Member, Shape, StoredConstraint};
use crate::native::feature_tree::NamedFields;
use crate::native::{CatiaCatalog, CatiaNative};
use crate::test_support::test_feature_tree::{part, stream_with_catalog, CATALOG};
use crate::test_support::test_product::linked_identity;

const FTYPE: u8 = 0x43;
const ELTS: u8 = 0x44;
const VALUES: u8 = 0x45;

fn catalog() -> CatiaCatalog {
    let mut names = CATALOG.to_vec();
    names.extend(["ftype", "elts", "values"]);
    CatiaNative::decode(&stream_with_catalog(&part(), &names)).catalogs[0].clone()
}

fn type_field(kind: u32) -> Vec<u8> {
    let mut field = vec![FTYPE];
    field.extend(linked_identity([7; 16], kind, 0));
    field
}

fn read(payload: &[u8]) -> Option<StoredConstraint> {
    StoredConstraint::read(&NamedFields::of(payload, &catalog()))
}

fn entity(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("catia:outer:sketch-entity#{name}")).unwrap()
}

fn curve(shape: Shape) -> Member {
    Member::Curve(entity("0000000000-0000000001"), shape)
}

/// A stored identity with the one name `name`.
fn named_type(name: &[u8]) -> Vec<u8> {
    let length = u16::try_from(name.len()).unwrap();
    let mut identity = vec![0x11, 0x03];
    identity.extend([7; 16]);
    identity.extend(u32::from(length + 2).to_le_bytes());
    identity.extend(length.to_le_bytes());
    identity.extend(name);
    identity
}

/// The 18-byte name of a type whose last four bytes are `number`.
fn type_name(number: u32) -> Vec<u8> {
    let mut name = vec![
        0x02, 0x10, 0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x1e, 0x35, 0xdc, 0x47, 0xa9,
    ];
    name.extend(number.to_be_bytes());
    name
}

/// The type name holds the number of the type plus three.
#[test]
fn a_type_has_an_entity_name_or_a_type_name() {
    let mut entity_name = vec![0x09];
    entity_name.extend(33_u32.to_le_bytes());
    assert_eq!(type_number(&named_type(&entity_name)), Some(33));
    assert_eq!(type_number(&named_type(&type_name(0x24))), Some(33));
    assert_eq!(type_number(&named_type(&type_name(2))), None);
    let mut other = type_name(0x24);
    other[13] = 0xaa;
    assert_eq!(type_number(&named_type(&other)), None);
    let mut long = type_name(0x24);
    long.push(0);
    assert_eq!(type_number(&named_type(&long)), None);
    assert_eq!(type_number(&named_type(&type_name(0x24)[..17])), None);
}

/// A length with an axis is measured between the ends of its line, so both
/// need a point.
#[test]
fn a_length_along_an_axis_is_a_distance_of_the_ends() {
    let (line, axis) = (curve(Shape::Line), Member::Frame(PrincipalEntity::XAxis));
    let of = entity("0000000000-0000000001");
    let mut points = BTreeMap::from([((of.clone(), CurvePoint::Start), entity("start"))]);
    assert_eq!(relations(37, &[&line, &axis], Some(2.0), &points), None);
    points.insert((of, CurvePoint::End), entity("end"));
    let stated = relations(37, &[&line, &axis], Some(2.0), &points).unwrap();
    let [SketchRelation::Distance {
        a: Operand::Entity(a),
        b: Operand::Entity(b),
        along: Some(DistanceAxis::Along(Operand::Frame(PrincipalEntity::XAxis))),
        ..
    }] = stated.as_slice()
    else {
        panic!("one distance along the axis: {stated:?}");
    };
    assert_eq!((a, b), (&entity("start"), &entity("end")));
    let origin = Member::Frame(PrincipalEntity::Origin);
    for (operands, value) in [
        ([&line, &axis], None),
        ([&line, &origin], Some(2.0)),
        ([&line, &line], Some(2.0)),
        ([&axis, &line], Some(2.0)),
    ] {
        assert_eq!(relations(37, &operands, value, &points), None);
    }
}

#[test]
fn the_named_fields_hold_the_type_the_operands_and_the_value() {
    let mut payload = vec![ELTS, 0x83, 0x81, 0x8a, 0x81, 0x80];
    payload.extend(5120_u32.to_le_bytes());
    payload.push(0x81);
    payload.extend(type_field(33));
    payload.extend([VALUES, 0x82, 0x81, 0x8c, 0x80, 1, 2, 3, 4, 0xfe]);
    assert_eq!(
        read(&payload),
        Some(StoredConstraint {
            kind: 33,
            operands: vec![9, 5120],
            value: Some(11),
        })
    );
}

/// An operand with a descriptor keeps its place and names no entity of the
/// graph (`catia.md` §7.3.2).
#[test]
fn an_operand_can_have_a_descriptor() {
    let mut payload = vec![ELTS, 0x83, 0x81, 0x05];
    payload.extend([0xe5, 2, 0, 0, 0, 0xfe, 0xfe, 0x8a, 0x81, 0x8b, 0x92]);
    payload.extend(type_field(34));
    payload.push(0xfe);
    assert_eq!(
        read(&payload),
        Some(StoredConstraint {
            kind: 34,
            operands: vec![0, 10],
            value: None,
        })
    );
}

#[test]
fn a_repeated_or_unwalked_field_leaves_the_constraint_native() {
    let operands = [ELTS, 0x82, 0x81, 0x8a, 0x81];
    let mut repeated = operands.to_vec();
    repeated.extend(operands);
    repeated.extend(type_field(37));
    repeated.push(0xfe);
    assert_eq!(read(&repeated), None);
    let mut unwalked = operands.to_vec();
    unwalked.extend(type_field(37));
    unwalked.extend([0x10, 0x86, 0xfe]);
    assert_eq!(read(&unwalked), None);
}

#[test]
fn a_dimension_without_a_value_has_no_relation() {
    let (line, circle) = (curve(Shape::Line), curve(Shape::Circle));
    for (kind, operands) in [
        (33, vec![&line, &line]),
        (37, vec![&line]),
        (38, vec![&line, &line]),
        (44, vec![&circle]),
    ] {
        assert!(relation(kind, &operands, Some(2.0)).is_some(), "{kind}");
        assert_eq!(relation(kind, &operands, None), None, "{kind}");
    }
}

#[test]
fn types_forty_nine_and_fifty_take_a_line_and_their_own_axis() {
    let line = curve(Shape::Line);
    let horizontal = Member::Frame(PrincipalEntity::XAxis);
    let vertical = Member::Frame(PrincipalEntity::YAxis);
    assert!(matches!(
        relation(49, &[&line, &horizontal], None),
        Some(SketchRelation::Horizontal { b: None, .. })
    ));
    assert!(matches!(
        relation(50, &[&vertical, &line], None),
        Some(SketchRelation::Vertical { b: None, .. })
    ));
    assert_eq!(relation(49, &[&line, &vertical], None), None);
    assert_eq!(relation(50, &[&line, &horizontal], None), None);
    assert_eq!(relation(49, &[&line, &line], None), None);
}

/// The stored distance of a circle is measured from its edge, and the
/// record does not state which edge.
#[test]
fn a_distance_from_a_circle_has_no_relation() {
    let (point, line, circle) = (
        curve(Shape::Point),
        curve(Shape::Line),
        curve(Shape::Circle),
    );
    for other in [&point, &line, &circle] {
        assert_eq!(relation(33, &[&circle, other], Some(2.0)), None);
        assert_eq!(relation(33, &[other, &circle], Some(2.0)), None);
    }
}
